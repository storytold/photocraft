//! Match Font's recognition (#17511): ranks the installed fonts by how much they look like the
//! text inside a box of the visible composite.
//!
//! No trained model: the box is reduced to ink coverage, split into lines and glyphs, and the
//! glyphs of the tallest line (the bigger text decides) are compared shape by shape with the
//! glyphs each candidate face draws through this engine. A face's score is the mean distance
//! from each sample glyph to its closest glyph of that face; the lowest scores come first.
//!
//! [`recognize_fonts`] does the work on the calling thread; [`MatchFontJob`] runs it on a thread
//! of its own, so a new box can cancel a running search without the canvas waiting for it.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

use photocraft_color::PixelFormat;
use photocraft_doc::TextLayer;
use photocraft_doc::text::{CharStyle, FontVariation, TextRun};
use photocraft_geom::Rect;
use photocraft_raster::{Interrupt, Surface};
use skrifa::MetadataProvider;

use crate::TextEngine;

/// The most fonts a search lists.
pub const MAX_MATCHES: usize = 10;

/// Samples bigger than this are read at a lower resolution (a whole-canvas box stays bounded).
const MAX_SAMPLE_PIXELS: u64 = 4 << 20;
/// A box side longer than this is refused (no document is that large).
const MAX_BOX_SIDE: u32 = 1 << 20;
/// Side of the square grid each glyph is compared on.
const GRID: usize = 32;
/// Glyphs of the sample compared at most (spread evenly over the line).
const MAX_GLYPHS: usize = 48;
/// Connected ink areas labelled at most; a box with more is mostly texture, not text.
const MAX_COMPONENTS: usize = 8192;
/// Glyphs shorter than this (in sample pixels) are too small to tell faces apart.
const MIN_GLYPH_PX: u32 = 6;
/// Lightness difference between ink and background below which the box holds no text.
const MIN_CONTRAST: f32 = 0.2;
/// Point size (at 72 dpi, so pixels) the candidate faces draw their glyphs at.
const TEMPLATE_PX: f32 = 64.0;

const LATIN: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
const JAPANESE: &str = "あいうえおかきくけこさしすせそたちつてとなにぬねのアイウエオカキクケコサシスセソ日本語文字一人大中山川";
/// A face takes part in a Japanese search only when it maps all of these.
const JAPANESE_PROBE: [char; 3] = ['あ', 'ア', '日'];

/// Which fonts a search ranks: the Roman option ranks fonts with Latin letters, the Japanese
/// option only fonts with Japanese kana and kanji (also for Latin text).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MatchScript {
    #[default]
    Roman,
    Japanese,
}

/// One ranked font.
#[derive(Clone, Debug, PartialEq)]
pub struct FontMatch {
    pub family: String,
    /// The face's style name ("Regular", "Bold Italic"), or the named instance of a variable face.
    pub style: String,
    pub postscript_name: Option<String>,
    /// Distance from the sample (0 = the same shapes); lower ranks first.
    pub score: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchFontError {
    /// The search was cancelled before it finished.
    Cancelled,
    /// The box is larger than any document.
    TooLarge,
    /// Memory for the sample could not be reserved.
    OutOfMemory,
    /// The search thread ended without a result.
    Stopped,
}

impl std::fmt::Display for MatchFontError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            MatchFontError::Cancelled => "font search cancelled",
            MatchFontError::TooLarge => "font search box is too large",
            MatchFontError::OutOfMemory => "not enough memory for the font search",
            MatchFontError::Stopped => "font search stopped without a result",
        })
    }
}

impl std::error::Error for MatchFontError {}

/// Ranks the fonts of `engine` by the text inside `area` of `composite` (the visible composite of
/// the document; the caller leaves hidden layers out of it). `canvas` bounds what is read.
/// Returns at most [`MAX_MATCHES`] fonts, best first, or none when the box holds no text.
pub fn recognize_fonts(
    engine: &mut TextEngine,
    composite: &Surface,
    canvas: Rect,
    area: Rect,
    script: MatchScript,
    ctl: &Interrupt,
) -> Result<Vec<FontMatch>, MatchFontError> {
    if ctl.cancelled() {
        return Err(MatchFontError::Cancelled);
    }
    let sample = read_sample(composite, canvas, area, ctl)?;
    let Some(glyphs) = sample_glyphs(&sample) else {
        return Ok(Vec::new());
    };
    // At most 1/64 of the current process budget (128 MiB at the default ceiling).
    let limit = (photocraft_raster::memory::stats().1.effective_process_bytes / 64).min(128 << 20) as usize;
    let mut cache = match engine.fonts.match_cache.take() {
        Some(cache) if cache.script == script && cache.used <= limit => cache,
        _ => {
            let faces = candidates(engine, script, ctl);
            // Never publish a partial list if enumeration was interrupted.
            if ctl.cancelled() {
                return Err(MatchFontError::Cancelled);
            }
            Box::new(MatchCache::new(script, faces))
        }
    };
    let result = rank(engine, &glyphs, &mut cache, limit, ctl);
    // A cancelled comparison still leaves complete templates for the next box.
    engine.fonts.match_cache = Some(cache);
    result
}

/// Each entry belongs to one exact face or named instance in this database and repertoire.
/// Keep the first templates that fit. Evicting the oldest on a sequential scan would miss
/// every face on the next pass for large installations.
pub(crate) struct MatchCache {
    script: MatchScript,
    faces: Vec<(Candidate, Option<Vec<Glyph>>)>,
    used: usize,
}

impl MatchCache {
    pub(crate) fn new(script: MatchScript, faces: Vec<Candidate>) -> Self {
        Self { script, faces: faces.into_iter().map(|c| (c, None)).collect(), used: 0 }
    }
}

struct SearchBox {
    composite: Surface,
    canvas: Rect,
    area: Rect,
    script: MatchScript,
    cancel: AtomicBool,
}

type SearchResult = Result<Vec<FontMatch>, MatchFontError>;

impl SearchBox {
    fn run(&self, engine: &mut TextEngine) -> SearchResult {
        let check = || self.cancel.load(Ordering::Relaxed);
        let ctl = Interrupt::cancel_only(&check);
        #[cfg(not(target_arch = "wasm32"))]
        if !ctl.cancelled()
            && let Some(update) = engine.fonts.installed_update()
        {
            engine.fonts.apply_installed(update);
        }
        recognize_fonts(engine, &self.composite, self.canvas, self.area, self.script, &ctl)
    }
}

/// A search and its worker. Keep the job while the box moves and call [`Self::restart`].
/// Dropping the job cancels the search and releases the worker and its templates.
pub struct MatchFontJob {
    current: Arc<SearchBox>,
    rx: mpsc::Receiver<SearchResult>,
    #[cfg(not(target_arch = "wasm32"))]
    requests: mpsc::Sender<(std::sync::Weak<SearchBox>, mpsc::Sender<SearchResult>)>,
    #[cfg(target_arch = "wasm32")]
    engine: TextEngine,
}

impl MatchFontJob {
    /// Build the engine once on the search thread. On the web, run synchronously.
    pub fn spawn(make_engine: impl FnOnce() -> TextEngine + Send + 'static, composite: Surface, canvas: Rect, area: Rect, script: MatchScript) -> Self {
        let current = Arc::new(SearchBox { composite, canvas, area, script, cancel: AtomicBool::new(false) });
        let (tx, rx) = mpsc::channel();
        #[cfg(not(target_arch = "wasm32"))]
        {
            let (requests, queue) = mpsc::channel();
            let _ = requests.send((Arc::downgrade(&current), tx));
            // A failed spawn drops the queue and result senders, so the job reports Stopped.
            let _ = std::thread::Builder::new().name("photocraft-match-font".into()).spawn(move || {
                let mut engine = std::cell::LazyCell::new(make_engine);
                for (request, reply) in queue {
                    // Superseded requests don't keep old composites alive during the font scan.
                    if let Some(request) = request.upgrade() {
                        let result = if request.cancel.load(Ordering::Relaxed) { Err(MatchFontError::Cancelled) } else { request.run(&mut engine) };
                        let _ = reply.send(result);
                    }
                }
            });
            Self { current, rx, requests }
        }
        #[cfg(target_arch = "wasm32")]
        {
            let mut engine = make_engine();
            let _ = tx.send(current.run(&mut engine));
            Self { current, rx, engine }
        }
    }

    /// Replace the current box and discard any old result, even if it was already queued.
    /// The worker finishes at most one engine build, however often the box moves.
    pub fn restart(&mut self, composite: Surface, canvas: Rect, area: Rect, script: MatchScript) {
        self.cancel();
        self.current = Arc::new(SearchBox { composite, canvas, area, script, cancel: AtomicBool::new(false) });
        let (tx, rx) = mpsc::channel();
        self.rx = rx;
        #[cfg(not(target_arch = "wasm32"))]
        let _ = self.requests.send((Arc::downgrade(&self.current), tx));
        #[cfg(target_arch = "wasm32")]
        let _ = tx.send(self.current.run(&mut self.engine));
    }

    /// Asks the search to stop; its result is then [`MatchFontError::Cancelled`].
    pub fn cancel(&self) {
        self.current.cancel.store(true, Ordering::Relaxed);
    }

    /// The result once the search has finished; `None` while it runs.
    pub fn try_result(&self) -> Option<Result<Vec<FontMatch>, MatchFontError>> {
        match self.rx.try_recv() {
            Ok(r) => Some(r),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Err(MatchFontError::Stopped)),
        }
    }

    /// Blocks until the search has finished (tests, scripts).
    pub fn wait(&self) -> Result<Vec<FontMatch>, MatchFontError> {
        self.rx.recv().unwrap_or(Err(MatchFontError::Stopped))
    }
}

impl Drop for MatchFontJob {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// Ink coverage (0 = background, 1 = ink) of a box, row by row.
struct Coverage {
    width: usize,
    height: usize,
    ink: Vec<f32>,
}

/// Reads `area` ∩ `canvas` of `composite` as lightness over white, then as ink coverage. A box
/// over [`MAX_SAMPLE_PIXELS`] is read every `f`-th row with `f` columns averaged.
fn read_sample(composite: &Surface, canvas: Rect, area: Rect, ctl: &Interrupt) -> Result<Coverage, MatchFontError> {
    let r = area.intersect(&canvas);
    let empty = Coverage { width: 0, height: 0, ink: Vec::new() };
    if r.is_empty() {
        return Ok(empty);
    }
    if r.width() > MAX_BOX_SIDE || r.height() > MAX_BOX_SIDE {
        return Err(MatchFontError::TooLarge);
    }
    let pixels = u64::from(r.width()) * u64::from(r.height());
    let factor = ((pixels as f64 / MAX_SAMPLE_PIXELS as f64).sqrt().ceil() as u32).max(1);
    let (w, h) = (r.width().div_ceil(factor) as usize, r.height().div_ceil(factor) as usize);
    let mut lum: Vec<f32> = Vec::new();
    lum.try_reserve_exact(w * h).map_err(|_| MatchFontError::OutOfMemory)?;
    let mut row: Vec<[f32; 4]> = Vec::new();
    row.try_reserve_exact(r.width() as usize).map_err(|_| MatchFontError::OutOfMemory)?;
    row.resize(r.width() as usize, [0.0; 4]);
    for oy in 0..h {
        if ctl.cancelled() {
            return Err(MatchFontError::Cancelled);
        }
        // The middle source row of this output row.
        let y = r.y0 + (oy as u32 * factor + factor / 2).min(r.height() - 1) as i32;
        composite.read_rgba_into(Rect::new(r.x0, y, r.x1, y + 1), &mut row);
        for chunk in row.chunks(factor as usize) {
            let sum: f32 = chunk.iter().map(|p| over_white(*p)).sum();
            lum.push(sum / chunk.len() as f32);
        }
    }
    Ok(to_coverage(w, h, lum).unwrap_or(empty))
}

/// Lightness of a straight RGBA pixel over white.
fn over_white([r, g, b, a]: [f32; 4]) -> f32 {
    let a = if a.is_finite() { a.clamp(0.0, 1.0) } else { 1.0 };
    let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let y = if y.is_finite() { y.clamp(0.0, 1.0) } else { 1.0 };
    a * y + (1.0 - a)
}

/// Splits lightness into ink and background (Otsu's threshold; the smaller class is ink) and
/// maps it to ink coverage. `None` when the box has no two distinct tones.
fn to_coverage(width: usize, height: usize, lum: Vec<f32>) -> Option<Coverage> {
    let mut hist = [0u64; 256];
    for v in &lum {
        hist[(v * 255.0).round().clamp(0.0, 255.0) as usize] += 1;
    }
    let total: u64 = hist.iter().sum();
    let sum_all: f64 = hist.iter().enumerate().map(|(i, n)| i as f64 * *n as f64).sum();
    let (mut best, mut best_var) = (None, 0.0f64);
    let (mut n0, mut sum0) = (0u64, 0.0f64);
    for (t, n) in hist.iter().enumerate() {
        n0 += n;
        sum0 += t as f64 * *n as f64;
        let n1 = total - n0;
        if n0 == 0 || n1 == 0 {
            continue;
        }
        let (m0, m1) = (sum0 / n0 as f64, (sum_all - sum0) / n1 as f64);
        let var = n0 as f64 * n1 as f64 * (m1 - m0) * (m1 - m0);
        if var > best_var {
            best_var = var;
            best = Some((n0, n1, (m0 / 255.0) as f32, (m1 / 255.0) as f32));
        }
    }
    let (n0, n1, dark, light) = best?;
    if light - dark < MIN_CONTRAST {
        return None;
    }
    let dark_ink = n0 <= n1;
    let span = light - dark;
    let mut ink = lum;
    for v in &mut ink {
        let c = if dark_ink { (light - *v) / span } else { (*v - dark) / span };
        *v = c.clamp(0.0, 1.0);
    }
    Some(Coverage { width, height, ink })
}

/// One glyph as a normalised shape: ink on a [`GRID`]² square, scaled to its longer side and
/// centred, slightly blurred so a pixel's shift costs little.
struct Glyph {
    cells: Vec<f32>,
    /// ln(width / height) of its ink box.
    aspect: f32,
}

/// A connected area of ink.
#[derive(Clone, Copy)]
struct Component {
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
    pixels: usize,
}

/// The glyphs of every line of `cov` whose height is at least `min_line` of the tallest line.
/// `min_part` drops glyphs shorter than that share of their line (punctuation, dashes).
fn glyphs_of(cov: &Coverage, min_line: f32, min_part: f32) -> Vec<Glyph> {
    let (w, h) = (cov.width, cov.height);
    if w == 0 || h == 0 {
        return Vec::new();
    }
    let mask: Vec<bool> = cov.ink.iter().map(|c| *c >= 0.5).collect();
    // Label 8-connected ink; 0 = none, component k has label k + 1.
    let mut labels = vec![0u32; w * h];
    let mut comps: Vec<Component> = Vec::new();
    let mut stack = Vec::new();
    'scan: for start in 0..w * h {
        if !mask[start] || labels[start] != 0 {
            continue;
        }
        if comps.len() >= MAX_COMPONENTS {
            break 'scan;
        }
        let label = comps.len() as u32 + 1;
        let mut c = Component { x0: start % w, y0: start / w, x1: start % w + 1, y1: start / w + 1, pixels: 0 };
        labels[start] = label;
        stack.push(start);
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            c.pixels += 1;
            c.x0 = c.x0.min(x);
            c.x1 = c.x1.max(x + 1);
            c.y0 = c.y0.min(y);
            c.y1 = c.y1.max(y + 1);
            for ny in y.saturating_sub(1)..(y + 2).min(h) {
                for nx in x.saturating_sub(1)..(x + 2).min(w) {
                    let j = ny * w + nx;
                    if mask[j] && labels[j] == 0 {
                        labels[j] = label;
                        stack.push(j);
                    }
                }
            }
        }
        comps.push(c);
    }
    // Lines: runs of rows with ink (specks of under 3 pixels left out).
    let mut row_ink = vec![false; h];
    for c in comps.iter().filter(|c| c.pixels >= 3) {
        row_ink[c.y0..c.y1].iter_mut().for_each(|r| *r = true);
    }
    let mut lines: Vec<(usize, usize)> = Vec::new();
    let mut y = 0;
    while y < h {
        if row_ink[y] {
            let top = y;
            while y < h && row_ink[y] {
                y += 1;
            }
            lines.push((top, y));
        } else {
            y += 1;
        }
    }
    // A band of detached parts only (the dots over a line of i and j, accents) joins the band
    // just below when each part sits over a glyph of it, so the parts stay with their glyphs
    // whether or not a taller letter spans the gap. Dots and accents are no taller than twice
    // their width, even in narrowed type; a part taller than that is a stroke of a smaller line
    // of text, which stays its own band.
    let parts = |(top, bottom): (usize, usize)| comps.iter().filter(move |c| c.pixels >= 3 && c.y0 >= top && c.y1 <= bottom);
    let mut bands: Vec<(usize, usize)> = Vec::new();
    for line in lines {
        if let Some(above) = bands.last_mut() {
            let above_h = above.1 - above.0;
            if line.0 - above.1 <= above_h && above_h * 2 <= line.1 - line.0 && parts(*above).all(|a| is_mark(a) && parts(line).any(|b| stacked(a, b))) {
                above.1 = line.1;
                continue;
            }
        }
        bands.push(line);
    }
    let lines = bands;
    let tallest = lines.iter().map(|(a, b)| b - a).max().unwrap_or(0);
    let mut out = Vec::new();
    for (top, bottom) in lines {
        let line_h = bottom - top;
        if (line_h as f32) < tallest as f32 * min_line {
            continue;
        }
        // The line's components in reading order; parts that overlap horizontally by half the
        // narrower one (the dot of an i, an accent) form one glyph.
        let mut members: Vec<usize> = (0..comps.len()).filter(|&k| comps[k].pixels >= 3 && comps[k].y0 >= top && comps[k].y1 <= bottom).collect();
        members.sort_by_key(|&k| comps[k].x0);
        let mut units: Vec<(Component, Vec<u32>)> = Vec::new();
        for k in members {
            let c = comps[k];
            let joined = units.iter_mut().rev().take(3).find(|(u, _)| stacked(u, &c));
            match joined {
                Some((u, ls)) => {
                    u.x0 = u.x0.min(c.x0);
                    u.x1 = u.x1.max(c.x1);
                    u.y0 = u.y0.min(c.y0);
                    u.y1 = u.y1.max(c.y1);
                    u.pixels += c.pixels;
                    ls.push(k as u32 + 1);
                }
                None => units.push((c, vec![k as u32 + 1])),
            }
        }
        for (u, ls) in units {
            let (uw, uh) = (u.x1 - u.x0, u.y1 - u.y0);
            if (uh as u32) < MIN_GLYPH_PX || (uh as f32) < line_h as f32 * min_part || uw > uh * 3 {
                continue;
            }
            out.push(normalise(cov, &labels, &u, &ls));
        }
    }
    out
}

/// Whether `a` and `b` overlap horizontally by at least half the narrower one (the dot of an i
/// over its stem, an accent over its letter).
fn stacked(a: &Component, b: &Component) -> bool {
    let overlap = a.x1.min(b.x1).saturating_sub(a.x0.max(b.x0));
    overlap * 2 >= (a.x1 - a.x0).min(b.x1 - b.x0)
}

/// Whether `c` is shaped like a dot or an accent: no taller than twice its width, so the dot
/// of narrowed type still counts.
fn is_mark(c: &Component) -> bool {
    c.y1 - c.y0 <= (c.x1 - c.x0) * 2
}

/// The [`Glyph`] of the components `labels_in` inside `u`.
fn normalise(cov: &Coverage, labels: &[u32], u: &Component, labels_in: &[u32]) -> Glyph {
    let (uw, uh) = ((u.x1 - u.x0) as f32, (u.y1 - u.y0) as f32);
    let scale = GRID as f32 / uw.max(uh);
    let (ox, oy) = ((GRID as f32 - uw * scale) / 2.0, (GRID as f32 - uh * scale) / 2.0);
    let mut cells = vec![0.0f32; GRID * GRID];
    const SUB: usize = 3;
    for gy in 0..GRID {
        for gx in 0..GRID {
            let mut sum = 0.0;
            for sy in 0..SUB {
                for sx in 0..SUB {
                    let fx = (gx as f32 + (sx as f32 + 0.5) / SUB as f32 - ox) / scale;
                    let fy = (gy as f32 + (sy as f32 + 0.5) / SUB as f32 - oy) / scale;
                    if fx < 0.0 || fy < 0.0 || fx >= uw || fy >= uh {
                        continue;
                    }
                    let i = (u.y0 + fy as usize) * cov.width + u.x0 + fx as usize;
                    if labels_in.contains(&labels[i]) || labels[i] == 0 {
                        sum += cov.ink[i];
                    }
                }
            }
            cells[gy * GRID + gx] = sum / (SUB * SUB) as f32;
        }
    }
    Glyph { cells: blur(&cells), aspect: (uw / uh).ln() }
}

/// A [1 2 1]² blur of a [`GRID`]² square.
fn blur(cells: &[f32]) -> Vec<f32> {
    let pass = |src: &[f32], dx: usize, dy: usize| -> Vec<f32> {
        let mut out = vec![0.0; GRID * GRID];
        for y in 0..GRID {
            for x in 0..GRID {
                let at = |x: Option<usize>, y: Option<usize>| match (x, y) {
                    (Some(x), Some(y)) if x < GRID && y < GRID => src[y * GRID + x],
                    _ => 0.0,
                };
                let before = at(x.checked_sub(dx), y.checked_sub(dy));
                let after = at(Some(x + dx), Some(y + dy));
                out[y * GRID + x] = (before + 2.0 * src[y * GRID + x] + after) / 4.0;
            }
        }
        out
    };
    pass(&pass(cells, 1, 0), 0, 1)
}

fn distance(a: &Glyph, b: &Glyph) -> f32 {
    let cells: f32 = a.cells.iter().zip(&b.cells).map(|(x, y)| (x - y).abs()).sum::<f32>() / (GRID * GRID) as f32;
    cells + 0.1 * (a.aspect - b.aspect).abs()
}

/// The sample's glyphs to compare, or `None` when the box holds no text: the lines at least
/// 0.7 times as tall as the tallest one, spread evenly when there are many glyphs.
fn sample_glyphs(cov: &Coverage) -> Option<Vec<Glyph>> {
    let mut glyphs = glyphs_of(cov, 0.7, 0.25);
    if glyphs.len() > MAX_GLYPHS {
        let step = glyphs.len() as f32 / MAX_GLYPHS as f32;
        let keep: Vec<usize> = (0..MAX_GLYPHS).map(|i| (i as f32 * step) as usize).collect();
        glyphs = glyphs.into_iter().enumerate().filter(|(i, _)| keep.contains(i)).map(|(_, g)| g).collect();
    }
    (!glyphs.is_empty()).then_some(glyphs)
}

/// One face (or named instance of a variable face) a search can rank.
#[derive(Clone, Debug)]
pub(crate) struct Candidate {
    pub(crate) family: String,
    pub(crate) style: String,
    pub(crate) postscript_name: Option<String>,
    pub(crate) weight: f32,
    italic: bool,
    pub(crate) variations: Vec<FontVariation>,
    /// The repertoire characters the face maps.
    chars: String,
}

/// The faces of `engine` that have the script's characters; fewer when `ctl` cancels the search
/// (which then ends at its next check).
pub(crate) fn candidates(engine: &mut TextEngine, script: MatchScript, ctl: &Interrupt) -> Vec<Candidate> {
    let repertoire: String = match script {
        MatchScript::Roman => LATIN.to_string(),
        MatchScript::Japanese => format!("{LATIN}{JAPANESE}"),
    };
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for family in engine.fonts.families() {
        if ctl.cancelled() {
            break;
        }
        let faces = engine.fonts.faces(&family);
        let Some(info) = engine.fonts.family_info(&family) else {
            continue;
        };
        let fonts: Vec<_> = info.fonts().to_vec();
        for (face, font) in faces.into_iter().zip(fonts) {
            if ctl.cancelled() {
                break;
            }
            let Some(blob) = font.load(Some(&mut engine.fonts.fcx.source_cache)) else {
                continue;
            };
            let Ok(sk) = skrifa::FontRef::from_index(blob.as_ref(), font.index()) else {
                continue;
            };
            let charmap = sk.charmap();
            let chars: String = repertoire.chars().filter(|c| charmap.map(*c).is_some()).collect();
            let usable = match script {
                // Most of the Latin letters and digits.
                MatchScript::Roman => chars.chars().count() * 10 >= LATIN.len() * 9,
                MatchScript::Japanese => JAPANESE_PROBE.iter().all(|c| charmap.map(*c).is_some()),
            };
            if !usable {
                continue;
            }
            let base = Candidate {
                family: face.family.clone(),
                style: face.style.clone(),
                postscript_name: face.postscript_name.clone(),
                weight: face.weight,
                italic: face.italic,
                variations: Vec::new(),
                chars,
            };
            if face.instances.is_empty() {
                let ps = base.postscript_name.clone();
                push_once(&mut out, &mut seen, base, ps.as_deref());
                continue;
            }
            for (i, instance) in face.instances.iter().enumerate() {
                let variations: Vec<FontVariation> =
                    instance.coordinates.iter().map(|(tag, value)| FontVariation { axis: String::from_utf8_lossy(tag).into_owned(), value: *value }).collect();
                // The instance is drawn by its own PostScript name: the variable face's name would
                // select another face of the family that has it (a static Regular) at its weight.
                // Without one it keeps the variable face's, which every such instance shares, so
                // only its style tells it from the others (#26496).
                let own = face.instance_postscript_names.get(i).cloned().flatten();
                let candidate = Candidate {
                    style: instance.name.clone(),
                    postscript_name: own.clone().or_else(|| base.postscript_name.clone()),
                    weight: variations.iter().find(|v| v.axis == "wght").map_or(base.weight, |v| v.value),
                    variations,
                    ..base.clone()
                };
                push_once(&mut out, &mut seen, candidate, own.as_deref());
            }
        }
    }
    out
}

/// Adds `c` unless a face listed before it in the same family has its PostScript name `ps` (the
/// face's own, not one shared with other instances) or its style: a static Regular and a variable
/// face's Regular instance are one row.
fn push_once(out: &mut Vec<Candidate>, seen: &mut HashSet<String>, c: Candidate, ps: Option<&str>) {
    let row = format!("{}\nstyle\n{}", c.family, c.style.to_lowercase());
    let ps = ps.map(|ps| format!("{}\nps\n{}", c.family, ps.to_lowercase()));
    if seen.contains(&row) || ps.as_ref().is_some_and(|ps| seen.contains(ps)) {
        return;
    }
    seen.insert(row);
    seen.extend(ps);
    out.push(c);
}

#[cfg(test)]
thread_local! {
    pub(crate) static TEMPLATE_DRAWS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The glyphs `c` draws for its repertoire, through the same segmentation as the sample.
fn templates(engine: &mut TextEngine, c: &Candidate) -> Vec<Glyph> {
    #[cfg(test)]
    TEMPLATE_DRAWS.set(TEMPLATE_DRAWS.get() + 1);
    let text: String = c.chars.chars().flat_map(|ch| [ch, ' ', ' ']).collect();
    let style = CharStyle {
        font_family: c.family.clone(),
        font_style: c.style.clone(),
        postscript_name: c.postscript_name.clone(),
        weight: c.weight.round().clamp(1.0, 1000.0) as u16,
        italic: c.italic,
        size_pt: TEMPLATE_PX,
        variations: c.variations.clone(),
        ..Default::default()
    };
    let layer = TextLayer { text: text.clone(), runs: vec![TextRun { len: text.len(), style }], ..Default::default() };
    let (_, rendered) = engine.render(&layer, 72.0, PixelFormat::GRAYA8);
    let r = rendered.rect;
    if r.is_empty() || u64::from(r.width()) * u64::from(r.height()) > MAX_SAMPLE_PIXELS * 4 {
        return Vec::new();
    }
    let (w, h) = (r.width() as usize, r.height() as usize);
    let mut px = vec![[0.0f32; 4]; w * h];
    rendered.surface.read_rgba_into(r, &mut px);
    let cov = Coverage { width: w, height: h, ink: px.iter().map(|p| if p[3].is_finite() { p[3].clamp(0.0, 1.0) } else { 0.0 }).collect() };
    glyphs_of(&cov, 0.0, 0.0)
}

/// Scores each candidate against `glyphs` and returns the best [`MAX_MATCHES`].
fn rank(engine: &mut TextEngine, glyphs: &[Glyph], cache: &mut MatchCache, limit: usize, ctl: &Interrupt) -> Result<Vec<FontMatch>, MatchFontError> {
    let mut scored = Vec::new();
    let count = cache.faces.len();
    for (i, (c, cached)) in cache.faces.iter_mut().enumerate() {
        if ctl.cancelled() {
            return Err(MatchFontError::Cancelled);
        }
        ctl.progress(i as f32 / count as f32);
        let temporary;
        let shapes: &[Glyph] = if let Some(shapes) = cached {
            shapes
        } else {
            let drawn = templates(engine, c);
            let bytes = drawn.capacity() * size_of::<Glyph>() + drawn.iter().map(|g| g.cells.capacity() * size_of::<f32>()).sum::<usize>();
            if !drawn.is_empty() && bytes <= limit - cache.used {
                cache.used += bytes;
                cached.insert(drawn)
            } else {
                temporary = drawn;
                &temporary
            }
        };
        if shapes.is_empty() {
            continue;
        }
        let mut best: Vec<f32> = glyphs.iter().map(|g| shapes.iter().map(|t| distance(g, t)).fold(f32::INFINITY, f32::min)).collect();
        best.sort_by(f32::total_cmp);
        // The worst fifth is left out: glyphs that touch, or that no face has, say little.
        let keep = (best.len() * 4).div_ceil(5).max(1);
        let score = best[..keep].iter().sum::<f32>() / keep as f32;
        if score.is_finite() {
            scored.push(FontMatch { family: c.family.clone(), style: c.style.clone(), postscript_name: c.postscript_name.clone(), score });
        }
    }
    if ctl.cancelled() {
        return Err(MatchFontError::Cancelled);
    }
    scored.sort_by(|a, b| a.score.total_cmp(&b.score));
    scored.truncate(MAX_MATCHES);
    Ok(scored)
}

#[cfg(test)]
mod tests {
    use super::{Coverage, MatchCache, MatchScript, candidates, glyphs_of, rank};
    use crate::match_font_recognition_tests::small_engine;
    use photocraft_raster::Interrupt;

    #[test]
    fn uncached_faces_still_compete_when_the_template_budget_runs_out() {
        let mut engine = small_engine();
        let script = MatchScript::Roman;
        let faces = candidates(&mut engine, script, &Interrupt::NONE);
        let mut cache = MatchCache::new(script, faces);
        let glyphs = glyphs_of(&dotted_stems(false), 0.7, 0.25);
        let uncached = rank(&mut engine, &glyphs, &mut cache, 0, &Interrupt::NONE).unwrap();
        assert!(!uncached.is_empty());
        assert_eq!(cache.used, 0);
        assert_eq!(rank(&mut engine, &glyphs, &mut cache, 128 << 20, &Interrupt::NONE).unwrap(), uncached);
        assert!(cache.used > 0);
    }

    /// A 40×20 box with two dotted stems (3-row dots over 12-row stems, a 2-row gap), and with
    /// `tall` a full-height stem beside them that spans the gap.
    fn dotted_stems(tall: bool) -> Coverage {
        let (width, height) = (40, 20);
        let mut ink = vec![0.0; width * height];
        let mut fill = |x0: usize, x1: usize, y0: usize, y1: usize| (y0..y1).for_each(|y| (x0..x1).for_each(|x| ink[y * width + x] = 1.0));
        for x in [5, 12] {
            fill(x, x + 3, 2, 5);
            fill(x, x + 3, 7, 19);
        }
        if tall {
            fill(25, 28, 2, 19);
        }
        Coverage { width, height, ink }
    }

    #[test]
    fn a_dot_band_stays_with_its_stems_without_a_taller_neighbour() {
        let alone = glyphs_of(&dotted_stems(false), 0.7, 0.25);
        let beside = glyphs_of(&dotted_stems(true), 0.7, 0.25);
        assert_eq!(alone.len(), 2);
        assert_eq!(beside.len(), 3);
        for (a, b) in alone.iter().zip(&beside) {
            assert_eq!(a.cells, b.cells, "the dotted stem reads differently without a taller neighbour");
        }
    }

    #[test]
    fn a_narrow_dot_stays_with_its_stem_without_a_taller_neighbour() {
        // A narrowed i: a 5x8 dot 5 px over a 4x36 stem.
        let (width, height) = (30, 54);
        let letters = |tall: bool| {
            let mut ink = vec![0.0; width * height];
            let mut fill = |x0: usize, x1: usize, y0: usize, y1: usize| (y0..y1).for_each(|y| (x0..x1).for_each(|x| ink[y * width + x] = 1.0));
            fill(5, 10, 2, 10);
            fill(5, 9, 15, 51);
            if tall {
                fill(20, 24, 2, 51);
            }
            Coverage { width, height, ink }
        };
        let alone = glyphs_of(&letters(false), 0.7, 0.25);
        let beside = glyphs_of(&letters(true), 0.7, 0.25);
        assert_eq!(alone.len(), 1);
        assert_eq!(beside.len(), 2);
        assert_eq!(alone[0].cells, beside[0].cells, "the narrow dot left its stem without a taller neighbour");
    }

    #[test]
    fn a_smaller_line_above_stays_out_of_the_glyphs_below() {
        let (width, height) = (20, 56);
        let stems = |small: bool| {
            let mut ink = vec![0.0; width * height];
            let mut fill = |x0: usize, x1: usize, y0: usize, y1: usize| (y0..y1).for_each(|y| (x0..x1).for_each(|x| ink[y * width + x] = 1.0));
            if small {
                fill(5, 8, 0, 12);
            }
            fill(5, 12, 24, 54);
            Coverage { width, height, ink }
        };
        let with_line = glyphs_of(&stems(true), 0.7, 0.25);
        let alone = glyphs_of(&stems(false), 0.7, 0.25);
        assert_eq!(with_line.len(), alone.len());
        assert_eq!(with_line[0].cells, alone[0].cells, "a smaller line above changed the glyph below");
    }
}

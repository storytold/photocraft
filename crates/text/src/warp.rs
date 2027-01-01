//! Warp Text: bends the glyph outlines of a type layer with one of Photoshop's fifteen warp
//! styles (the PSD `warp` descriptor's `warpStyle`).
//!
//! The style math lives in `photocraft_geom::warp` (shared with Edit › Transform › Warp): our
//! own closed-form approximations of each style's look (observed behaviour, not Adobe's
//! formulas), the identity at `bend = 0` and continuous in `bend`. The mapping is evaluated per
//! point; the renderer subdivides long segments so straight edges bend.

use photocraft_doc::text::{TextShape, TextWarp};
use photocraft_doc::vector::Subpath;
use photocraft_geom::warp::{StyleWarp, Warp as BoxWarp, WarpStyle};
use photocraft_geom::{Rect, TILE_SIZE};
use photocraft_raster::Surface;
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use crate::layout::{LineInfo, TextLayout};

/// Warp styles in Photoshop's menu order: (PSD `warpStyle` value, short id used by commands).
pub const STYLES: [(&str, &str); 15] = [
    ("warpArc", "arc"),
    ("warpArcLower", "arcLower"),
    ("warpArcUpper", "arcUpper"),
    ("warpArch", "arch"),
    ("warpBulge", "bulge"),
    ("warpShellLower", "shellLower"),
    ("warpShellUpper", "shellUpper"),
    ("warpFlag", "flag"),
    ("warpWave", "wave"),
    ("warpFish", "fish"),
    ("warpRise", "rise"),
    ("warpFisheye", "fisheye"),
    ("warpInflate", "inflate"),
    ("warpSqueeze", "squeeze"),
    ("warpTwist", "twist"),
];

/// PSD style name (`warpArc`) for a short id (`arc`, case-insensitive) or a PSD name.
pub fn psd_style(id: &str) -> Option<&'static str> {
    let l = id.to_ascii_lowercase();
    if l == "none" || l == "warpnone" {
        return Some("warpNone");
    }
    STYLES.iter().find(|(psd, short)| psd.to_ascii_lowercase() == l || short.to_ascii_lowercase() == l).map(|(psd, _)| *psd)
}

/// Short id (`flag`, `none`) for a PSD style name (`warpFlag`, `warpNone`): the reverse of [`psd_style`].
pub fn short_style(psd: &str) -> Option<&'static str> {
    if psd == "warpNone" {
        return Some("none");
    }
    STYLES.iter().find(|(p, _)| *p == psd).map(|(_, short)| *short)
}

/// Where a glyph goes when the layout is bent: see [`Warp::place_glyph`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Placement {
    /// Not path text: bend the outline point by point with [`Warp::apply`].
    Bend,
    /// Beyond either end of the path: the glyph is not drawn.
    Hidden,
    /// Path text: the glyph keeps its shape and is moved rigidly by this text-space map
    /// (`[a, b, c, d, e, f]`, applied to text-space points).
    Frame([f64; 6]),
}

/// A warp prepared for one layout: the shared style math of
/// [`photocraft_geom::warp::StyleWarp`] (also used by Edit › Transform › Warp) over the text box,
/// or a path the type runs along.
#[derive(Clone, Debug)]
pub struct Warp(Kind);

#[derive(Clone, Debug)]
enum Kind {
    Style(Box<StyleWarp>),
    /// A Cylinder over the text box: its mesh, in text space.
    Cylinder(Box<BoxWarp>),
    Path(PathFrame),
}

/// Whether `w` is a Cylinder, which has seven values in place of a bend.
pub fn is_cylinder(w: &TextWarp) -> bool {
    w.style == WarpStyle::Cylinder.psd_name()
}

/// Largest text-space value of a Cylinder that is drawn: far past any real type, and small enough
/// that a hostile file's values stay finite through the mesh and the layer's transform.
const MAX_CYLINDER_VALUE: f64 = 1e7;

/// The Cylinder `w` over the text box `bounds`. `None` for another style, an empty box, or values
/// that describe no upright cylinder (the only kind measured).
fn cylinder(w: &TextWarp, bounds: [f64; 4]) -> Option<BoxWarp> {
    let upright = w.horizontal && w.horizontal_distortion == 0.0 && w.vertical_distortion == 0.0;
    let boxed = bounds.iter().all(|v| v.is_finite()) && bounds[2] > bounds[0] && bounds[3] > bounds[1];
    if !is_cylinder(w) || !upright || !boxed || w.values.iter().any(|v| v.is_nan() || v.abs() > MAX_CYLINDER_VALUE) {
        return None;
    }
    BoxWarp::cylinder(&w.values, bounds)
}

/// Where the Cylinder `c` puts the text-space point `(x, y)`. Its lines from the top edge to the bottom one are
/// straight, so ink above or below the text box (a baseline shift, tall marks) goes on along them: the mesh
/// alone would flatten it onto the edge. Past the sides it stays on the silhouettes.
fn on_cylinder(c: &BoxWarp, x: f64, y: f64) -> (f64, f64) {
    let [_, y0, _, y1] = c.bounds;
    let (top, bottom) = (c.map(x, y0), c.map(x, y1));
    let t = (y - y0) / (y1 - y0);
    (top.0 + (bottom.0 - top.0) * t, top.1 + (bottom.1 - top.1) * t)
}

/// Whether `t` is drawn deformed (set on a path, or warped), so its glyphs leave its laid-out lines.
pub fn deforms(t: &photocraft_doc::TextLayer) -> bool {
    Warp::on_path(&t.shape).is_some() || t.warp.as_ref().is_some_and(|w| Warp::new(w, [0.0, 0.0, 1.0, 1.0]).is_some())
}

/// Whether the pixels `t` shows cover document point (`x`, `y`): ink is drawn there, not only inside its ink's
/// bounds. A cache without alpha counts its whole content bounds.
pub fn covers(t: &photocraft_doc::TextLayer, x: f64, y: f64) -> bool {
    let Some(c) = &t.cache else { return false };
    let r = c.content_bounds();
    let (px, py) = (x.floor(), y.floor());
    if r.is_empty() || !(px >= f64::from(r.x0) && px < f64::from(r.x1) && py >= f64::from(r.y0) && py < f64::from(r.y1)) {
        return false;
    }
    let (px, py) = (px as i32, py as i32);
    !c.format().alpha || c.sample_channel(px, py, c.channels() - 1) > 0.0
}

/// Whether `t`'s hit uses the pixels it shows rather than its laid-out lines, because those pixels can sit
/// off the lines: text set on a path or warped, or imported type that still shows the pixels read from its file
/// (#24476) where they lie off `laid` (its layout and text → document transform; none to be had counts as off), as
/// when a font was substituted. Imported type whose layout agrees with its pixels keeps its line boxes, so a press
/// between its letters still lands on it. Warped type uses [`covers`], while imported off-layout type uses
/// [`covers_imported_line`].
pub fn hits_by_pixels(t: &photocraft_doc::TextLayer, laid: Option<(&crate::TextLayout, &photocraft_geom::Affine)>) -> bool {
    deforms(t) || shown_off_layout(t, laid)
}

/// Whether `t` is imported type, not warped or on a path, that still shows the pixels read from its file where they lie
/// off `laid` (its layout and text → document transform; none to be had counts as off). Its layout is then drawn
/// nowhere, so neither its lines nor its bounds are a hit; the shown line bands and raster bounds are (#24476, #25623).
pub fn shown_off_layout(t: &photocraft_doc::TextLayer, laid: Option<(&crate::TextLayout, &photocraft_geom::Affine)>) -> bool {
    if deforms(t) || t.cache_from_file == Some(false) {
        return false;
    }
    // The bounds of the pixels that show: clear pixels a file keeps colour in do not count.
    let Some(ink) = t.cache.as_ref().map(shown_ink).filter(|r| !r.is_empty()) else { return false };
    let ink = [f64::from(ink.x0), f64::from(ink.y0), f64::from(ink.x1), f64::from(ink.y1)];
    !laid.is_some_and(|(l, aff)| layout_matches_pixels(l, aff, &t.text, ink))
}

/// How many caches of shown ink or line bands to remember on a thread.
const SHOWN_INK_MEMO: usize = 64;

/// Pixel and scratch read-error generations of a scanned surface.
type ScanGeneration = (u64, u64);

/// What the line bands of a surface depend on: its pixels, whether its lines are columns, and what joins their parts.
type BandKey = (ScanGeneration, bool, LineJoin);

thread_local! {
    /// The covered bounds of recently classified caches, by their pixels' generation and the scratch read-error
    /// generation they were scanned in, oldest first.
    static SHOWN_INK: std::cell::RefCell<VecDeque<(ScanGeneration, Rect)>> =
        const { std::cell::RefCell::new(VecDeque::new()) };
    /// Bands of retained imported pixels, with the same invalidation as covered bounds, by how they were scanned too.
    static SHOWN_LINES: std::cell::RefCell<VecDeque<(BandKey, Arc<[Rect]>)>> =
        const { std::cell::RefCell::new(VecDeque::new()) };
}

#[cfg(test)]
thread_local! {
    /// Raster scans [`shown_ink`] made on this thread, for tests.
    static SHOWN_INK_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The bounds of the pixels `c` shows ([`photocraft_raster::Surface::covered_bounds`]). The Type tool classifies every
/// candidate layer several times a frame while an edit is open, and the scan can visit every stored tile, so the result
/// is kept by the pixels' generation: unchanged pixels are scanned once. A tile whose scratch read fails reads as clear
/// until it recovers, which moves [`photocraft_raster::spill::read_error_generation`] but not the pixels' generation, so
/// the result is kept by both, and a scan during which that generation moved is not kept.
fn shown_ink(c: &photocraft_raster::Surface) -> photocraft_geom::Rect {
    let scratch = photocraft_raster::spill::read_error_generation();
    let generation = (c.generation(), scratch);
    if let Some(r) = SHOWN_INK.with_borrow(|memo| memo.iter().find(|(g, _)| *g == generation).map(|&(_, r)| r)) {
        return r;
    }
    #[cfg(test)]
    SHOWN_INK_SCANS.set(SHOWN_INK_SCANS.get() + 1);
    let r = c.covered_bounds();
    if photocraft_raster::spill::check_since(scratch).is_err() {
        return r;
    }
    SHOWN_INK.with_borrow_mut(|memo| {
        if memo.len() >= SHOWN_INK_MEMO {
            memo.pop_front();
        }
        memo.push_back((generation, r));
    });
    r
}

/// Line bands of the retained imported pixels, in document coordinates (#25623), for `t` laid out as `laid`. A run of
/// adjacent occupied rows (columns, where the lines run down the document) makes one band spanning the first to the
/// last ink in those rows, including gaps between letters; runs that `laid` tells are parts of one line, as a dot over
/// its stem, make one band too ([`LineJoin`]). A cache without alpha has one band. `None` where such bands do not
/// describe the lines, so the pixels are the hit ([`covers`]): lines at an angle to the document's axes share its rows
/// and columns, and a non-clear default has no finite ink support independent of content bounds.
pub fn imported_line_bands(t: &photocraft_doc::TextLayer, laid: Option<&TextLayout>) -> Option<Arc<[Rect]>> {
    let c = t.cache.as_ref()?;
    if c.format().alpha && c.default_pixel().last().is_some_and(|&a| a > 0.0) {
        return None;
    }
    let columns = lines_run_down(t)?;
    let join = laid.map_or(LineJoin::default(), |l| LineJoin::new(l, t, columns));
    let scratch = photocraft_raster::spill::read_error_generation();
    let key = ((c.generation(), scratch), columns, join);
    if let Some(bands) = SHOWN_LINES.with_borrow(|memo| memo.iter().find(|(k, _)| *k == key).map(|(_, r)| r.clone())) {
        return Some(bands);
    }
    let bands = scan_line_bands(c, columns, join);
    // A tile that was unreadable before the scan does not move the generation, so ask the tiles as well.
    if photocraft_raster::spill::check_since(scratch).is_ok() && c.scratch_health().is_ok() {
        SHOWN_LINES.with_borrow_mut(|memo| {
            if memo.len() >= SHOWN_INK_MEMO {
                memo.pop_front();
            }
            memo.push_back((key, bands.clone()));
        });
    }
    Some(bands)
}

/// The high-priority hit for imported type whose visible lines and substituted layout `laid` disagree.
pub fn covers_imported_line(t: &photocraft_doc::TextLayer, laid: Option<&TextLayout>, x: f64, y: f64) -> bool {
    imported_line_bands(t, laid).map_or_else(
        || covers(t, x, y),
        |bands| bands.iter().any(|r| x >= f64::from(r.x0) && x < f64::from(r.x1) && y >= f64::from(r.y0) && y < f64::from(r.y1)),
    )
}

/// Whether `t`'s lines run down (or up) the document rather than across it; `None` at an angle to both axes.
fn lines_run_down(t: &photocraft_doc::TextLayer) -> Option<bool> {
    /// The slope up to which a line counts as along an axis: a pixel in a thousand.
    const STRAIGHT: f64 = 1e-3;
    let [a, b, c, d, _, _] = t.transform.m;
    let (x, y) = if t.orientation == photocraft_doc::text::Orientation::Vertical { (c.abs(), d.abs()) } else { (a.abs(), b.abs()) };
    if x > 0.0 && y <= x * STRAIGHT {
        Some(false)
    } else if y > 0.0 && x <= y * STRAIGHT {
        Some(true)
    } else {
        None
    }
}

/// When two runs of ink one below the other are parts of one line, in document pixels across the line: the clear space
/// between them is at most `gap`, as between a dot and its stem, and together they are no thicker than `line`, which
/// two whole lines are however tightly they are set. A run that fits both of its neighbours goes with the one before it.
/// Where there are fewer bands than `lines`, dots standing apart not counted, some lines touch: those thicker than the `thickest` line are taken for
/// several. The default joins nothing and takes no band for several lines.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct LineJoin {
    gap: i32,
    line: i32,
    thickest: i32,
    lines: usize,
}

impl LineJoin {
    /// From the thinnest line of `l` with a visible character and the closest two of them stand: which run of ink is
    /// which line is not known, so a larger line beside small ones may keep its dots apart, but small lines never join.
    fn new(l: &TextLayout, t: &photocraft_doc::TextLayer, columns: bool) -> Self {
        let [a, b, c, d, _, _] = t.transform.m;
        let (x, y) = if l.vertical { (a, b) } else { (c, d) };
        let across = if columns { x.abs() } else { y.abs() };
        let visible: Vec<&LineInfo> = l.lines.iter().filter(|ln| is_visible(ln, &t.text)).collect();
        let thickness = visible.iter().map(|ln| ln.ascent + ln.descent);
        let thickest = f64::from(thickness.clone().fold(0.0, f32::max)) * across;
        let apart = visible.windows(2).map(|w| (w[1].baseline - w[0].baseline).abs());
        let line = thickness.chain(apart).filter(|v| *v > 0.0).fold(f32::INFINITY, f32::min);
        let line = f64::from(line) * across;
        if !line.is_finite() {
            return Self::default();
        }
        // A sixth of a line is wider than the space under a dot or an accent, and narrower than the one between lines at
        // ordinary leading.
        Self { gap: (line / 6.0) as i32, line: line as i32, thickest: thickest.ceil() as i32, lines: visible.len() }
    }
}

/// The bands of `c`'s ink along its rows, or along its `columns`. Scans stored tiles only, so empty space between
/// sparse lines or letters costs no raster work.
fn scan_line_bands(c: &Surface, columns: bool, join: LineJoin) -> Arc<[Rect]> {
    let format = c.format();
    if !format.alpha {
        let bounds = c.content_bounds();
        return if bounds.is_empty() { Arc::from([]) } else { Arc::from([bounds]) };
    }
    // The ink of each occupied row or column: its first pixel along the line and the one past its last.
    let mut spans = BTreeMap::<i32, (i32, i32)>::new();
    let bpp = format.bytes_per_pixel();
    let alpha = format.channels() - 1;
    for (coord, tile) in c.tiles() {
        let Ok(bytes) = tile.try_bytes() else { continue };
        let origin = coord.rect();
        let mut add = |across: i32, from: i32, to: i32| {
            spans.entry(across).and_modify(|s| *s = (s.0.min(from), s.1.max(to))).or_insert((from, to));
        };
        let covered = |px: &[u8]| photocraft_color::read_sample(px, format.sample, alpha) > 0.0;
        // The ink of each of the tile's columns, first and last row.
        let mut down = [None::<(i32, i32)>; TILE_SIZE as usize];
        for (row, y) in bytes.chunks_exact(bpp * TILE_SIZE as usize).zip(origin.y0..origin.y1) {
            let mut pixels = row.chunks_exact(bpp).take(origin.width() as usize);
            if columns {
                for (span, _) in down.iter_mut().zip(pixels).filter(|(_, px)| covered(px)) {
                    span.get_or_insert((y, y)).1 = y;
                }
                continue;
            }
            let Some(left) = pixels.clone().position(covered) else { continue };
            let right = pixels.rposition(covered).unwrap_or(left);
            add(y, origin.x0.saturating_add(left as i32), origin.x0.saturating_add(right as i32 + 1));
        }
        for (span, x) in down.iter().zip(origin.x0..origin.x1) {
            if let Some((top, bottom)) = span {
                add(x, *top, bottom.saturating_add(1));
            }
        }
    }
    let rect = |across: i32, (from, to): (i32, i32)| {
        let next = across.saturating_add(1);
        if columns { Rect::new(across, from, next, to) } else { Rect::new(from, across, to, next) }
    };
    let extent = |r: &Rect| if columns { (r.x0, r.x1) } else { (r.y0, r.y1) };
    // Joins each rectangle to the one before it where `one` says both are one band.
    let merge = |parts: Vec<Rect>, one: &dyn Fn(i32, i32) -> bool| {
        parts.into_iter().fold(Vec::<Rect>::new(), |mut bands, r| {
            let (from, to) = extent(&r);
            match bands.last_mut() {
                Some(last) if one(from.saturating_sub(extent(last).1), to.saturating_sub(extent(last).0)) => *last = last.union(&r),
                _ => bands.push(r),
            }
            bands
        })
    };
    let parts: Vec<Rect> = spans.into_iter().map(|(across, span)| rect(across, span)).collect();
    let runs = merge(parts.clone(), &|gap, _| gap <= 0);
    let bands = merge(runs, &|gap, thickness| gap <= join.gap && thickness <= join.line);
    // Lines that touch, as a descender and an ascender under it, would make one band as long as the longest of them.
    // Where one ends and the next begins is not known, so such ink is cut in strips no thicker than the gap that joins,
    // and where its ends jump by more than that, each as long as its own ink: the space beyond a short line's end stays
    // off it. Not row by row: the canvas grows a claimed area thinner than the pointer.
    let strip = join.gap.max(1);
    let thickness = |band: &Rect| extent(band).1.saturating_sub(extent(band).0);
    let touching = bands.iter().filter(|band| thickness(band) > join.gap).count() < join.lines;
    let several = |band: &Rect| touching && thickness(band) > join.thickest;
    let ends = |r: &Rect| if columns { (r.y0, r.y1) } else { (r.x0, r.x1) };
    let level = |a: i32, b: i32| a.abs_diff(b) <= strip.unsigned_abs();
    let alike = |a: &Rect, b: &Rect| level(ends(a).0, ends(b).0) && level(ends(a).1, ends(b).1);
    let mut parts = parts.into_iter().peekable();
    let mut out = Vec::<Rect>::new();
    for band in bands {
        let (start, end) = extent(&band);
        let own: Vec<Rect> = std::iter::from_fn(|| parts.next_if(|part| extent(part).0 < end)).collect();
        if several(&band) {
            let at = |part: &Rect| extent(part).0.saturating_sub(start) / strip;
            // Each row against the first of its strip, so ends that move a little per row do not add up.
            let mut first = None::<Rect>;
            for row in own {
                match out.last_mut() {
                    Some(last) if first.is_some_and(|f| at(&f) == at(&row) && alike(&f, &row)) => *last = last.union(&row),
                    _ => {
                        out.push(row);
                        first = Some(row);
                    }
                }
            }
        } else {
            out.push(band);
        }
    }
    out.into()
}

/// Whether a layout's ink in the document and the bounds of the pixels shown for it (`ink`, x0, y0, x1, y1) agree to
/// within half a line's thickness on every side: the font is the one the file was made with, or one of the same
/// metrics, so the laid-out lines stand where the glyphs are drawn. The layout's ink is what it draws
/// ([`crate::render::ink_rect`]): each glyph outline through the transform, with its baseline shift, and its underlines
/// and strikethroughs. Blank paragraphs and spaces draw nothing, a rotated layer is measured by its outlines rather than
/// the corners of its line boxes, and punctuation is measured by its glyphs rather than its lines' ascent and descent.
fn layout_matches_pixels(l: &crate::TextLayout, aff: &photocraft_geom::Affine, text: &str, ink: [f64; 4]) -> bool {
    let Some(thickness) = line_thickness(l, text) else { return false };
    let r = crate::render::ink_rect(l, aff);
    if r.is_empty() {
        return false;
    }
    let laid = [f64::from(r.x0), f64::from(r.y0), f64::from(r.x1), f64::from(r.y1)];
    // A line's thickness in the document: its extent across the line (text space y, or x for vertical columns)
    // through the transform, so a layer stretched along its lines keeps the tolerance of its height.
    let [a, b, c, d, _, _] = aff.m;
    let across = if l.vertical { a.hypot(b) } else { c.hypot(d) };
    let tol = f64::from(thickness) * across / 2.0;
    if !tol.is_finite() || tol <= 0.0 {
        return false;
    }
    let within =
        |inner: [f64; 4], outer: [f64; 4]| inner[0] >= outer[0] - tol && inner[2] <= outer[2] + tol && inner[1] >= outer[1] - tol && inner[3] <= outer[3] + tol;
    within(ink, laid) && within(laid, ink)
}

/// The thickness (ascent + descent, text space) of the first line of `l` with a visible character, or of its first
/// line when none has one (a paragraph of underlined spaces draws only its underline); `None` without lines.
fn line_thickness(l: &crate::TextLayout, text: &str) -> Option<f32> {
    let ln = l.lines.iter().find(|ln| is_visible(ln, text)).or_else(|| l.lines.first())?;
    Some(ln.ascent + ln.descent)
}

/// Whether line `ln` of `text` has a visible character.
fn is_visible(ln: &LineInfo, text: &str) -> bool {
    text.get(ln.range.clone()).is_none_or(|s| s.chars().any(|ch| !ch.is_whitespace()))
}

impl Warp {
    /// Prepares `w` for text whose bounds are `[x0, y0, x1, y1]` (text space). `None` for
    /// `warpNone`, unknown styles, an all-zero warp or empty bounds.
    pub fn new(w: &TextWarp, bounds: [f32; 4]) -> Option<Warp> {
        if is_cylinder(w) {
            return cylinder(w, bounds.map(f64::from)).map(|c| Warp(Kind::Cylinder(Box::new(c))));
        }
        let style = WarpStyle::parse(&w.style).filter(|s| s.is_preset() && s.psd_name() == w.style)?;
        StyleWarp::new(style, f64::from(w.value), f64::from(w.horizontal_distortion), f64::from(w.vertical_distortion), !w.horizontal, bounds.map(f64::from))
            .map(|s| Warp(Kind::Style(Box::new(s))))
    }

    /// The deformation of type on a path (`None` for any other shape, or a path without length).
    pub fn on_path(shape: &TextShape) -> Option<Warp> {
        let TextShape::Path { path, start, end, flip, .. } = shape else { return None };
        PathFrame::new(path, *start, *end, *flip).map(|f| Warp(Kind::Path(f)))
    }

    /// Path text with its logical left edge after paragraph alignment. A closed path has
    /// one lap of capacity from this edge, including centred and right-aligned text whose
    /// coordinates start below zero. Open paths keep their existing endpoint clipping.
    pub fn on_path_with_text_start(shape: &TextShape, text_start: f64) -> Option<Warp> {
        Self::on_path_oriented(shape, text_start, false)
    }

    /// Path text with its logical line start and orientation.
    /// Deforms text along a path with explicit line origin and vertical orientation support.
    pub fn on_path_oriented(shape: &TextShape, text_start: f64, vertical: bool) -> Option<Warp> {
        if !text_start.is_finite() {
            return None;
        }
        let mut warp = Self::on_path(shape)?;
        if let Kind::Path(frame) = &mut warp.0 {
            frame.text_start = text_start;
            frame.vertical = vertical;
        }
        Some(warp)
    }

    /// Path text laid out as `layout`: its left edge after alignment and its orientation, and
    /// with `lower_half` on a closed path (#19136) the lines after the first placed on the half
    /// of the path opposite the start, running the other way so they read upright. `None` for
    /// any shape but path text, or a path without length.
    pub fn on_path_for_layout(shape: &TextShape, layout: &TextLayout) -> Option<Warp> {
        let lower_half = matches!(shape, TextShape::Path { path, lower_half: true, .. } if path.closed) && !layout.vertical;
        let left = |lines: &[LineInfo]| lines.iter().map(|l| f64::from(l.x0)).filter(|x| x.is_finite()).reduce(f64::min);
        // The lines after the first need a second baseline below the first to go on a run of their own.
        let lower = layout.lines.split_first().filter(|_| lower_half).and_then(|(first, rest)| {
            let (upper, lower) = (f64::from(first.baseline), f64::from(rest.first()?.baseline));
            // Halfway between the first two baselines: a glyph, a caret or a decoration belongs to
            // the line whose baseline is nearer, whatever its own height (boxes of lines at
            // ordinary leading overlap, so no y between them clears both).
            let run = LowerRun { split: (upper + lower) / 2.0, shift: upper - lower, text_start: left(rest).unwrap_or(0.0) };
            (upper.is_finite() && lower.is_finite() && lower > upper).then_some((first, run))
        });
        let text_start = match &lower {
            // The first line has the upper half to itself.
            Some((first, _)) => left(std::slice::from_ref(first)).unwrap_or(0.0),
            None => layout.line_bounds().map_or(0.0, |bounds| f64::from(bounds[0])),
        };
        let mut warp = Self::on_path_oriented(shape, text_start, layout.vertical)?;
        if let (Some((_, run)), Kind::Path(frame)) = (lower, &mut warp.0) {
            frame.lower = Some(run);
        }
        Some(warp)
    }

    /// Text-space x nearest a point on a type path, using the same seam and one-lap
    /// interval as glyph placement. Used when clicking to place the caret after the seam.
    pub fn path_text_x(&self, x: f64, y: f64) -> Option<f64> {
        let Kind::Path(frame) = &self.0 else { return None };
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        let offset = frame.project(x, y) - frame.start;
        Some(if frame.closed {
            let origin = if frame.range_length.is_some() { 0.0 } else { frame.text_start };
            (offset - origin).rem_euclid(frame.length()) + origin
        } else {
            offset
        })
    }

    /// Caret hit testing in the occupied text interval. In a closed path's unused gap,
    /// choose the nearer endpoint along the path instead of always choosing the last caret.
    pub fn path_text_x_near_text(&self, x: f64, y: f64, text_end: f64) -> Option<f64> {
        let offset = self.path_text_x(x, y)?;
        let Kind::Path(frame) = &self.0 else { return None };
        if let Some(span) = frame.range_length {
            let lower = if frame.closed { 0.0 } else { (-frame.start).max(0.0) };
            let upper = if frame.closed { span.min(frame.length()) } else { span.min(frame.length() - frame.start) };
            let lower = lower.max(frame.text_start);
            let upper = upper.min(text_end).max(lower);
            let mut nearest = offset;
            if frame.closed && offset > upper && lower + frame.length() - offset < offset - upper {
                nearest -= frame.length();
            } else if frame.closed && offset < lower && offset + frame.length() - upper < lower - offset {
                nearest += frame.length();
            }
            return Some(nearest.clamp(lower, upper));
        }
        if frame.closed && text_end.is_finite() && offset > text_end {
            let previous = offset - frame.length();
            if frame.text_start - previous < offset - text_end {
                return Some(previous);
            }
        }
        Some(offset)
    }

    /// Where a click at (`x`, `y`) lands in path text laid out as `layout`: a text-space x and,
    /// for path text with `lower_half`, the index of the line the click is on (the lower run's x
    /// runs the other way round the path). Other path text has no line: the x is that of
    /// [`Warp::path_text_x_near_text`].
    pub fn path_hit_near_text(&self, x: f64, y: f64, layout: &TextLayout) -> Option<(f64, Option<usize>)> {
        let Kind::Path(frame) = &self.0 else { return None };
        match frame.line_hit(x, y, &layout.lines) {
            Some((offset, line)) => Some((offset, Some(line))),
            None => {
                let text_end = layout.line_bounds().map_or(0.0, |bounds| f64::from(bounds[2]));
                self.path_text_x_near_text(x, y, text_end).map(|offset| (offset, None))
            }
        }
    }

    /// Clip a decoration interval to an explicit path range.
    pub(crate) fn clip_decoration(&self, x0: f64, x1: f64) -> Option<(f64, f64)> {
        let Kind::Path(frame) = &self.0 else { return Some((x0, x1)) };
        let Some(span) = frame.range_length else { return Some((x0, x1)) };
        let lower = if frame.closed { 0.0 } else { (-frame.start).max(0.0) };
        let upper = if frame.closed { span.min(frame.length()) } else { span.min(frame.length() - frame.start) };
        let (a, b) = (x0.max(lower), x1.min(upper));
        (a < b).then_some((a, b))
    }

    /// Longest segment (text-space px) worth sending through [`Warp::apply`] unsplit.
    pub fn max_segment(&self) -> f64 {
        match &self.0 {
            Kind::Style(s) => s.max_segment(),
            // As a style's: a 32nd of the box's short side.
            Kind::Cylinder(c) => ((c.bounds[2] - c.bounds[0]).min(c.bounds[3] - c.bounds[1]) / 32.0).max(0.5),
            Kind::Path(_) => 2.0,
        }
    }

    /// Maps a text-space point.
    /// Applies path deformation to map horizontal or vertical text coordinates onto the curved baseline.
    pub fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        match &self.0 {
            Kind::Style(s) => s.apply(x, y),
            Kind::Cylinder(c) => on_cylinder(c, x, y),
            Kind::Path(p) => p.apply(x, y),
        }
    }

    /// The text-space point a Warp Text style draws at (`x`, `y`), or the nearest one its box reaches: where a
    /// click on warped glyphs lands in the laid-out lines. `None` for type on a path, whose place along the path
    /// is [`Warp::path_text_x`], and for a point that is not finite.
    pub fn unapply(&self, x: f64, y: f64) -> Option<(f64, f64)> {
        match &self.0 {
            Kind::Style(s) if x.is_finite() && y.is_finite() => Some(s.unapply(x, y)),
            Kind::Cylinder(c) if x.is_finite() && y.is_finite() => {
                let (s, t) = c.mesh.as_ref()?.param_at([x, y]);
                let [x0, y0, x1, y1] = c.bounds;
                Some((x0 + s * (x1 - x0), y0 + t * (y1 - y0)))
            }
            _ => None,
        }
    }

    /// Maps a text-space point of the line whose baseline is at text-space `baseline`, which may
    /// differ from `y` (a caret's or a selection's top and bottom, a shifted underline): path text
    /// with `lower_half` puts the point on the run of its line, so a mark that reaches into the
    /// neighbouring line's box stays on its own line's run.
    pub fn apply_on_line(&self, x: f64, y: f64, baseline: f64) -> (f64, f64) {
        match &self.0 {
            Kind::Style(s) => s.apply(x, y),
            Kind::Cylinder(c) => on_cylinder(c, x, y),
            Kind::Path(p) => p.apply_on_line(x, y, baseline),
        }
    }

    /// How to place a glyph whose horizontal centre is at text-space `cx`, on the first line.
    pub fn place_glyph(&self, cx: f64) -> Placement {
        self.place_glyph_at(cx, f64::NEG_INFINITY)
    }

    /// How to place a glyph whose horizontal centre is at text-space `cx` on the line whose
    /// baseline is at text-space `baseline`: path text with `lower_half` puts the lines after
    /// the first on the lower half of the path (see [`Warp::on_path_for_layout`]).
    pub fn place_glyph_at(&self, cx: f64, baseline: f64) -> Placement {
        match &self.0 {
            Kind::Style(_) | Kind::Cylinder(_) => Placement::Bend,
            Kind::Path(p) => p.frame_at(cx, baseline).map_or(Placement::Hidden, Placement::Frame),
        }
    }
}

/// The arc length along `path`, measured as type on it measures it (from the end it starts at
/// with `flip`), of the point on the path nearest (`x`, `y`): the `start` that puts the type's
/// origin where the Type tool clicked on the path. `None` for a path without length.
pub fn arc_length_at(path: &Subpath, flip: bool, x: f64, y: f64) -> Option<f64> {
    PathFrame::new(path, 0.0, None, flip).map(|f| f.project(x, y))
}

/// Effective explicit range in text-space units, limited by the path capacity.
pub fn path_range_length(shape: &TextShape) -> Option<f64> {
    let TextShape::Path { path, start, end: Some(end), flip, .. } = shape else { return None };
    let frame = PathFrame::new(path, *start, Some(*end), *flip)?;
    let capacity = if frame.closed { frame.length() } else { (frame.length() - frame.start).max(0.0) };
    Some(frame.range_length?.min(capacity))
}

/// Most cubic segments of a type path that are followed (a hostile file cannot make this large).
const MAX_PATH_SEGMENTS: usize = 4096;

/// Geometry for sampling and projecting points onto a text path.
#[derive(Clone, Debug)]
pub struct PathGeometry {
    frame: PathFrame,
}

impl PathGeometry {
    /// Flatten a non-degenerate path, optionally reversing its direction.
    pub fn new(path: &Subpath, flip: bool) -> Option<Self> {
        Some(Self { frame: PathFrame::new(path, 0.0, None, flip)? })
    }

    /// Total path length.
    /// Returns the total arc length of the flattened path frame.
    pub fn length(&self) -> f64 {
        self.frame.length()
    }

    /// Largest `f32` arc-length that never exceeds `length()`.
    pub fn canonical_length_f32(&self) -> f32 {
        let length = self.length();
        let f = length as f32;
        if f64::from(f) > length && f > 0.0 { f32::from_bits(f.to_bits() - 1) } else { f }
    }

    /// Returns the geometry traversed in the opposite direction.
    pub fn flipped(&self) -> Self {
        let mut pts = self.frame.pts.clone();
        pts.reverse();
        let mut cum = Vec::with_capacity(pts.len());
        let mut acc = 0.0;
        for (i, p) in pts.iter().enumerate() {
            if let Some(q) = i.checked_sub(1).and_then(|j| pts.get(j)) {
                acc += (p.0 - q.0).hypot(p.1 - q.1);
            }
            cum.push(acc);
        }
        Self {
            frame: PathFrame {
                pts,
                cum,
                closed: self.frame.closed,
                start: self.frame.start,
                range_length: self.frame.range_length,
                text_start: self.frame.text_start,
                vertical: self.frame.vertical,
                lower: self.frame.lower,
            },
        }
    }

    /// Sample a point and unit tangent at an arc length.
    pub fn sample(&self, arc: f64) -> Option<((f64, f64), (f64, f64))> {
        if !arc.is_finite() {
            return None;
        }
        let (p, t) = self.frame.at(arc);
        (p.0.is_finite() && p.1.is_finite() && t.0.is_finite() && t.1.is_finite()).then_some((p, t))
    }

    /// Projects to candidate branches maintaining movement-aware continuity near `previous`.
    pub fn project_near(&self, x: f64, y: f64, previous: f64) -> Option<(f64, f64)> {
        if !x.is_finite() || !y.is_finite() || !previous.is_finite() {
            return None;
        }
        let arc = self.frame.project_near(x, y, previous);
        let (p, t) = self.sample(arc)?;
        let distance = (x - p.0) * -t.1 + (y - p.1) * t.0;
        distance.is_finite().then_some((arc, distance))
    }

    /// Project a point to arc length and signed distance on the left normal.
    pub fn project(&self, x: f64, y: f64) -> Option<(f64, f64)> {
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        let arc = self.frame.project(x, y);
        let (p, t) = self.sample(arc)?;
        let distance = (x - p.0) * -t.1 + (y - p.1) * t.0;
        distance.is_finite().then_some((arc, distance))
    }
}

/// A flattened path with arc lengths: text-space `x` is arc length from `start`, `y` the
/// distance to the left of the direction of travel (the side the glyph tops point to).
#[derive(Clone, Debug)]
struct PathFrame {
    pts: Vec<(f64, f64)>,
    /// Arc length at each point.
    cum: Vec<f64>,
    start: f64,
    closed: bool,
    text_start: f64,
    range_length: Option<f64>,
    vertical: bool,
    /// The lines after the first, on the half of a closed path opposite `start` (#19136).
    lower: Option<LowerRun>,
}

/// Where path text with `lower_half` puts its lines after the first: along the stretch of path
/// opposite the first line's (its point reflection through half the path length), travelled
/// the other way, with tops toward the other side of the path.
#[derive(Clone, Copy, Debug, PartialEq)]
struct LowerRun {
    /// Text-space y halfway between the first two baselines: a line whose baseline is below it
    /// is on the lower run. The lines' boxes overlap at ordinary leading, so a point is placed
    /// by the baseline of its line, not by where its own y falls.
    split: f64,
    /// Added to a lower-run y so the second baseline sits on the path as the first one does.
    shift: f64,
    /// Left edge of the lower lines after alignment, where their one lap of capacity starts.
    text_start: f64,
}

impl PathFrame {
    /// Flattens a cubic Bézier subpath into polyline approximations with cumulative arc lengths and optional range limits.
    fn new(path: &Subpath, start: f32, end: Option<f32>, flip: bool) -> Option<PathFrame> {
        let mut pts: Vec<(f64, f64)> = Vec::new();
        for seg in path.segments().iter().take(MAX_PATH_SEGMENTS) {
            let p = seg.map(|q| (q.x, q.y));
            if p.iter().any(|q| !q.0.is_finite() || !q.1.is_finite()) {
                return None;
            }
            let poly = (p[1].0 - p[0].0).hypot(p[1].1 - p[0].1) + (p[2].0 - p[1].0).hypot(p[2].1 - p[1].1) + (p[3].0 - p[2].0).hypot(p[3].1 - p[2].1);
            let n = ((poly / 2.0).ceil() as usize).clamp(4, 128);
            if pts.is_empty() {
                pts.push(p[0]);
            }
            for i in 1..=n {
                let t = i as f64 / n as f64;
                let u = 1.0 - t;
                let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
                pts.push((a * p[0].0 + b * p[1].0 + c * p[2].0 + d * p[3].0, a * p[0].1 + b * p[1].1 + c * p[2].1 + d * p[3].1));
            }
        }
        // Drop repeated points so every piece has a direction.
        pts.dedup_by(|b, a| (b.0 - a.0).abs() < 1e-9 && (b.1 - a.1).abs() < 1e-9);
        if flip {
            pts.reverse();
        }
        let mut cum = Vec::with_capacity(pts.len());
        let mut acc = 0.0;
        for (i, p) in pts.iter().enumerate() {
            if let Some(q) = i.checked_sub(1).and_then(|j| pts.get(j)) {
                acc += (p.0 - q.0).hypot(p.1 - q.1);
            }
            cum.push(acc);
        }
        (pts.len() >= 2 && acc.is_finite() && acc > 1e-6 && start.is_finite()).then(|| PathFrame {
            pts,
            cum,
            // A click at the seam may project to either 0 or length (then round as f32).
            start: if path.closed { f64::from(start).rem_euclid(acc) } else { f64::from(start) },
            closed: path.closed,
            text_start: 0.0,
            range_length: end.map(|end| if end.is_finite() && end >= start { f64::from(end) - f64::from(start) } else { 0.0 }),
            vertical: false,
            lower: None,
        })
    }

    /// Total arc length of the flattened frame polyline.
    fn length(&self) -> f64 {
        self.cum.last().copied().unwrap_or(0.0)
    }

    /// Distance and arc length of the point on the flattened path nearest (`x`, `y`).
    fn project_with_dist(&self, x: f64, y: f64) -> (f64, f64) {
        let mut best = (f64::INFINITY, 0.0);
        for (i, w) in self.pts.windows(2).enumerate() {
            let [a, b] = [w[0], w[1]];
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let len2 = dx * dx + dy * dy;
            let t = if len2 > 0.0 { (((x - a.0) * dx + (y - a.1) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
            let d = (a.0 + dx * t - x).hypot(a.1 + dy * t - y);
            if d < best.0 {
                best = (d, self.cum.get(i).copied().unwrap_or(0.0) + len2.sqrt() * t);
            }
        }
        best
    }

    /// Arc length of the point on the flattened path nearest (`x`, `y`).
    fn project(&self, x: f64, y: f64) -> f64 {
        self.project_with_dist(x, y).1
    }

    /// Projects a point to candidate branches, maintaining continuity near `previous` while tracking closest projections.
    fn project_near(&self, x: f64, y: f64, previous: f64) -> f64 {
        if self.pts.len() < 2 {
            return 0.0;
        }
        let (min_d, nearest) = self.project_with_dist(x, y);
        let length = self.length();
        // Distance from current pointer (x, y) to the previous projected path point (self.at(previous)).
        // Smoothly broadens the candidate basin limit as the pointer moves farther from the path projection.
        let (prev_pt, _) = self.at(previous);
        let pointer_to_prev_path_dist = (x - prev_pt.0).hypot(y - prev_pt.1);
        let limit = min_d + (pointer_to_prev_path_dist * 0.5 + 0.5).clamp(0.5, 4.0);

        // Adjacent near-distance segments belong to one branch basin. Keep its closest
        // projection before comparing arc continuity between separate branches.
        struct Branch {
            first: usize,
            last: usize,
            distance: f64,
            arc: f64,
        }
        let mut branches: Vec<Branch> = Vec::new();
        for (i, w) in self.pts.windows(2).enumerate() {
            let [a, b] = [w[0], w[1]];
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let len2 = dx * dx + dy * dy;
            let t = if len2 > 0.0 { (((x - a.0) * dx + (y - a.1) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
            let distance = (a.0 + dx * t - x).hypot(a.1 + dy * t - y);
            if distance > limit {
                continue;
            }
            let arc = self.cum.get(i).copied().unwrap_or(0.0) + len2.sqrt() * t;
            if let Some(last) = branches.last_mut()
                && last.last + 1 == i
            {
                last.last = i;
                if distance < last.distance {
                    last.distance = distance;
                    last.arc = arc;
                }
            } else {
                branches.push(Branch { first: i, last: i, distance, arc });
            }
        }

        // Seam first and last basins merge across closed path endpoints.
        if self.closed
            && branches.len() > 1
            && branches.first().is_some_and(|f| f.first == 0)
            && branches.last().is_some_and(|l| l.last + 2 == self.pts.len())
            && let Some(last) = branches.pop()
            && let Some(first) = branches.first_mut()
            && last.distance < first.distance
        {
            first.distance = last.distance;
            first.arc = last.arc;
        }

        let continuity_distance = |arc: f64| -> f64 {
            let diff = (arc - previous).abs();
            if self.closed && length > 0.0 {
                let d = diff.rem_euclid(length);
                d.min(length - d)
            } else {
                diff
            }
        };

        let local_threshold = (pointer_to_prev_path_dist * 2.0 + 2.0).clamp(4.0, 24.0);
        branches
            .iter()
            .filter(|b| continuity_distance(b.arc) <= local_threshold)
            .min_by(|a, b| a.distance.total_cmp(&b.distance).then_with(|| continuity_distance(a.arc).total_cmp(&continuity_distance(b.arc))))
            .map(|b| b.arc)
            .unwrap_or_else(|| branches.iter().min_by(|a, b| continuity_distance(a.arc).total_cmp(&continuity_distance(b.arc))).map_or(nearest, |b| b.arc))
    }

    /// Point and unit tangent: closed paths wrap; open paths extend their end tangents.
    fn at(&self, s: f64) -> ((f64, f64), (f64, f64)) {
        let s = if self.closed { s.rem_euclid(self.length()) } else { s };
        let last = self.pts.len() - 1;
        let i = self.cum.partition_point(|&c| c < s).clamp(1, last);
        let (a, b) = (self.pts[i - 1], self.pts[i]);
        let len = (b.0 - a.0).hypot(b.1 - a.1).max(1e-12);
        let t = ((b.0 - a.0) / len, (b.1 - a.1) / len);
        let along = s - self.cum[i - 1];
        ((a.0 + t.0 * along, a.1 + t.1 * along), t)
    }

    /// Maps horizontal or vertical line-space coordinates onto the deformed path baseline.
    fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        self.apply_on_line(x, y, y)
    }

    /// [`PathFrame::apply`] for a point of the line whose baseline is at `baseline`.
    fn apply_on_line(&self, x: f64, y: f64, baseline: f64) -> (f64, f64) {
        if let Some(lower) = self.lower_run(baseline) {
            let (p, t) = self.at(self.lower_arc(x));
            let y = y + lower.shift;
            // The lower run travels against the path: its tangent is `-t`.
            return (p.0 + t.1 * y, p.1 - t.0 * y);
        }
        if self.vertical {
            let (p, t) = self.at(self.start + y);
            (p.0 + t.1 * x, p.1 - t.0 * x)
        } else {
            let (p, t) = self.at(self.start + x);
            (p.0 - t.1 * y, p.1 + t.0 * y)
        }
    }

    /// The lower run a text-space point at `y` belongs to, if any: `y` is its line's baseline.
    fn lower_run(&self, y: f64) -> Option<LowerRun> {
        self.lower.filter(|lower| !self.vertical && y > lower.split)
    }

    /// Which of `lines` a click at (`x`, `y`) is on when some of them are on the lower run, and
    /// the text-space x along that line (its nearer end when the click is beside it). The click's
    /// offset across the path is compared with each line's ascent and descent around its baseline
    /// (moved by `shift` on the lower run, so lines past the second reach outside the path), and
    /// its place along the path with the line's extent; where boxes overlap, the line whose box
    /// is centred nearer wins. `None` without a lower run.
    fn line_hit(&self, x: f64, y: f64, lines: &[LineInfo]) -> Option<(f64, usize)> {
        self.lower.filter(|_| !self.vertical)?;
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        let arc = self.project(x, y);
        let (p, t) = self.at(arc);
        let side = (x - p.0) * -t.1 + (y - p.1) * t.0;
        let length = self.length();
        let mut best: Option<((f64, f64), (f64, usize))> = None;
        for (index, line) in lines.iter().enumerate() {
            let baseline = f64::from(line.baseline);
            let (text_x, text_y) = match self.lower_run(baseline) {
                Some(lower) => (self.lower_arc(arc), -side - lower.shift),
                None => (arc - self.start, side),
            };
            let (mut x0, mut x1) = (f64::from(line.x0), f64::from(line.x1));
            if let Some(span) = self.range_length {
                let span = span.clamp(0.0, length);
                (x0, x1) = (x0.clamp(0.0, span), x1.clamp(0.0, span));
            }
            let (top, bottom) = (baseline - f64::from(line.ascent), baseline + f64::from(line.descent));
            if ![x0, x1, top, bottom].iter().all(|v| v.is_finite()) {
                continue;
            }
            let x1 = x1.max(x0);
            let offset = (text_x - x0).rem_euclid(length) + x0;
            let (offset, along) = if offset <= x1 {
                (offset, 0.0)
            } else if offset - x1 < x0 + length - offset {
                (x1, offset - x1)
            } else {
                (x0, x0 + length - offset)
            };
            let across = (top - text_y).max(text_y - bottom).max(0.0);
            let score = (along.hypot(across), (text_y - (top + bottom) / 2.0).abs());
            if best.is_none_or(|(b, _)| score.0.total_cmp(&b.0).then(score.1.total_cmp(&b.1)).is_lt()) {
                best = Some((score, (offset, index)));
            }
        }
        best.map(|(_, hit)| hit)
    }

    /// Arc length, in the direction of travel, where text-space `x` of a lower line lands: the
    /// first line's stretch `[start, start + span]` reflected through half the path length and
    /// read backwards, so `x` runs the other way round the path.
    fn lower_arc(&self, x: f64) -> f64 {
        let span = self.range_length.map_or(0.0, |span| span.clamp(0.0, self.length()));
        self.start + self.length() / 2.0 + span - x
    }

    /// The rigid map for a glyph centred at text-space `cx` on the line with baseline
    /// `baseline`; `None` outside the path.
    fn frame_at(&self, cx: f64, baseline: f64) -> Option<[f64; 6]> {
        let Some(lower) = self.lower_run(baseline) else { return self.frame(cx) };
        if !cx.is_finite() {
            return None;
        }
        let length = self.length();
        if let Some(span) = self.range_length {
            if span <= 0.0 || cx < 0.0 || cx > span || cx >= length {
                return None;
            }
        } else if !(lower.text_start..lower.text_start + length).contains(&cx) {
            return None;
        }
        let (p, t) = self.at(self.lower_arc(cx));
        // Turned to the reversed tangent `r = -t`, and moved by `shift` across the path.
        let (r0, r1, dy) = (-t.0, -t.1, lower.shift);
        Some([r0, r1, -r1, r0, p.0 - r0 * cx - r1 * dy, p.1 - r1 * cx + r0 * dy])
    }

    /// The rigid map for a glyph centred at text-space `cx`; `None` outside the path.
    fn frame(&self, cx: f64) -> Option<[f64; 6]> {
        let s = self.start + cx;
        if !cx.is_finite() {
            return None;
        }
        if let Some(span) = self.range_length {
            if span <= 0.0 || cx < 0.0 || cx > span || (self.closed && cx >= self.length()) || (!self.closed && !(0.0..=self.length()).contains(&s)) {
                return None;
            }
        } else if self.closed {
            if !(self.text_start..self.text_start + self.length()).contains(&cx) {
                return None;
            }
        } else if !(0.0..=self.length()).contains(&s) {
            return None;
        }
        let (p, t) = self.at(s);
        let m = [t.0, t.1, -t.1, t.0, p.0 - t.0 * cx, p.1 - t.1 * cx];
        if self.vertical {
            // Compose the rigid placement frame with the inverse rotation
            // mapping text space (x, y) to canonical line space (y, -x).
            Some([t.1, -t.0, t.0, t.1, m[4], m[5]])
        } else {
            Some(m)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `text` laid out and drawn by our engine through `transform`, its pixels then taken for a file's: (layout, layer,
    /// shown pixels).
    fn drawn_at(
        text: &str,
        style: photocraft_doc::text::CharStyle,
        transform: photocraft_geom::Affine,
    ) -> (crate::TextLayout, photocraft_doc::TextLayer, photocraft_raster::Surface) {
        let mut layer = photocraft_doc::TextLayer {
            text: text.into(),
            runs: vec![photocraft_doc::text::TextRun { len: text.len(), style }],
            transform,
            cache_from_file: Some(true),
            ..Default::default()
        };
        let (layout, drawn) = crate::TextEngine::new().render(&layer, 72.0, photocraft_color::PixelFormat::RGBA8);
        layer.cache = Some(drawn.surface.clone());
        (layout, layer, drawn.surface)
    }

    /// `text` laid out and drawn by our engine, its pixels then taken for a file's: (layout, layer, shown pixels).
    fn drawn_as_imported(text: &str, style: photocraft_doc::text::CharStyle) -> (crate::TextLayout, photocraft_doc::TextLayer, photocraft_raster::Surface) {
        drawn_at(text, style, photocraft_geom::Affine::IDENTITY)
    }

    /// `layer` showing a block over the bounds of its pixels moved `dy` document pixels down.
    fn shown_moved(layer: &photocraft_doc::TextLayer, dy: i32) -> photocraft_doc::TextLayer {
        let r = layer.cache.as_ref().map_or(photocraft_geom::Rect::EMPTY, |c| c.covered_bounds());
        let mut cache = photocraft_raster::Surface::new(photocraft_color::PixelFormat::RGBA8);
        cache.fill_rect(r.translate(0, dy), &[1.0, 1.0, 1.0, 1.0]);
        photocraft_doc::TextLayer { cache: Some(cache), ..layer.clone() }
    }

    /// Three quarters of the first line's thickness of `l`, in text pixels.
    fn most_of_a_line(l: &crate::TextLayout) -> i32 {
        l.lines.first().map_or(0, |ln| ((ln.ascent + ln.descent) * 0.75).ceil() as i32)
    }

    /// Imported type whose file pixels stand off its layout by more than half a line across the line is hit by those
    /// pixels, also when the layer is stretched along its lines, which leaves a line's thickness in the document as it
    /// was (#24476); pixels on the layout keep the line boxes, and so does type rendered by our engine.
    #[test]
    fn imported_pixels_off_the_layout_across_a_stretched_line_are_its_hit() {
        let style = photocraft_doc::text::CharStyle { size_pt: 24.0, ..Default::default() };
        let stretched = photocraft_geom::Affine { m: [4.0, 0.0, 0.0, 1.0, 0.0, 0.0] };
        let (layout, on_layout, _) = drawn_at("Text", style, stretched);
        assert!(!hits_by_pixels(&on_layout, Some((&layout, &stretched))), "pixels on the layout keep its line boxes");
        let off = shown_moved(&on_layout, most_of_a_line(&layout));
        assert!(hits_by_pixels(&off, Some((&layout, &stretched))), "pixels most of a line below the layout are its hit");
        assert!(hits_by_pixels(&off, None), "with no layout the pixels are its hit");
        let rendered = photocraft_doc::TextLayer { cache_from_file: Some(false), ..off };
        assert!(!hits_by_pixels(&rendered, Some((&layout, &stretched))), "our own rendering is on the layout");
    }

    /// Imported type that ends with blank paragraphs keeps its line boxes when its glyphs stand on its layout: the empty
    /// lines show no pixels, so they are no part of the comparison; glyphs shown off the layout are still its hit.
    #[test]
    fn trailing_blank_paragraphs_do_not_move_aligned_imported_type_off_its_layout() {
        let style = photocraft_doc::text::CharStyle { size_pt: 24.0, ..Default::default() };
        let (layout, aligned, _) = drawn_as_imported("Text\n\n  ", style);
        let identity = photocraft_geom::Affine::IDENTITY;
        assert!(layout.lines.len() > 1, "the blank paragraphs have lines of their own");
        assert!(!hits_by_pixels(&aligned, Some((&layout, &identity))), "the glyphs stand on the first line, the rest is blank");
        let off = shown_moved(&aligned, most_of_a_line(&layout));
        assert!(hits_by_pixels(&off, Some((&layout, &identity))), "glyphs most of a line below it are still off the layout");
    }

    /// A rotated layer whose short first line stands over a long one is compared by where its glyphs are drawn, not by
    /// the corners of the box around both lines, which a rotation swings out past them: aligned, it keeps its line boxes.
    #[test]
    fn rotated_lines_of_unequal_length_stay_on_their_layout() {
        let style = photocraft_doc::text::CharStyle { size_pt: 24.0, ..Default::default() };
        for turn in [-std::f64::consts::FRAC_PI_4, std::f64::consts::FRAC_PI_4] {
            let rotated = photocraft_geom::Affine::translate(400.0, 400.0).then(&photocraft_geom::Affine::rotate(turn));
            let (layout, layer, _) = drawn_at("i\nWWWWWWWWWWWW", style.clone(), rotated);
            assert!(!hits_by_pixels(&layer, Some((&layout, &rotated))), "the rotated lines stand where their glyphs are drawn ({turn})");
        }
    }

    /// Text raised by a baseline shift of more than its line's thickness is drawn above its line: pixels drawn there
    /// are on its layout, and the same pixels moved most of a line further are not.
    #[test]
    fn a_baseline_shift_moves_the_layout_with_its_glyphs() {
        let style = photocraft_doc::text::CharStyle { size_pt: 24.0, baseline_shift_pt: 60.0, ..Default::default() };
        let (layout, raised, _) = drawn_as_imported("Text", style);
        let identity = photocraft_geom::Affine::IDENTITY;
        assert!(!hits_by_pixels(&raised, Some((&layout, &identity))), "the raised glyphs are on the layout");
        let off = shown_moved(&raised, most_of_a_line(&layout));
        assert!(hits_by_pixels(&off, Some((&layout, &identity))), "glyphs most of a line below them are off it");
    }

    /// Punctuation stands low on its line, far below the line's ascent: pixels where its glyphs are drawn are on its
    /// layout, and the same pixels moved most of a line are not.
    #[test]
    fn punctuation_is_compared_by_its_glyphs_not_its_line() {
        let style = photocraft_doc::text::CharStyle { size_pt: 24.0, ..Default::default() };
        let (layout, dots, _) = drawn_as_imported("....", style);
        let identity = photocraft_geom::Affine::IDENTITY;
        assert!(!hits_by_pixels(&dots, Some((&layout, &identity))), "the dots are on the layout");
        let off = shown_moved(&dots, most_of_a_line(&layout));
        assert!(hits_by_pixels(&off, Some((&layout, &identity))), "dots most of a line below them are off it");
    }

    /// Spaces that lead a line move its glyphs along it without drawing: imported type whose glyphs stand where its
    /// layout puts them after those spaces keeps its line boxes, as the same text without them does, while glyphs
    /// standing a few spaces off their layout are still its hit.
    #[test]
    fn leading_spaces_do_not_move_aligned_imported_type_off_its_layout() {
        let style = photocraft_doc::text::CharStyle { size_pt: 24.0, ..Default::default() };
        let (plain_layout, plain, _) = drawn_as_imported("Text", style.clone());
        let (spaced_layout, spaced, spaced_ink) = drawn_as_imported("        Text", style);
        let identity = photocraft_geom::Affine::IDENTITY;
        assert!(!hits_by_pixels(&plain, Some((&plain_layout, &identity))), "the text without spaces stands on its layout");
        assert!(!hits_by_pixels(&spaced, Some((&spaced_layout, &identity))), "so does the same text after leading spaces");
        let displaced = photocraft_doc::TextLayer { cache: Some(spaced_ink), ..plain };
        assert!(hits_by_pixels(&displaced, Some((&plain_layout, &identity))), "glyphs drawn several spaces along from their layout are off it");
    }

    /// A paragraph of underlined spaces draws its underline, so it is part of the layout the shown pixels are compared
    /// with: imported type ending with one keeps its line boxes.
    #[test]
    fn an_underlined_paragraph_of_spaces_is_part_of_the_layout() {
        let style = photocraft_doc::text::CharStyle { size_pt: 24.0, underline: true, ..Default::default() };
        let (_, _, alone) = drawn_as_imported("Text", style.clone());
        let (layout, layer, ink) = drawn_as_imported("Text\n        ", style);
        assert!(ink.covered_bounds().y1 > alone.covered_bounds().y1, "the underline under the spaces is drawn below the first line");
        assert!(!hits_by_pixels(&layer, Some((&layout, &photocraft_geom::Affine::IDENTITY))), "the underlined spaces are on the layout");
    }

    /// The shown pixels' bounds are scanned once for unchanged pixels and again once they change.
    #[test]
    fn shown_ink_is_scanned_once_per_pixel_generation() {
        use photocraft_color::PixelFormat;
        use photocraft_geom::Rect;
        use photocraft_raster::Surface;
        let mut cache = Surface::new(PixelFormat::RGBA8);
        cache.fill_rect(Rect::new(0, 0, 10, 10), &[1.0, 1.0, 1.0, 1.0]);
        let layer = photocraft_doc::TextLayer { text: "Text".into(), cache: Some(cache), cache_from_file: Some(true), ..Default::default() };
        let before = SHOWN_INK_SCANS.get();
        for _ in 0..4 {
            assert!(shown_off_layout(&layer, None));
        }
        assert_eq!(SHOWN_INK_SCANS.get() - before, 1, "unchanged pixels are scanned once");
        let mut layer = layer;
        let Some(cache) = layer.cache.as_mut() else { return };
        cache.fill_rect(Rect::new(20, 20, 30, 30), &[1.0, 1.0, 1.0, 1.0]);
        let Some(cache) = layer.cache.as_ref() else { return };
        assert_eq!(shown_ink(cache), Rect::new(0, 0, 30, 30), "changed pixels are scanned again");
        assert_eq!(SHOWN_INK_SCANS.get() - before, 2);
    }

    #[test]
    fn imported_bands_join_glyphs_across_tiles_but_leave_the_space_between_lines() {
        use photocraft_color::PixelFormat;
        for format in [PixelFormat::RGBA8, PixelFormat::RGBA16, PixelFormat::RGBA32F] {
            let mut cache = Surface::new(format);
            let ink = [1.0, 0.0, 0.0, 0.5];
            cache.fill_rect(Rect::new(-8, -3, -2, 4), &ink);
            cache.fill_rect(Rect::new(260, 0, 264, 6), &ink);
            cache.fill_rect(Rect::new(15, 20, 25, 30), &ink);
            // Clear pixels with stored colour cannot extend or join visible bands.
            cache.fill_rect(Rect::new(-30, 7, 280, 20), &[1.0, 0.0, 0.0, 0.0]);
            let mut layer = photocraft_doc::TextLayer { cache: Some(cache), cache_from_file: Some(true), ..Default::default() };
            assert!(covers_imported_line(&layer, None, 130.0, 2.0));
            assert!(!covers(&layer, 130.0, 2.0));
            assert!(!covers_imported_line(&layer, None, -9.0, 2.0));
            assert!(!covers_imported_line(&layer, None, 264.0, 2.0));
            assert!(!covers_imported_line(&layer, None, 20.0, -4.0));
            assert!(!covers_imported_line(&layer, None, 20.0, 12.0));
            assert!(covers_imported_line(&layer, None, 20.0, 25.0));
            assert!(!covers_imported_line(&layer, None, 130.0, 25.0));
            assert!(!covers_imported_line(&layer, None, 20.0, 30.0));
            let before = imported_line_bands(&layer, None).unwrap();
            assert!(Arc::ptr_eq(&before, &imported_line_bands(&layer, None).unwrap()), "unchanged raster reuses the scanned bands");
            layer.cache.as_mut().unwrap().fill_rect(Rect::new(15, 6, 25, 20), &ink);
            assert!(covers_imported_line(&layer, None, 130.0, 12.0), "new ink joins the lines and invalidates their cached bands");
        }
    }

    /// A cache with white ink in each of `ink`.
    fn inked(ink: &[Rect]) -> Surface {
        let mut cache = Surface::new(photocraft_color::PixelFormat::RGBA8);
        for r in ink {
            cache.fill_rect(*r, &[1.0, 1.0, 1.0, 1.0]);
        }
        cache
    }

    /// Lines that run down the document (vertical type, or horizontal type turned a quarter) have their bands along
    /// their columns: a gap between glyphs of one column is on its line, the space between two columns is not.
    #[test]
    fn imported_bands_follow_lines_that_run_down_the_document() {
        use photocraft_doc::text::Orientation;
        // Two columns, the first with a gap between its glyphs, across a tile boundary.
        let cache = inked(&[Rect::new(250, 0, 270, 20), Rect::new(250, 260, 270, 280), Rect::new(300, 0, 320, 280)]);
        let turned = photocraft_geom::Affine::rotate(std::f64::consts::FRAC_PI_2);
        let layer = |orientation, transform| photocraft_doc::TextLayer {
            cache: Some(cache.clone()),
            cache_from_file: Some(true),
            orientation,
            transform,
            ..Default::default()
        };
        let upright = photocraft_geom::Affine::IDENTITY;
        for down in [layer(Orientation::Vertical, upright), layer(Orientation::Horizontal, turned)] {
            assert!(covers_imported_line(&down, None, 260.0, 140.0), "between the glyphs of a column");
            assert!(!covers_imported_line(&down, None, 285.0, 10.0), "between the columns");
            assert!(!covers_imported_line(&down, None, 260.0, 281.0), "below a column's end");
        }
        // The same pixels as lines across the document: their rows are what counts.
        assert!(covers_imported_line(&layer(Orientation::Vertical, turned), None, 285.0, 10.0));
    }

    /// Lines at an angle share the document's rows and columns, so no band describes them: their pixels are the hit.
    #[test]
    fn imported_type_at_an_angle_is_hit_by_its_pixels() {
        let transform = photocraft_geom::Affine::rotate(std::f64::consts::FRAC_PI_6);
        let cache = inked(&[Rect::new(0, 0, 10, 10), Rect::new(40, 5, 50, 15)]);
        let layer = photocraft_doc::TextLayer { cache: Some(cache), cache_from_file: Some(true), transform, ..Default::default() };
        assert!(imported_line_bands(&layer, None).is_none());
        assert!(covers_imported_line(&layer, None, 5.0, 7.0));
        assert!(!covers_imported_line(&layer, None, 25.0, 7.0), "clear pixels in a row of ink");
    }

    /// The clear rows under a line's dots are on that line, but the dots of the next line are not on the one above, and
    /// lines set as tightly as their own thickness stay apart.
    #[test]
    fn imported_bands_join_the_dots_of_a_line_but_not_the_next_line() {
        let style = photocraft_doc::text::CharStyle { size_pt: 60.0, ..Default::default() };
        let (layout, layer, _) = drawn_as_imported("iiii\niiii", style);
        let pitch = layout.lines[1].baseline - layout.lines[0].baseline;
        let line = pitch.min(layout.lines[0].ascent + layout.lines[0].descent);
        let at = |f: f32| (f * line) as i32;
        // Dots and stems of two lines, a dot's gap a tenth of a line and the lines' half of one.
        let next = at(1.4);
        let part = |y0: i32, y1: i32| [Rect::new(0, y0, 5, y1), Rect::new(40, y0, 45, y1)];
        let ink = [part(0, at(0.1)), part(at(0.2), at(0.9)), part(next, next + at(0.1)), part(next + at(0.2), next + at(0.9))].concat();
        let shown = photocraft_doc::TextLayer { cache: Some(inked(&ink)), ..layer.clone() };
        let hit = |layer: &photocraft_doc::TextLayer, y: i32| covers_imported_line(layer, Some(&layout), 20.0, f64::from(y));
        assert!(hit(&shown, at(0.15)), "between the dots and the stems of the first line");
        assert!(hit(&shown, next + at(0.15)), "and of the second");
        assert!(!hit(&shown, at(1.15)), "between the lines");

        let tight = [part(0, at(0.9)), part(at(1.0), at(1.9))].concat();
        let tight = photocraft_doc::TextLayer { cache: Some(inked(&tight)), ..layer };
        assert!(!hit(&tight, at(0.95)), "a gap as small as a dot's between two whole lines");
    }

    /// A long line whose descender touches the short line under it: each keeps the gaps between its own glyphs, and the
    /// space beyond the short line's end is on neither.
    #[test]
    fn imported_lines_that_touch_keep_their_own_ends() {
        let style = photocraft_doc::text::CharStyle { size_pt: 60.0, ..Default::default() };
        let (layout, layer, _) = drawn_as_imported("iiii\niiii\niiii", style);
        let thickness = layout.lines[0].ascent + layout.lines[0].descent;
        let at = |f: f32| (f * thickness) as i32;
        let long = [Rect::new(0, 0, 5, at(1.0)), Rect::new(100, 0, 105, at(0.8))];
        let short = [Rect::new(0, at(1.0), 5, at(1.8)), Rect::new(40, at(1.0), 45, at(1.8))];
        // A third line whose dots stand too far off to join it: no line of their own.
        let dotted = [Rect::new(0, at(2.5), 5, at(2.58)), Rect::new(0, at(2.85), 5, at(3.5))];
        let shown = photocraft_doc::TextLayer { cache: Some(inked(&[long, short, dotted].concat())), ..layer };
        let hit = |x: f64, y: i32| covers_imported_line(&shown, Some(&layout), x, f64::from(y));
        assert!(hit(70.0, at(0.4)), "between the long line's glyphs");
        assert!(hit(20.0, at(1.4)), "between the short line's glyphs");
        assert!(!hit(70.0, at(1.4)), "beyond the short line's end");
        assert!(!hit(70.0, at(0.8)), "right under the long line's last glyph");
    }

    /// Where lines touch, ink that grows a little longer with each row does not lengthen the rows before it.
    #[test]
    fn touching_lines_with_sloped_ends_keep_each_rows_length() {
        let style = photocraft_doc::text::CharStyle { size_pt: 60.0, ..Default::default() };
        let (layout, layer, _) = drawn_as_imported("iiii\niiii", style);
        let bottom = ((layout.lines[0].ascent + layout.lines[0].descent) * 1.8) as i32;
        let mut ink: Vec<Rect> = (0..10).map(|y| Rect::new(0, y, 100 + 5 * y, y + 1)).collect();
        ink.push(Rect::new(0, 10, 150, bottom));
        let shown = photocraft_doc::TextLayer { cache: Some(inked(&ink)), ..layer };
        assert!(covers_imported_line(&shown, Some(&layout), 130.0, 9.0), "on the longer rows");
        assert!(!covers_imported_line(&shown, Some(&layout), 130.0, 0.0), "beyond the first row's end");
    }

    /// A file's font can stand taller than the one laid out for it: a line with a band of its own keeps it whole.
    #[test]
    fn an_imported_line_taller_than_its_layout_keeps_its_band() {
        let style = photocraft_doc::text::CharStyle { size_pt: 60.0, ..Default::default() };
        let (layout, layer, _) = drawn_as_imported("iiii", style);
        let at = |f: f32| (f * (layout.lines[0].ascent + layout.lines[0].descent)) as i32;
        let ink = [Rect::new(0, 0, 5, at(1.4)), Rect::new(100, 0, 105, at(0.8))];
        let shown = photocraft_doc::TextLayer { cache: Some(inked(&ink)), ..layer };
        assert!(covers_imported_line(&shown, Some(&layout), 70.0, f64::from(at(1.1))));
    }

    /// Verifies sampling and perpendicular projection along linear and flipped path geometries, rejecting non-finite coordinates.
    #[test]
    fn path_geometry_samples_and_projects() {
        let line = Subpath::polyline(&[(0.0, 0.0), (100.0, 0.0)]);
        let geometry = PathGeometry::new(&line, false).unwrap();
        assert!((geometry.length() - 100.0).abs() < 1e-9);
        assert_eq!(geometry.sample(25.0), Some(((25.0, 0.0), (1.0, 0.0))));
        assert_eq!(geometry.project(25.0, 3.0), Some((25.0, 3.0)));
        assert_eq!(geometry.project(25.0, -3.0), Some((25.0, -3.0)));
        let flipped = PathGeometry::new(&line, true).unwrap();
        assert_eq!(flipped.sample(25.0), Some(((75.0, 0.0), (-1.0, 0.0))));
        assert_eq!(flipped.project(25.0, 3.0), Some((75.0, -3.0)));
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(geometry.sample(value).is_none());
            assert!(geometry.project(value, 0.0).is_none());
            assert!(geometry.project(0.0, value).is_none());
        }
        assert!(PathGeometry::new(&Subpath::polyline(&[(1.0, 1.0), (1.0, 1.0)]), false).is_none());
    }

    /// Proves dragging across self-intersecting path crossings preserves branch continuity based on prior cursor arc length.
    #[test]
    fn path_geometry_project_near_crossings_stay_on_branch() {
        // Hourglass / bowtie shape with diagonal crossing at (50.0, 50.0).
        let path = Subpath::polygon(&[(0.0, 0.0), (100.0, 100.0), (0.0, 100.0), (100.0, 0.0)]);
        let geometry = PathGeometry::new(&path, false).unwrap();
        // Diagonal 1 from (0, 0) to (100, 100) has arc ~70.71 at (50, 50).
        // Diagonal 2 from (0, 100) to (100, 0) has arc ~312.13 at (50, 50).
        let d1 = 50.0 * 2.0_f64.sqrt();
        let d2 = 100.0 * 2.0_f64.sqrt() + 100.0 + 50.0 * 2.0_f64.sqrt();

        // Approaching crossing along branch 1: stays on branch 1 even if perturbed slightly toward branch 2.
        let near_b1 = geometry.project_near(50.005, 49.995, d1 - 1.0).unwrap();
        assert!((near_b1.0 - d1).abs() < 0.1, "should stay on branch 1: {}", near_b1.0);

        // Approaching crossing along branch 2: stays on branch 2 even if perturbed slightly toward branch 1.
        let near_b2 = geometry.project_near(50.005, 50.005, d2 - 1.0).unwrap();
        assert!((near_b2.0 - d2).abs() < 0.1, "should stay on branch 2: {}", near_b2.0);

        // 0.1 pointer move across crossing from (49.95, 49.95) to (50.05, 49.95) avoids ~241 arc jump.
        let step1 = geometry.project_near(49.95, 49.95, d1 - 1.0).unwrap();
        let step2 = geometry.project_near(50.05, 49.95, step1.0).unwrap();
        assert!((step2.0 - d1).abs() < 0.2, "bowtie 0.1 move stays on branch 1 without ~241 jump: {}", step2.0);

        // Moving deliberately away along branch 2 eventually allows switching to branch 2.
        let away = geometry.project_near(70.0, 30.0, step1.0).unwrap();
        assert!((away.0 - (d2 + 20.0 * 2.0_f64.sqrt())).abs() < 1.0, "deliberate move switches to branch 2: {}", away.0);
    }

    /// Verifies movement-aware continuity preserves branch basins across perturbed non-symmetric crossings.
    #[test]
    fn path_geometry_project_near_perturbed_crossing() {
        // Perturbed bowtie crossing near (50.1, 49.9).
        let path = Subpath::polygon(&[(0.0, 0.0), (100.2, 99.8), (0.0, 99.8), (100.2, 0.0)]);
        let geometry = PathGeometry::new(&path, false).unwrap();
        let (d1, _) = geometry.project(50.1, 49.9).unwrap();
        let step1 = geometry.project_near(49.9, 49.8, d1 - 1.0).unwrap();
        let step2 = geometry.project_near(50.3, 50.0, step1.0).unwrap();
        assert!((step2.0 - d1).abs() < 1.0, "perturbed crossing preserves branch 1: {}", step2.0);
    }

    #[test]
    fn path_geometry_project_near_seam_basins_merge_and_compete() {
        let mut path = Subpath::polygon(&[(0.0, 0.0), (100.0, 0.0), (50.0, 80.0)]);
        path.closed = true;
        let geometry = PathGeometry::new(&path, false).unwrap();
        let len = geometry.length();

        let (arc_first, dist_first) = geometry.project_near(2.0, 0.5, len - 1.0).unwrap();
        assert!((arc_first - 2.0).abs() < 0.1);
        assert!((dist_first - 0.5).abs() < 0.1);

        let (arc_last, _) = geometry.project_near(0.5, 1.0, 1.0).unwrap();
        assert!(arc_last > len - 2.0);

        let mut p = Subpath::polygon(&[(0.0, 0.0), (50.0, 0.0), (0.0, 1.0), (0.0, 50.0)]);
        p.closed = true;
        let g = PathGeometry::new(&p, false).unwrap();
        let mid_arc = g.project(0.0, 1.0).unwrap().0;
        let (arc_mid, _) = g.project_near(0.0, 1.05, mid_arc).unwrap();
        assert!((arc_mid - mid_arc).abs() < 1.0);
    }

    /// Verifies projection tracking remains continuous across sharp polygon corners, closed seams, and perpendicular flips.
    #[test]
    fn path_geometry_project_near_corners_seams_and_flips() {
        // Rectangle: (0, 0) -> (100, 0) -> (100, 100) -> (0, 100) -> (0, 0). Length = 400.
        let path = Subpath::polygon(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)]);
        let geometry = PathGeometry::new(&path, false).unwrap();

        // Corner at (100.0, 0.0), arc = 100.0.
        // Dragging around corner from top edge onto right edge.
        let (arc, dist) = geometry.project_near(100.0, 5.0, 99.0).unwrap();
        assert!((arc - 105.0).abs() < 1e-6);
        assert!(dist.abs() < 1e-6);

        // Dragging backwards around corner onto top edge.
        let (arc, dist) = geometry.project_near(95.0, 0.0, 101.0).unwrap();
        assert!((arc - 95.0).abs() < 1e-6);
        assert!(dist.abs() < 1e-6);

        // Closed seam at (0.0, 0.0): dragging forward past the seam.
        let (arc, dist) = geometry.project_near(2.0, 0.0, 399.0).unwrap();
        assert!((arc - 2.0).abs() < 1e-6);
        assert!(dist.abs() < 1e-6);

        // Closed seam: dragging backward before the seam.
        let (arc, dist) = geometry.project_near(0.0, 2.0, 1.0).unwrap();
        assert!((arc - 398.0).abs() < 1e-6);
        assert!(dist.abs() < 1e-6);

        // Flips: dragging perpendicular to curve (off-path) preserves arc length.
        let (arc_above, dist_above) = geometry.project_near(50.0, -10.0, 50.0).unwrap();
        assert!((arc_above - 50.0).abs() < 1e-6);
        assert!((dist_above - -10.0).abs() < 1e-6);

        let (arc_below, dist_below) = geometry.project_near(50.0, 10.0, 50.0).unwrap();
        assert!((arc_below - 50.0).abs() < 1e-6);
        assert!((dist_below - 10.0).abs() < 1e-6);
    }

    /// Ensures off-path cursor drag gestures do not lag or stall across flattened segment boundaries on the same branch.
    #[test]
    fn path_geometry_project_near_off_path_drag_does_not_lag_on_segment_boundaries() {
        let path = Subpath::polyline(&[(0.0, 0.0), (160.0, 0.0)]);
        let geometry = PathGeometry::new(&path, false).unwrap();
        // Dragging horizontally at y = -10 (off-path), previous at 20.0, cursor at x = 30.0.
        // Flattened segment endpoints within 0.01 tolerance on the same branch must not cause lag.
        let (arc, dist) = geometry.project_near(30.0, -10.0, 20.0).unwrap();
        assert!((arc - 30.0).abs() < 1e-6);
        assert!((dist - -10.0).abs() < 1e-6);
    }

    /// Proves sampling coordinates wrap modularly across the seam of a closed polygon path.
    #[test]
    fn path_geometry_closed_wraps() {
        let path = Subpath::polygon(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)]);
        let geometry = PathGeometry::new(&path, false).unwrap();
        assert_eq!(geometry.sample(2.0), geometry.sample(geometry.length() + 2.0));
        assert_eq!(geometry.sample(-2.0), geometry.sample(geometry.length() - 2.0));
    }

    /// Test helper building a warp for style presets.
    fn warp(style: &str, value: f32) -> Warp {
        let w = TextWarp {
            style: psd_style(style).unwrap().into(),
            value,
            horizontal_distortion: 0.0,
            vertical_distortion: 0.0,
            horizontal: true,
            ..Default::default()
        };
        Warp::new(&w, [0.0, -40.0, 200.0, 10.0]).unwrap()
    }

    /// Verifies text decoration clipping truncates at closed path seams and prevents overflow past a single lap.
    #[test]
    fn decoration_ranges_clip_at_closed_seam_and_one_lap() {
        let path = Subpath::polygon(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)]);
        for flip in [false, true] {
            let warp = Warp(Kind::Path(PathFrame::new(&path, 35.0, Some(45.0), flip).unwrap()));
            assert_eq!(warp.clip_decoration(-2.0, 20.0), Some((0.0, 10.0)));
            assert_eq!(warp.clip_decoration(11.0, 20.0), None);
            let lap = Warp(Kind::Path(PathFrame::new(&path, 35.0, Some(135.0), flip).unwrap()));
            let (a, b) = lap.clip_decoration(0.0, 100.0).unwrap();
            assert_eq!(a, 0.0);
            assert!((b - 40.0).abs() < 1e-6, "b={b}");
            let legacy = Warp(Kind::Path(PathFrame::new(&path, 35.0, None, flip).unwrap()));
            assert_eq!(legacy.clip_decoration(-2.0, 100.0), Some((-2.0, 100.0)));
        }
    }

    /// Proves glyph frames are hidden when their centers fall outside the explicit start and end bounds of a path frame.
    #[test]
    fn explicit_path_ranges_clip_glyphs() {
        let line = Subpath::polyline(&[(0.0, 0.0), (100.0, 0.0)]);
        for flip in [false, true] {
            let frame = PathFrame::new(&line, 20.0, Some(40.0), flip).unwrap();
            assert!(frame.frame(20.0).is_some());
            assert!(frame.frame(21.0).is_none());
            assert!(frame.frame(-1.0).is_none());
            assert!(PathFrame::new(&line, 20.0, Some(20.0), flip).unwrap().frame(0.0).is_none());
            assert!(PathFrame::new(&line, 20.0, Some(f32::NAN), flip).unwrap().frame(0.0).is_none());
            assert!(PathFrame::new(&line, 90.0, Some(120.0), flip).unwrap().frame(11.0).is_none());
            assert!(PathFrame::new(&line, 20.0, None, flip).unwrap().frame(30.0).is_some());
        }
        let mut square = Subpath::polyline(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)]);
        square.closed = true;
        let frame = PathFrame::new(&square, 45.0, Some(50.0), false).unwrap();
        assert!(frame.frame(5.0).is_some());
        assert!(frame.frame(6.0).is_none());
        let frame = PathFrame::new(&square, 0.0, Some(100.0), false).unwrap();
        assert!(frame.frame(frame.length()).is_none());
        let legacy = PathFrame::new(&square, 0.0, None, false).unwrap();
        assert!(legacy.frame(-1.0).is_none());
        assert!(legacy.frame(legacy.length()).is_none());
    }

    /// #218: the Warp Text dialog shows a layer's PSD style by its short id.
    #[test]
    fn short_ids_round_trip_with_psd_styles() {
        assert_eq!(short_style("warpFlag"), Some("flag"));
        assert_eq!(short_style("warpNone"), Some("none"));
        assert_eq!(short_style("warpCustom"), None);
        for (psd, short) in STYLES {
            assert_eq!(short_style(psd), Some(short));
            assert_eq!(psd_style(short_style(psd).unwrap()), Some(psd));
        }
    }

    /// The Type tool's click on a path: the nearest point's arc length, from the other end with flip.
    #[test]
    fn arc_length_at_projects_onto_the_path() {
        let line = Subpath::polyline(&[(0.0, 0.0), (100.0, 0.0), (100.0, 50.0)]);
        let at = |flip, x, y| arc_length_at(&line, flip, x, y).unwrap();
        assert!((at(false, 30.0, -8.0) - 30.0).abs() < 1e-6);
        assert!((at(false, 110.0, 20.0) - 120.0).abs() < 1e-6, "on the second segment");
        assert!((at(true, 30.0, -8.0) - 120.0).abs() < 1e-6, "flipped: measured from the far end");
        assert!(at(false, -50.0, 0.0).abs() < 1e-6, "clamped to the start");
        assert!(arc_length_at(&Subpath::polyline(&[(5.0, 5.0), (5.0, 5.0)]), false, 0.0, 0.0).is_none());
    }

    #[test]
    fn styles_resolve_and_none_is_identity() {
        assert_eq!(psd_style("Arc"), Some("warpArc"));
        assert_eq!(psd_style("warpTwist"), Some("warpTwist"));
        assert_eq!(psd_style("none"), Some("warpNone"));
        assert_eq!(psd_style("spiral"), None);
        let none = TextWarp { style: "warpNone".into(), value: 50.0, ..Default::default() };
        assert!(Warp::new(&none, [0.0, 0.0, 10.0, 10.0]).is_none());
        let flat = TextWarp { style: "warpArc".into(), value: 0.0, ..Default::default() };
        assert!(Warp::new(&flat, [0.0, 0.0, 10.0, 10.0]).is_none());
    }

    #[test]
    fn every_style_is_continuous_and_fixes_the_centre_column() {
        for (_, id) in STYLES {
            let w = warp(id, 50.0);
            let (x, y) = w.apply(100.0, -15.0);
            assert!(x.is_finite() && y.is_finite(), "{id}");
            // Tiny bends barely move anything.
            let t = warp(id, 0.5);
            let (x2, y2) = t.apply(20.0, 0.0);
            assert!((x2 - 20.0).abs() < 2.0 && y2.abs() < 2.0, "{id}: {x2},{y2}");
        }
    }

    #[test]
    fn arc_raises_the_middle_relative_to_the_ends() {
        let w = warp("arc", 50.0);
        let mid = w.apply(100.0, -15.0);
        let end = w.apply(0.0, -15.0);
        // As in Photoshop: the bottom edge keeps its corners, the middle rises and the ends of
        // the upper rows swing out and down along the arc.
        let corner = w.apply(0.0, 10.0);
        assert!(corner.0.abs() < 1e-9 && (corner.1 - 10.0).abs() < 1e-9, "{corner:?}");
        assert!(mid.1 < -15.0, "the middle rises: {mid:?}");
        assert!(end.1 > mid.1 + 5.0, "ends drop below the centre: {end:?}");
        assert!(end.0 < 0.0, "ends swing out along the arc: {end:?}");
        // A negative bend smiles.
        let s = warp("arc", -50.0);
        assert!(s.apply(0.0, -15.0).1 < -20.0);
    }

    #[test]
    fn bulge_and_squeeze_change_height_in_the_middle() {
        let b = warp("bulge", 50.0);
        assert!(b.apply(100.0, -40.0).1 < -50.0);
        // Squeeze (Photoshop) pinches the sides in while the top and bottom bow out a little.
        let s = warp("squeeze", 50.0);
        assert!(s.apply(0.0, -15.0).0 > 10.0, "{:?}", s.apply(0.0, -15.0));
        assert!(s.apply(100.0, -40.0).1 < -40.0);
    }
}

#[cfg(test)]
#[path = "closed_path_tests.rs"]
mod closed_path_tests;

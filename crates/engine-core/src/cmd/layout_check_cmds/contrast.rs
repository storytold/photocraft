//! The WCAG contrast of text against what is drawn behind it. The document is rendered with and
//! without the layer; under each letter the two pictures give the letter's colour and the one
//! behind it, so photos, gradients, opacity and blend modes count as they look. The text is judged
//! in squares of about half its size, and the worst square decides.

use craft_cms::{Builtin, Profile, Transform, TransformOptions};
use photocraft_color::blend::BlendMode;
use photocraft_compose::Buffer;
use photocraft_doc::Document;
use photocraft_geom::Rect;
use rayon::prelude::*;
use serde_json::json;

use super::{Report, Severity, Text, shown, xywh};
use crate::color_cmds::cms_err;
use crate::{EngineError, Result};

const KIND: &str = "color.contrast";

/// Coverage of a pixel that shows the letter's own colour, and the least one it can be worked out
/// from (thin strokes).
const FULL: f32 = 0.95;
const PARTIAL: f32 = 0.4;
/// Pixels of a square needed to judge it.
const MIN_SAMPLES: usize = 6;
/// Samples along a side of a square.
const SAMPLES_ACROSS: i32 = 16;
/// Pixels rendered at a time.
const BAND_PIXELS: i64 = 1 << 19;
/// Texts measured at the same time, which bounds the memory.
const TEXTS_AT_ONCE: usize = 8;
/// How far from a letter its shadow, glow or stroke is read.
const RING: i32 = 3;
/// Share of the letters that may be covered before it is mentioned.
const COVERED: f64 = 0.1;

#[derive(Clone, Copy)]
struct Sample {
    ratio: f32,
    letter: [f32; 3],
    behind: [f32; 3],
}

#[derive(Default)]
struct Reading {
    worst: Option<(Sample, Rect)>,
    squares: usize,
    failed: usize,
    /// Pixels of letters that showed, that something covers, and that have nothing behind them.
    shown: usize,
    covered: usize,
    transparent: usize,
}

impl Reading {
    fn and(self, other: Self) -> Self {
        let worst = match (self.worst, other.worst) {
            (Some(a), Some(b)) => Some(if b.0.ratio < a.0.ratio { b } else { a }),
            (a, b) => a.or(b),
        };
        Self {
            worst,
            squares: self.squares + other.squares,
            failed: self.failed + other.failed,
            shown: self.shown + other.shown,
            covered: self.covered + other.covered,
            transparent: self.transparent + other.transparent,
        }
    }
}

fn luminance(c: [f32; 3]) -> f32 {
    let [r, g, b] = c.map(|v| photocraft_color::convert::srgb_to_linear(v.clamp(0.0, 1.0)));
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn ratio(a: [f32; 3], b: [f32; 3]) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn hex(c: [f32; 3]) -> String {
    let [r, g, b] = c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    format!("#{r:02X}{g:02X}{b:02X}")
}

/// Rounded down, so a ratio just short of the limit never reads as reaching it.
fn floor2(v: f32) -> f64 {
    (f64::from(v) * 100.0 + 1e-3).floor() / 100.0
}

/// A `ratio` that misses `needed`, as printed: at least a hundredth below the printed limit, even
/// where [`floor2`]'s allowance for rounding lifts it to the limit.
fn short_of(ratio: f32, needed: f32) -> f64 {
    let (ratio, needed) = (floor2(ratio), floor2(needed));
    if ratio < needed { ratio } else { ((needed * 100.0).round() - 1.0) / 100.0 }
}

fn rgb(p: [f32; 4]) -> [f32; 3] {
    [p[0], p[1], p[2]]
}

fn distance(a: [f32; 4], b: [f32; 4]) -> f32 {
    rgb(a).iter().zip(rgb(b)).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max)
}

/// Less than one step of 8 bits apart.
fn unchanged(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1.0 / 255.0)
}

/// The sample in the middle by ratio.
fn median(samples: &mut [Sample]) -> Option<Sample> {
    let middle = samples.len() / 2;
    (!samples.is_empty()).then(|| *samples.select_nth_unstable_by(middle, |a, b| a.ratio.total_cmp(&b.ratio)).1)
}

/// The composite's colours as sRGB, which the WCAG formula is written for.
struct ToSrgb(Option<std::sync::Arc<Transform>>);

impl ToSrgb {
    fn new(profile: &Profile) -> Result<Self> {
        let srgb = Builtin::Srgb.profile();
        if profile.content_hash() == srgb.content_hash() {
            return Ok(Self(None));
        }
        Ok(Self(Some(craft_cms::cached(profile, srgb, TransformOptions::default()).map_err(cms_err)?)))
    }

    fn apply(&self, colors: &mut Vec<[f32; 3]>) -> Result<()> {
        if let Some(transform) = &self.0
            && !colors.is_empty()
        {
            let mut out = vec![[0.0; 3]; colors.len()];
            transform.convert_f32(colors.as_flattened(), 3, out.as_flattened_mut(), 3, false).map_err(cms_err)?;
            *colors = out;
        }
        Ok(())
    }
}

/// One band of a text's area: the letters alone, the document with them and without.
struct Band<'a> {
    text: &'a Text<'a>,
    own: Buffer,
    with: Buffer,
    without: Buffer,
    /// The part where the text seems to change nothing, and which letters show there.
    doubtful: Rect,
    shown: Vec<bool>,
    needed: f32,
    to_srgb: &'a ToSrgb,
}

/// Measures `text` where it shows in its canvas or artboard.
fn read(doc: &Document, text: &Text, needed: f32, to_srgb: &ToSrgb) -> Result<Reading> {
    let mut reading = Reading::default();
    let Some(surface) = &text.text.cache else { return Ok(reading) };
    let mut without = doc.clone();
    match without.layer_mut(text.seen.layer.id) {
        Some(layer) => layer.visible = false,
        None => return Ok(reading),
    }
    let area = text.ink.intersect(&text.seen.frame.rect);
    let square = ((text.size / 2.0) as i32).clamp(8, 128);
    let rows = (BAND_PIXELS / i64::from(area.width().max(1)) / i64::from(square)).clamp(1, 64) as i32 * square;
    for top in (area.y0..area.y1).step_by(rows as usize) {
        let rect = Rect::new(area.x0, top, area.x1, top.saturating_add(rows).min(area.y1));
        let own = photocraft_compose::surface_to_buffer(surface, rect);
        if own.px.iter().all(|p| p[3] < PARTIAL) {
            continue;
        }
        let (with, without) = rayon::join(|| photocraft_compose::render(doc, rect), || photocraft_compose::render(&without, rect));
        let mut band = Band { text, own, with, without, doubtful: Rect::EMPTY, shown: Vec::new(), needed, to_srgb };
        band.doubtful = band.same(rect, square);
        if !band.doubtful.is_empty() {
            band.shown = shown::letters(doc, text, None, band.doubtful, PARTIAL);
        }
        let lines: Vec<i32> = (rect.y0..rect.y1).step_by(square as usize).collect();
        let found = lines
            .into_par_iter()
            .map(|y| {
                (rect.x0..rect.x1).step_by(square as usize).try_fold(Reading::default(), |all, x| {
                    let cell = Rect::new(x, y, (x + square).min(rect.x1), (y + square).min(rect.y1));
                    Ok::<_, EngineError>(all.and(band.judge(cell, square)?))
                })
            })
            .try_reduce(Reading::default, |a, b| Ok(a.and(b)))?;
        reading = reading.and(found);
    }
    Ok(reading)
}

impl Band<'_> {
    /// Whether something covers the letter at this pixel: its colour should show and does not.
    fn covered(&self, px: i32, py: i32) -> bool {
        let layer = self.text.seen.layer;
        let (mine, before) = (self.own.get(px, py), self.without.get(px, py));
        let expected = distance(mine, before) * self.text.seen.opacity * mine[3];
        let plain = layer.blend == BlendMode::Normal && !photocraft_compose::effects::has_effects(layer);
        plain && expected > 0.02 && distance(self.with.get(px, py), before) < expected * 0.1
    }

    /// The squares where most letters not known to be covered look the same with and without the
    /// text: they may be covered, or have the colour of what is behind them.
    fn same(&self, rect: Rect, square: i32) -> Rect {
        let mut found = Rect::EMPTY;
        for y in (rect.y0..rect.y1).step_by(square as usize) {
            for x in (rect.x0..rect.x1).step_by(square as usize) {
                let cell = Rect::new(x, y, (x + square).min(rect.x1), (y + square).min(rect.y1));
                let (mut letters, mut same) = (0, 0);
                for (px, py) in (cell.y0..cell.y1).flat_map(|py| (cell.x0..cell.x1).map(move |px| (px, py))) {
                    if self.own.get(px, py)[3] >= PARTIAL && !self.covered(px, py) {
                        letters += 1;
                        same += usize::from(unchanged(self.with.get(px, py), self.without.get(px, py)));
                    }
                }
                if same * 2 > letters {
                    found = found.union(&cell);
                }
            }
        }
        found
    }

    /// What one square of side `square` shows.
    fn judge(&self, cell: Rect, square: i32) -> Result<Reading> {
        let mut reading = Reading::default();
        let layer = self.text.seen.layer;
        let step = (square / SAMPLES_ACROSS).max(1) as usize;
        let effects = photocraft_compose::effects::has_effects(layer);
        let own = &self.own;
        // Letters and what is behind them in turn, with the letters' coverage.
        let (mut colors, mut coverage, mut ring) = (Vec::new(), Vec::new(), Vec::new());
        for py in (cell.y0..cell.y1).step_by(step) {
            for px in (cell.x0..cell.x1).step_by(step) {
                let mine = own.get(px, py);
                if mine[3] < PARTIAL {
                    // Beside a letter: what its shadow, glow or stroke leaves there.
                    let letter = |(x, y): &(i32, i32)| own.rect.contains(*x, *y) && own.get(*x, *y)[3] >= PARTIAL;
                    let beside = |d: i32| [(px - d, py), (px + d, py), (px, py - d), (px, py + d)].iter().any(letter);
                    let (now, before) = (self.with.get(px, py), self.without.get(px, py));
                    if effects && mine[3] < 0.02 && !unchanged(now, before) && (1..=RING).any(beside) {
                        ring.push(rgb(now));
                    }
                    continue;
                }
                let (now, before) = (self.with.get(px, py), self.without.get(px, py));
                if now[3] < 0.99 || before[3] < 0.99 {
                    reading.transparent += 1;
                    continue;
                }
                let part = self.doubtful;
                let shows = || !part.contains(px, py) || self.shown[(py - part.y0) as usize * part.width() as usize + (px - part.x0) as usize];
                if self.covered(px, py) || !shows() {
                    reading.covered += 1;
                    continue;
                }
                let (now, before) = (rgb(now), rgb(before));
                reading.shown += 1;
                // The letter's colour from a pixel it covers in part.
                let cover = mine[3];
                colors.push(std::array::from_fn(|i| (before[i] + (now[i] - before[i]) / cover).clamp(0.0, 1.0)));
                colors.push(before);
                coverage.push(cover);
            }
        }
        if coverage.len() < MIN_SAMPLES {
            return Ok(reading);
        }
        self.to_srgb.apply(&mut colors)?;
        self.to_srgb.apply(&mut ring)?;
        let samples = |least: f32| -> Vec<Sample> {
            let pairs = colors.as_chunks::<2>().0.iter().zip(&coverage).filter(|(_, c)| **c >= least);
            pairs.map(|([letter, behind], _)| Sample { ratio: ratio(*letter, *behind), letter: *letter, behind: *behind }).collect()
        };
        let mut picked = samples(FULL);
        if picked.len() < MIN_SAMPLES {
            picked = samples(PARTIAL);
        }
        let Some(mut found) = median(&mut picked) else { return Ok(reading) };
        let mut around: Vec<Sample> = ring.iter().map(|c| Sample { ratio: ratio(found.letter, *c), letter: found.letter, behind: *c }).collect();
        if around.len() >= MIN_SAMPLES
            && let Some(edge) = median(&mut around)
            && edge.ratio > found.ratio
        {
            found = edge;
        }
        reading.squares = 1;
        reading.failed = usize::from(found.ratio < self.needed);
        reading.worst = Some((found, cell));
        Ok(reading)
    }
}

pub(super) fn check(doc: &Document, profile: &Profile, texts: &[Text], limit: Option<f32>, out: &mut Report) -> Result<()> {
    if texts.is_empty() {
        return Ok(());
    }
    let to_srgb = ToSrgb::new(profile)?;
    let shows = |t: &&Text| t.seen.asked && !t.decorative && !t.ink.intersect(&t.seen.frame.rect).is_empty();
    let needed = |t: &Text| limit.unwrap_or(if t.large { 3.0 } else { 4.5 });
    let measured: Vec<&Text> = texts.iter().filter(shows).collect();
    let mut readings = Vec::with_capacity(measured.len());
    for some in measured.chunks(TEXTS_AT_ONCE) {
        readings.extend(some.par_iter().map(|t| read(doc, t, needed(t), &to_srgb)).collect::<Result<Vec<_>>>()?);
    }
    for (text, reading) in measured.into_iter().zip(readings) {
        let (layer, needed) = (text.seen.layer, needed(text));
        let covered = reading.covered as f64 / (reading.covered + reading.shown + reading.transparent).max(1) as f64;
        if covered > COVERED {
            let percent = (covered * 100.0).round();
            out.skip(KIND, layer, format!("{percent}% of the letters are covered by a layer above, masked or clipped away"));
        }
        if reading.transparent > 0 {
            out.skip(KIND, layer, "there is no background behind some or all of the letters, so their contrast depends on where the picture is used");
        }
        let Some((worst, at)) = reading.worst else {
            if reading.transparent == 0 && covered <= COVERED {
                out.skip(KIND, layer, "the letters are too thin or too small to measure");
            }
            continue;
        };
        if worst.ratio >= needed {
            continue;
        }
        let share = reading.failed as f64 / reading.squares.max(1) as f64;
        let part =
            if reading.failed == reading.squares { "everywhere".to_owned() } else { format!("in {}% of the text", ((share * 100.0).round() as u32).max(1)) };
        let (letter, behind) = (hex(worst.letter), hex(worst.behind));
        let (ratio, needed) = (short_of(worst.ratio, needed), floor2(needed));
        out.find(
            Severity::High,
            KIND,
            layer,
            format!("Contrast {ratio:.2}:1 at its worst, needs {needed:.2}:1 ({letter} on {behind}); too low {part}"),
            json!({"ratio": ratio, "needed": needed, "large": text.large, "foreground": letter, "background": behind, "worstArea": xywh(at), "share": (share * 100.0).round() / 100.0}),
        );
    }
    Ok(())
}

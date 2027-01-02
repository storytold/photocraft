//! The largest type size at which a layer's text fits a width or its text box.
//!
//! One size for the whole text. Dynamic Text (`layout::block`) is something else: it gives every line
//! a size of its own so that each one spans the box.

use photocraft_color::PixelFormat;
use photocraft_doc::{TextLayer, text::TextShape};
use photocraft_geom::Affine;

use crate::{TextEngine, render};

/// What the text has to fit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FitTo {
    /// The drawn letters are at most this wide, in whole document pixels as the layer's bounds count them.
    Width(f32),
    /// Every line is inside the layer's text box, descenders included, and no word is broken. Letters
    /// drawn away from their line (baseline shift, vertical scale, warp) have to be inside as well.
    /// Punctuation that hangs off a line's end (hanging punctuation) stands outside the box on purpose.
    Box,
}

/// Why text does not fit at a size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Misfit {
    /// The drawn letters are wider than [`FitTo::Width`].
    TooWide,
    /// The box cuts off lines: some of the text is not drawn.
    LinesCut,
    /// A line reaches outside the box.
    LinesOutside,
    /// A word is broken across lines.
    BrokenWord,
    /// The renderer refuses to draw the text that large.
    TooLargeToDraw,
    /// The lines are inside the box, but letters drawn away from them (warp, vertical scale, baseline shift) are not.
    LettersOutside,
}

/// The size [`TextEngine::largest_size`] found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FitSize {
    pub size_pt: f32,
    /// Why the text does not fit at `size_pt`; `None` when it does. Text that fits at no size allowed is set
    /// in the smallest, or, when at every size only its letters stand out of the box, in the largest size at
    /// which its lines are in the box.
    pub misfit: Option<Misfit>,
}

impl FitSize {
    /// Whether the text fits at [`Self::size_pt`].
    pub fn fits(&self) -> bool {
        self.misfit.is_none()
    }
}

/// Sizes between the two limits are tried in steps of 1/100 pt, the precision of the size field.
const STEPS_PER_PT: f32 = 100.0;
/// Sizes tried between the limits when the smallest does not fit, each a fixed share of the one before.
const SCAN_SIZES: i32 = 40;
/// How far a line may reach past its box and still fit (px): rounding, not a visible overhang.
const BOX_EPS: f32 = 0.05;
/// How far letters may reach past the sides of the box their lines start from, as a share of the type size:
/// accents, italics and side bearings do so at every size.
const OVERHANG: f32 = 0.35;

/// Whether the lines fit at a size: nothing fits, or at most the letters drawn away from them stand out.
fn lines_fit(misfit: Option<Misfit>) -> bool {
    matches!(misfit, None | Some(Misfit::LettersOutside))
}

/// From `best`, whose size is `low` steps and passes `ok`, halves the steps up to `high`, which does not.
fn grow(check: &mut impl FnMut(f32) -> Option<Misfit>, (mut low, mut high): (u32, u32), mut best: FitSize, ok: fn(Option<Misfit>) -> bool) -> FitSize {
    while high.saturating_sub(low) > 1 {
        let middle = low + (high - low) / 2;
        let size = middle as f32 / STEPS_PER_PT;
        let misfit = check(size);
        if ok(misfit) {
            (low, best) = (middle, FitSize { size_pt: size, misfit });
        } else {
            high = middle;
        }
    }
    best
}

impl TextEngine {
    /// The largest size from `min` to `max` (pt) at which all of `layer`'s text, set in that one
    /// size, fits `to` as drawn in a document of `format`. Everything else about the layer stays as it is, a fixed leading included.
    pub fn largest_size(&mut self, layer: &TextLayer, dpi: f32, format: PixelFormat, to: FitTo, [min, max]: [f32; 2]) -> FitSize {
        let mut probe = TextLayer { cache: None, psd_raw: None, runs: layer.char_runs(), ..layer.clone() };
        let mut check = |size: f32| {
            for run in &mut probe.runs {
                run.style.size_pt = size;
            }
            probe.sync_summary();
            self.misfit(&probe, dpi, format, to)
        };
        let at_max = check(max);
        if at_max.is_none() {
            return FitSize { size_pt: max, misfit: None };
        }
        let steps = |size: f32| (size * STEPS_PER_PT).round() as u32;
        let (mut low, mut high) = ((min * STEPS_PER_PT).floor() as u32, (max * STEPS_PER_PT).ceil() as u32);
        let mut start = FitSize { size_pt: min, misfit: None };
        let at_min = check(min);
        if at_min.is_some() {
            // The largest size tried at which only letters stand out of the box, with the steps of the smallest tried above it.
            let mut lines_in = (at_max == Some(Misfit::LettersOutside)).then_some((max, high));
            // A shift in points can carry small letters out of a box that larger ones, whose lines
            // start further in, stay inside of: look for such a size from the top.
            let ratio = (min / max).powf(1.0 / SCAN_SIZES as f32);
            let found = (1..SCAN_SIZES).find_map(|i| {
                let size = steps(max * ratio.powi(i)) as f32 / STEPS_PER_PT;
                // Rounding to a step can carry a size past either limit.
                if !(size > min && size < max) {
                    high = steps(size);
                    return None;
                }
                let misfit = check(size);
                if misfit.is_none() {
                    return Some(size);
                }
                if misfit == Some(Misfit::LettersOutside) && lines_in.is_none() {
                    lines_in = Some((size, high));
                }
                high = steps(size);
                None
            });
            let Some(size) = found else {
                // Nothing fits. Where only letters stand out, the lines still fit as large as they can.
                let lines_in = lines_in.or((at_min == Some(Misfit::LettersOutside)).then_some((min, high)));
                let Some((size, above)) = lines_in else { return FitSize { size_pt: min, misfit: at_min } };
                return grow(&mut check, (steps(size), above), FitSize { size_pt: size, misfit: Some(Misfit::LettersOutside) }, lines_fit);
            };
            (start, low) = (FitSize { size_pt: size, misfit: None }, steps(size));
        }
        // From a size that fits on, text only grows out of its limits: halve the steps up to one that does not.
        grow(&mut check, (low, high), start, |misfit| misfit.is_none())
    }

    /// Why `layer` does not fit `to` as it is, `None` when it does.
    fn misfit(&mut self, layer: &TextLayer, dpi: f32, format: PixelFormat, to: FitTo) -> Option<Misfit> {
        let laid = self.layout(layer, dpi);
        let warp = render::layout_deform(&laid, layer);
        let sample = format.sample;
        let drawable = || render::check_raster_limits(&laid, &layer.transform, format, warp.as_ref()).is_ok();
        match to {
            FitTo::Width(width) => {
                if !drawable() {
                    return Some(Misfit::TooLargeToDraw);
                }
                let wide = render::ink_width(&laid, &layer.transform, warp.as_ref(), sample).is_none_or(|ink| ink > f64::from(width));
                wide.then_some(Misfit::TooWide)
            }
            FitTo::Box => {
                let TextShape::Box { x, y, width, height } = layer.shape else { return Some(Misfit::LinesOutside) };
                if laid.overflows(&layer.text) {
                    return Some(Misfit::LinesCut);
                }
                let (right, bottom) = (x + width, y + height);
                // Lines are measured to the text edge: punctuation that hangs off their ends stands outside the box on purpose.
                if let Some([x0, y0, x1, y1]) = laid.text_edge_bounds() {
                    // A row's top is its font's, which may be above the box; a column's is where its text starts.
                    let starts_above = laid.vertical && y0 < y - BOX_EPS;
                    if starts_above || x0 < x - BOX_EPS || x1 > right + BOX_EPS || y1 > bottom + BOX_EPS {
                        return Some(Misfit::LinesOutside);
                    }
                }
                if laid.breaks_word {
                    return Some(Misfit::BrokenWord);
                }
                if !drawable() {
                    return Some(Misfit::TooLargeToDraw);
                }
                // Text that draws nothing has no letters to stand out: it fits.
                let ink = render::drawn_bounds(&laid, &Affine::IDENTITY, warp.as_ref(), sample)?;
                let [x0, y0, x1, y1] = ink.map(|v| v as f32);
                let over = OVERHANG * layer.size_pt * laid.px_per_pt;
                // Lines stack down from the box's top, columns left from its right edge: nothing passes the far side.
                let (left, below) = if laid.vertical { (BOX_EPS, over) } else { (over, BOX_EPS) };
                // A hanging mark's letter stands as far out as the mark hangs: along the row, or along the column.
                let (start, end) = laid.hang_reach();
                let (past_left, past_right, past_top, past_bottom) =
                    if laid.vertical { (left, over, over + start, below + end) } else { (left + start, over + end, over, below) };
                let inside = x0 >= x - past_left && x1 <= right + past_right && y0 >= y - past_top && y1 <= bottom + past_bottom;
                (!inside).then_some(Misfit::LettersOutside)
            }
        }
    }
}

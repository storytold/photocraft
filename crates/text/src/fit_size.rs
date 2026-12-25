//! The largest type size at which a layer's text fits a width or its text box.
//!
//! One size for the whole text. Dynamic Text (`layout::block`) is something else: it gives every line
//! a size of its own so that each one spans the box.

use photocraft_doc::{TextLayer, text::TextShape};
use photocraft_geom::Affine;

use crate::{TextEngine, render};

/// What the text has to fit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FitTo {
    /// The drawn letters are at most this wide, in whole document pixels as the layer's bounds count them.
    Width(f32),
    /// Every line is inside the layer's text box, descenders included, and no word is broken. Letters
    /// drawn away from their line (baseline shift, vertical scale) have to be inside as well.
    Box,
}

/// The size [`TextEngine::largest_size`] found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FitSize {
    pub size_pt: f32,
    /// `false`: the text does not fit at the smallest size allowed either, which `size_pt` then is.
    pub fits: bool,
}

/// Sizes between the two limits are tried in steps of 1/100 pt, the precision of the size field.
const STEPS_PER_PT: f32 = 100.0;
/// How far a line may reach past its box and still fit (px): rounding, not a visible overhang.
const BOX_EPS: f32 = 0.05;
/// How far letters may reach past the sides of the box their lines start from, as a share of the type size:
/// accents, italics and side bearings do so at every size.
const OVERHANG: f32 = 0.35;

impl TextEngine {
    /// The largest size from `min` to `max` (pt) at which all of `layer`'s text, set in that one
    /// size, fits `to`. Everything else about the layer stays as it is, a fixed leading included.
    pub fn largest_size(&mut self, layer: &TextLayer, dpi: f32, to: FitTo, min: f32, max: f32) -> FitSize {
        let mut probe = TextLayer { cache: None, psd_raw: None, runs: layer.char_runs(), ..layer.clone() };
        let mut fits = |size: f32| {
            for run in &mut probe.runs {
                run.style.size_pt = size;
            }
            probe.sync_summary();
            self.fits(&probe, dpi, to)
        };
        if fits(max) {
            return FitSize { size_pt: max, fits: true };
        }
        if !fits(min) {
            return FitSize { size_pt: min, fits: false };
        }
        // Text only grows with its size, so halve the steps between a size that fits and one that does not.
        let (mut low, mut high) = ((min * STEPS_PER_PT).floor() as u32, (max * STEPS_PER_PT).ceil() as u32);
        let mut best = min;
        while high.saturating_sub(low) > 1 {
            let middle = low + (high - low) / 2;
            let size = middle as f32 / STEPS_PER_PT;
            if fits(size) {
                (low, best) = (middle, size);
            } else {
                high = middle;
            }
        }
        FitSize { size_pt: best, fits: true }
    }

    fn fits(&mut self, layer: &TextLayer, dpi: f32, to: FitTo) -> bool {
        let laid = self.layout(layer, dpi);
        match to {
            FitTo::Width(width) => {
                let warp = render::layout_deform(&laid, layer);
                render::ink_width(&laid, &layer.transform, warp.as_ref()).is_some_and(|ink| ink <= f64::from(width))
            }
            FitTo::Box => {
                let TextShape::Box { x, y, width, height } = layer.shape else { return false };
                if laid.breaks_word || laid.overflows(&layer.text) {
                    return false;
                }
                let Some([x0, _, x1, y1]) = laid.bounds() else { return true };
                let (right, bottom) = (x + width, y + height);
                if x0 < x - BOX_EPS || x1 > right + BOX_EPS || y1 > bottom + BOX_EPS {
                    return false;
                }
                let Some(ink) = render::drawn_bounds(&laid, &Affine::IDENTITY, None) else { return true };
                let [x0, y0, x1, y1] = ink.map(|v| v as f32);
                let over = OVERHANG * layer.size_pt * laid.px_per_pt;
                // Lines stack down from the box's top, columns left from its right edge: nothing passes the far side.
                let (left, below) = if laid.vertical { (BOX_EPS, over) } else { (over, BOX_EPS) };
                x0 >= x - left && x1 <= right + over && y0 >= y - over && y1 <= bottom + below
            }
        }
    }
}

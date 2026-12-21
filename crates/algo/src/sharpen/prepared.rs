//! Native plans that share Gaussian work across large sharpening tiles.
use super::{Image, Interrupt, Rect, exact, preview, smart_combine};
use crate::FilterParams;
use photocraft_raster::Surface;

mod bounds;
use bounds::Bounds;

pub(crate) enum Prepared {
    Quick { grid: preview::shared::Grid, amount: f32, reduce_noise: f32 },
    Smart { plan: exact::stripe::Plan, amount: f32, reduce_noise: f32 },
    Unsharp { plan: exact::stripe::Plan, bounds: Option<Bounds>, amount: f32, threshold: f32 },
}

fn wide_unsharp(radius: f32, threshold: f32) -> bool {
    threshold > 0.0 && radius >= 64.0
}

fn uses_bounds(surface: &Surface, selection: Option<&Surface>, amount: f32, threshold: f32) -> bool {
    selection.is_none() && surface.format().sample != photocraft_color::SampleType::F32 && amount > 0.0 && threshold * (1.0 + amount / 100.0) >= 255.0
}

/// Reserve for the exact fallback even when every stripe might be certified.
/// The grid's cap includes its preparation scratch and all parallel reads.
pub(crate) fn working_bytes(surface: &Surface, params: &FilterParams, area: Rect, extent: Rect, selection: Option<&Surface>) -> Option<u64> {
    let FilterParams::UnsharpMask { radius, threshold, amount } = *params else { return None };
    if !wide_unsharp(radius, threshold) || !surface.format().alpha || surface.channels() != 4 || !exact::stripe::Plan::supports(radius, area, extent) {
        return None;
    }
    let tile = crate::auto_tile(params, area);
    let width = exact::stripe::WIDTH as u64;
    let height = u64::from(area.height()).min((tile as u64).pow(2) / width);
    let stripes = u64::from(area.width()).div_ceil(width) * u64::from(area.height()).div_ceil(height);
    let workers = stripes.min(rayon::current_num_threads() as u64);
    let margin = 2 * exact::halo(radius) as u64;
    // Per worker: one clamped band plus its source and row, horizontal
    // results including the halo, originals and space for a selection.
    let band = (width + margin) * (2 * width + 1);
    let scratch = (band + width * (height + margin) + 2 * width * height) * 16;
    // The dispatcher batches at least one output per worker.
    let results = (crate::RESULT_BUDGET as u64).max(workers * width * height * 16).min(area.size().area() * 16);
    let grid = if uses_bounds(surface, selection, amount, threshold) { Bounds::working_bytes(area, (radius * 3.0).ceil() as usize) } else { 0 };
    Some(grid + workers * scratch + results)
}

impl Prepared {
    pub(crate) fn new(
        surface: &Surface,
        area: Rect,
        extent: Rect,
        params: &FilterParams,
        scale: Option<i32>,
        selection: Option<&Surface>,
        ctl: &Interrupt,
    ) -> Option<Self> {
        if let FilterParams::SmartSharpen { amount, radius, reduce_noise } = *params
            && let Some(scale) = scale
        {
            let grid = preview::shared::Grid::prepare(surface, area, extent, radius, scale, ctl)?;
            return Some(Self::Quick { grid, amount, reduce_noise });
        }
        if !surface.format().alpha || surface.channels() != 4 {
            return None;
        }
        let stripes = |radius| exact::stripe::Plan::new(radius, area, extent);
        match *params {
            FilterParams::SmartSharpen { amount, radius, reduce_noise } if radius <= 64.0 => Some(Self::Smart { plan: stripes(radius)?, amount, reduce_noise }),
            // A positive threshold rules out FFT summation. Reuse horizontal rows
            // without changing the order of the taps that decide the threshold.
            FilterParams::UnsharpMask { amount, radius, threshold } if wide_unsharp(radius, threshold) => {
                let plan = stripes(radius)?;
                // Selections mix the unclipped floats. Only integer writeback without
                // a selection can use a proof that all possible results clip alike.
                let bounds = if uses_bounds(surface, selection, amount, threshold) { Bounds::prepare(surface, area, extent, &plan.kernel, ctl) } else { None };
                Some(Self::Unsharp { plan, bounds, amount, threshold })
            }
            _ => None,
        }
    }

    pub(crate) fn tile_size(&self, tile: i32) -> (i32, i32) {
        match self {
            Self::Quick { .. } => (tile, tile),
            // Taller stripes reuse horizontal rows within the same output budget.
            Self::Smart { .. } | Self::Unsharp { .. } => (exact::stripe::WIDTH, tile * tile / exact::stripe::WIDTH),
        }
    }

    pub(crate) fn render(&self, surface: &Surface, out: Rect, ctl: &Interrupt) -> Option<(Image, Vec<f32>)> {
        match *self {
            Self::Quick { ref grid, amount, reduce_noise } => {
                let src = Image::read(surface, out);
                let data = grid.render(&src, out, surface.format().alpha, ctl, smart_combine(amount, reduce_noise))?;
                Some((src, data))
            }
            Self::Smart { ref plan, amount, reduce_noise } => plan.run(surface, out, ctl, smart_combine(amount, reduce_noise)),
            Self::Unsharp { ref plan, ref bounds, amount, threshold } => {
                let combine = exact::unsharp_combine(amount, threshold);
                if let Some(bounds) = bounds
                    && let Some(tile) = bounds.render(surface, out, ctl, &combine)
                {
                    return Some(tile);
                }
                if ctl.cancelled() {
                    return None;
                }
                plan.run(surface, out, ctl, combine)
            }
        }
    }
}

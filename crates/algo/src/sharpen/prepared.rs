//! Native plans that share Gaussian work across large sharpening tiles.
use super::{Image, Interrupt, Rect, exact, preview, smart_combine};
use crate::FilterParams;
use photocraft_raster::Surface;

pub(crate) enum Prepared {
    Quick { grid: preview::shared::Grid, amount: f32, reduce_noise: f32 },
    Smart { plan: exact::stripe::Plan, amount: f32, reduce_noise: f32 },
    Unsharp { plan: exact::stripe::Plan, amount: f32, threshold: f32 },
}

impl Prepared {
    pub(crate) fn new(
        surface: &Surface,
        area: Rect,
        extent: Rect,
        params: &FilterParams,
        scale: Option<i32>,
        exact_auto_tiles: bool,
        ctl: &Interrupt,
    ) -> Option<Self> {
        if let FilterParams::SmartSharpen { amount, radius, reduce_noise } = *params
            && let Some(scale) = scale
        {
            let grid = preview::shared::Grid::prepare(surface, area, extent, radius, scale, ctl)?;
            return Some(Self::Quick { grid, amount, reduce_noise });
        }
        if !exact_auto_tiles || !surface.format().alpha || surface.channels() != 4 {
            return None;
        }
        let stripes = |radius| exact::stripe::Plan::new(radius, area, extent);
        match *params {
            FilterParams::SmartSharpen { amount, radius, reduce_noise } if radius <= 64.0 => Some(Self::Smart { plan: stripes(radius)?, amount, reduce_noise }),
            // A positive threshold rules out FFT summation. Reuse horizontal rows
            // without changing the order of the taps that decide the threshold.
            FilterParams::UnsharpMask { amount, radius, threshold } if threshold > 0.0 && radius >= 64.0 => {
                Some(Self::Unsharp { plan: stripes(radius)?, amount, threshold })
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
            Self::Unsharp { ref plan, amount, threshold } => plan.run(surface, out, ctl, exact::unsharp_combine(amount, threshold)),
        }
    }
}

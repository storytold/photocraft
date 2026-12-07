//! Native plans that share Gaussian work across large Smart Sharpen tiles.
use super::{Image, Interrupt, Rect, exact, preview};
use photocraft_raster::Surface;

pub(crate) enum Prepared {
    Quick(preview::shared::Grid),
    Exact(exact::stripe::Plan),
}

impl Prepared {
    pub(crate) fn new(surface: &Surface, area: Rect, extent: Rect, radius: f32, scale: Option<i32>, exact_auto_tiles: bool, ctl: &Interrupt) -> Option<Self> {
        if let Some(scale) = scale {
            return preview::shared::Grid::prepare(surface, area, extent, radius, scale, ctl).map(Self::Quick);
        }
        if exact_auto_tiles && surface.format().alpha && surface.channels() == 4 {
            return exact::stripe::Plan::new(radius, area, extent).map(Self::Exact);
        }
        None
    }

    pub(crate) fn tile_size(&self, tile: i32) -> (i32, i32) {
        match self {
            Self::Quick(_) => (tile, tile),
            // Taller stripes reuse horizontal rows within the same output budget.
            Self::Exact(_) => (exact::stripe::WIDTH, tile * tile / exact::stripe::WIDTH),
        }
    }

    pub(crate) fn render(&self, surface: &Surface, out: Rect, ctl: &Interrupt, combine: impl Fn(f32, f32) -> f32) -> Option<(Image, Vec<f32>)> {
        match self {
            Self::Quick(grid) => {
                let src = Image::read(surface, out);
                let data = grid.render(&src, out, surface.format().alpha, ctl, combine)?;
                Some((src, data))
            }
            Self::Exact(plan) => plan.run(surface, out, ctl, combine),
        }
    }
}

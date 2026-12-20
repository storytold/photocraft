//! Source grids of the CPU picture that RasterDisplay actually drew.

use craft::behavior::{CanvasView, PixelSize};
use craft::ui::canvas::{DetailPlan, PixelRect};
use photocraft_geom::Rect;

#[derive(Clone, Copy)]
pub(crate) struct CpuSampling {
    bounds: PixelRect,
    factor: u32,
    scale: u32,
    linear: bool,
    detail: Option<DetailPlan>,
}

impl CpuSampling {
    pub(super) fn new(bounds: PixelRect, factor: u32, detail: Option<DetailPlan>, view: &CanvasView, ppp: f32) -> Self {
        // RasterDisplay shrinks linearly. Unmapped full-size textures also blend at
        // fractional magnifications between 1x and 2x on either device axis.
        let filtered = |zoom: f64| {
            let z = zoom * f64::from(ppp);
            z < 1.0 || (z < 2.0 && (z - z.round()).abs() >= 1e-3)
        };
        Self { bounds, factor, scale: 1, linear: filtered(view.zoom) || filtered(view.zoom_x()), detail }
    }

    /// A size-changing preview is centred in document space. RasterDisplay sizes its
    /// texture in source pixels and maps it without a crop extension or detail pass.
    pub(super) fn mapped(painted: Rect, source: PixelSize, side: u32, device_zoom: f64) -> Self {
        let bounds = PixelRect::new(painted.x0, painted.y0, painted.x1, painted.y1);
        // preview_bounds expands both axes by the same integer proxy factor.
        let scale = (painted.width() / source.width.max(1)).max(1);
        let reduction = craft::ui::primitives::texture_factor(source, side);
        let linear = device_zoom * f64::from(scale) < 1.0;
        Self { bounds, factor: reduction, scale, linear, detail: None }
    }

    pub(super) fn any_region(&self, x: f64, y: f64, mut test: impl FnMut(Rect) -> bool) -> bool {
        // The base mesh has a cutout for the detail region, even at transparent pixels.
        let (bounds, factor) = self
            .detail
            .filter(|plan| {
                let r = plan.region;
                x >= f64::from(r.x0) && x < f64::from(r.x1) && y >= f64::from(r.y0) && y < f64::from(r.y1)
            })
            .map_or((self.bounds, self.factor), |plan| (plan.region, plan.factor));
        let area = super::cpu_sampled_rect(x, y, bounds, factor.saturating_mul(self.scale), factor > 1 || self.linear);
        !area.is_empty() && test(area)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mapped_preview_picks_only_the_painted_grid() {
        // A rotated proxy extends above the document and leaves a margin on the left.
        let preview = CpuSampling::mapped(Rect::new(16, -16, 48, 48), PixelSize::new(16, 32), 32, 1.0);
        assert!(!preview.any_region(10.5, 10.5, |_| true));
        assert!(preview.any_region(16.5, -15.5, |area| area.contains(17, -15) && !area.contains(18, -15)));
    }

    #[test]
    fn replacing_detail_keeps_the_previous_picture_and_its_cutout() {
        let bounds = PixelRect::new(259, 261, 267, 269);
        let plan = DetailPlan::of(bounds, 4, 1.0, PixelRect::new(261, 263, 263, 265)).unwrap();
        assert_eq!(plan.region, PixelRect::new(261, 263, 263, 265));
        let painted = CpuSampling { bounds, factor: 2, scale: 1, linear: false, detail: Some(plan) };
        let coarse_only = |area: Rect| area.contains(260, 262);
        assert!(!painted.any_region(261.5, 263.5, coarse_only), "detail replaces the base regardless of opacity");
        assert!(painted.any_region(261.5, 263.5, |area| area.contains(261, 263)));
        assert!(painted.any_region(260.5, 262.5, coarse_only), "the base still draws outside detail");

        let next = CpuSampling { detail: None, ..painted };
        assert!(next.any_region(261.5, 263.5, coarse_only), "removing the detail restores the base");
        assert!(!painted.any_region(261.5, 263.5, coarse_only), "the previous picture stays immutable");
        assert!(!painted.any_region(262.5, 264.5, |area| area.contains(264, 265)), "the last detail texel excludes the base");
    }
}

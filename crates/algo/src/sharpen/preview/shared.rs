//! Prepare the low frequencies once across neighbouring preview tiles. Only
//! the two reduced planes are resident. Full-size source rows stream in bands.

use super::{Image, Interrupt, Rect, exact};
use photocraft_raster::Surface;
use rayon::prelude::*;

pub(crate) struct Grid {
    pub(super) blurred: Image,
    pub(super) scale: i32,
}

impl Grid {
    pub(crate) fn prepare(surface: &Surface, area: Rect, extent: Rect, radius: f32, scale: i32, ctl: &Interrupt) -> Option<Self> {
        Self::with_kernel(surface, area, extent, &super::kernel(radius, scale), scale, ctl)
    }

    pub(in crate::sharpen) fn cell(&self, x: i32, y: i32) -> &[f32] {
        self.blurred.px(x.div_euclid(self.scale), y.div_euclid(self.scale))
    }

    // Use the same cap and temporary sizes for admission and execution.
    pub(in crate::sharpen) fn samples(area: Rect, scale: i32, reach: i32, n: usize) -> Option<usize> {
        let rect = super::grid_rect(area, scale);
        let padded = rect.inflate(reach);
        let len = (rect.width() as usize).checked_mul(n)?;
        let rows = padded.height() as usize;
        let threads = rayon::current_num_threads().min(rows);
        let input_len = (padded.width() as usize).checked_mul(n)?;
        // Two reduced planes and the largest live reads, including clamped edge copies.
        let scratch = threads.checked_mul(input_len)?.checked_mul((2 * scale * scale + 1) as usize)?;
        let samples = len.checked_mul(rows.checked_add(rect.height() as usize)?)?.checked_add(scratch)?;
        (samples <= 32 * 1024 * 1024).then_some(samples)
    }

    pub(in crate::sharpen) fn with_kernel(surface: &Surface, area: Rect, extent: Rect, kernel: &[f32], scale: i32, ctl: &Interrupt) -> Option<Self> {
        if !exact::valid_area(extent) || !extent.contains_rect(&area) || area.width().min(area.height()) < 1024 {
            return None;
        }
        let rect = super::grid_rect(area, scale);
        let reach = i32::try_from(kernel.len() / 2).ok()?;
        let padded = rect.inflate(reach);
        let n = surface.channels();
        let len = (rect.width() as usize).checked_mul(n)?;
        let rows = padded.height() as usize;
        let input_len = (padded.width() as usize).checked_mul(n)?;
        if !(1..=crate::fxutil::MAXC).contains(&n) || ctl.cancelled() {
            return None;
        }
        Self::samples(area, scale, reach, n)?;

        let mut horizontal = exact::zeros(len.checked_mul(rows)?)?;
        horizontal.par_chunks_exact_mut(len).enumerate().try_for_each(|(i, dst)| {
            if ctl.cancelled() {
                return None;
            }
            let y = (padded.y0 + i as i32) * scale;
            // A border cell can be wholly outside the extent. Read its nearest
            // real row and repeat it, as the full-size tile halo does.
            let lo = y.clamp(extent.y0, extent.y1 - 1);
            let hi = (y + scale - 1).clamp(extent.y0, extent.y1 - 1) + 1;
            let band = Rect::new(padded.x0 * scale, lo, padded.x1 * scale, hi);
            let src = Image::read_clamped(surface, band, extent);
            let mut reduced = exact::zeros(input_len)?;
            for sy in y..y + scale {
                let sy = sy.clamp(lo, hi - 1);
                super::add_cells(&mut reduced, src.row(Rect::new(band.x0, sy, band.x1, sy + 1)), n, scale as usize, surface.format().alpha);
            }
            for v in &mut reduced {
                *v *= 1.0 / (scale * scale) as f32;
            }
            exact::convolve_row(dst, &reduced, n, kernel)
        })?;
        let mut data = exact::zeros(len.checked_mul(rect.height() as usize)?)?;
        data.par_chunks_exact_mut(len).enumerate().try_for_each(|(y, dst)| {
            if ctl.cancelled() {
                return None;
            }
            exact::convolve_row(dst, horizontal.get(y * len..)?, len, kernel)
        })?;
        Some(Self { blurred: Image { rect, ch: n, data }, scale })
    }

    pub(crate) fn render(&self, src: &Image, out: Rect, alpha: bool, ctl: &Interrupt, combine: impl Fn(f32, f32) -> f32) -> Option<Vec<f32>> {
        super::render(src, out, alpha, self.scale, ctl, combine, &self.blurred)
    }
}

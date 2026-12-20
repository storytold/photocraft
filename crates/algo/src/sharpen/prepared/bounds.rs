//! Bound an exact Gaussian with a smaller positive convolution. The grid
//! never supplies output colours. It can only certify a threshold decision
//! or saturation that is independent of the precise blur.
use super::{Image, Interrupt, Rect, Surface, exact, preview::shared::Grid};

pub(crate) struct Bounds {
    lower: Grid,
    missing: f32,
    roundoff: f32,
}

impl Bounds {
    fn layout(radius: usize) -> (usize, usize) {
        // Keep roughly 48 cells per sigma. Larger cells are cheaper but
        // leave more weight unresolved, so more stripes need the exact pass.
        let side = (radius / (3 * 48)).clamp(4, 16);
        let reach = (radius + 1) / side - 1;
        (side, reach)
    }

    pub(super) fn working_bytes(area: Rect, radius: usize) -> u64 {
        let (side, reach) = Self::layout(radius);
        // A declined grid falls through to the exact plan without allocating.
        Grid::samples(area, side as i32, reach as i32, 4).unwrap_or(0) as u64 * 4
    }

    pub(super) fn prepare(surface: &Surface, area: Rect, extent: Rect, kernel: &[f32], ctl: &Interrupt) -> Option<Self> {
        let radius = kernel.len() / 2;
        let (side, reach) = Self::layout(radius);
        // For cells d apart the tap offset ranges from d*side-(side-1)
        // to d*side+(side-1). All other cells can have zero weight.
        // Grid averages each cell, so restore its width in both passes.
        let weights: Vec<_> = (0..=2 * reach)
            .map(|i| {
                let center = radius + i * side - reach * side;
                let taps = &kernel[center + 1 - side..center + side];
                taps.iter().copied().fold(f32::INFINITY, f32::min) * side as f32
            })
            .collect();
        let mass = |k: &[f32]| k.iter().map(|&v| f64::from(v)).sum::<f64>().powi(2);
        // Premultiplied integer colour and alpha are in [0,1], so the
        // missing kernel mass bounds the missing sum in every channel.
        let missing = (mass(kernel) - mass(&weights)).max(0.0) as f32;
        // A full-resolution term sees at most 2N additions across both
        // passes. Cell averaging plus both shorter passes uses fewer than N
        // (side² + 2N/side). At N <= 6001, 4N eps covers both sums,
        // products, normalization and rounding the interval endpoints.
        let roundoff = 4.0 * kernel.len() as f32 * f32::EPSILON;
        let lower = Grid::with_kernel(surface, area, extent, &weights, side as i32, ctl)?;
        Some(Self { lower, missing, roundoff })
    }

    pub(super) fn render(&self, surface: &Surface, out: Rect, ctl: &Interrupt, combine: impl Fn(f32, f32) -> f32) -> Option<(Image, Vec<f32>)> {
        let original = Image::read(surface, out);
        let mut data = exact::zeros(original.data.len())?;
        data.copy_from_slice(&original.data);
        for (y, row) in data.chunks_exact_mut(out.width() as usize * 4).enumerate() {
            if ctl.cancelled() {
                return None;
            }
            for (x, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                if pixel[3] == 0.0 {
                    continue;
                }
                let cell = self.lower.cell(out.x0 + x as i32, out.y0 + y as i32);
                let low_alpha = cell[3] - self.roundoff;
                if low_alpha <= 1e-7 {
                    return None;
                }
                let high_alpha = cell[3] + self.missing + self.roundoff;
                for (v, &sum) in pixel[..3].iter_mut().zip(cell) {
                    let low = (sum - self.roundoff).max(0.0) / high_alpha;
                    let high = (sum + self.missing + self.roundoff) / low_alpha;
                    // For positive amount, sharpening is nonincreasing in
                    // the blur, including the two jumps at the threshold.
                    let value = combine(*v, low).clamp(0.0, 1.0);
                    if value != combine(*v, high).clamp(0.0, 1.0) {
                        return None;
                    }
                    *v = value;
                }
            }
        }
        Some((original, data))
    }
}

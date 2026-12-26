//! Direct RGBA8 tile path running both separable blur passes and the unsharp combine per tile.
//! Keeps both convolution passes in normalized, premultiplied f32 before encoding back to u8.
use super::{filter_row, zeros};
use crate::FilterParams;
use photocraft_color::PixelFormat;
use photocraft_geom::Rect;
use photocraft_raster::{Interrupt, Surface};

pub(crate) struct Plan {
    kernel: Vec<f32>,
    halo: i32,
    amount: f32,
    threshold: f32,
}

impl Plan {
    pub(crate) fn new(surface: &Surface, params: &FilterParams, enabled: bool) -> Option<Self> {
        let FilterParams::UnsharpMask { amount, radius, threshold } = *params else { return None };
        if !enabled || surface.format() != PixelFormat::RGBA8 || !super::valid_params(amount, radius, threshold) || radius > 8.0 {
            return None;
        }
        Some(Self { kernel: crate::blur::gaussian_kernel(radius), halo: super::halo(radius), amount: amount / 100.0, threshold: threshold / 255.0 })
    }

    pub(crate) fn tile(&self, surface: &Surface, out: Rect, extent: Option<Rect>, ctl: &Interrupt) -> Option<Vec<u8>> {
        let r = self.kernel.len() / 2;
        let win = out.inflate(r as i32);
        // Match the float path's `exact::halo(radius)` contract when deciding whether
        // a disjoint extent clamps into the read window (including small positive radii
        // where `gaussian_kernel` collapses to `[1.0]` while `exact::halo` expands by 2).
        let float_win = out.inflate(self.halo);
        if extent.is_some_and(|e| win.intersect(&e).is_empty() && !float_win.intersect(&e).is_empty()) {
            return None;
        }
        // Read the same clamped window as Image::read_clamped. A disjoint
        // extent uses the raw window, including its surface default pixel.
        let inner = extent.map_or(win, |e| win.intersect(&e));
        let inner = if inner.is_empty() { win } else { inner };
        if !inner.contains_rect(&out) {
            return None;
        }
        let mut input = Vec::new();
        let pixels = (inner.width() as usize).checked_mul(inner.height() as usize)?;
        input.try_reserve_exact(pixels).ok()?;
        input.resize(pixels, [0u8; 4]);
        surface.read_rgba8_into(inner, &mut input);
        let width = win.width() as usize * 4;
        let stride = out.width() as usize * 4;
        let left = (inner.x0 - win.x0) as usize;
        let read = |y: i32| {
            let y = (y.clamp(inner.y0, inner.y1 - 1) - inner.y0) as usize;
            &input[y * inner.width() as usize..][..inner.width() as usize]
        };
        let mut row = zeros(width)?;
        let mut tmp = zeros(stride.checked_mul(win.height() as usize)?)?;
        for (y, dst) in tmp.chunks_exact_mut(stride).enumerate() {
            if ctl.cancelled() {
                return None;
            }
            let src = read(win.y0 + y as i32);
            let (before, rest) = row.as_chunks_mut::<4>().0.split_at_mut(left);
            let (middle, after) = rest.split_at_mut(src.len());
            for (px, dst) in src.iter().zip(&mut *middle) {
                let [c0, c1, c2, a] = px.map(|v| f32::from(v) / 255.0);
                *dst = [c0 * a, c1 * a, c2 * a, a];
            }
            before.fill(middle[0]);
            after.fill(middle[middle.len() - 1]);
            filter_row(&row, dst, 4, &self.kernel);
        }
        let mut output = Vec::new();
        output.try_reserve_exact(stride.checked_mul(out.height() as usize)?).ok()?;
        output.resize(stride * out.height() as usize, 0u8);
        for (y, dst) in output.chunks_exact_mut(stride).enumerate() {
            if ctl.cancelled() {
                return None;
            }
            filter_row(&tmp[y * stride..], &mut row[..stride], stride, &self.kernel);
            let src = &read(out.y0 + y as i32)[(out.x0 - inner.x0) as usize..];
            for ((encoded, original), blur) in dst.as_chunks_mut::<4>().0.iter_mut().zip(src).zip(row.as_chunks::<4>().0) {
                let a = blur[3];
                let o = original.map(|v| f32::from(v) / 255.0);
                let px: [u8; 4] = std::array::from_fn(|c| {
                    let b = if a > 1e-7 { blur[c] / a } else { 0.0 };
                    let d = o[c] - b;
                    if c < 3 && original[3] != 0 && d.abs() + 1e-6 >= self.threshold {
                        ((o[c] + self.amount * d).clamp(0.0, 1.0) * 255.0 + 0.5) as u8
                    } else {
                        original[c]
                    }
                });
                *encoded = px;
            }
        }
        Some(output)
    }
}

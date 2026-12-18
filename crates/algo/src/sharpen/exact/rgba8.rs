//! Interior byte tiles only need a decoded row and the horizontal blur.
//! Keep both convolution passes in normalized, premultiplied f32.
use super::{filter_row, zeros};
use crate::FilterParams;
use photocraft_color::PixelFormat;
use photocraft_geom::Rect;
use photocraft_raster::{Interrupt, Surface};

pub(crate) struct Plan {
    kernel: Vec<f32>,
    amount: f32,
    threshold: f32,
}

impl Plan {
    pub(crate) fn new(surface: &Surface, params: &FilterParams, enabled: bool) -> Option<Self> {
        let FilterParams::UnsharpMask { amount, radius, threshold } = *params else { return None };
        if !enabled || surface.format() != PixelFormat::RGBA8 || radius > 8.0 {
            return None;
        }
        Some(Self { kernel: crate::blur::gaussian_kernel(radius), amount: amount / 100.0, threshold: threshold / 255.0 })
    }

    pub(crate) fn tile(&self, surface: &Surface, out: Rect, extent: Option<Rect>, ctl: &Interrupt) -> Option<Vec<u8>> {
        let r = self.kernel.len() / 2;
        let win = out.inflate(r as i32);
        if extent.is_some_and(|e| !e.contains_rect(&win)) {
            return None;
        }
        let input = surface.try_to_interleaved(win).ok()?;
        let width = win.width() as usize * 4;
        let stride = out.width() as usize * 4;
        let mut row = zeros(width)?;
        let mut tmp = zeros(stride.checked_mul(win.height() as usize)?)?;
        for (src, dst) in input.chunks_exact(width).zip(tmp.chunks_exact_mut(stride)) {
            if ctl.cancelled() {
                return None;
            }
            for (px, dst) in src.as_chunks::<4>().0.iter().zip(row.as_chunks_mut::<4>().0) {
                let [c0, c1, c2, a] = px.map(|v| f32::from(v) / 255.0);
                *dst = [c0 * a, c1 * a, c2 * a, a];
            }
            filter_row(&row, dst, 4, &self.kernel);
        }
        let mut output = Vec::new();
        output.try_reserve_exact(stride.checked_mul(out.height() as usize)?).ok()?;
        for y in 0..out.height() as usize {
            if ctl.cancelled() {
                return None;
            }
            filter_row(&tmp[y * stride..], &mut row[..stride], stride, &self.kernel);
            let start = (y + r) * width + 4 * r;
            for (original, blur) in input[start..start + stride].as_chunks::<4>().0.iter().zip(row.as_chunks::<4>().0) {
                let mut px = *original;
                if px[3] != 0 {
                    let a = blur[3];
                    for c in 0..3 {
                        let o = f32::from(px[c]) / 255.0;
                        let b = if a == 1.0 {
                            blur[c]
                        } else if a > 1e-7 {
                            blur[c] / a
                        } else {
                            0.0
                        };
                        let d = o - b;
                        if d.abs() + 1e-6 >= self.threshold {
                            px[c] = ((o + self.amount * d).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                        }
                    }
                }
                output.extend_from_slice(&px);
            }
        }
        Some(output)
    }
}

//! Exact separable RGBA convolution in tall stripes. Keep colour and coverage
//! in separate spans of each horizontal row, so opaque rows can share their
//! coverage sum. Source halos are read only a short band at a time.

use super::{Image, Interrupt, Rect, convolve_row, zeros};
use photocraft_raster::Surface;

pub(crate) const WIDTH: i32 = 128;

pub(crate) struct Plan {
    pub(in crate::sharpen) kernel: Vec<f32>,
    extent: Rect,
    horizontal_one: f32,
    vertical_one: f32,
}

impl Plan {
    pub(in crate::sharpen) fn supports(radius: f32, area: Rect, extent: Rect) -> bool {
        (16.0..=1000.0).contains(&radius) && super::valid_area(extent) && extent.contains_rect(&area) && area.width().min(area.height()) >= 1024
    }

    pub(crate) fn new(radius: f32, area: Rect, extent: Rect) -> Option<Self> {
        if !Self::supports(radius, area, extent) {
            return None;
        }
        let kernel = crate::blur::gaussian_kernel(radius);
        // The sequential f32 sum of the normalized weights can differ from 1.
        let horizontal_one = kernel.iter().sum::<f32>();
        let vertical_one = kernel.iter().fold(0.0, |sum, &weight| sum + horizontal_one * weight);
        Some(Self { kernel, extent, horizontal_one, vertical_one })
    }

    pub(crate) fn run(&self, surface: &Surface, out: Rect, ctl: &Interrupt, combine: impl Fn(f32, f32) -> f32) -> Option<(Image, Vec<f32>)> {
        let radius = i32::try_from(self.kernel.len() / 2).ok()?;
        let width = out.width() as usize;
        let row_len = width.checked_mul(4)?;
        let window = out.inflate(radius);
        let input_width = window.width() as usize;
        let mut rgb = zeros(input_width.checked_mul(3)?)?;
        let mut alpha = zeros(input_width)?;
        let mut tmp = zeros((window.height() as usize).checked_mul(row_len)?)?;
        let real = window.intersect(&self.extent);
        let top = (real.y0 - window.y0) as usize * row_len;
        let (top, rows) = tmp.split_at_mut(top);
        let (rows, bottom) = rows.split_at_mut(real.height() as usize * row_len);
        let mut all_opaque = true;
        for (band, rows) in rows.chunks_mut(WIDTH as usize * row_len).enumerate() {
            let y = real.y0 + band as i32 * WIDTH;
            let rect = Rect::new(window.x0, y, window.x1, y + (rows.len() / row_len) as i32);
            let src = Image::read_clamped(surface, rect, self.extent);
            for (input, row) in src.data.chunks_exact(input_width * 4).zip(rows.chunks_exact_mut(row_len)) {
                if ctl.cancelled() {
                    return None;
                }
                let px = input.as_chunks::<4>().0;
                let opaque = px.iter().all(|p| p[3] == 1.0);
                all_opaque &= opaque;
                let (colors, coverage) = row.split_at_mut(width * 3);
                if opaque {
                    for (dst, &[r, g, b, _]) in rgb.as_chunks_mut::<3>().0.iter_mut().zip(px) {
                        *dst = [r, g, b];
                    }
                    coverage.fill(self.horizontal_one);
                } else {
                    for ((dst, a), &[r, g, b, opacity]) in rgb.as_chunks_mut::<3>().0.iter_mut().zip(&mut alpha).zip(px) {
                        *dst = [r * opacity, g * opacity, b * opacity];
                        *a = opacity;
                    }
                    convolve_row(coverage, &alpha, 1, &self.kernel)?;
                }
                convolve_row(colors, &rgb, 3, &self.kernel)?;
            }
        }
        for dst in top.chunks_exact_mut(row_len) {
            dst.copy_from_slice(&rows[..row_len]);
        }
        for dst in bottom.chunks_exact_mut(row_len) {
            dst.copy_from_slice(&rows[rows.len() - row_len..]);
        }

        let originals = Image::read(surface, out);
        let mut result = zeros(originals.data.len())?;
        result.copy_from_slice(&originals.data);
        let colors = &mut rgb[..width * 3];
        let coverage = &mut alpha[..width];
        for (y, row) in result.chunks_exact_mut(row_len).enumerate() {
            if ctl.cancelled() {
                return None;
            }
            let source = &tmp[y * row_len..];
            colors.fill(0.0);
            convolve_row(colors, source, row_len, &self.kernel)?;
            if all_opaque {
                coverage.fill(self.vertical_one);
            } else {
                coverage.fill(0.0);
                convolve_row(coverage, &source[width * 3..], row_len, &self.kernel)?;
            }
            for ((pixel, blurred), &a) in row.as_chunks_mut::<4>().0.iter_mut().zip(colors.as_chunks::<3>().0).zip(coverage.iter()) {
                if pixel[3] <= 0.0 {
                    continue;
                }
                for (v, &low) in pixel.iter_mut().zip(blurred) {
                    *v = combine(*v, if a > 1e-7 { low / a } else { 0.0 });
                }
            }
        }
        Some((originals, result))
    }
}

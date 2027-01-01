//! Approximate just the low frequencies of a wide Gaussian for interactive sharpening.
//! Colours and coverage use full-resolution detail against the interpolated blur.

use super::{Image, exact};
use photocraft_geom::Rect;
use photocraft_raster::Interrupt;

#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod shared;

pub(crate) fn scale(radius: f32) -> Option<i32> {
    match radius {
        r if (32.0..=64.0).contains(&r) => Some(4),
        r if (16.0..32.0).contains(&r) => Some(2),
        _ => None,
    }
}

/// A coarse cell represents the average of a globally aligned square of source pixels.
/// Sharing the alignment across tiles keeps their interpolated blur continuous.
fn coarse_position(pixel: i32, scale: i32) -> (i32, f32) {
    let offset = pixel - scale / 2;
    (offset.div_euclid(scale), (offset.rem_euclid(scale) as f32 + 0.5) / scale as f32)
}

fn average_premultiplied(src: &Image, grid: Rect, scale: i32, alpha: bool, ctl: &Interrupt) -> Option<Image> {
    let source = Rect::new(grid.x0.checked_mul(scale)?, grid.y0.checked_mul(scale)?, grid.x1.checked_mul(scale)?, grid.y1.checked_mul(scale)?);
    if !src.rect.contains_rect(&source) || !(1..=crate::fxutil::MAXC).contains(&src.ch) {
        return None;
    }
    let mut reduced = Image::new(grid, src.ch);
    let n = src.ch;
    let scale_usize = scale as usize;
    let row_len = reduced.w() as usize * n;
    for (gy, row) in reduced.data.chunks_exact_mut(row_len).enumerate() {
        if ctl.cancelled() {
            return None;
        }
        let y0 = source.y0 + gy as i32 * scale;
        for y in y0..y0 + scale {
            let samples = src.row(Rect::new(source.x0, y, source.x1, y + 1));
            add_cells(row, samples, n, scale_usize, alpha);
        }
        for value in row {
            *value *= 1.0 / (scale * scale) as f32;
        }
    }
    Some(reduced)
}

fn add_cells(row: &mut [f32], samples: &[f32], n: usize, scale_usize: usize, alpha: bool) {
    let color_channels = n - usize::from(alpha);
    for (cell, samples) in row.chunks_exact_mut(n).zip(samples.chunks_exact(n * scale_usize)) {
        for pixel in samples.chunks_exact(n) {
            let coverage = if alpha { pixel[color_channels] } else { 1.0 };
            for (sum, value) in cell.iter_mut().zip(pixel).take(color_channels) {
                *sum += value * coverage;
            }
            if alpha {
                cell[color_channels] += coverage;
            }
        }
    }
}

/// The extra halo covers averaging across a coarse cell and interpolation between cell centres.
pub(crate) fn halo(scale: i32) -> i32 {
    3 * scale
}

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn grid_rect(out: Rect, scale: i32) -> Rect {
    let (left, _) = coarse_position(out.x0, scale);
    let (top, _) = coarse_position(out.y0, scale);
    let (right, _) = coarse_position(out.x1 - 1, scale);
    let (bottom, _) = coarse_position(out.y1 - 1, scale);
    Rect::new(left, top, right + 2, bottom + 2)
}

fn kernel(radius: f32, scale: i32) -> Vec<f32> {
    // Cell averaging and interpolation widen the Gaussian slightly. Subtract their
    // average variance before evaluating the same kernel on the coarser grid.
    let scale_f = scale as f32;
    let variance = (scale_f * scale_f) / 4.0 - 1.0 / 12.0;
    crate::blur::gaussian_kernel((radius * radius - variance).sqrt() / scale_f)
}

pub(crate) fn run(src: &Image, out: Rect, alpha: bool, radius: f32, scale: i32, ctl: &Interrupt, combine: impl Fn(f32, f32) -> f32) -> Option<Vec<f32>> {
    if ctl.cancelled() || out.is_empty() || !exact::valid_area(out) || !exact::valid_area(src.rect) || !src.rect.contains_rect(&out) {
        return None;
    }

    let grid = grid_rect(out, scale);
    let kernel = kernel(radius, scale);
    let reduced = average_premultiplied(src, grid.inflate((kernel.len() / 2) as i32), scale, alpha, ctl)?;
    let blurred = Image { rect: grid, ch: src.ch, data: crate::blur::conv_sep(&reduced, grid, &kernel, &kernel, false) };

    render(src, out, alpha, scale, ctl, combine, &blurred)
}

fn render(src: &Image, out: Rect, alpha: bool, scale: i32, ctl: &Interrupt, combine: impl Fn(f32, f32) -> f32, blurred: &Image) -> Option<Vec<f32>> {
    let n = src.ch;
    let colors = n - usize::from(alpha);
    let columns: Vec<_> = (out.x0..out.x1).map(|x| coarse_position(x, scale)).collect();
    let mut result = photocraft_raster::scratch::take_cap(out.width() as usize * out.height() as usize * n);
    for y in out.y0..out.y1 {
        if ctl.cancelled() {
            return None;
        }
        let (gy, fy) = coarse_position(y, scale);
        let original = src.row(Rect::new(out.x0, y, out.x1, y + 1));
        let begin = result.len();
        result.extend_from_slice(original);
        for (pixel, &(gx, fx)) in result[begin..].chunks_exact_mut(n).zip(&columns) {
            if alpha && pixel[colors] <= 0.0 {
                continue;
            }
            let a = blurred.px(gx, gy);
            let b = blurred.px(gx + 1, gy);
            let c = blurred.px(gx, gy + 1);
            let d = blurred.px(gx + 1, gy + 1);
            let interpolate = |channel| mix(mix(a[channel], b[channel], fx), mix(c[channel], d[channel], fx), fy);
            let coverage = if alpha { interpolate(colors) } else { 1.0 };
            for (channel, original) in pixel[..colors].iter_mut().enumerate() {
                let low = if coverage > 1e-7 { interpolate(channel) / coverage } else { 0.0 };
                *original = combine(*original, low);
            }
            if alpha {
                pixel[colors] = combine(pixel[colors], coverage.min(1.0)).clamp(0.0, 1.0);
            }
        }
    }
    Some(result)
}

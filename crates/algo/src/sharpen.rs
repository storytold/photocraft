//! Unsharp Mask, Smart Sharpen (basic), High Pass.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Interrupt;

use crate::Ctx;
use crate::blur::{conv_sep, gaussian_kernel};
use crate::image::Image;

pub(crate) mod exact;
pub(crate) mod preview;

#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod fft;

#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod prepared;

#[cfg(test)]
mod tests;

#[cfg(all(test, not(target_arch = "wasm32")))]
mod fft_bench;

pub(crate) fn unsharp(src: &Image, out: Rect, ctx: &Ctx, amount: f32, radius: f32, threshold: f32) -> Vec<f32> {
    exact::run(src, out, ctx, amount, radius, threshold, &Interrupt::NONE).unwrap_or_default()
}

pub(crate) fn smart(src: &Image, out: Rect, ctx: &Ctx, amount: f32, radius: f32, reduce_noise: f32) -> Vec<f32> {
    smart_with(src, out, ctx, amount, radius, reduce_noise, &Interrupt::NONE).unwrap_or_default()
}

pub(crate) fn smart_with(src: &Image, out: Rect, ctx: &Ctx, amount: f32, radius: f32, reduce_noise: f32, ctl: &Interrupt) -> Option<Vec<f32>> {
    exact::run_with(src, out, ctx, radius, ctl, smart_combine(amount, reduce_noise))
}

pub(crate) fn smart_combine(amount: f32, reduce_noise: f32) -> impl Fn(f32, f32) -> f32 {
    let k = amount / 100.0;
    let nr = (reduce_noise / 100.0).clamp(0.0, 1.0);
    move |o, b| {
        let d = o - b;
        // Suppress small (noise-level) differences.
        let keep = 1.0 - nr * (-(d.abs() * 40.0)).exp();
        o + k * d * keep
    }
}

pub(crate) fn high_pass(src: &Image, out: Rect, ctx: &Ctx, radius: f32, format: Option<PixelFormat>) -> Vec<f32> {
    let mut blurred = if format.is_some_and(|fmt| fmt.sample == SampleType::U8) {
        crate::blur::gaussian(src, out, ctx, radius)
    } else if let Some(boxes) = crate::blur::box_widths(&crate::FilterParams::HighPass { radius }) {
        crate::blur::box_passes(src, out, ctx.alpha, &boxes)
    } else {
        let k = gaussian_kernel(radius);
        conv_sep(src, out, &k, &k, ctx.alpha)
    };
    high_pass_residual(&mut blurred, &src.crop(out), src.ch, ctx.alpha, format);
    blurred
}

/// Turn straight blurred colours into the residual before mixing the selection.
pub(crate) fn high_pass_residual(blurred: &mut [f32], original: &[f32], n: usize, alpha: bool, format: Option<PixelFormat>) {
    // Match the stored Gaussian Blur byte. CMYK stores ink, so its midpoint is the
    // complement of the light midpoint.
    let midpoint = format.filter(|fmt| fmt.sample == SampleType::U8).map(|fmt| if fmt.mode == ColorMode::Cmyk { 127.0 } else { 128.0 });
    for (dst, src) in blurred.chunks_exact_mut(n).zip(original.chunks_exact(n)) {
        if alpha && src[n - 1] <= 0.0 {
            dst.copy_from_slice(src);
            continue;
        }
        for c in 0..n - usize::from(alpha) {
            dst[c] = if let Some(mid) = midpoint {
                let low = (dst[c].clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                let original = (src[c] * 255.0).round();
                (original - f32::from(low) + mid).clamp(0.0, 255.0) / 255.0
            } else {
                0.5 + (src[c] - dst[c])
            };
        }
        if alpha {
            dst[n - 1] = src[n - 1];
        }
    }
}

//! Unsharp Mask, Smart Sharpen (basic), High Pass.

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

fn with_blur(src: &Image, out: Rect, ctx: &Ctx, radius: f32, mut f: impl FnMut(f32, f32) -> f32) -> Vec<f32> {
    let k = gaussian_kernel(radius);
    let blurred = conv_sep(src, out, &k, &k, ctx.alpha);
    let mut res = src.crop(out);
    let n = src.ch;
    let cc = if ctx.alpha { n - 1 } else { n };
    for (px, bl) in res.chunks_exact_mut(n).zip(blurred.chunks_exact(n)) {
        if ctx.alpha && px[n - 1] <= 0.0 {
            continue;
        }
        for c in 0..cc {
            px[c] = f(px[c], bl[c]);
        }
    }
    res
}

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

std::thread_local! {
    static PARTIAL_CHANNELS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `f` for a filter applied to only some colour channels (the Channels panel targets a or b
/// alone, say). High Pass there keeps adding 0.5 to every channel, as it did before #30324.
/// Read on the calling thread, which is where `apply` decides ([`lab_ab_mid`]).
pub(crate) fn with_partial_channels<R>(f: impl FnOnce() -> R) -> R {
    struct Reset(bool);
    impl Drop for Reset {
        fn drop(&mut self) {
            PARTIAL_CHANNELS.with(|c| c.set(self.0));
        }
    }
    let _reset = Reset(PARTIAL_CHANNELS.with(|c| c.replace(true)));
    f()
}

/// The stored middle of a and b where it is not 0.5: Lab at 16 bits keeps neutral at 128/255, which
/// 0.5 misses by half a level of 8 bits. Other modes and depths (8-bit Lab rounds it away) keep
/// adding 0.5, as does a filter run on only some channels ([`with_partial_channels`]).
pub(crate) fn lab_ab_mid(mode: photocraft_color::ColorMode, sample: photocraft_color::SampleType) -> Option<f32> {
    let lab16 = mode == photocraft_color::ColorMode::Lab && sample == photocraft_color::SampleType::U16;
    (lab16 && !PARTIAL_CHANNELS.with(std::cell::Cell::get)).then_some(128.0 / 255.0)
}

/// The value a residual is added to for channel `c`.
fn mid_of(c: usize, ab_mid: Option<f32>) -> f32 {
    match ab_mid {
        Some(mid) if c == 1 || c == 2 => mid,
        _ => 0.5,
    }
}

pub(crate) fn high_pass(src: &Image, out: Rect, ctx: &Ctx, radius: f32) -> Vec<f32> {
    high_pass_with(src, out, ctx, radius, None)
}

/// [`high_pass`] adding `ab_mid` ([`lab_ab_mid`]) to channels 1 and 2 instead of 0.5.
pub(crate) fn high_pass_with(src: &Image, out: Rect, ctx: &Ctx, radius: f32, ab_mid: Option<f32>) -> Vec<f32> {
    if let Some(boxes) = crate::blur::box_widths(&crate::FilterParams::HighPass { radius }) {
        let mut blurred = crate::blur::box_passes(src, out, ctx.alpha, &boxes);
        high_pass_residual(&mut blurred, &src.crop(out), src.ch, ctx.alpha, ab_mid);
        return blurred;
    }
    // `with_blur` calls back once per colour channel of each pixel it filters, in order.
    let colour = (src.ch - usize::from(ctx.alpha)).max(1);
    let mut c = 0;
    with_blur(src, out, ctx, radius, |o, b| {
        let mid = mid_of(c, ab_mid);
        c = (c + 1) % colour;
        mid + (o - b)
    })
}

/// Turn straight blurred colours into the residual before mixing the selection.
pub(crate) fn high_pass_residual(blurred: &mut [f32], original: &[f32], n: usize, alpha: bool, ab_mid: Option<f32>) {
    for (dst, src) in blurred.chunks_exact_mut(n).zip(original.chunks_exact(n)) {
        if alpha && src[n - 1] <= 0.0 {
            dst.copy_from_slice(src);
            continue;
        }
        for c in 0..n - usize::from(alpha) {
            dst[c] = mid_of(c, ab_mid) + (src[c] - dst[c]);
        }
        if alpha {
            dst[n - 1] = src[n - 1];
        }
    }
}

//! Unsharp Mask, Smart Sharpen (basic), High Pass.

use photocraft_geom::Rect;
use photocraft_raster::Interrupt;

use crate::Ctx;
use crate::blur::{conv_sep, gaussian_kernel, measured_kernel};
use crate::image::Image;

pub(crate) mod exact;
pub(crate) mod preview;
pub(crate) mod weak_edges;

#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod fft;

#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod prepared;

#[cfg(test)]
mod tests;

#[cfg(all(test, not(target_arch = "wasm32")))]
mod fft_bench;

fn with_blur(src: &Image, out: Rect, ctx: &Ctx, radius: f32, mut f: impl FnMut(f32, f32) -> f32) -> Vec<f32> {
    let k = measured_kernel(radius);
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

pub(crate) fn unsharp_gaussian(src: &Image, out: Rect, ctx: &Ctx, amount: f32, radius: f32, threshold: f32) -> Vec<f32> {
    exact::run_gaussian(src, out, ctx, (amount, radius, threshold), &Interrupt::NONE).unwrap_or_default()
}

pub(crate) fn smart(src: &Image, out: Rect, ctx: &Ctx, amount: f32, radius: f32, reduce_noise: f32) -> Vec<f32> {
    let mut data = smart_with(src, out, ctx, amount, radius, &Interrupt::NONE).unwrap_or_default();
    let settings = weak_edges::Settings { amount, radius, noise: reduce_noise };
    // Like a sharpening that is rejected, Reduce Noise that would hold too much gives no result.
    if !smart_is_identity(amount, radius) && !weak_edges::hold_back(&mut data, &weak_edges::Pixels::Window(src), out, ctx, settings, &Interrupt::NONE) {
        return Vec::new();
    }
    data
}

pub(crate) fn smart_is_identity(amount: f32, radius: f32) -> bool {
    (amount == 0.0 || radius == 0.0) && exact::valid_params(amount, radius, 0.0)
}

/// How far a Gaussian blur of `sigma` reads.
pub(crate) fn blur_reach(sigma: f32) -> i32 {
    ((sigma.max(0.0) * 3.0).ceil() as i32).saturating_add(1)
}

/// Smart Sharpen before its Reduce Noise ([`weak_edges::hold_back`]).
pub(crate) fn smart_with(src: &Image, out: Rect, ctx: &Ctx, amount: f32, radius: f32, ctl: &Interrupt) -> Option<Vec<f32>> {
    let combine = (!smart_is_identity(amount, radius)).then(|| smart_combine(amount));
    exact::run_with(src, out, ctx, radius, ctl, combine)
}

pub(crate) fn smart_combine(amount: f32) -> impl Fn(f32, f32) -> f32 {
    let k = amount / 100.0;
    move |o, b| o + k * (o - b)
}

std::thread_local! {
    static ONE_CHANNEL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `f` for a filter applied to one colour channel alone (the Channels panel targets a or b,
/// say). High Pass there keeps adding 0.5 to every channel, as it did before #30324.
/// Read on the calling thread, which is where `apply` decides ([`lab_ab_mid`]).
pub(crate) fn with_one_channel<R>(f: impl FnOnce() -> R) -> R {
    struct Reset(bool);
    impl Drop for Reset {
        fn drop(&mut self) {
            ONE_CHANNEL.with(|c| c.set(self.0));
        }
    }
    let _reset = Reset(ONE_CHANNEL.with(|c| c.replace(true)));
    f()
}

/// Read on the calling thread before dispatching tiles to workers.
pub(crate) fn one_channel() -> bool {
    ONE_CHANNEL.with(std::cell::Cell::get)
}

std::thread_local! {
    static ALPHA_KEPT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `f`, a filter whose opacity the caller puts back afterwards (a layer with locked transparency, or an edit of colour
/// channels alone). Smart Sharpen changes the opacity of an edge, and a soft selection weights a colour by its opacity, so
/// inside `f` the old opacity is back before the selection mixes the colours: they then mix by the coverage alone, in
/// floating point, and overshoot is not clipped to the surface's range before the mix (#32082).
/// Read on the calling thread, which is where `apply` decides ([`alpha_kept`]).
pub(crate) fn with_alpha_kept<R>(f: impl FnOnce() -> R) -> R {
    struct Reset(bool);
    impl Drop for Reset {
        fn drop(&mut self) {
            ALPHA_KEPT.with(|c| c.set(self.0));
        }
    }
    let _reset = Reset(ALPHA_KEPT.with(|c| c.replace(true)));
    f()
}

/// Whether the caller runs the filter inside [`with_alpha_kept`].
pub(crate) fn alpha_kept() -> bool {
    ALPHA_KEPT.with(std::cell::Cell::get)
}

/// What High Pass adds to a and b instead of 0.5, or `None` for 0.5. Lab stores neutral a and b at
/// 128/255 at every depth, and 0.5 misses that by half a level of 8 bits. Only 16-bit Lab is
/// corrected: 8-bit Lab keeps its old result on purpose (rounding hides the offset on flat areas),
/// 32-bit Lab and a run on one channel alone ([`with_one_channel`]) because they were not
/// measured.
pub(crate) fn lab_ab_mid(mode: photocraft_color::ColorMode, sample: photocraft_color::SampleType) -> Option<f32> {
    let lab16 = mode == photocraft_color::ColorMode::Lab && sample == photocraft_color::SampleType::U16;
    (lab16 && !one_channel()).then_some(128.0 / 255.0)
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
        let mut blurred = crate::blur::box_passes(src, out, ctx.alpha, &boxes, false);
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

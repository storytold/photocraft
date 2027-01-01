//! Unsharp Mask, Smart Sharpen (basic), High Pass.

use photocraft_geom::Rect;
use photocraft_raster::Interrupt;

use crate::Ctx;
use crate::blur::{conv_sep, gaussian_kernel, measured_kernel};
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

/// Current Smart Sharpen (Remove: Gaussian Blur) narrows the Gaussian and softens the dark
/// halo slightly more than the light halo (#32020). Fitted to the measured 8-bit edges
/// (64->192, 20->60, 195->235) and single-pixel impulse at Amount 100%, Radius 3 px,
/// Reduce Noise 0% (max error 1 level across all measured samples).
const SMART_GAUSSIAN_RADIUS_SCALE: f32 = 0.72;
const SMART_GAUSSIAN_POS_GAIN: f32 = 0.94;
const SMART_GAUSSIAN_NEG_GAIN: f32 = 0.83;

/// Whether the current Gaussian calibration applies for these Smart Sharpen parameters.
/// Only Radius 3 px with Reduce Noise 0% was measured (#32020); this exact single-point
/// check intentionally preserves previous output for all unmeasured settings (causing a
/// step change at nearby radii or Reduce Noise > 0%) until additional reference settings
/// are measured.
pub(crate) fn use_calibrated_gaussian(radius: f32, reduce_noise: f32, legacy: bool) -> bool {
    !legacy && radius == 3.0 && reduce_noise == 0.0
}

pub(crate) fn smart_radius(radius: f32, reduce_noise: f32, legacy: bool) -> f32 {
    if use_calibrated_gaussian(radius, reduce_noise, legacy) { radius * SMART_GAUSSIAN_RADIUS_SCALE } else { radius }
}

#[derive(Clone, Copy)]
pub(crate) struct SmartGaussian {
    pub(crate) amount: f32,
    pub(crate) radius: f32,
    pub(crate) reduce_noise: f32,
    pub(crate) legacy: bool,
}

pub(crate) fn smart(src: &Image, out: Rect, ctx: &Ctx, amount: f32, radius: f32, reduce_noise: f32) -> Vec<f32> {
    smart_with(src, out, ctx, amount, radius, reduce_noise, &Interrupt::NONE).unwrap_or_default()
}

pub(crate) fn smart_with(src: &Image, out: Rect, ctx: &Ctx, amount: f32, radius: f32, reduce_noise: f32, ctl: &Interrupt) -> Option<Vec<f32>> {
    smart_with_gaussian(src, out, ctx, SmartGaussian { amount, radius, reduce_noise, legacy: false }, ctl)
}

pub(crate) fn smart_with_gaussian(src: &Image, out: Rect, ctx: &Ctx, params: SmartGaussian, ctl: &Interrupt) -> Option<Vec<f32>> {
    if params.radius.is_nan() || params.radius > exact::MAX_RADIUS {
        return None;
    }
    exact::run_with(
        src,
        out,
        ctx,
        smart_radius(params.radius, params.reduce_noise, params.legacy),
        ctl,
        smart_combine_for(params.amount, params.radius, params.reduce_noise, params.legacy),
    )
}

pub(crate) fn smart_combine(amount: f32, radius: f32, reduce_noise: f32) -> impl Fn(f32, f32) -> f32 {
    smart_combine_for(amount, radius, reduce_noise, false)
}

pub(crate) fn smart_combine_for(amount: f32, radius: f32, reduce_noise: f32, legacy: bool) -> impl Fn(f32, f32) -> f32 {
    let k = amount / 100.0;
    let nr = (reduce_noise / 100.0).clamp(0.0, 1.0);
    let calibrated = use_calibrated_gaussian(radius, reduce_noise, legacy);
    move |o, b| {
        let d = o - b;
        // Suppress small (noise-level) differences.
        let keep = 1.0 - nr * (-(d.abs() * 40.0)).exp();
        if calibrated {
            let gain = if d >= 0.0 { SMART_GAUSSIAN_POS_GAIN } else { SMART_GAUSSIAN_NEG_GAIN };
            o + k * gain * d * keep
        } else {
            o + k * d * keep
        }
    }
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

//! Focus Area (heuristic): selects the in-focus parts of an image.
//!
//! Sharpness is measured as local Laplacian energy (the classic "sum of modified Laplacian" /
//! Laplacian focus measure, Nayar & Nakagawa, "Shape from Focus", PAMI 1994) on a working copy,
//! normalised by its 99th percentile. `range` (`0.00..=7.50`) lowers the threshold monotonically
//! as it grows, reaching whole-canvas selection once the effective range
//! `range * (1 + 10 * (noise - 0.002))` reaches `7.50` (at `range` `7.50` for any `noise`, earlier
//! as `noise` rises); `noise` (`0.002..=0.100`) widens the effective focus range so noisier images
//! tolerate more blur. Either parameter can be omitted to
//! compute an automatic per-image value independently. The thresholded map is smoothed with a
//! guided filter (image as guide) so it follows object edges, cleaned, and upsampled with a soft
//! edge.

use photocraft_geom::Rect;

use super::{Region, Sampler, clean_mask};
use crate::matting::{box_mean, guided_filter_color};

/// Working-resolution budget (pixels).
pub const WORK_PX: usize = 1_000_000;

/// Minimum In-Focus Range value (`0.00`).
pub const MIN_RANGE: f32 = 0.0;
/// Maximum In-Focus Range value (`7.50`), which selects the entire canvas.
pub const MAX_RANGE: f32 = 7.5;
/// Minimum Image Noise Level value (`0.002`).
pub const MIN_NOISE: f32 = 0.002;
/// Maximum Image Noise Level value (`0.100`).
pub const MAX_NOISE: f32 = 0.1;

/// Automatic `range` fallback on a flat or empty image (`3.00`).
pub const EMPTY_AUTO_RANGE: f32 = 3.0;
/// Automatic `noise` fallback on a flat or empty image (`0.005`).
pub const EMPTY_AUTO_NOISE: f32 = 0.005;

/// How strongly `noise` above [`MIN_NOISE`] widens the effective focus range.
const NOISE_RANGE_GAIN: f32 = 10.0;

/// Result of [`focus_area_auto`]: the selected region (if any) together with the `range` and
/// `noise` values that were used (either caller-supplied or computed automatically).
#[derive(Debug, Clone)]
pub struct FocusAreaResult {
    pub region: Option<Region>,
    pub range: f32,
    pub noise: f32,
}

/// Computes local modified-Laplacian energy `e`, its 25th percentile `p25`, and its 99th
/// percentile `p99`.
fn laplacian_energy(img: &super::RgbImage) -> (Vec<f32>, f32, f32) {
    let (w, h) = (img.w, img.h);
    let y: Vec<f32> = img.px.iter().map(|p| 0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2]).collect();
    let at = |x: usize, yy: usize| y[yy * w + x];
    let mut lap = vec![0.0f32; w * h];
    for yy in 0..h {
        for x in 0..w {
            let c = at(x, yy);
            let l = (2.0 * c - at(x.saturating_sub(1), yy) - at((x + 1).min(w - 1), yy)).abs()
                + (2.0 * c - at(x, yy.saturating_sub(1)) - at(x, (yy + 1).min(h - 1))).abs();
            lap[yy * w + x] = l;
        }
    }
    let r = (w.min(h) / 60).max(3);
    let e = box_mean(&lap, w, h, r);
    if e.is_empty() {
        return (e, 0.0, 0.0);
    }
    let mut sorted = e.clone();
    let last = sorted.len() - 1;
    let k99 = ((sorted.len() as f32 * 0.99) as usize).min(last);
    let p99 = *sorted.select_nth_unstable_by(k99, |a, b| a.total_cmp(b)).1;
    let k25 = ((sorted.len() as f32 * 0.25) as usize).min(k99);
    let p25 = *sorted[..=k99].select_nth_unstable_by(k25, |a, b| a.total_cmp(b)).1;
    (e, p25, p99)
}

/// Automatic Image Noise Level (`0.002..=0.100`, rounded to three decimals) from local energy.
fn auto_noise(p25: f32, p99: f32) -> f32 {
    if !p99.is_finite() || p99 < 1e-5 {
        return EMPTY_AUTO_NOISE;
    }
    let bg = if p25.is_finite() { p25.max(0.0) } else { 0.0 };
    let raw = (EMPTY_AUTO_NOISE + 0.015 * p99.min(1.0) + bg / 4.0).clamp(MIN_NOISE, MAX_NOISE);
    (raw * 1000.0).round() / 1000.0
}

/// Automatic In-Focus Range (`0.00..=7.50`, rounded to two decimals) from local energy.
fn auto_range(p25: f32, p99: f32) -> f32 {
    if !p99.is_finite() || p99 < 1e-5 {
        return EMPTY_AUTO_RANGE;
    }
    let bg = if p25.is_finite() { p25.max(0.0) } else { 0.0 };
    let sep = ((p99 - bg) / p99).clamp(0.0, 1.0);
    let raw = (EMPTY_AUTO_RANGE + 0.5 * sep).clamp(MIN_RANGE, MAX_RANGE);
    (raw * 100.0).round() / 100.0
}

/// Maps `(range, noise)` to the normalised sharpness threshold `t`.
///
/// Works on the effective range `range * (1 + 10 * (noise - 0.002))`. Continuous and strictly
/// decreasing in `range` until that effective range reaches [`MAX_RANGE`]: above `1.0` for very
/// small effective ranges (selecting nothing), smoothly decreasing across the working range, and
/// `0.0` from there on (selecting the entire canvas), so with `noise` above `0.002` the plateau
/// starts below `range` `7.5`.
fn threshold(range: f32, noise: f32) -> f32 {
    let r = range.clamp(MIN_RANGE, MAX_RANGE);
    let n = noise.clamp(MIN_NOISE, MAX_NOISE);
    let r_eff = r * (1.0 + NOISE_RANGE_GAIN * (n - MIN_NOISE));
    if r_eff >= MAX_RANGE {
        return 0.0;
    }
    if r_eff < 0.75 {
        return 1.0 + (0.75 - r_eff);
    }
    if r_eff < 1.0 {
        return 1.0 - 2.2 * (r_eff - 0.75);
    }
    0.45 * ((MAX_RANGE - r_eff) / (MAX_RANGE - 1.0)).powf(1.25)
}

/// Per-pixel normalised sharpness (`0..=1`) of `img`.
pub fn sharpness(img: &super::RgbImage, _noise: f32) -> Vec<f32> {
    let (e, _, p99) = laplacian_energy(img);
    let denom = p99.max(1e-6);
    e.iter().map(|v| (v / denom).clamp(0.0, 1.0)).collect()
}

/// Focus Area selection over `canvas` with independent optional `range` (`0.00..=7.50`) and
/// `noise` (`0.002..=0.100`). Omitting either computes its automatic value from the image; both
/// used values are returned even when nothing is selected.
pub fn focus_area_auto(sampler: &dyn Sampler, canvas: Rect, range: Option<f32>, noise: Option<f32>) -> FocusAreaResult {
    if canvas.width() < 4 || canvas.height() < 4 {
        return FocusAreaResult {
            region: None,
            range: range.filter(|v| v.is_finite()).unwrap_or(EMPTY_AUTO_RANGE).clamp(MIN_RANGE, MAX_RANGE),
            noise: noise.filter(|v| v.is_finite()).unwrap_or(EMPTY_AUTO_NOISE).clamp(MIN_NOISE, MAX_NOISE),
        };
    }
    let step = super::scale_for(canvas, WORK_PX);
    let img = sampler.rgb_scaled(canvas, step);
    let (w, h) = (img.w, img.h);
    let (e, p25, p99) = laplacian_energy(&img);
    let used_noise = noise.filter(|v| v.is_finite()).unwrap_or_else(|| auto_noise(p25, p99)).clamp(MIN_NOISE, MAX_NOISE);
    let used_range = range.filter(|v| v.is_finite()).unwrap_or_else(|| auto_range(p25, p99)).clamp(MIN_RANGE, MAX_RANGE);
    let t = threshold(used_range, used_noise);
    let (fw, fh) = (canvas.width() as usize, canvas.height() as usize);
    if t <= 0.0 {
        return FocusAreaResult { region: Some(Region { bbox: canvas, mask: vec![255u8; fw * fh] }), range: used_range, noise: used_noise };
    }
    if t > 1.0 {
        return FocusAreaResult { region: None, range: used_range, noise: used_noise };
    }
    let denom = p99.max(1e-6);
    let bin: Vec<f32> = e.iter().map(|v| if (v / denom).clamp(0.0, 1.0) >= t { 1.0 } else { 0.0 }).collect();
    let r = (w.min(h) / 50).max(2);
    let smooth = guided_filter_color(&img, &bin, r, 1e-2);
    let mask: Vec<bool> = smooth.iter().map(|v| *v >= 0.5).collect();
    let mask = clean_mask(&mask, w, h, 0.05, 0.02);
    if !mask.iter().any(|v| *v) {
        return FocusAreaResult { region: None, range: used_range, noise: used_noise };
    }
    // Soft upsampling: bilinear field, steepened to about a working pixel of transition.
    let field: Vec<f32> = mask.iter().zip(&smooth).map(|(m, v)| if *m { v.clamp(0.5, 1.0) } else { v.clamp(0.0, 0.5) }).collect();
    let st = step as f32;
    let mut out = vec![0u8; fw * fh];
    let row = |yy: usize, o: &mut [u8]| {
        let fy = ((yy as f32 + 0.5) / st - 0.5).clamp(0.0, (h - 1) as f32);
        let (y0, ty) = (fy.floor() as usize, fy.fract());
        let y1 = (y0 + 1).min(h - 1);
        for (xx, px) in o.iter_mut().enumerate() {
            let fx = ((xx as f32 + 0.5) / st - 0.5).clamp(0.0, (w - 1) as f32);
            let (x0, tx) = (fx.floor() as usize, fx.fract());
            let x1 = (x0 + 1).min(w - 1);
            let top = field[y0 * w + x0] * (1.0 - tx) + field[y0 * w + x1] * tx;
            let bot = field[y1 * w + x0] * (1.0 - tx) + field[y1 * w + x1] * tx;
            let v = top * (1.0 - ty) + bot * ty;
            *px = (((v - 0.5) * 3.0 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        use rayon::prelude::*;
        out.par_chunks_mut(fw).enumerate().for_each(|(y, o)| row(y, o));
    }
    #[cfg(target_arch = "wasm32")]
    out.chunks_mut(fw).enumerate().for_each(|(y, o)| row(y, o));
    FocusAreaResult { region: super::trim_region(Region { bbox: canvas, mask: out }), range: used_range, noise: used_noise }
}

/// Focus Area selection over `canvas` with explicit `range` (`0.00..=7.50`) and `noise`
/// (`0.002..=0.100`).
pub fn focus_area(sampler: &dyn Sampler, canvas: Rect, range: f32, noise: f32) -> Option<Region> {
    focus_area_auto(sampler, canvas, Some(range), Some(noise)).region
}

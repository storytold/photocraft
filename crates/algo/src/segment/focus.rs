//! Focus Area (heuristic): selects the in-focus parts of an image.
//!
//! Sharpness is measured as local Laplacian energy (the classic "sum of modified Laplacian" /
//! Laplacian focus measure, Nayar & Nakagawa, "Shape from Focus", PAMI 1994) on a working copy,
//! normalised by its 99th percentile. `range` (`0.00..=7.50`) lowers the threshold monotonically
//! as it grows, reaching whole-canvas selection once the effective range
//! `range * (1 + 10 * (noise - 0.002))` reaches `7.50` (at `range` `7.50` for any `noise`, earlier
//! as `noise` rises); `noise` (`0.002..=0.100`) widens the effective focus range so noisier images
//! tolerate more blur. Either parameter can be omitted to compute an automatic per-image value
//! independently. Because the local energy averages over a window of radius `r`, the thresholded
//! mask extends into the blurry side of sharp boundaries; a banded contrast-sensitive min-cut snaps
//! the boundary back to the sharp edge. By default the result is a hard binary mask (0 or 255);
//! `soften_edge` adds a narrow soft transition along the
//! edge.

use photocraft_geom::Rect;

use super::{FREE, HARD_BG, HARD_FG, Region, RgbImage, Sampler, clean_mask, grid_cut_with};
use crate::matting::{box_mean, gaussian_blur};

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

/// Exponential colour-contrast decay (`1 / (2 * 0.035^2)`) for the boundary-snapping min-cut.
const EDGE_BETA: f32 = 1.0 / (2.0 * 0.035 * 0.035);
/// Minimum cut weight across a strong colour step, preventing disconnected islands.
const EDGE_FLOOR: f32 = 0.02;
/// Gaussian sigma (full-resolution pixels) when `soften_edge` is enabled: grows bounds by ~2 px
/// on each side with a narrow partly selected band along the edge.
const SOFTEN_SIGMA: f32 = 0.8;
/// Gaussian sigma (working-resolution pixels) applied to the binary working mask before it is
/// interpolated up to full resolution; small enough to keep thin sharp structures.
const UPSAMPLE_SIGMA: f32 = 0.6;

/// Local Laplacian energy window radius for a working image of size `w × h`.
fn energy_radius(w: usize, h: usize) -> usize {
    (w.min(h) / 60).max(3)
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
    let r = energy_radius(w, h);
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

/// Separable square dilation of a boolean mask by Chebyshev radius `r`.
fn dilate_bool(src: &[bool], w: usize, h: usize, r: usize) -> Vec<bool> {
    if r == 0 || w == 0 || h == 0 {
        return src.to_vec();
    }
    let mut tmp = vec![false; w * h];
    for y in 0..h {
        let row = &src[y * w..(y + 1) * w];
        let out = &mut tmp[y * w..(y + 1) * w];
        let mut count = 0usize;
        for &v in row.iter().take((r + 1).min(w)) {
            if v {
                count += 1;
            }
        }
        for x in 0..w {
            out[x] = count > 0;
            if x >= r && row[x - r] {
                count -= 1;
            }
            if x + r + 1 < w && row[x + r + 1] {
                count += 1;
            }
        }
    }
    let mut dst = vec![false; w * h];
    for x in 0..w {
        let mut count = 0usize;
        for y in 0..(r + 1).min(h) {
            if tmp[y * w + x] {
                count += 1;
            }
        }
        for y in 0..h {
            dst[y * w + x] = count > 0;
            if y >= r && tmp[(y - r) * w + x] {
                count -= 1;
            }
            if y + r + 1 < h && tmp[(y + r + 1) * w + x] {
                count += 1;
            }
        }
    }
    dst
}

/// Chebyshev (L∞) distance of every `true` pixel in `mask` to the nearest `false` pixel
/// (out-of-bounds pixels count as `true`, so regions touching the image border do not pull away
/// from the border). Returns `u32::MAX` for `true` pixels when `mask` contains no `false` pixel.
fn chebyshev_distance_inside(mask: &[bool], w: usize, h: usize) -> Vec<u32> {
    let n = w * h;
    let mut dist = vec![0u32; n];
    for (d, &m) in dist.iter_mut().zip(mask) {
        if m {
            *d = u32::MAX;
        }
    }
    if w == 0 || h == 0 {
        return dist;
    }
    // Two-pass chessboard distance transform (Rosenfeld & Pfaltz 1966).
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let mut best = dist[i];
            if best == 0 {
                continue;
            }
            if x > 0 {
                best = best.min(dist[i - 1].saturating_add(1));
            }
            if y > 0 {
                let up = i - w;
                best = best.min(dist[up].saturating_add(1));
                if x > 0 {
                    best = best.min(dist[up - 1].saturating_add(1));
                }
                if x + 1 < w {
                    best = best.min(dist[up + 1].saturating_add(1));
                }
            }
            dist[i] = best;
        }
    }
    for y in (0..h).rev() {
        for x in (0..w).rev() {
            let i = y * w + x;
            let mut best = dist[i];
            if best == 0 {
                continue;
            }
            if x + 1 < w {
                best = best.min(dist[i + 1].saturating_add(1));
            }
            if y + 1 < h {
                let dn = i + w;
                best = best.min(dist[dn].saturating_add(1));
                if x > 0 {
                    best = best.min(dist[dn - 1].saturating_add(1));
                }
                if x + 1 < w {
                    best = best.min(dist[dn + 1].saturating_add(1));
                }
            }
            dist[i] = best;
        }
    }
    dist
}

/// Snaps the dilated sharpness mask `rough` to the sharp image boundary using a contrast-sensitive
/// min-cut in a band around `rough`'s edge.
fn snap_boundary(img: &RgbImage, rough: &[bool], r: usize) -> Vec<bool> {
    let (w, h) = (img.w, img.h);
    let n = w * h;
    let band_in = (r + 1) as u32;
    let band_out = r + 1;
    let dist = chebyshev_distance_inside(rough, w, h);
    let (labels, sizes) = super::components(rough, w, h);
    let mut comp_max = vec![0u32; sizes.len()];
    for (&l, &d) in labels.iter().zip(&dist) {
        if l != 0 {
            let slot = &mut comp_max[l as usize];
            if d > *slot {
                *slot = d;
            }
        }
    }
    // Seed HARD_FG per connected component: wide components keep their eroded core
    // (`dist > r + 1`), while narrow components whose eroded core would be empty seed their
    // deepest medial pixels (`dist == comp_max`) so the min-cut still trims their box-mean spill.
    let mut sure_fg = vec![false; n];
    let mut any_fg = false;
    for i in 0..n {
        let l = labels[i] as usize;
        if l == 0 {
            continue;
        }
        let max_d = comp_max[l];
        if if max_d > band_in { dist[i] > band_in } else { dist[i] == max_d } {
            sure_fg[i] = true;
            any_fg = true;
        }
    }
    if !any_fg {
        return rough.to_vec();
    }
    let near_fg = dilate_bool(rough, w, h, band_out);
    let mut fixed = vec![FREE; n];
    // Weak data preference towards `rough` scaled by `1 / r` so trimming an `r`-pixel box-mean
    // spill along a contrast edge stays much cheaper than cutting through smooth background,
    // while dropping an entire sharp interior cell stays more expensive than cutting at the edge.
    let data = 0.3 / (r.max(1) as f32);
    let mut cost_fg = vec![0.0f32; n];
    let mut cost_bg = vec![0.0f32; n];
    for i in 0..n {
        if sure_fg[i] {
            fixed[i] = HARD_FG;
        } else if !near_fg[i] {
            fixed[i] = HARD_BG;
        } else if rough[i] {
            cost_bg[i] = data;
        } else {
            cost_fg[i] = data;
        }
    }
    let cut = grid_cut_with(img, &cost_fg, &cost_bg, &fixed, |d2| EDGE_FLOOR + (-EDGE_BETA * d2).exp());
    if cut.len() == n && cut.iter().any(|v| *v) { cut } else { rough.to_vec() }
}

/// Softens the edges of a trimmed binary `region` within `canvas` using a narrow Gaussian blur.
fn soften_region(region: Region, canvas: Rect) -> Option<Region> {
    let pad = (3.0 * SOFTEN_SIGMA).ceil() as i32;
    let area = region.bbox.inflate(pad).intersect(&canvas);
    let (aw, ah) = (area.width() as usize, area.height() as usize);
    if aw == 0 || ah == 0 {
        return None;
    }
    let rw = region.bbox.width() as usize;
    let mut buf = vec![0.0f32; aw * ah];
    for y in region.bbox.y0..region.bbox.y1 {
        let sy = (y - region.bbox.y0) as usize;
        let dy = (y - area.y0) as usize;
        let dx0 = (region.bbox.x0 - area.x0) as usize;
        for (x, &v) in region.mask[sy * rw..(sy + 1) * rw].iter().enumerate() {
            buf[dy * aw + dx0 + x] = f32::from(v) / 255.0;
        }
    }
    let blurred = gaussian_blur(&buf, aw, ah, SOFTEN_SIGMA);
    let mask: Vec<u8> = blurred.into_iter().map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8).collect();
    super::trim_region(Region { bbox: area, mask })
}

/// Focus Area selection over `canvas` with independent optional `range` (`0.00..=7.50`) and
/// `noise` (`0.002..=0.100`). Omitting either computes its automatic value from the image; both
/// used values are returned even when nothing is selected. `soften_edge` adds a narrow soft
/// transition along the edge.
pub fn focus_area_auto(sampler: &dyn Sampler, canvas: Rect, range: Option<f32>, noise: Option<f32>, soften_edge: bool) -> FocusAreaResult {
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
    let bin: Vec<bool> = e.iter().map(|v| (v / denom).clamp(0.0, 1.0) >= t).collect();
    let rough = clean_mask(&bin, w, h, 0.05, 0.02);
    if !rough.iter().any(|v| *v) {
        return FocusAreaResult { region: None, range: used_range, noise: used_noise };
    }
    let snapped = snap_boundary(&img, &rough, energy_radius(w, h));
    let mask = clean_mask(&snapped, w, h, 0.05, 0.02);
    if !mask.iter().any(|v| *v) {
        return FocusAreaResult { region: None, range: used_range, noise: used_noise };
    }
    let mut out = vec![0u8; fw * fh];
    if step <= 1 {
        for (o, &m) in out.iter_mut().zip(&mask) {
            *o = if m { 255 } else { 0 };
        }
    } else {
        // Smooth the binary working mask (as 0.0/1.0) slightly, interpolate it bilinearly at each
        // full-resolution pixel centre and re-threshold at 0.5. Without the smoothing the nearest
        // working pixel always outweighs its neighbours at steps 2 and 3, reproducing `step`-pixel
        // blocks; with it the 0.5 contour cuts diagonal and curved edges smoothly below
        // working-pixel scale, while straight edges stay put and the output stays strictly binary.
        let field = gaussian_blur(&mask.iter().map(|&m| if m { 1.0f32 } else { 0.0 }).collect::<Vec<f32>>(), w, h, UPSAMPLE_SIGMA);
        let inv = 1.0 / step as f32;
        let fill = |yy: usize, row: &mut [u8]| {
            let fy = ((yy as f32 + 0.5) * inv - 0.5).clamp(0.0, (h - 1) as f32);
            let y0 = fy.floor() as usize;
            let y1 = (y0 + 1).min(h - 1);
            let ty = fy - y0 as f32;
            for (xx, px) in row.iter_mut().enumerate() {
                let fx = ((xx as f32 + 0.5) * inv - 0.5).clamp(0.0, (w - 1) as f32);
                let x0 = fx.floor() as usize;
                let x1 = (x0 + 1).min(w - 1);
                let tx = fx - x0 as f32;
                let m = |x: usize, y: usize| field[y * w + x];
                let top = m(x0, y0) * (1.0 - tx) + m(x1, y0) * tx;
                let bot = m(x0, y1) * (1.0 - tx) + m(x1, y1) * tx;
                let v = top * (1.0 - ty) + bot * ty;
                *px = if v >= 0.5 { 255 } else { 0 };
            }
        };
        #[cfg(not(target_arch = "wasm32"))]
        {
            use rayon::prelude::*;
            out.par_chunks_mut(fw).enumerate().for_each(|(y, o)| fill(y, o));
        }
        #[cfg(target_arch = "wasm32")]
        out.chunks_mut(fw).enumerate().for_each(|(y, o)| fill(y, o));
    }
    let region = super::trim_region(Region { bbox: canvas, mask: out });
    let region = if soften_edge { region.and_then(|r| soften_region(r, canvas)) } else { region };
    FocusAreaResult { region, range: used_range, noise: used_noise }
}

/// Focus Area selection over `canvas` with explicit `range` (`0.00..=7.50`) and `noise`
/// (`0.002..=0.100`).
pub fn focus_area(sampler: &dyn Sampler, canvas: Rect, range: f32, noise: f32, soften_edge: bool) -> Option<Region> {
    focus_area_auto(sampler, canvas, Some(range), Some(noise), soften_edge).region
}

//! Edge refinement ("Select and Mask" / Refine Edge) and colour decontamination.
//!
//! * Soft edges come from the **guided filter** (K. He, J. Sun and X. Tang, "Guided Image
//!   Filtering", ECCV 2010 / PAMI 2013): filtering the binary selection with the image as guide
//!   fits a local linear model `α ≈ aᵀI + b` in every window, so the mask takes on the image's
//!   soft transitions (hair, blur) inside a band of `radius` pixels around the selection edge.
//!   "Smart radius" adapts the band per pixel to the transition width observed in the image.
//! * Then, in Photoshop's order: Smooth, Feather (Gaussian, σ from [`FEATHER_SIGMAS`]), Contrast and
//!   Shift Edge (grey dilation / erosion).
//! * **Decontaminate colours** replaces fringe colours by the normalised-convolution average of
//!   nearby fully selected pixels, blended by `amount` and the fringe's transparency.
//!
//! Work is tiled: only tiles near the selection boundary are processed (in parallel on native
//! targets), so cost scales with the boundary length rather than the selection area.

use photocraft_color::PixelFormat;
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde::{Deserialize, Serialize};
use std::ops::Range;

use crate::segment::{RgbImage, Sampler};
use crate::selection::{Region, edt};

/// Largest feather (pixels) the refinement honours; larger values would build a Gaussian kernel
/// thousands of times wider than any image.
const MAX_FEATHER: f32 = 1000.0;

/// Select and Mask parameters (Photoshop's units).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RefineParams {
    /// Edge-detection band radius in pixels (0 = no edge detection).
    pub radius: f32,
    /// Adapt the band to the edge's observed softness.
    pub smart_radius: bool,
    /// 0–100.
    pub smooth: f32,
    /// Pixels.
    pub feather: f32,
    /// 0–100.
    pub contrast: f32,
    /// −100–100. A curve on the refined coverage, applied last: each pixel's odds (`a / (1 − a)`)
    /// are multiplied by `49^(shift / 100)`, so at −100% a half-covered pixel drops to 2% and at
    /// +100% it rises to 98%. Fully selected and unselected pixels never change, so Shift Edge
    /// moves only soft borders and a hard edge stays put (measured against the reference
    /// application: the fit holds within ±0.05 in log-odds at feathers of 2, 5 and 10 px).
    pub shift_edge: f32,
}

impl Default for RefineParams {
    fn default() -> Self {
        Self { radius: 0.0, smart_radius: false, smooth: 0.0, feather: 0.0, contrast: 0.0, shift_edge: 0.0 }
    }
}

/// Guided-filter regulariser (colour guide, samples in 0–1).
pub const EPS: f32 = 1e-4;
const TILE: i32 = 256;
/// Feather (px) → Gaussian σ (px), fitted so a straight 8-bit edge reproduces the reference
/// application's coverage at its measured feathers (#16715): the two pixels beside the edge,
/// and the width of the transition. σ between points is interpolated linearly.
const FEATHER_SIGMAS: [(f32, f32); 5] = [(0.0, 0.0), (0.5, 0.7), (1.0, 1.07), (2.0, 1.79), (4.0, 4.07)];

/// Largest guided-filter box radius (full-size pixels).
const MAX_GF_RADIUS: f32 = 64.0;

/// Smooth without any other refinement uses outline geometry to find straight edges and Gaussian coverage to round
/// nearby corners (#31856, see [`round_corners`]). This is the σ in pixels at 100%. The ramps give the coverage at
/// which a pixel is removed or kept, fitted to the corner rows measured at 25, 50 and 100%.
const CORNER_SIGMA: f32 = 12.8;
const CORNER_RAMPS: [(f32, f32, f32); 3] = [(25.0, 0.18, 0.31), (50.0, 0.285, 0.484), (100.0, 0.37, 0.5)];
/// The share of a line through a pixel that has to be selected for the pixel to lie on a straight edge or in a stripe:
/// under the first it does not, from the second on it does.
const STRAIGHT: (f32, f32) = (0.8, 0.95);
/// An outline is straight where a piece of it this long (px, end to end) is.
const STRAIGHT_RUN: f32 = 32.0;
/// How far the fitted band can exceed the width of one pixel projected onto its normal.
/// The small tolerance accounts for fitting a direction to a finite rasterized segment.
const BENT: (f32, f32) = (0.15, 0.2);
/// How far past each end of a straight piece the outline has to stay in its line (steps), or else leave it, as a corner does.
const BEYOND: usize = 16;
/// An outline that has left the line of a straight piece by this much (px) within [`BEYOND`] steps turns in a corner. A large
/// circle, which also has a flat run along its top, is still within it there.
const TURN: f32 = 4.0;
/// How far the mask has to go on on both sides of a straight edge (px), and the share of the edge where it has to: under
/// the first the edge belongs to a stripe or a gap, from the second on it does not.
const DEEP: usize = 28;
const DEEP_SHARE: (f32, f32) = (0.5, 0.75);
/// Smooth on its own leaves a hard mask alone this close to a soft pixel.
const NEAR_SOFT: usize = 26;
/// The corner path follows the nearest outline for up to this many four-neighbour steps.
const BESIDE: usize = 13;
/// Two ends of outlines this close along a side of the buffer (px) are the tip of one shape, whichever outlines they belong to,
/// as long as both outlines are long enough to be straight: a speck beside an edge is no other branch of a tip.
const TIP: isize = 4;
/// An outline can continue across a buffer side this many steps from its endpoint. The halo exceeds this reach plus
/// [`BESIDE`], so a tile boundary cannot supply continuation evidence to an output pixel.
const TO_BORDER: usize = 56;

impl RefineParams {
    /// Whether Smooth is the only refinement. With another one it was not measured and blurs the mask as before.
    fn smooth_only(&self) -> bool {
        self.smooth > 0.0 && !self.uses_image() && self.feather_sigma() == 0.0 && self.contrast == 0.0 && self.shift_edge == 0.0
    }
    /// The ends of the ramp in [`CORNER_RAMPS`] at this Smooth.
    fn corner_ramp(&self) -> (f32, f32) {
        let s = self.smooth.clamp(CORNER_RAMPS[0].0, CORNER_RAMPS[2].0);
        let i = if s < CORNER_RAMPS[1].0 { 1 } else { 2 };
        let ((s0, lo0, hi0), (s1, lo1, hi1)) = (CORNER_RAMPS[i - 1], CORNER_RAMPS[i]);
        let t = (s - s0) / (s1 - s0);
        (lo0 + (lo1 - lo0) * t, hi0 + (hi1 - hi0) * t)
    }
    fn gf_radius_at(&self, proxy_scale: u32) -> usize {
        let cap = (MAX_GF_RADIUS / proxy_scale.max(1) as f32).max(1.0);
        if self.radius.is_nan() || self.radius <= 0.0 {
            return 1;
        }
        let r = if self.radius.is_finite() { self.radius } else { cap };
        r.ceil().clamp(1.0, cap) as usize
    }
    /// Whether Smooth is large enough to change the mask.
    fn smooths(&self) -> bool {
        self.smooth_sigma() >= 0.3
    }
    fn smooth_sigma(&self) -> f32 {
        self.smooth.clamp(0.0, 100.0) / 100.0 * 4.0
    }
    /// The σ of [`round_corners`].
    fn corner_sigma(&self) -> f32 {
        self.smooth.clamp(0.0, 100.0) / 100.0 * CORNER_SIGMA
    }
    /// Pixels Smooth reads around an output pixel.
    fn smooth_halo(&self) -> f32 {
        if !self.smooths() {
            0.0
        } else if self.smooth_only() {
            // The outline beside the pixel, the piece of it that has to be straight, and what lies on both sides of that.
            (3.0 * CORNER_SIGMA).max(STRAIGHT_RUN + (BESIDE + DEEP + 2) as f32)
        } else {
            3.0 * self.smooth_sigma()
        }
    }
    fn feather_sigma(&self) -> f32 {
        // The same bound the Select and Mask command applies; `clamp` would pass a NaN through.
        let f = if self.feather.is_nan() { 0.0 } else { self.feather.clamp(0.0, MAX_FEATHER) };
        let (last_f, last_sigma) = FEATHER_SIGMAS[FEATHER_SIGMAS.len() - 1];
        if f >= last_f {
            // Not measured past the table: keep the previous half-feather growth, continuing from the last point.
            return last_sigma + (f - last_f) / 2.0;
        }
        let i = FEATHER_SIGMAS.partition_point(|&(x, _)| x <= f);
        let ((f0, s0), (f1, s1)) = (FEATHER_SIGMAS[i - 1], FEATHER_SIGMAS[i]);
        s0 + (s1 - s0) * (f - f0) / (f1 - f0)
    }
    /// The factor Shift Edge multiplies each pixel's odds by: `49^(shift / 100)`, 1 at 0%.
    fn shift_odds(&self) -> f32 {
        let s = self.shift_edge.clamp(-100.0, 100.0) / 100.0;
        if s.is_finite() { 49f32.powf(s) } else { 1.0 }
    }
    fn uses_image(&self) -> bool {
        self.radius > 0.0
    }
    /// Pixels read around an output pixel.
    pub fn halo(&self) -> i32 {
        self.halo_for(1)
    }
    /// Pixels read around an output pixel when refining on a `proxy_scale`-reduced document.
    pub fn halo_for(&self, proxy_scale: u32) -> i32 {
        let edge = if self.uses_image() {
            let g = self.gf_radius_at(proxy_scale) as i32;
            (self.radius.ceil() as i32).max(2 * g + if self.smart_radius { g + 1 } else { 0 })
        } else {
            0
        };
        edge.saturating_add(self.smooth_halo().ceil() as i32).saturating_add((3.0 * self.feather_sigma()).ceil() as i32).saturating_add(2)
    }
    /// How far the refined mask can extend beyond the original.
    pub fn spread(&self) -> i32 {
        let smooth = if !self.smooths() {
            0.0
        } else if self.smooth_only() {
            self.corner_sigma()
        } else {
            self.smooth_sigma()
        };
        (if self.uses_image() { self.radius.ceil() as i32 } else { 0 })
            .saturating_add((3.0 * smooth).ceil() as i32)
            .saturating_add((3.0 * self.feather_sigma()).ceil() as i32)
            .saturating_add(1)
    }
}

/// Box mean with radius `r` (window clipped to the image, divided by the pixel count).
pub fn box_mean(src: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    let mut tmp = vec![0.0f32; w * h];
    let mut pre = vec![0.0f64; w.max(h) + 1];
    for y in 0..h {
        let row = &src[y * w..(y + 1) * w];
        for x in 0..w {
            pre[x + 1] = pre[x] + row[x] as f64;
        }
        for x in 0..w {
            let (lo, hi) = (x.saturating_sub(r), (x + r + 1).min(w));
            tmp[y * w + x] = ((pre[hi] - pre[lo]) / (hi - lo) as f64) as f32;
        }
    }
    let mut out = vec![0.0f32; w * h];
    let mut col = vec![0.0f64; (h + 1) * w];
    for y in 0..h {
        for x in 0..w {
            col[(y + 1) * w + x] = col[y * w + x] + tmp[y * w + x] as f64;
        }
    }
    for y in 0..h {
        let (lo, hi) = (y.saturating_sub(r), (y + r + 1).min(h));
        let n = (hi - lo) as f64;
        for x in 0..w {
            out[y * w + x] = ((col[hi * w + x] - col[lo * w + x]) / n) as f32;
        }
    }
    out
}

/// Guided filter with a grayscale guide.
pub fn guided_filter_gray(guide: &[f32], p: &[f32], w: usize, h: usize, r: usize, eps: f32) -> Vec<f32> {
    let mi = box_mean(guide, w, h, r);
    let mp = box_mean(p, w, h, r);
    let ip: Vec<f32> = guide.iter().zip(p).map(|(a, b)| a * b).collect();
    let ii: Vec<f32> = guide.iter().map(|a| a * a).collect();
    let mip = box_mean(&ip, w, h, r);
    let mii = box_mean(&ii, w, h, r);
    let mut a = vec![0.0f32; w * h];
    let mut b = vec![0.0f32; w * h];
    for i in 0..w * h {
        let var = mii[i] - mi[i] * mi[i];
        let cov = mip[i] - mi[i] * mp[i];
        a[i] = cov / (var + eps);
        b[i] = mp[i] - a[i] * mi[i];
    }
    let ma = box_mean(&a, w, h, r);
    let mb = box_mean(&b, w, h, r);
    (0..w * h).map(|i| ma[i] * guide[i] + mb[i]).collect()
}

/// Guided filter with a colour guide (He et al., Eq. 19–21: `a_k = (Σ_k + εU)⁻¹ cov_k(I, p)`).
pub fn guided_filter_color(guide: &RgbImage, p: &[f32], r: usize, eps: f32) -> Vec<f32> {
    let (w, h) = (guide.w, guide.h);
    let n = w * h;
    let ch = |c: usize| -> Vec<f32> { guide.px.iter().map(|q| q[c]).collect() };
    let chans = [ch(0), ch(1), ch(2)];
    let m: Vec<Vec<f32>> = chans.iter().map(|c| box_mean(c, w, h, r)).collect();
    let mp = box_mean(p, w, h, r);
    let mip: Vec<Vec<f32>> = chans.iter().map(|c| box_mean(&c.iter().zip(p).map(|(a, b)| a * b).collect::<Vec<_>>(), w, h, r)).collect();
    let pairs = [(0, 0), (0, 1), (0, 2), (1, 1), (1, 2), (2, 2)];
    let mii: Vec<Vec<f32>> = pairs.iter().map(|&(a, b)| box_mean(&chans[a].iter().zip(&chans[b]).map(|(x, y)| x * y).collect::<Vec<_>>(), w, h, r)).collect();
    let mut av = [vec![0.0f32; n], vec![0.0f32; n], vec![0.0f32; n]];
    let mut bv = vec![0.0f32; n];
    for i in 0..n {
        let mu = [m[0][i] as f64, m[1][i] as f64, m[2][i] as f64];
        let s = |k: usize, a: usize, b: usize| mii[k][i] as f64 - mu[a] * mu[b];
        let e = eps as f64;
        let (rr, rg, rb, gg, gb, bb) = (s(0, 0, 0) + e, s(1, 0, 1), s(2, 0, 2), s(3, 1, 1) + e, s(4, 1, 2), s(5, 2, 2) + e);
        let cov = [mip[0][i] as f64 - mu[0] * mp[i] as f64, mip[1][i] as f64 - mu[1] * mp[i] as f64, mip[2][i] as f64 - mu[2] * mp[i] as f64];
        // Inverse of the symmetric 3×3 matrix.
        let i00 = gg * bb - gb * gb;
        let i01 = gb * rb - rg * bb;
        let i02 = rg * gb - gg * rb;
        let i11 = rr * bb - rb * rb;
        let i12 = rb * rg - rr * gb;
        let i22 = rr * gg - rg * rg;
        let det = rr * i00 + rg * i01 + rb * i02;
        let (a0, a1, a2) = if det.abs() < 1e-30 {
            (0.0, 0.0, 0.0)
        } else {
            (
                (i00 * cov[0] + i01 * cov[1] + i02 * cov[2]) / det,
                (i01 * cov[0] + i11 * cov[1] + i12 * cov[2]) / det,
                (i02 * cov[0] + i12 * cov[1] + i22 * cov[2]) / det,
            )
        };
        av[0][i] = a0 as f32;
        av[1][i] = a1 as f32;
        av[2][i] = a2 as f32;
        bv[i] = (mp[i] as f64 - a0 * mu[0] - a1 * mu[1] - a2 * mu[2]) as f32;
    }
    let ma: Vec<Vec<f32>> = av.iter().map(|a| box_mean(a, w, h, r)).collect();
    let mb = box_mean(&bv, w, h, r);
    (0..n).map(|i| ma[0][i] * chans[0][i] + ma[1][i] * chans[1][i] + ma[2][i] * chans[2][i] + mb[i]).collect()
}

/// Separable Gaussian blur (edge-clamped).
pub fn gaussian_blur(src: &[f32], w: usize, h: usize, sigma: f32) -> Vec<f32> {
    if sigma < 0.1 {
        return src.to_vec();
    }
    gaussian_window(src, w, h, sigma, (0..w, 0..h))
}

/// Only columns in the output need a horizontal convolution. For the vertical pass those
/// columns are needed above and below the output too, up to the kernel's radius.
fn gaussian_window(src: &[f32], w: usize, h: usize, sigma: f32, (cols, rows): (Range<usize>, Range<usize>)) -> Vec<f32> {
    if cols.is_empty() || rows.is_empty() {
        return Vec::new();
    }
    let width = cols.len();
    let mut out = Vec::with_capacity(width * rows.len());
    if sigma < 0.1 {
        for y in rows {
            out.extend_from_slice(&src[y * w + cols.start..y * w + cols.end]);
        }
        return out;
    }
    let r = (sigma * 3.0).ceil() as i64;
    let k: Vec<f32> = (-r..=r).map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp()).collect();
    let s: f32 = k.iter().sum();
    let k: Vec<f32> = k.iter().map(|v| v / s).collect();
    let radius = k.len() / 2;
    let first = rows.start.saturating_sub(radius);
    let last = rows.end.saturating_add(radius).min(h);
    let mut tmp = vec![0.0; width * (last - first)];
    let mut padded = vec![0.0; w + 2 * radius];
    for (src, dst) in src[first * w..last * w].chunks_exact(w).zip(tmp.chunks_exact_mut(width)) {
        padded[..radius].fill(src[0]);
        padded[radius..radius + w].copy_from_slice(src);
        padded[radius + w..].fill(src[w - 1]);
        for (tap, &weight) in k.iter().enumerate() {
            add_weighted_row(dst, &padded[tap + cols.start..tap + cols.end], weight);
        }
    }
    out.resize(width * rows.len(), 0.0);
    for (y, dst) in rows.zip(out.chunks_exact_mut(width)) {
        for (tap, &weight) in k.iter().enumerate() {
            let yy = (y + tap).saturating_sub(radius).min(h - 1) - first;
            add_weighted_row(dst, &tmp[yy * width..(yy + 1) * width], weight);
        }
    }
    out
}

/// Adjacent pixels have independent accumulators. Visiting a whole row per tap lets the
/// compiler vectorize both passes while keeping each pixel's sum in kernel order.
fn add_weighted_row(dst: &mut [f32], src: &[f32], weight: f32) {
    for (out, &sample) in dst.iter_mut().zip(src) {
        *out += sample * weight;
    }
}

/// Grey dilation (`grow`) or erosion with the octagonal element of `r` alternating
/// 3×3 square/cross steps. Masks without NaNs or negative zero use O(w*h*log(r+1))
/// work; those values retain the original comparison order. Invalid sizes return an empty buffer.
pub fn morph(src: &[f32], w: usize, h: usize, r: usize, grow: bool) -> Vec<f32> {
    morphology::morph(src, w, h, r, grow)
}

mod brush;
mod morphology;

pub use brush::{EdgeBrush, EdgeStroke, MAX_SWEPT_AREA, SIZE_RANGE as BRUSH_SIZE_RANGE, brush_surface, painted_tiles, stroke_area, swept_area};

/// Running max (or min) over a window of radius `r` (edge-clipped), van Herk / Gil–Werman:
/// three comparisons per sample whatever the radius.
fn running_extreme(src: &[f32], out: &mut [f32], r: usize, max: bool, g: &mut Vec<f32>, hb: &mut Vec<f32>) {
    let n = src.len();
    let k = 2 * r + 1;
    let f = |a: f32, b: f32| if max { a.max(b) } else { a.min(b) };
    let pad = if max { f32::NEG_INFINITY } else { f32::INFINITY };
    let m = (n + 2 * r).div_ceil(k) * k;
    g.clear();
    g.resize(m, pad);
    hb.clear();
    hb.resize(m, pad);
    let p = |j: usize| if j >= r && j < r + n { src[j - r] } else { pad };
    for j in 0..m {
        g[j] = if j % k == 0 { p(j) } else { f(g[j - 1], p(j)) };
    }
    for j in (0..m).rev() {
        hb[j] = if j % k == k - 1 || j == m - 1 { p(j) } else { f(hb[j + 1], p(j)) };
    }
    for (i, o) in out.iter_mut().enumerate() {
        *o = f(hb[i], g[i + 2 * r]);
    }
}

/// Running max (or min) over a square window of radius `r` (edge-clipped), separable.
fn max_square(src: &[f32], w: usize, h: usize, r: usize, max: bool) -> Vec<f32> {
    let (mut g, mut hb) = (Vec::new(), Vec::new());
    let mut tmp = vec![0.0f32; w * h];
    for y in 0..h {
        running_extreme(&src[y * w..(y + 1) * w], &mut tmp[y * w..(y + 1) * w], r.min(w.saturating_sub(1)), max, &mut g, &mut hb);
    }
    let mut out = vec![0.0f32; w * h];
    let (mut col, mut res) = (vec![0.0f32; h], vec![0.0f32; h]);
    for x in 0..w {
        for y in 0..h {
            col[y] = tmp[y * w + x];
        }
        running_extreme(&col, &mut res, r.min(h.saturating_sub(1)), max, &mut g, &mut hb);
        for y in 0..h {
            out[y * w + x] = res[y];
        }
    }
    out
}

/// Per-pixel transition width (pixels) of the guide's luminance: local range / local max
/// gradient over a window of radius `r` (a sharp step gives ~2, a ramp of width L gives ~L).
pub fn edge_width(img: &RgbImage, r: usize) -> Vec<f32> {
    let (w, h) = (img.w, img.h);
    let y: Vec<f32> = img.px.iter().map(|p| 0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2]).collect();
    let mut g = vec![0.0f32; w * h];
    for yy in 0..h {
        for xx in 0..w {
            let at = |x: usize, y2: usize| y[y2 * w + x];
            let gx = (at((xx + 1).min(w - 1), yy) - at(xx.saturating_sub(1), yy)) / 2.0;
            let gy = (at(xx, (yy + 1).min(h - 1)) - at(xx, yy.saturating_sub(1))) / 2.0;
            g[yy * w + xx] = (gx * gx + gy * gy).sqrt();
        }
    }
    let gm = max_square(&g, w, h, r, true);
    let hi = max_square(&y, w, h, r, true);
    let lo = max_square(&y, w, h, r, false);
    (0..w * h).map(|i| (hi[i] - lo[i]) / gm[i].max(1e-4)).collect()
}

/// How far `v` is on the way from the first to the second value of `ends`.
fn between((from, to): (f32, f32), v: f32) -> f32 {
    ((v - from) / (to - from)).clamp(0.0, 1.0)
}

/// Smooth on its own (#31856): rounds the corners of the mask `m` in `smoothed`, which holds `m` blurred and steepened, and
/// makes its straight edges hard again. Corners that point outwards lose coverage and inner ones gain it in the same way.
/// `smoothed` stays near soft pixels and where the outline supplies no straight segment. A shallow arc can still qualify
/// if it rasterizes to a straight segment at this scale.
fn round_corners(m: &[f32], smoothed: &mut [f32], w: usize, h: usize, p: &RefineParams) {
    let soft: Vec<f32> = m.iter().map(|v| f32::from(*v > 0.0 && *v < 1.0)).collect();
    let soft = max_square(&soft, w, h, NEAR_SOFT, true);
    if soft.iter().all(|v| *v > 0.0) {
        return;
    }
    let Some(edges) = beside_straight_edges(m, w, h) else { return };
    let sigma = p.corner_sigma();
    let blurred = gaussian_blur(m, w, h, sigma);
    let ramp = p.corner_ramp();
    let lines = Lines::new(sigma);
    for (i, out) in smoothed.iter_mut().enumerate() {
        let edge = edges[i];
        let rounded = edge.straight * (1.0 - soft[i]);
        if rounded <= 0.0 {
            continue;
        }
        let selected = m[i] >= 0.5;
        // Two branches returning to the same side can form an apex there.
        let borders = edge.border_ends[0] ^ edge.border_ends[1];
        // The coverage of the pixel's own side.
        let mut stays = between(ramp, if selected { blurred[i] } else { 1.0 - blurred[i] });
        if stays < 1.0 {
            stays = stays.max(between(STRAIGHT, lines.longest(m, w, h, i, selected, borders)));
        }
        if stays < 1.0 && borders != 0 {
            stays = stays.max(between(ramp, lines.own_side_at_border(m, w, h, i, selected, borders)));
        }
        if edge.outline.is_none() {
            // Tied outlines can keep a shared pixel sharp, but cannot round it away from either side.
            stays = stays.max(if selected { *out } else { 1.0 - *out });
        }
        let value = if selected { stays } else { 1.0 - stays };
        *out += (value - *out) * rounded;
    }
}

/// What the outline of a mask is at a pixel on it or, away from it, where it is nearest.
#[derive(Clone, Copy, Default)]
struct Edge {
    /// 1 on a straight edge, 0 on a curve, a jagged edge or a thin or small shape.
    straight: f32,
    /// The nearby buffer sides reached at each end of the outline.
    border_ends: [u8; 2],
    /// Which outline is nearest, or None when different outlines are equally close, unless they end at a common side of the
    /// buffer (see [`Edge::join`]). Outlines that a diagonal contact cuts apart around one pixel count as one (see [`Shapes`]).
    outline: Option<usize>,
}

impl Edge {
    /// The buffer sides the nearby ends of the outline reach.
    fn reached(&self) -> u8 {
        self.border_ends[0] | self.border_ends[1]
    }
    fn join(&mut self, other: Edge) {
        self.straight = self.straight.max(other.straight);
        if self.outline.is_some() && self.outline == other.outline {
            self.border_ends[0] |= other.border_ends[0];
            self.border_ends[1] |= other.border_ends[1];
        } else if self.reached() & other.reached() != 0 {
            // Two outlines that end at the same side of the buffer are the two branches of one apex there. A block can cut the
            // outline between them in two, and its identity must not decide what the pixel between them is.
            self.border_ends = [self.reached(), other.reached()];
            self.outline = self.outline.min(other.outline);
        } else {
            self.outline = None;
            self.border_ends = [0; 2];
        }
    }
}

/// Which outlines of a mask are one, and which of them are long enough to be straight.
struct Shapes {
    /// The first outline each outline is one with, by the order the outlines are walked in.
    first: Vec<usize>,
    /// The steps of each outline together with those it is one with, by the first of them.
    steps: Vec<usize>,
    /// Where the long outlines end at the sides of the buffer.
    ends: Ends,
}

impl Shapes {
    /// A first walk over the outlines of `m`. Where an outline stops at a diagonal contact, it goes on around the same pixel
    /// with another. They are the two branches of one apex there, as they are when nothing cuts them in two, and whether a
    /// block of the canvas cuts the outline further away does not change that.
    fn new(m: &[f32], w: usize, h: usize) -> Self {
        let (mut first, mut own_steps): (Vec<usize>, Vec<usize>) = (Vec::new(), Vec::new());
        let (mut resumes, mut saddles, mut open) = (std::collections::HashMap::new(), Vec::new(), Vec::new());
        walk_outlines(m, w, h, |outline| {
            let id = first.len();
            first.push(id);
            own_steps.push(outline.steps.len());
            if outline.resumes {
                resumes.insert((outline.steps[0].selected, outline.steps[0].direction), id);
            }
            if let Some(next) = outline.saddle {
                saddles.push((id, next));
            }
            if let Some(ends) = outline.ends(w, h) {
                open.push((id, ends));
            }
        });
        let find = |first: &mut Vec<usize>, mut id: usize| {
            while first[id] != id {
                first[id] = first[first[id]];
                id = first[id];
            }
            id
        };
        for (id, next) in saddles {
            if let Some(&other) = resumes.get(&(next.selected, next.direction)) {
                let (a, b) = (find(&mut first, id), find(&mut first, other));
                first[a.max(b)] = a.min(b);
            }
        }
        let mut steps = vec![0; first.len()];
        for (id, own) in own_steps.into_iter().enumerate() {
            let root = find(&mut first, id);
            first[id] = root;
            steps[root] += own;
        }
        let mut shapes = Self { first, steps, ends: Ends::new(w, h) };
        let long: Vec<_> = open.into_iter().filter(|(id, _)| shapes.long(*id)).collect();
        for (_, ends) in long {
            for (corner, sides) in ends {
                shapes.ends.add(corner, sides);
            }
        }
        shapes
    }
    /// The first outline that outline `id` is one with.
    fn of(&self, id: usize) -> usize {
        self.first[id]
    }
    /// Whether the outlines that outline `id` is one with can be straight: they have enough steps for a straight piece.
    fn long(&self, id: usize) -> bool {
        self.steps[self.first[id]] >= STRAIGHT_RUN as usize
    }
}

/// The [`Edge`] of every pixel of the hard mask `m` up to [`BESIDE`] pixels from its outline, each from the outline it is
/// nearest to: a small shape next to a straight edge so keeps its own.
fn beside_straight_edges(m: &[f32], w: usize, h: usize) -> Option<Vec<Edge>> {
    let shapes = Shapes::new(m, w, h);
    let mut edges = vec![Edge::default(); w * h];
    let mut ring = vec![usize::MAX; w * h];
    let mut last = Vec::new();
    let mut id = 0;
    walk_outlines(m, w, h, |outline| {
        let straight = outline.straightness(m, w, h);
        let long = shapes.long(id);
        let [(first_border, first_tip), (last_border, last_tip)] = match outline.ends(w, h) {
            Some(ends) if long => ends.map(|(corner, sides)| (sides, shapes.ends.tip_at(corner, sides))),
            _ => [(0, false); 2],
        };
        let shape = shapes.of(id);
        for (k, step) in outline.steps.iter().enumerate() {
            let straight = straight.get(k).copied().unwrap_or(0.0);
            let (near_first, near_last) = (k < TO_BORDER, outline.steps.len() - 1 - k < TO_BORDER);
            let mut border_ends = [if near_first { first_border } else { 0 }, if near_last { last_border } else { 0 }];
            // The other branch of a tip ends right beside this end, so the outline cannot go on past the side there.
            if near_first && first_tip {
                border_ends[1] |= first_border;
            }
            if near_last && last_tip {
                border_ends[0] |= last_border;
            }
            let edge = Edge { straight, border_ends, outline: Some(shape) };
            for side in [step.selected, step.other(w)] {
                if ring[side] == 0 {
                    edges[side].join(edge);
                } else {
                    edges[side] = edge;
                    ring[side] = 0;
                    last.push(side);
                }
            }
        }
        id += 1;
    });
    if edges.iter().all(|edge| edge.straight <= 0.0) {
        return None;
    }
    // Propagate from the nearest transitions, staying on the same side of the mask. A shared
    // pixel carries the tie forward, so neither outline can lend border evidence to the other.
    for distance in 1..=BESIDE {
        let mut next = Vec::new();
        for &i in &last {
            let (x, y, edge) = (i % w, i / w, edges[i]);
            let neighbors = [(x > 0, i.wrapping_sub(1)), (x + 1 < w, i + 1), (y > 0, i.wrapping_sub(w)), (y + 1 < h, i + w)];
            for (inside, j) in neighbors {
                if !inside || (m[i] >= 0.5) != (m[j] >= 0.5) {
                    continue;
                }
                if ring[j] == usize::MAX {
                    ring[j] = distance;
                    edges[j] = edge;
                    next.push(j);
                } else if ring[j] == distance {
                    edges[j].join(edge);
                }
            }
        }
        if next.is_empty() {
            break;
        }
        last = next;
    }
    Some(edges)
}

/// The buffer sides beyond a sample (left, right, top, bottom).
fn outside(x: isize, y: isize, w: usize, h: usize) -> u8 {
    u8::from(x < 0) | (u8::from(x >= w as isize) << 1) | (u8::from(y < 0) << 2) | (u8::from(y >= h as isize) << 3)
}

/// One step of an outline: the side of a selected pixel towards one that is not, walked with the selected one on the right.
#[derive(Clone, Copy)]
struct Step {
    selected: usize,
    /// 0 to the right along the top side, 1 down the right side, 2 to the left along the bottom side, 3 up the left side.
    direction: u8,
}

impl Step {
    fn delta(self) -> (isize, isize) {
        [(1, 0), (0, 1), (-1, 0), (0, -1)][usize::from(self.direction)]
    }
    /// The pixel on the left, which is not selected.
    fn other(self, w: usize) -> usize {
        match self.direction {
            0 => self.selected - w,
            1 => self.selected + 1,
            2 => self.selected + w,
            _ => self.selected - 1,
        }
    }
    /// The pixel corner the step starts at.
    fn start(self, w: usize) -> (isize, isize) {
        let (x, y) = ((self.selected % w) as isize, (self.selected / w) as isize);
        [(x, y), (x + 1, y), (x + 1, y + 1), (x, y + 1)][usize::from(self.direction)]
    }
}

/// The pixel corners on each side of the buffer (left, right, top, bottom) where an outline that can be straight ends. A
/// shorter one, such as a speck, is no other branch of a tip.
struct Ends([Vec<bool>; 4]);

impl Ends {
    fn new(w: usize, h: usize) -> Self {
        Self([vec![false; h + 1], vec![false; h + 1], vec![false; w + 1], vec![false; w + 1]])
    }
    /// The index of the side and the place of the pixel corner `(x, y)` along it.
    fn place((x, y): (isize, isize), side: u8) -> Option<(usize, usize)> {
        let along = match side {
            0b0001 | 0b0010 => y,
            0b0100 | 0b1000 => x,
            _ => return None,
        };
        Some((side.trailing_zeros() as usize, usize::try_from(along).ok()?))
    }
    fn add(&mut self, corner: (isize, isize), side: u8) {
        if let Some(end) = Self::place(corner, side).and_then(|(side, along)| self.0[side].get_mut(along)) {
            *end = true;
        }
    }
    /// Whether an outline ends at the pixel corner `(x, y)` on the buffer `side` and another one within [`TIP`] pixels along it.
    fn tip_at(&self, corner: (isize, isize), side: u8) -> bool {
        let Some((index, at)) = Self::place(corner, side) else { return false };
        let ends = |along: Option<usize>| along.and_then(|along| self.0[index].get(along)).copied().unwrap_or(false);
        (1..=TIP as usize).any(|d| ends(at.checked_add(d)) || ends(at.checked_sub(d)))
    }
}

/// A connected outline of the hard mask, split at diagonal contacts and at the buffer border.
struct Outline {
    steps: Vec<Step>,
    closed: bool,
    /// Where the outline stops at a diagonal contact, the step that goes on around the same pixel. It starts another outline.
    saddle: Option<Step>,
    /// Whether the outline starts where another one stopped at a diagonal contact.
    resumes: bool,
}

/// The outlines of the hard mask `m`. The border of the buffer is none: the mask goes on there.
fn walk_outlines(m: &[f32], w: usize, h: usize, mut visit: impl FnMut(&Outline)) {
    let on = |x: isize, y: isize| {
        let inside = (0..w as isize).contains(&x) && (0..h as isize).contains(&y);
        inside.then(|| m[y as usize * w + x as usize] >= 0.5)
    };
    let is_step = |i: usize, direction: u8| {
        let (x, y) = ((i % w) as isize, (i / w) as isize);
        let (dx, dy) = [(0, -1), (1, 0), (0, 1), (-1, 0)][usize::from(direction)];
        on(x, y) == Some(true) && on(x + dx, y + dy) == Some(false)
    };
    // Stop at a saddle where two boundaries touch diagonally. This separates them for both
    // mask polarities, so tracing a hole cannot connect outlines that tracing a shape separates.
    // The step that goes on around the same pixel where `after` stops at a saddle.
    let turn = |step: Step| Step { direction: (step.direction + 1) % 4, ..step };
    let after = |step: Step| {
        let ((x, y), (dx, dy)) = (((step.selected % w) as isize, (step.selected / w) as isize), step.delta());
        let ahead = on(x + dx, y + dy)?;
        // The pixel ahead on the left, one to the left of the walking direction.
        let (lx, ly) = (x + dx + dy, y + dy - dx);
        let ahead_left = on(lx, ly) == Some(true);
        if !ahead {
            return (!ahead_left).then_some(turn(step));
        }
        let at = |x: isize, y: isize| y as usize * w + x as usize;
        Some(if ahead_left {
            Step { selected: at(lx, ly), direction: (step.direction + 3) % 4 }
        } else {
            Step { selected: at(x + dx, y + dy), direction: step.direction }
        })
    };
    let mut walked = vec![0u8; w * h];
    let mut outline = Outline { steps: Vec::new(), closed: false, saddle: None, resumes: false };
    let mut walk = |first: Step, resumes: bool| {
        outline.steps.clear();
        outline.resumes = resumes;
        outline.closed = false;
        outline.saddle = None;
        let mut step = Some(first);
        while let Some(at) = step {
            let bit = 1u8 << at.direction;
            if walked[at.selected] & bit != 0 {
                outline.closed = true;
                break;
            }
            walked[at.selected] |= bit;
            outline.steps.push(at);
            step = after(at);
            if step.is_none() {
                // At a saddle the pixel ahead is not selected and the one ahead on the left is.
                let ((x, y), (dx, dy)) = (((at.selected % w) as isize, (at.selected / w) as isize), at.delta());
                outline.saddle = (on(x + dx, y + dy) == Some(false) && on(x + dx + dy, y + dy - dx) == Some(true)).then(|| turn(at));
            }
        }
        if !outline.steps.is_empty() {
            visit(&outline);
        }
    };
    // Start open outlines at a buffer side or a saddle before walking closed outlines.
    let mut remaining = Vec::new();
    for i in 0..w * h {
        for direction in 0..4 {
            if !is_step(i, direction) {
                continue;
            }
            let step = Step { selected: i, direction };
            let ((x, y), (dx, dy)) = (((i % w) as isize, (i / w) as isize), step.delta());
            let behind = on(x - dx, y - dy);
            let behind_left = on(x - dx + dy, y - dy - dx);
            let resumes = behind == Some(false) && behind_left == Some(true);
            if behind.is_none() || resumes {
                walk(step, resumes);
            } else {
                remaining.push(step);
            }
        }
    }
    for step in remaining {
        walk(step, false);
    }
}

impl Outline {
    /// The pixel corners at the two ends of an open outline and the buffer sides they lie on.
    fn ends(&self, w: usize, h: usize) -> Option<[((isize, isize), u8); 2]> {
        if self.closed {
            return None;
        }
        let border = |(x, y): (isize, isize)| outside(x - 1, y - 1, w, h) | outside(x, y, w, h);
        let first = self.steps[0].start(w);
        let last = self.steps[self.steps.len() - 1];
        let ((end_x, end_y), (dx, dy)) = (last.start(w), last.delta());
        let end = (end_x + dx, end_y + dy);
        Some([first, end].map(|corner| (corner, border(corner))))
    }

    /// How straight the outline is at each step: the best of the pieces of [`STRAIGHT_RUN`] length the step is in, for those
    /// that stay in their line for [`BEYOND`] steps on both sides, or end there, or turn away in a corner.
    fn straightness(&self, m: &[f32], w: usize, h: usize) -> Vec<f32> {
        let n = self.steps.len();
        if n < STRAIGHT_RUN as usize {
            return Vec::new();
        }
        let mut straight = vec![0.0f32; n];
        let (mut piece, mut beyond) = (Vec::new(), Vec::new());
        for first in 0..n {
            let Some(len) = self.piece(first, &mut piece) else { continue };
            let bend = bend(&piece);
            let mut score = 1.0 - bend.excess_beyond(BENT);
            for tail in [false, true] {
                if score > 0.0 {
                    score = score.min(self.goes_on(first, len, tail, &bend, &piece, &mut beyond));
                }
            }
            if score > 0.0 {
                score *= between(DEEP_SHARE, self.deep_share(first, len, bend.along, m, w, h));
            }
            if score > 0.0 {
                for k in first..first + len {
                    straight[k % n] = straight[k % n].max(score);
                }
            }
        }
        straight
    }

    /// The pixel corners of the piece of [`STRAIGHT_RUN`] length from step `first` on, and its number of steps. None where the
    /// outline ends before, or goes back, as it does around noise, teeth and corners.
    fn piece(&self, first: usize, corners: &mut Vec<(f32, f32)>) -> Option<usize> {
        corners.clear();
        let (mut x, mut y, mut seen) = (0isize, 0isize, 0u8);
        corners.push((0.0, 0.0));
        for k in 0..self.steps.len() {
            let step = match self.steps.get(first + k) {
                Some(step) => step,
                None if self.closed => &self.steps[first + k - self.steps.len()],
                None => return None,
            };
            seen |= 1 << step.direction;
            if seen & 0b0101 == 0b0101 || seen & 0b1010 == 0b1010 {
                return None;
            }
            let (dx, dy) = step.delta();
            (x, y) = (x + dx, y + dy);
            corners.push((x as f32, y as f32));
            if (x * x + y * y) as f32 >= STRAIGHT_RUN * STRAIGHT_RUN {
                return Some(k + 1);
            }
        }
        None
    }

    /// How far the outline stays in the line of the piece of `len` steps from `first` on, beyond its start (`tail` false) or its
    /// end, for [`BEYOND`] steps: 1 where it does, where it ends, or where it turns away in a corner, 0 where it bends away
    /// gradually, as the top of a large circle does. `corners` are those of the piece.
    fn goes_on(&self, first: usize, len: usize, tail: bool, line: &Bend, corners: &[(f32, f32)], beyond: &mut Vec<(f32, f32)>) -> f32 {
        let n = self.steps.len();
        // A closed outline must not run into itself from both sides.
        let reach = if self.closed { BEYOND.min((n - len) / 2) } else { BEYOND };
        beyond.clear();
        let (mut x, mut y) = if tail { corners[len] } else { corners[0] };
        for k in 0..reach {
            let at = if tail { (first + len + k) as isize } else { first as isize - 1 - k as isize };
            let at = if self.closed { at.rem_euclid(n as isize) } else { at };
            let Some(step) = usize::try_from(at).ok().and_then(|at| self.steps.get(at)) else { break };
            let (dx, dy) = step.delta();
            (x, y) = if tail { (x + dx as f32, y + dy as f32) } else { (x - dx as f32, y - dy as f32) };
            beyond.push((x, y));
        }
        if beyond.is_empty() {
            return 1.0;
        }
        let side = |(x, y): (f32, f32)| y * line.along.0 - x * line.along.1;
        let left = beyond.iter().map(|c| (line.band.0 - side(*c)).max(side(*c) - line.band.1)).fold(0.0, f32::max);
        if left >= TURN {
            return 1.0;
        }
        let mut all = corners.to_vec();
        all.extend_from_slice(beyond);
        1.0 - bend(&all).excess_beyond(BENT)
    }

    /// The share of the piece of `len` steps from `first` on whose two sides go on for [`DEEP`] pixels, straight away from its
    /// direction `along`. The border of the buffer ends nothing.
    fn deep_share(&self, first: usize, len: usize, along: (f32, f32), m: &[f32], w: usize, h: usize) -> f32 {
        // To the right of the walking direction, where the selected side is.
        let normal = (-along.1, along.0);
        let goes_on = |step: Step, sign: f32| {
            let (x, y) = step.start(w);
            let (dx, dy) = step.delta();
            let middle = (x as f32 + dx as f32 / 2.0, y as f32 + dy as f32 / 2.0);
            // The first pixels may still belong to a step of the edge.
            (2..=DEEP).all(|t| {
                let at = |v: f32, n: f32| (v + sign * n * t as f32).floor();
                let (x, y) = (at(middle.0, normal.0), at(middle.1, normal.1));
                let inside = x >= 0.0 && y >= 0.0 && x < w as f32 && y < h as f32;
                !inside || (m[y as usize * w + x as usize] >= 0.5) == (sign > 0.0)
            })
        };
        let (mut asked, mut deep) = (0u32, 0u32);
        for k in (first..first + len).step_by(3) {
            let step = self.steps[k % self.steps.len()];
            asked += 1;
            deep += u32::from(goes_on(step, 1.0) && goes_on(step, -1.0));
        }
        deep as f32 / asked as f32
    }
}

/// How a piece of outline lies around its line.
struct Bend {
    /// The width of the band its corners take up.
    width: f32,
    /// The direction of the line, one pixel long, from the first corner to the last.
    along: (f32, f32),
    /// Where the corners lie across the line: the lowest and the highest of `y * along.0 - x * along.1`.
    band: (f32, f32),
}

impl Bend {
    /// How far the band is wider than one pixel projected across the line, as a share from 0 to 1 of the span of `ends`.
    fn excess_beyond(&self, ends: (f32, f32)) -> f32 {
        between(ends, self.width - (self.along.0.abs() + self.along.1.abs()))
    }
}

/// The corners on the convex hull of `corners`, in order around it.
fn hull(corners: &[(f32, f32)]) -> Vec<(f32, f32)> {
    let mut sorted = corners.to_vec();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    sorted.dedup();
    if sorted.len() < 3 {
        return sorted;
    }
    let turn = |o: (f32, f32), a: (f32, f32), b: (f32, f32)| (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0);
    let mut hull: Vec<(f32, f32)> = Vec::with_capacity(sorted.len() + 1);
    // The lower half from left to right, then the upper half back.
    let half = |corner: (f32, f32), least: usize, hull: &mut Vec<(f32, f32)>| {
        while hull.len() >= least && turn(hull[hull.len() - 2], hull[hull.len() - 1], corner) <= 0.0 {
            hull.pop();
        }
        hull.push(corner);
    };
    for corner in &sorted {
        half(*corner, 2, &mut hull);
    }
    let lower = hull.len() + 1;
    for corner in sorted.iter().rev().skip(1) {
        half(*corner, lower, &mut hull);
    }
    hull.pop();
    hull
}

/// The line that fits `corners` best, and the band around it. The direction is the one in which the band is the narrowest next
/// to the width of a pixel: the least squares line, or the direction of a side of the hull of the corners. A straight edge
/// with few steps in a piece has its corners unevenly spread, and the least squares line then leaves its direction.
fn bend(corners: &[(f32, f32)]) -> Bend {
    let n = corners.len() as f32;
    let sum = corners.iter().fold((0.0, 0.0), |sum, c| (sum.0 + c.0, sum.1 + c.1));
    let mean = (sum.0 / n, sum.1 / n);
    let (mut xx, mut xy, mut yy) = (0.0f32, 0.0f32, 0.0f32);
    for (x, y) in corners.iter().map(|c| (c.0 - mean.0, c.1 - mean.1)) {
        (xx, xy, yy) = (xx + x * x, xy + x * y, yy + y * y);
    }
    let (first, last) = (corners[0], corners[corners.len() - 1]);
    let across =
        |(sin, cos): (f32, f32)| corners.iter().map(|(x, y)| y * cos - x * sin).fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), v| (lo.min(v), hi.max(v)));
    let bend = |(sin, cos): (f32, f32)| {
        let sign = if (last.0 - first.0) * cos + (last.1 - first.1) * sin < 0.0 { -1.0 } else { 1.0 };
        let (lo, hi) = across((sin, cos));
        Bend { width: hi - lo, along: (cos * sign, sin * sign), band: if sign > 0.0 { (lo, hi) } else { (-hi, -lo) } }
    };
    let excess = |bend: &Bend| bend.width - (bend.along.0.abs() + bend.along.1.abs());
    let mut best = bend((0.5 * (2.0 * xy).atan2(xx - yy)).sin_cos());
    let hull = hull(corners);
    for (i, a) in hull.iter().enumerate() {
        let b = hull[(i + 1) % hull.len()];
        let length = (b.0 - a.0).hypot(b.1 - a.1);
        if length > 0.0 {
            let candidate = bend(((b.1 - a.1) / length, (b.0 - a.0) / length));
            if excess(&candidate) < excess(&best) {
                best = candidate;
            }
        }
    }
    best
}

/// Lines through a pixel in eight directions, weighted like a Gaussian from the pixel outwards.
struct Lines {
    /// The steps of each direction, nearest first: both ends of a step have the same weight.
    steps: Vec<Vec<(isize, isize, f32)>>,
    centre: f32,
    /// The Gaussian by the distance from the pixel, in one direction; both directions add up to 1.
    weights: Vec<f32>,
}

impl Lines {
    fn new(sigma: f32) -> Self {
        let reach = (3.0 * sigma).ceil() as i32;
        let weight = |i: i32| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp();
        let total: f32 = (-reach..=reach).map(weight).sum();
        // Look along at most one straight outline segment. A short side can have strong
        // directional support even when the larger corner blur reaches past both its ends.
        let line_reach = reach.min((STRAIGHT_RUN / 2.0) as i32);
        let line_total: f32 = (-line_reach..=line_reach).map(weight).sum();
        let steps = (0..8)
            .map(|d| {
                let (sin, cos) = (std::f32::consts::PI * d as f32 / 8.0).sin_cos();
                (1..=line_reach).map(|i| ((i as f32 * cos).round() as isize, (i as f32 * sin).round() as isize, weight(i) / line_total)).collect()
            })
            .collect();
        Self { steps, centre: 1.0 / line_total, weights: (0..=reach).map(|i| weight(i) / total).collect() }
    }

    /// The blurred share of pixel `i`'s own side where the blur reaches over the border of the hard mask `m`, else 0. The
    /// outline continues only across the sides it actually reaches. Across those sides, reflect the opposite coverage.
    fn own_side_at_border(&self, m: &[f32], w: usize, h: usize, i: usize, selected: bool, borders: u8) -> f32 {
        let (x, y) = ((i % w) as isize, (i / w) as isize);
        let reach = self.weights.len() as isize - 1;
        let window_borders = outside(x - reach, y - reach, w, h) | outside(x + reach, y + reach, w, h);
        if window_borders & borders == 0 {
            return 0.0;
        }
        let own = |x: isize, y: isize| (m[y as usize * w + x as usize] >= 0.5) == selected;
        let mut share = 0.0;
        let mut total = 0.0;
        for dy in -reach..=reach {
            let mut row = 0.0;
            let mut weight = 0.0;
            for dx in -reach..=reach {
                let beyond = outside(x + dx, y + dy, w, h);
                let opposite = outside(x - dx, y - dy, w, h);
                // Near a canvas corner, omit pairs that would require guessing across an
                // unrelated side, or pairs with neither sample in the canvas.
                if (beyond | opposite) & !borders != 0 || beyond != 0 && opposite != 0 {
                    continue;
                }
                let wx = self.weights[dx.unsigned_abs()];
                weight += wx;
                let sample_is_own = if beyond == 0 { own(x + dx, y + dy) } else { !own(x - dx, y - dy) };
                if sample_is_own {
                    row += wx;
                }
            }
            let wy = self.weights[dy.unsigned_abs()];
            share += row * wy;
            total += weight * wy;
        }
        share / total
    }

    /// The largest share of a line through pixel `i` of the hard mask `m` that lies on the pixel's own side, up to the
    /// share that makes a straight edge. Samples beyond a side the outline reaches can support the line.
    fn longest(&self, m: &[f32], w: usize, h: usize, i: usize, selected: bool, borders: u8) -> f32 {
        let (x, y) = ((i % w) as isize, (i / w) as isize);
        let own = |dx: isize, dy: isize| {
            if outside(x + dx, y + dy, w, h) & !borders != 0 {
                return false;
            }
            let (x, y) = ((x + dx).clamp(0, w as isize - 1), (y + dy).clamp(0, h as isize - 1));
            (m[y as usize * w + x as usize] >= 0.5) == selected
        };
        let mut longest = 0.0f32;
        for steps in &self.steps {
            let share: f32 = steps.iter().map(|(dx, dy, weight)| weight * f32::from(u8::from(own(*dx, *dy)) + u8::from(own(-dx, -dy)))).sum();
            longest = longest.max(share + self.centre);
            if longest >= STRAIGHT.1 {
                break;
            }
        }
        longest
    }
}

/// Refines a soft mask buffer `m` (`w × h`) with `img` as guide (required when `radius > 0`).
pub fn refine_buffer(img: Option<&RgbImage>, m: &[f32], w: usize, h: usize, p: &RefineParams) -> Vec<f32> {
    refine_buffer_with(img, m, w, h, (p, 1), None, (0..w, 0..h))
}

/// The Refine Edge Brush over one buffer: signed coverage (`w × h`, see [`EdgeBrush`]) and the
/// box radius of its colour estimate.
#[derive(Clone, Copy)]
struct BrushBuf<'a> {
    v: &'a [f32],
    window: usize,
}

fn refine_buffer_with(
    img: Option<&RgbImage>,
    m: &[f32],
    w: usize,
    h: usize,
    (p, proxy_scale): (&RefineParams, u32),
    brush: Option<BrushBuf>,
    output: (Range<usize>, Range<usize>),
) -> Vec<f32> {
    let mut a = m.to_vec();
    if let (true, Some(img)) = (p.uses_image(), img) {
        let bin: Vec<bool> = m.iter().map(|v| *v >= 0.5).collect();
        let mut boundary = vec![false; w * h];
        let mut any = false;
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let v = bin[i];
                let diff = (x > 0 && bin[i - 1] != v) || (x + 1 < w && bin[i + 1] != v) || (y > 0 && bin[i - w] != v) || (y + 1 < h && bin[i + w] != v);
                boundary[i] = diff;
                any |= diff;
            }
        }
        if any {
            let dist = edt(&boundary, w, h);
            let r = p.gf_radius_at(proxy_scale);
            let q = guided_filter_color(img, m, r, EPS);
            let widths = p.smart_radius.then(|| edge_width(img, r));
            for i in 0..w * h {
                let reff = match &widths {
                    Some(wd) => wd[i].clamp(1.5, p.radius.max(1.5)),
                    None => p.radius,
                };
                let mut wgt = (reff + 1.0 - dist[i]).clamp(0.0, 1.0);
                // Restored by the brush: the original edge.
                if let Some(b) = brush.and_then(|b| b.v.get(i)).filter(|b| **b < 0.0) {
                    wgt *= 1.0 + b;
                }
                if wgt > 0.0 {
                    a[i] = m[i] + (q[i].clamp(0.0, 1.0) - m[i]) * wgt;
                }
            }
        }
    }
    // Added by the brush: coverage estimated from the image.
    if let (Some(b), Some(img)) = (brush.filter(|b| b.v.iter().any(|v| *v > 0.0)), img) {
        let est = brush::estimate(img, m, b.v, w, h, b.window);
        for ((ai, ei), bi) in a.iter_mut().zip(&est).zip(b.v) {
            if *bi > 0.0 {
                *ai += (ei - *ai) * bi;
            }
        }
    }
    let ss = p.smooth_sigma();
    if p.smooths() {
        let hard = p.smooth_only().then(|| a.clone());
        a = gaussian_blur(&a, w, h, ss);
        let gain = 1.0 + ss;
        for v in &mut a {
            *v = ((*v - 0.5) * gain + 0.5).clamp(0.0, 1.0);
        }
        if let Some(hard) = hard {
            round_corners(&hard, &mut a, w, h, p);
        }
    }
    a = gaussian_window(&a, w, h, p.feather_sigma(), output);
    let contrast_only = p.radius == 0.0 && !p.smart_radius && p.smooth == 0.0 && p.feather == 0.0 && p.shift_edge == 0.0;
    if contrast_only && p.contrast > 0.0 && p.contrast < 100.0 {
        // The measured 50% curve with all other refinements off raises the coverage odds to the fifth power (#16716).
        // Between the endpoints, increase that power monotonically, with the same peak
        // slope as the maximum. An overflow in the inverse odds maps to zero coverage.
        let strength = p.contrast / 100.0;
        let power = (1.0 + 4.0 * strength / (1.0 - strength)).min(100.0);
        for v in &mut a {
            let coverage = v.clamp(0.0, 1.0);
            *v = if coverage > 0.0 && coverage < 1.0 { 1.0 / (1.0 + ((1.0 - coverage) / coverage).powf(power)) } else { coverage };
        }
    } else if p.contrast > 0.0 {
        // Keep the existing response when combined with other refinements and at the maximum.
        let gain = 1.0 / (1.0 - 0.99 * p.contrast.clamp(0.0, 100.0) / 100.0);
        for v in &mut a {
            *v = ((*v - 0.5) * gain + 0.5).clamp(0.0, 1.0);
        }
    }
    let k = p.shift_odds();
    if (k - 1.0).abs() >= 1.0e-6 {
        for v in &mut a {
            *v = shift_coverage(*v, k);
        }
    }
    a
}

/// Shift Edge on one coverage value: its odds times `k`. 0 and 1 stay exact.
fn shift_coverage(v: f32, k: f32) -> f32 {
    let v = v.clamp(0.0, 1.0);
    if v <= 0.0 || v >= 1.0 {
        return v;
    }
    let shifted = k * v / (k * v + (1.0 - v));
    if shifted.is_finite() { shifted.clamp(0.0, 1.0) } else { v }
}

/// Bounds reachable by refinement and brush additions, clipped to the canvas.
pub fn refine_area(content: Rect, canvas: Rect, p: &RefineParams, brush: Option<&EdgeBrush>) -> Rect {
    let content = content.intersect(&canvas);
    if content.is_empty() {
        return Rect::EMPTY;
    }
    content.inflate(p.spread()).union(&brush.map_or(Rect::EMPTY, EdgeBrush::added_bounds)).intersect(&canvas)
}

/// Refines a selection mask. `mask(r)` returns coverage over `r` (row-major); `content` bounds
/// its non-zero pixels; the result is clipped to `canvas`. `sampler` supplies the guide image
/// (only read when `radius > 0`). Returns `None` when nothing remains selected.
#[cfg(test)]
pub fn refine_mask(sampler: &dyn Sampler, mask: &(dyn Fn(Rect) -> Vec<f32> + Sync), content: Rect, canvas: Rect, p: &RefineParams) -> Option<Region> {
    refine_mask_with(sampler, mask, content, canvas, p, None)
}

/// [`refine_mask`] with the Refine Edge Brush: where `brush` adds, coverage comes from the image
/// (the area can reach beyond the edge-detection band); where it restores, the original edge
/// stays. The sampler is read wherever the brush adds, whatever the radius.
#[cfg(test)]
pub fn refine_mask_brushed(
    sampler: &dyn Sampler,
    mask: &(dyn Fn(Rect) -> Vec<f32> + Sync),
    content: Rect,
    canvas: Rect,
    p: &RefineParams,
    brush: Option<&EdgeBrush>,
) -> Option<Region> {
    refine_mask_with(sampler, mask, content, canvas, p, brush)
}

/// Internal helper for dense refinement test oracles.
#[cfg(test)]
fn refine_mask_with(
    sampler: &dyn Sampler,
    mask: &(dyn Fn(Rect) -> Vec<f32> + Sync),
    content: Rect,
    canvas: Rect,
    p: &RefineParams,
    brush: Option<&EdgeBrush>,
) -> Option<Region> {
    let bbox = refine_area(content, canvas, p, brush);
    if bbox.is_empty() {
        return None;
    }
    let halo = p.halo().saturating_add(brush.map_or(0, |b| i32::try_from(b.window() * 4).unwrap_or(i32::MAX)));
    let mut tiles = Vec::new();
    let mut y = bbox.y0;
    while y < bbox.y1 {
        let mut x = bbox.x0;
        while x < bbox.x1 {
            tiles.push(Rect::new(x, y, (x + TILE).min(bbox.x1), (y + TILE).min(bbox.y1)));
            x += TILE;
        }
        y += TILE;
    }
    let run = |t: &Rect| -> (Rect, Vec<u8>) {
        let r = t.inflate(halo).intersect(&canvas);
        let m = mask(r);
        let (rw, rh) = (r.width() as usize, r.height() as usize);
        let first = m.first().copied().unwrap_or(0.0);
        let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        let (cx, cy, cw, ch) = ((t.x0 - r.x0) as usize, (t.y0 - r.y0) as usize, t.width() as usize, t.height() as usize);
        let core = |buf: &[f32]| -> Vec<u8> {
            let mut out = Vec::with_capacity(cw * ch);
            for yy in 0..ch {
                out.extend(buf[(cy + yy) * rw + cx..(cy + yy) * rw + cx + cw].iter().map(|v| q(*v)));
            }
            out
        };
        let painted = brush.filter(|b| !b.bounds().intersect(&r).is_empty()).map(|b| b.read(r));
        let adds = painted.as_ref().is_some_and(|v| v.iter().any(|v| *v > 0.0));
        if !adds && (first == 0.0 || first == 1.0) && m.iter().all(|v| *v == first) {
            return (*t, vec![q(first); cw * ch]);
        }
        let img = (p.uses_image() || adds).then(|| sampler.rgb(r));
        let bb = match (&painted, brush) {
            (Some(v), Some(b)) => Some(BrushBuf { v, window: b.window() }),
            _ => None,
        };
        let out = refine_buffer_with(img.as_ref(), &m, rw, rh, (p, 1), bb, (0..rw, 0..rh));
        (*t, core(&out))
    };
    #[cfg(not(target_arch = "wasm32"))]
    let results: Vec<(Rect, Vec<u8>)> = {
        use rayon::prelude::*;
        tiles.par_iter().map(run).collect()
    };
    #[cfg(target_arch = "wasm32")]
    let results: Vec<(Rect, Vec<u8>)> = tiles.iter().map(run).collect();
    let bw = bbox.width() as usize;
    let mut out = vec![0u8; bw * bbox.height() as usize];
    for (t, data) in results {
        let cw = t.width() as usize;
        for (yy, row) in data.chunks_exact(cw).enumerate() {
            let o = ((t.y0 - bbox.y0) as usize + yy) * bw + (t.x0 - bbox.x0) as usize;
            out[o..o + cw].copy_from_slice(row);
        }
    }
    crate::segment::trim_region(Region { bbox, mask: out })
}

/// Refines sparse coverage without materializing its bounding rectangle.
/// Missing input tiles use the mask's default; output is zero outside the canvas.
pub fn refine_surface(
    sampler: &dyn Sampler,
    mask: &Surface,
    canvas: Rect,
    p: &RefineParams,
    brush: Option<&EdgeBrush>,
) -> Result<Option<Surface>, photocraft_raster::AllocationError> {
    refine_surface_proxy_with_interrupt(sampler, mask, canvas, p, 1, brush, &photocraft_raster::Interrupt::NONE)
}

/// Refines sparse coverage on a `proxy_scale`-reduced document, keeping the 64 px guided-filter
/// cap in full-size pixels (#34851).
pub fn refine_surface_proxy(
    sampler: &dyn Sampler,
    mask: &Surface,
    canvas: Rect,
    p: &RefineParams,
    proxy_scale: u32,
    brush: Option<&EdgeBrush>,
) -> Result<Option<Surface>, photocraft_raster::AllocationError> {
    refine_surface_proxy_with_interrupt(sampler, mask, canvas, p, proxy_scale, brush, &photocraft_raster::Interrupt::NONE)
}

/// Interruptible refinement. Cancellation discards the partial result and returns `Ok(None)`.
/// Callers distinguish cancellation from an empty mask through `interrupt.cancelled()`.
pub fn refine_surface_with_interrupt(
    sampler: &dyn Sampler,
    mask: &Surface,
    canvas: Rect,
    p: &RefineParams,
    brush: Option<&EdgeBrush>,
    interrupt: &photocraft_raster::Interrupt<'_>,
) -> Result<Option<Surface>, photocraft_raster::AllocationError> {
    refine_surface_proxy_with_interrupt(sampler, mask, canvas, p, 1, brush, interrupt)
}

/// Interruptible refinement on a `proxy_scale`-reduced document, keeping the 64 px guided-filter
/// cap in full-size pixels (#34851).
pub fn refine_surface_proxy_with_interrupt(
    sampler: &dyn Sampler,
    mask: &Surface,
    canvas: Rect,
    p: &RefineParams,
    proxy_scale: u32,
    brush: Option<&EdgeBrush>,
    interrupt: &photocraft_raster::Interrupt<'_>,
) -> Result<Option<Surface>, photocraft_raster::AllocationError> {
    if interrupt.cancelled() {
        return Ok(None);
    }
    use std::collections::{BTreeSet, HashMap};
    use std::sync::Arc;
    let default = mask.default_pixel().first().copied().unwrap_or(0.0);
    let content = if default > 0.0 { canvas } else { mask.content_bounds().intersect(&canvas) };
    let bbox = refine_area(content, canvas, p, brush);
    if bbox.is_empty() {
        return Ok(None);
    }
    let halo = p.halo_for(proxy_scale).saturating_add(brush.map_or(0, |b| (b.window() as i32).saturating_mul(4)));
    // Preserve the dense implementation's block origin, including non-aligned selections.
    let mut blocks = BTreeSet::new();
    let mut include = |area: Rect| -> Result<(), photocraft_raster::AllocationError> {
        let area = area.intersect(&bbox);
        if area.is_empty() {
            return Ok(());
        }
        let x0 = (i64::from(area.x0) - i64::from(bbox.x0)) / i64::from(TILE);
        let y0 = (i64::from(area.y0) - i64::from(bbox.y0)) / i64::from(TILE);
        let x1 = (i64::from(area.x1) - 1 - i64::from(bbox.x0)) / i64::from(TILE);
        let y1 = (i64::from(area.y1) - 1 - i64::from(bbox.y0)) / i64::from(TILE);
        for y in y0..=y1 {
            for x in x0..=x1 {
                if interrupt.cancelled() {
                    return Ok(());
                }
                blocks.insert((y, x));
                if blocks.len() > 1_048_576 {
                    return Err(photocraft_raster::AllocationError::NotEnoughMemory { bytes: blocks.len().saturating_mul(64) });
                }
            }
        }
        Ok(())
    };
    if default > 0.0 {
        include(bbox)?;
    } else {
        for (tc, _) in mask.tiles() {
            if interrupt.cancelled() {
                return Ok(None);
            }
            include(tc.rect().inflate(p.spread()))?;
        }
    }
    if let Some(b) = brush {
        for tc in b.tile_coords() {
            if interrupt.cancelled() {
                return Ok(None);
            }
            include(tc.rect().inflate(p.spread()))?;
        }
    }
    if interrupt.cancelled() {
        return Ok(None);
    }
    let mut uniform: HashMap<usize, Option<f32>> = HashMap::new();
    let mut output = Surface::new(PixelFormat::GRAY8);
    let solid = output.solid_tile(&[1.0]);
    // Only mixed blocks need expensive filtering. Keep their concurrency and aggregate
    // scratch estimate bounded; uniform interiors still take the cheap serial path.
    struct Work {
        core: Rect,
        input: Rect,
        painted: Option<Vec<f32>>,
    }
    let run = |work: &Work| {
        let (t, r) = (work.core, work.input);
        if interrupt.cancelled() {
            return (t, Vec::new());
        }
        let m = crate::selection::mask_from_surface(Some(mask), r);
        let (rw, rh) = (r.width() as usize, r.height() as usize);
        let adds = work.painted.as_ref().is_some_and(|v| v.iter().any(|v| *v > 0.0));
        // An allocated tile can be mixed while this block's clipped halo is constant.
        // Preserve the dense path's local check before sampling the guide image.
        let first = m.first().copied().unwrap_or(0.0);
        if !adds && (first == 0.0 || first == 1.0) && m.iter().all(|v| *v == first) {
            return (t, vec![(first * 255.0).round() as u8; t.width() as usize * t.height() as usize]);
        }
        let img = (p.uses_image() || adds).then(|| sampler.rgb(r));
        let bb = match (&work.painted, brush) {
            (Some(v), Some(b)) => Some(BrushBuf { v, window: b.window() }),
            _ => None,
        };
        let cols = (t.x0 - r.x0) as usize..(t.x1 - r.x0) as usize;
        let rows = (t.y0 - r.y0) as usize..(t.y1 - r.y0) as usize;
        let refined = refine_buffer_with(img.as_ref(), &m, rw, rh, (p, proxy_scale), bb, (cols, rows));
        let data = refined.into_iter().map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8).collect();
        (t, data)
    };
    let flush = |pending: &mut Vec<Work>, output: &mut Surface| -> Result<(), photocraft_raster::AllocationError> {
        if interrupt.cancelled() {
            pending.clear();
            return Ok(());
        }
        #[cfg(not(target_arch = "wasm32"))]
        let results: Vec<_> = {
            use rayon::prelude::*;
            pending.par_iter().map(&run).collect()
        };
        #[cfg(target_arch = "wasm32")]
        let results: Vec<_> = pending.iter().map(&run).collect();
        if interrupt.cancelled() {
            pending.clear();
            return Ok(());
        }
        for (t, data) in results {
            if data.iter().any(|v| *v != 0) {
                output.try_write_interleaved(t, &data)?;
                for tc in t.tiles() {
                    if output.tile(tc).is_some_and(|tile| tile.bytes().iter().all(|v| *v == 255)) {
                        output.put_tiles([(tc, solid.clone())]);
                    }
                }
            }
        }
        pending.clear();
        Ok(())
    };
    let mut pending = Vec::new();
    let mut pending_bytes = 0usize;
    const MAX_SCRATCH_BYTES: usize = 512 * 1024 * 1024;
    // A larger queue lets Rayon balance cheap and expensive diagonal blocks.
    // The scratch budget still limits how many blocks can enter a batch.
    const MAX_FILTER_BATCH: usize = 24;
    for (by, bx) in blocks {
        if interrupt.cancelled() {
            return Ok(None);
        }
        let x = (i64::from(bbox.x0) + bx * i64::from(TILE)) as i32;
        let y = (i64::from(bbox.y0) + by * i64::from(TILE)) as i32;
        let t = Rect::new(x, y, x.saturating_add(TILE).min(bbox.x1), y.saturating_add(TILE).min(bbox.y1));
        let r = t.inflate(halo).intersect(&canvas);
        let scratch_pixels = (r.width() as usize).checked_mul(r.height() as usize).ok_or(photocraft_raster::AllocationError::SizeOverflow)?;
        let scratch_bytes = scratch_pixels.checked_mul(256).ok_or(photocraft_raster::AllocationError::SizeOverflow)?;
        let painted = brush
            .filter(|b| b.has_tile_in(r))
            .map(|b| {
                if scratch_bytes > MAX_SCRATCH_BYTES {
                    return Err(photocraft_raster::AllocationError::NotEnoughMemory { bytes: scratch_bytes });
                }
                Ok(b.read(r))
            })
            .transpose()?;
        let adds = painted.as_ref().is_some_and(|v| v.iter().any(|v| *v > 0.0));
        let mut constant = None;
        let mut all_uniform = true;
        for tc in r.tiles() {
            let value = if let Some(tile) = mask.tile(tc) {
                let key = Arc::as_ptr(tile) as usize;
                *uniform.entry(key).or_insert_with(|| {
                    let first = mask.sample_channel(tc.rect().x0, tc.rect().y0, 0);
                    let fmt = mask.format();
                    let bytes = fmt.bytes_per_pixel();
                    let binding = tile.bytes();
                    let first_pixel = binding.get(..bytes)?;
                    binding.chunks_exact(bytes).all(|p| p == first_pixel).then_some(first)
                })
            } else {
                Some(default)
            };
            let Some(value) = value else {
                all_uniform = false;
                break;
            };
            if constant.is_some_and(|v| v != value) {
                all_uniform = false;
                break;
            }
            constant = Some(value);
        }
        if !adds && all_uniform && matches!(constant, Some(0.0)) {
            continue;
        }
        if !adds && all_uniform && matches!(constant, Some(1.0)) {
            let tc = photocraft_geom::TileCoord::containing(t.x0, t.y0);
            if tc.rect() == t {
                output.put_tiles([(tc, solid.clone())]);
                continue;
            }
            output.fill_rect(t, &[1.0]);
        } else {
            if scratch_bytes > MAX_SCRATCH_BYTES {
                return Err(photocraft_raster::AllocationError::NotEnoughMemory { bytes: scratch_bytes });
            }
            if !pending.is_empty() && (pending.len() >= MAX_FILTER_BATCH || pending_bytes.saturating_add(scratch_bytes) > MAX_SCRATCH_BYTES) {
                flush(&mut pending, &mut output)?;
                pending_bytes = 0;
            }
            pending_bytes = pending_bytes.saturating_add(scratch_bytes);
            pending.push(Work { core: t, input: r, painted });
            continue;
        }
        // Canonical tiles can straddle two legacy blocks. Share them as soon as complete,
        // keeping solid interiors compact even when the processing origin is unaligned.
        for tc in t.tiles() {
            if output.tile(tc).is_some_and(|tile| tile.bytes().iter().all(|v| *v == 255)) {
                output.put_tiles([(tc, solid.clone())]);
            }
        }
    }
    flush(&mut pending, &mut output)?;
    if interrupt.cancelled() {
        return Ok(None);
    }
    Ok((output.tile_count() > 0).then_some(output))
}

/// A mask reader over a [`Region`] (zero outside its box).
#[cfg(test)]
pub fn region_reader(reg: &Region) -> impl Fn(Rect) -> Vec<f32> + Sync + '_ {
    move |r: Rect| {
        let mut v = Vec::with_capacity(r.width() as usize * r.height() as usize);
        for y in r.y0..r.y1 {
            for x in r.x0..r.x1 {
                v.push(reg.at(x, y));
            }
        }
        v
    }
}

/// A mask reader over a selection surface (channel 0).
#[cfg(test)]
pub fn surface_reader(s: &Surface) -> impl Fn(Rect) -> Vec<f32> + Sync + '_ {
    move |r: Rect| crate::selection::mask_from_surface(Some(s), r)
}

/// GRAY8 surface (default 0) holding a region's coverage (a selection or a layer mask).
pub fn region_surface(reg: &Region) -> Surface {
    let mut s = Surface::from_interleaved(PixelFormat::GRAY8, reg.bbox, &reg.mask);
    s.prune();
    s
}

/// Partitions an area into fixed-size tile rectangles.
#[cfg(test)]
fn tiles_of(area: Rect) -> Vec<Rect> {
    let mut tiles = Vec::new();
    let mut y = area.y0;
    while y < area.y1 {
        let mut x = area.x0;
        while x < area.x1 {
            tiles.push(Rect::new(x, y, (x + TILE).min(area.x1), (y + TILE).min(area.y1)));
            x += TILE;
        }
        y += TILE;
    }
    tiles
}

/// Maps a function over tile rectangles in parallel on native targets.
#[cfg(test)]
fn par_tiles<T: Send>(tiles: &[Rect], f: impl Fn(&Rect) -> Option<T> + Sync + Send) -> Vec<T> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        use rayon::prelude::*;
        tiles.par_iter().filter_map(f).collect()
    }
    #[cfg(target_arch = "wasm32")]
    {
        tiles.iter().filter_map(f).collect()
    }
}

/// Decontaminates colours in the soft fringe of `alpha`: each fringe pixel moves towards the
/// average colour of nearby fully selected pixels (normalised convolution with a box of radius
/// `max(radius, 3)`, widened ×4 where no such pixel is near), by `amount`% scaled by its
/// transparency. Works in the surface's own colour channels (any model / depth).
#[cfg(test)]
pub fn decontaminate(src: &Surface, alpha: &Region, radius: f32, amount: f32) -> Surface {
    let fmt = src.format();
    let n = fmt.channels();
    let nc = n - fmt.alpha as usize;
    let rad = radius.max(3.0).ceil() as usize;
    let halo = (rad * 4) as i32;
    let amount = amount.clamp(0.0, 100.0) / 100.0;
    let soft = |a: f32| a > 0.02 && a < 0.98;
    let results = par_tiles(&tiles_of(alpha.bbox), |t| {
        if !(t.y0..t.y1).any(|y| (t.x0..t.x1).any(|x| soft(alpha.at(x, y)))) {
            return None;
        }
        let r = t.inflate(halo);
        let (rw, rh) = (r.width() as usize, r.height() as usize);
        let mut px = Vec::new();
        src.read_region_into(r, &mut px);
        let al: Vec<f32> = (r.y0..r.y1).flat_map(|y| (r.x0..r.x1).map(move |x| alpha.at(x, y))).collect();
        let wts: Vec<f32> = (0..rw * rh).map(|i| if al[i] >= 0.98 { if fmt.alpha { px[i * n + n - 1] } else { 1.0 } } else { 0.0 }).collect();
        let den = box_mean(&wts, rw, rh, rad);
        let den2 = box_mean(&wts, rw, rh, rad * 4);
        let mut nums = Vec::with_capacity(nc);
        for c in 0..nc {
            let v: Vec<f32> = (0..rw * rh).map(|i| wts[i] * px[i * n + c]).collect();
            nums.push((box_mean(&v, rw, rh, rad), box_mean(&v, rw, rh, rad * 4)));
        }
        let (cx, cy, cw, ch) = ((t.x0 - r.x0) as usize, (t.y0 - r.y0) as usize, t.width() as usize, t.height() as usize);
        let mut out = Vec::with_capacity(cw * ch * n);
        for yy in 0..ch {
            for xx in 0..cw {
                let i = (cy + yy) * rw + cx + xx;
                let a = al[i];
                let k = if soft(a) { amount * ((1.0 - a) * 4.0).clamp(0.0, 1.0) } else { 0.0 };
                for c in 0..n {
                    let v = px[i * n + c];
                    if c >= nc || k == 0.0 {
                        out.push(v);
                        continue;
                    }
                    let f = if den[i] > 1e-4 {
                        nums[c].0[i] / den[i]
                    } else if den2[i] > 1e-4 {
                        nums[c].1[i] / den2[i]
                    } else {
                        v
                    };
                    out.push(v + (f - v) * k);
                }
            }
        }
        Some((*t, out))
    });
    let mut out = src.clone();
    for (t, data) in results {
        out.write_region(t, &data);
    }
    out
}

/// Decontaminates sparse GRAY8 alpha, processing one fringe tile at a time.
pub fn decontaminate_surface(src: &Surface, alpha: &Surface, radius: f32, amount: f32) -> Surface {
    let fmt = src.format();
    let n = fmt.channels();
    let nc = n - fmt.alpha as usize;
    let rad = radius.max(3.0).ceil() as usize;
    let halo = (rad * 4) as i32;
    let amount = amount.clamp(0.0, 100.0) / 100.0;
    let soft = |a: f32| a > 0.02 && a < 0.98;
    let run = |t: &Rect| {
        if !(t.y0..t.y1).any(|y| (t.x0..t.x1).any(|x| soft(alpha.sample_channel(x, y, 0)))) {
            return None;
        }
        let r = t.inflate(halo);
        let (rw, rh) = (r.width() as usize, r.height() as usize);
        let mut px = Vec::new();
        src.read_region_into(r, &mut px);
        let al: Vec<f32> = (r.y0..r.y1).flat_map(|y| (r.x0..r.x1).map(move |x| alpha.sample_channel(x, y, 0))).collect();
        let wts: Vec<f32> = (0..rw * rh).map(|i| if al[i] >= 0.98 { if fmt.alpha { px[i * n + n - 1] } else { 1.0 } } else { 0.0 }).collect();
        let den = box_mean(&wts, rw, rh, rad);
        let den2 = box_mean(&wts, rw, rh, rad * 4);
        let mut nums = Vec::with_capacity(nc);
        for c in 0..nc {
            let v: Vec<f32> = (0..rw * rh).map(|i| wts[i] * px[i * n + c]).collect();
            nums.push((box_mean(&v, rw, rh, rad), box_mean(&v, rw, rh, rad * 4)));
        }
        let (cx, cy, cw, ch) = ((t.x0 - r.x0) as usize, (t.y0 - r.y0) as usize, t.width() as usize, t.height() as usize);
        let mut out = Vec::with_capacity(cw * ch * n);
        for yy in 0..ch {
            for xx in 0..cw {
                let i = (cy + yy) * rw + cx + xx;
                let a = al[i];
                let k = if soft(a) { amount * ((1.0 - a) * 4.0).clamp(0.0, 1.0) } else { 0.0 };
                for c in 0..n {
                    let v = px[i * n + c];
                    if c >= nc || k == 0.0 {
                        out.push(v);
                        continue;
                    }
                    let f = if den[i] > 1e-4 {
                        nums[c].0[i] / den[i]
                    } else if den2[i] > 1e-4 {
                        nums[c].1[i] / den2[i]
                    } else {
                        v
                    };
                    out.push(v + (f - v) * k);
                }
            }
        }
        Some((*t, out))
    };
    let mut out = src.clone();
    let mut hard = std::collections::HashMap::new();
    for (tc, tile) in alpha.tiles() {
        let key = std::sync::Arc::as_ptr(tile) as usize;
        let uniform_hard = *hard.entry(key).or_insert_with(|| tile.bytes().iter().all(|v| *v == 0 || *v == 255));
        if uniform_hard {
            continue;
        }
        if let Some((t, data)) = run(&tc.rect()) {
            out.write_region(t, &data);
        }
    }
    out
}

/// Marks every pixel of `area` with the pixel nearest to it that `mask` (GRAY8) fully reveals, in `near` (row-major, one
/// entry a pixel). False, with `near` unusable, when nothing is fully revealed or nothing partly: a hard edge was not
/// measured. The cost doesn't grow with the distance: first comes the nearest one in each pixel's own column, then the
/// nearest of those along its row (P. Felzenszwalb and D. Huttenlocher, "Distance Transforms of Sampled Functions", 2012).
fn nearest_revealed(mask: &Surface, area: Rect, near: &mut [[i32; 2]]) -> bool {
    const NONE: [i32; 2] = [i32::MAX; 2];
    let (w, h) = (area.width() as usize, area.height() as usize);
    let mut row = Vec::new();
    let (mut full, mut partly) = (false, false);
    for (line, y) in near.chunks_exact_mut(w.max(1)).zip(area.y0..) {
        mask.read_region_into(Rect::new(area.x0, y, area.x1, y + 1), &mut row);
        for ((slot, v), x) in line.iter_mut().zip(&row).zip(area.x0..) {
            *slot = if *v >= 1.0 { [x, y] } else { NONE };
            full |= *v >= 1.0;
            partly |= *v > 0.0 && *v < 1.0;
        }
    }
    if !full || !partly {
        return false;
    }
    let rows_away = |[_, sy]: [i32; 2], y: i32| (i64::from(sy) - i64::from(y)).abs();
    for k in 1..h {
        let (above, rest) = near.split_at_mut(k * w);
        for (slot, up) in rest[..w].iter_mut().zip(&above[(k - 1) * w..]) {
            if *slot == NONE {
                *slot = *up;
            }
        }
    }
    for k in (1..h).rev() {
        let (upper, below) = near.split_at_mut(k * w);
        let y = area.y0 + k as i32 - 1;
        for (slot, down) in upper[(k - 1) * w..].iter_mut().zip(&*below) {
            if *down != NONE && (*slot == NONE || rows_away(*down, y) < rows_away(*slot, y)) {
                *slot = *down;
            }
        }
    }
    // The first x of row `y` that is nearer to `right` than to `left`, which lies in a column before it.
    let first_nearer = |left: [i32; 2], right: [i32; 2], y: i32| {
        let [(lx, l), (rx, r)] = [left, right].map(|source| (i64::from(source[0]), rows_away(source, y).pow(2)));
        (rx * rx - lx * lx + r - l).div_euclid(2 * (rx - lx)) + 1
    };
    // The sources that are the nearest one somewhere along the row, each with the first x where it is.
    let mut kept: Vec<([i32; 2], i64)> = Vec::new();
    for (line, y) in near.chunks_exact_mut(w).zip(area.y0..) {
        kept.clear();
        for source in line.iter().filter(|source| **source != NONE) {
            let from = loop {
                let Some(&(last, start)) = kept.last() else { break i64::from(area.x0) };
                let from = first_nearer(last, *source, y);
                if from > start {
                    break from;
                }
                kept.pop();
            };
            kept.push((*source, from));
        }
        let mut next = kept.iter().peekable();
        let mut nearest = NONE;
        for (slot, x) in line.iter_mut().zip(i64::from(area.x0)..) {
            while let Some((source, _)) = next.next_if(|(_, start)| *start <= x) {
                nearest = *source;
            }
            *slot = nearest;
        }
    }
    true
}

/// Color Decontaminate from a layer mask (#27187): every pixel of `area` that `mask` (GRAY8) doesn't fully reveal moves
/// by `amount`% towards the colour at the fully revealed pixel nearest to it, however far that is: the mean of the
/// revealed pixels within `max(radius, 3)` of it. Revealed pixels, alpha and everything outside `area` stay, and so does
/// the whole surface when `mask` reveals nothing fully there or has a hard edge. `near` is working memory, one entry for
/// every pixel of `area`: the caller allocates it, as only it can refuse; the rest is worked out tile by tile.
pub fn spread_revealed_colors(src: &Surface, mask: &Surface, area: Rect, near: &mut [[i32; 2]], radius: f32, amount: f32) -> Surface {
    use photocraft_geom::TileCoord;
    let mut out = src.clone();
    let amount = amount.clamp(0.0, 100.0) / 100.0;
    let w = area.width() as usize;
    if area.is_empty() || near.len() != w * area.height() as usize || amount <= 0.0 || !nearest_revealed(mask, area, near) {
        return out;
    }
    let nearest = |x: i32, y: i32| near[(y - area.y0) as usize * w + (x - area.x0) as usize];
    let points = |t: Rect| (t.y0..t.y1).flat_map(move |y| (t.x0..t.x1).map(move |x| (x, y)));
    // Which tiles take colour from revealed pixels of which tile. A revealed pixel is its own nearest one.
    let mut takers: std::collections::BTreeMap<TileCoord, Vec<TileCoord>> = Default::default();
    for tc in area.tiles() {
        for (x, y) in points(tc.rect().intersect(&area)) {
            let [sx, sy] = nearest(x, y);
            if [sx, sy] != [x, y] {
                let list = takers.entry(TileCoord::containing(sx, sy)).or_default();
                if list.last() != Some(&tc) {
                    list.push(tc);
                }
            }
        }
    }
    let n = src.format().channels();
    let nc = n - src.format().alpha as usize;
    let rad = radius.max(3.0).ceil() as usize;
    for (source, tiles) in takers {
        let r = source.rect().inflate(rad as i32).intersect(&area);
        let (rw, rh) = (r.width() as usize, r.height() as usize);
        let px = src.read_region(r);
        let wts: Vec<f32> = mask.read_region(r).iter().map(|v| if *v >= 1.0 { 1.0 } else { 0.0 }).collect();
        let den = box_mean(&wts, rw, rh, rad);
        let nums: Vec<Vec<f32>> = (0..nc)
            .map(|c| {
                let v: Vec<f32> = wts.iter().zip(px.chunks_exact(n)).map(|(k, p)| k * p[c]).collect();
                box_mean(&v, rw, rh, rad)
            })
            .collect();
        for tc in tiles {
            let t = tc.rect().intersect(&area);
            let mut px = out.read_region(t);
            for (p, (x, y)) in px.chunks_exact_mut(n).zip(points(t)) {
                let [sx, sy] = nearest(x, y);
                if [sx, sy] != [x, y] && TileCoord::containing(sx, sy) == source {
                    // The source is revealed itself, so its own weight keeps `den` above zero.
                    let i = (sy - r.y0) as usize * rw + (sx - r.x0) as usize;
                    for (old, num) in p.iter_mut().zip(&nums) {
                        *old += (num[i] / den[i] - *old) * amount;
                    }
                }
            }
            out.write_region(t, &px);
        }
    }
    out
}

/// The pixels of `src` with their alpha multiplied by `alpha` (zero outside its box); the result
/// has an alpha channel even if `src` does not.
#[cfg(test)]
pub fn masked_copy(src: &Surface, alpha: &Region) -> Surface {
    let fmt = src.format();
    let n = fmt.channels();
    let out_fmt = PixelFormat { alpha: true, ..fmt };
    let m = out_fmt.channels();
    let results = par_tiles(&tiles_of(alpha.bbox), |t| {
        let mut px = Vec::new();
        src.read_region_into(*t, &mut px);
        let mut out = Vec::with_capacity(t.width() as usize * t.height() as usize * m);
        let mut any = false;
        let mut i = 0;
        for y in t.y0..t.y1 {
            for x in t.x0..t.x1 {
                let a = alpha.at(x, y);
                let p = &px[i * n..(i + 1) * n];
                out.extend_from_slice(&p[..m - 1]);
                let sa = if fmt.alpha { p[n - 1] } else { 1.0 };
                out.push(sa * a);
                any |= sa * a > 0.0;
                i += 1;
            }
        }
        any.then_some((*t, out))
    });
    let mut out = Surface::new(out_fmt);
    for (t, data) in results {
        out.write_region(t, &data);
    }
    out.prune();
    out
}

/// Failure of the bounded native Remove Black Matte operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Cancelled,
    Allocation,
    InvalidGeometry,
    ChannelMismatch,
    NonFiniteSample,
    WorkspaceLimit,
}
impl std::fmt::Display for Error {
    /// Describe checked native matting failures, including geometry, workspace, allocation and cancellation errors.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Cancelled => "native matting cancelled",
            Self::Allocation => "native matting allocation unavailable",
            Self::InvalidGeometry => "native matting geometry is invalid",
            Self::ChannelMismatch => "native matting color channels do not match",
            Self::NonFiniteSample => "native matting requires finite samples",
            Self::WorkspaceLimit => "native matting exceeds its working-byte allowance",
        })
    }
}
impl std::error::Error for Error {}

/// Remove Black/White Matte in floating RGB coordinates without clipping finite HDR values.
/// Results outside the representable float range saturate; zero/opaque alpha is unchanged.
/// Conversion to/from document channels belongs to the caller's native pixel format.
pub fn remove_matte_pixel(q: &mut [f32; 4], white: bool) {
    if q[3] > 0.0 && q[3] < 1.0 {
        let a = q[3];
        for v in &mut q[..3] {
            let value = if white { (f64::from(*v) - (1.0 - f64::from(a))) / f64::from(a) } else { f64::from(*v) / f64::from(a) };
            *v = value.clamp(-f64::from(f32::MAX), f64::from(f32::MAX)) as f32;
        }
    }
}

/// Existing native Remove Black Matte with fallible COW tiles/rows and cancellation.
/// It removes the native black point without a lossy RGB pixel round trip, changes only `bounds`,
/// and is identity on a surface without alpha. No partial result is published on error.
pub fn remove_black_matte_with(src: &Surface, bounds: Rect, ctl: &photocraft_raster::Interrupt) -> Result<Surface, Error> {
    ctl.check().map_err(|_| Error::Cancelled)?;
    let area = src.content_bounds().intersect(&bounds);
    if !src.format().alpha || area.is_empty() {
        return Ok(src.clone());
    }
    let format = src.format();
    let channels = format.channels();
    if channels == 0 || channels > 8 {
        return Err(Error::ChannelMismatch);
    }
    let width = usize::try_from(area.width()).map_err(|_| Error::InvalidGeometry)?;
    let height = usize::try_from(area.height()).map_err(|_| Error::InvalidGeometry)?;
    if width.checked_mul(height).is_none_or(|n| n > crate::coverage::MAX_PIXELS) {
        return Err(Error::WorkspaceLimit);
    }
    let tile = i64::from(photocraft_geom::TILE_SIZE);
    let tiles = |a: i32, b: i32| -> Result<usize, Error> {
        usize::try_from((i64::from(b) - 1).div_euclid(tile) - i64::from(a).div_euclid(tile) + 1).map_err(|_| Error::InvalidGeometry)
    };
    let bytes = tiles(area.x0, area.x1)?
        .checked_mul(tiles(area.y0, area.y1)?)
        .and_then(|n| n.checked_mul((tile * tile) as usize * format.bytes_per_pixel() + 128))
        .and_then(|n| n.checked_add(src.tile_count().checked_mul(128)?))
        .and_then(|n| n.checked_add(width.checked_mul(channels)?.checked_mul(4)?))
        .ok_or(Error::WorkspaceLimit)?;
    if bytes > crate::coverage::MAX_WORKSPACE_BYTES {
        return Err(Error::WorkspaceLimit);
    }
    // Black is not zero in every native encoding. Resolve the working CMYK profile's
    // black once; Lab stores its neutral chroma at 128/255. Pixel separations stay native.
    let mut black = [0.; 8];
    match format.mode {
        photocraft_color::ColorMode::Cmyk => black[..4].copy_from_slice(&photocraft_color::convert::rgb_to_cmyk([0.; 3])),
        photocraft_color::ColorMode::Lab => {
            black[1] = 128. / 255.;
            black[2] = 128. / 255.;
        }
        _ => {}
    }
    if black.iter().any(|value| !value.is_finite()) {
        return Err(Error::NonFiniteSample);
    }
    let mut out = src.clone();
    for y in area.y0..area.y1 {
        ctl.check().map_err(|_| Error::Cancelled)?;
        let row_bounds = Rect::new(area.x0, y, area.x1, y + 1);
        let mut row = src.try_read_region(row_bounds).map_err(|_| Error::Allocation)?;
        for (index, samples) in row.chunks_exact_mut(channels).enumerate() {
            if index.is_multiple_of(1024) {
                ctl.check().map_err(|_| Error::Cancelled)?;
            }
            if samples.iter().any(|value| !value.is_finite()) {
                return Err(Error::NonFiniteSample);
            }
            let alpha = *samples.last().ok_or(Error::ChannelMismatch)?;
            if alpha > 0. && alpha < 1. {
                for (value, matte) in samples.iter_mut().take(channels - 1).zip(black) {
                    let unassociated = (f64::from(*value) - f64::from(matte) * (1. - f64::from(alpha))) / f64::from(alpha);
                    *value = if format.sample == photocraft_color::SampleType::F32 {
                        unassociated.clamp(-f64::from(f32::MAX), f64::from(f32::MAX)) as f32
                    } else {
                        unassociated.clamp(0., 1.) as f32
                    };
                }
            }
        }
        out.try_write_region(row_bounds, &row).map_err(|_| Error::Allocation)?;
    }
    ctl.check().map_err(|_| Error::Cancelled)?;
    Ok(out)
}

/// Copies selected pixels without collecting buffers across the alpha bounds.
/// `alpha` is a zero-default GRAY8 surface, as returned by [`refine_surface`].
/// Explicit `bounds` preserve source colour under zero alpha inside the finite mask extent.
pub fn masked_copy_surface(src: &Surface, alpha: &Surface, bounds: Rect) -> Surface {
    let fmt = src.format();
    let n = fmt.channels();
    let output_fmt = PixelFormat { alpha: true, ..fmt };
    let mut out = Surface::new(output_fmt);
    let mut default = src.default_pixel();
    if !fmt.alpha {
        default.push(1.0);
    }
    let default_tile = out.solid_tile(&default);
    let mut full = std::collections::HashMap::new();
    for (tc, tile) in alpha.tiles() {
        let key = std::sync::Arc::as_ptr(tile) as usize;
        let opaque = bounds.contains_rect(&tc.rect()) && *full.entry(key).or_insert_with(|| tile.bytes().iter().all(|v| *v == 255));
        if opaque && fmt.alpha {
            if let Some(t) = src.tile(*tc) {
                out.put_tiles([(*tc, t.clone())]);
            } else if default.last().is_some_and(|a| *a > 0.0) {
                out.put_tiles([(*tc, default_tile.clone())]);
            }
            continue;
        }
        if opaque && src.tile(*tc).is_none() {
            out.put_tiles([(*tc, default_tile.clone())]);
            continue;
        }
        let r = tc.rect().intersect(&bounds);
        let px = src.read_region(r);
        let al = alpha.read_region(r);
        let mut data = Vec::with_capacity(al.len().saturating_mul(output_fmt.channels()));
        let mut any = false;
        for (p, a) in px.chunks_exact(n).zip(al) {
            let colors = n - usize::from(fmt.alpha);
            data.extend_from_slice(p.get(..colors).unwrap_or(&[]));
            let sa = if fmt.alpha { p.last().copied().unwrap_or(0.0) } else { 1.0 };
            data.push(sa * a);
            any |= sa * a > 0.0;
        }
        if any {
            out.write_region(r, &data);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::segment::ImageSampler;
    use photocraft_color::SampleType;

    /// #27187, checked against every revealed pixel in turn.
    #[test]
    fn every_pixel_gets_the_revealed_pixel_nearest_to_it() {
        let nearest = |area: Rect, revealed: &[[i32; 2]]| {
            let mut mask = Surface::new(PixelFormat::GRAY8);
            mask.fill_rect(area, &[0.5]);
            for [x, y] in revealed {
                mask.write_pixel(*x, *y, &[1.0]);
            }
            let mut near = vec![[0; 2]; area.width() as usize * area.height() as usize];
            assert!(nearest_revealed(&mask, area, &mut near));
            near
        };
        let squared = |[ax, ay]: [i32; 2], [bx, by]: [i32; 2]| (ax - bx).pow(2) + (ay - by).pow(2);
        let area = Rect::new(-7, 5, 34, 36);
        let mut seed = 27187u32;
        let mut below = |limit: u32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            ((seed >> 16) % limit) as i32
        };
        for count in [1, 2, 3, 5, 12, 80, 600] {
            let revealed: Vec<[i32; 2]> = (0..count).map(|_| [area.x0 + below(area.width()), area.y0 + below(area.height())]).collect();
            for (i, got) in nearest(area, &revealed).into_iter().enumerate() {
                let at = [area.x0 + i as i32 % area.width() as i32, area.y0 + i as i32 / area.width() as i32];
                assert!(revealed.contains(&got), "{at:?} took {got:?}");
                assert_eq!(Some(squared(got, at)), revealed.iter().map(|r| squared(*r, at)).min(), "{at:?} took {got:?} of {count}");
            }
        }
        // Handing on a neighbour's nearest pixel misses this one: 292 against 293.
        assert_eq!(nearest(Rect::new(0, 0, 32, 32), &[[2, 20], [6, 22], [14, 23]])[6 * 32 + 12], [6, 22]);
    }

    #[test]
    fn feather_keeps_the_scalar_kernel_order_and_repeats_edge_pixels() {
        for (w, h) in [(1, 1), (1, 19), (17, 1), (5, 9), (35, 12)] {
            let src: Vec<_> = (0..w * h).map(|i| ((i * 17 + i / w * 29) % 67) as f32 / 66.0).collect();
            for sigma in [0.25, 1.0, 4.5, 50.0, 150.0] {
                let kernel = crate::blur::gaussian_kernel(sigma);
                let radius = (kernel.len() / 2) as isize;
                let pass = |pixels: &[f32], horizontal: bool| -> Vec<f32> {
                    (0..w * h)
                        .map(|i| {
                            let (x, y) = ((i % w) as isize, (i / w) as isize);
                            kernel.iter().enumerate().fold(0.0, |sum, (tap, weight)| {
                                let delta = tap as isize - radius;
                                let (sx, sy) = if horizontal { ((x + delta).clamp(0, w as isize - 1), y) } else { (x, (y + delta).clamp(0, h as isize - 1)) };
                                sum + pixels[sy as usize * w + sx as usize] * weight
                            })
                        })
                        .collect()
                };
                let expected = pass(&pass(&src, true), false);
                assert_eq!(gaussian_blur(&src, w, h, sigma), expected, "{w}×{h}, sigma {sigma}");
                let cols = w / 3..w.saturating_sub(w / 4);
                let rows = h / 3..h.saturating_sub(h / 4);
                let wanted: Vec<_> = rows.clone().flat_map(|y| expected[y * w + cols.start..y * w + cols.end].iter().copied()).collect();
                assert_eq!(gaussian_window(&src, w, h, sigma, (cols, rows)), wanted);
            }
        }
    }

    #[test]
    fn sparse_refine_matches_dense_at_unaligned_origins() {
        let canvas = Rect::new(-15, -9, 540, 280);
        let source = Surface::new(PixelFormat::RGBA8);
        let sampler = crate::segment::SurfaceSampler(&source);
        let mut mask = Surface::new(PixelFormat::GRAY8);
        mask.fill_rect(Rect::new(-3, 4, 310, 210), &[1.0]);
        mask.fill_rect(Rect::new(64, 50, 130, 90), &[0.25]);
        for params in [RefineParams::default(), RefineParams { radius: 4.0, smart_radius: true, smooth: 10.0, feather: 2.0, contrast: 20.0, shift_edge: -15.0 }]
        {
            let dense = refine_mask(&sampler, &surface_reader(&mask), mask.content_bounds(), canvas, &params).expect("dense");
            let sparse = refine_surface(&sampler, &mask, canvas, &params, None).expect("allocation").expect("sparse");
            assert_eq!(sparse.to_interleaved(canvas), region_surface(&dense).to_interleaved(canvas));
        }
    }

    #[test]
    fn refinement_discards_partial_output_after_cancellation() {
        use std::sync::atomic::{AtomicBool, Ordering};
        struct CancelGuide<'a>(&'a AtomicBool);
        impl Sampler for CancelGuide<'_> {
            fn rgba(&self, r: Rect) -> Vec<[f32; 4]> {
                self.0.store(true, Ordering::Relaxed);
                vec![[0.2, 0.4, 0.7, 1.0]; r.width() as usize * r.height() as usize]
            }
        }
        let cancelled = AtomicBool::new(false);
        let cancel = || cancelled.load(Ordering::Relaxed);
        let interrupt = photocraft_raster::Interrupt::cancel_only(&cancel);
        let canvas = Rect::new(0, 0, 1024, 1024);
        let mut mask = Surface::new(PixelFormat::GRAY8);
        mask.fill_rect(Rect::new(100, 100, 800, 800), &[1.0]);
        let before = mask.clone();
        let params = RefineParams { radius: 4.0, ..Default::default() };
        let result = refine_surface_with_interrupt(&CancelGuide(&cancelled), &mask, canvas, &params, None, &interrupt).unwrap();
        assert!(cancelled.load(Ordering::Relaxed), "guide must trigger cancellation");
        assert!(result.is_none(), "partial refinement must be discarded");
        assert_eq!(mask, before);

        // Multi-batch cancellation: an earlier batch flushes and writes output, and a later
        // guide sample triggers cancellation. The partial output must be discarded.
        let multi_cancelled = AtomicBool::new(false);
        let multi_cancel = || multi_cancelled.load(Ordering::Relaxed);
        let multi_interrupt = photocraft_raster::Interrupt::cancel_only(&multi_cancel);
        struct MultiBatchGuide<'a> {
            cancelled: &'a AtomicBool,
            samples: std::sync::atomic::AtomicUsize,
            cancel_after: usize,
        }
        impl Sampler for MultiBatchGuide<'_> {
            fn rgba(&self, r: Rect) -> Vec<[f32; 4]> {
                let prev = self.samples.fetch_add(1, Ordering::SeqCst);
                if prev >= self.cancel_after {
                    self.cancelled.store(true, Ordering::Relaxed);
                }
                vec![[0.2, 0.4, 0.7, 1.0]; r.width() as usize * r.height() as usize]
            }
        }
        // 32 mixed blocks along x exceed MAX_FILTER_BATCH (24), forcing at least one completed flush.
        let multi_canvas = Rect::new(0, 0, 32 * 256, 256);
        let mut multi_mask = Surface::new(PixelFormat::GRAY8);
        multi_mask.fill_rect(Rect::new(0, 0, 32 * 256, 128), &[1.0]);
        let multi_before = multi_mask.clone();
        let multi_guide = MultiBatchGuide { cancelled: &multi_cancelled, samples: std::sync::atomic::AtomicUsize::new(0), cancel_after: 24 };
        let multi_result = refine_surface_with_interrupt(&multi_guide, &multi_mask, multi_canvas, &params, None, &multi_interrupt).unwrap();
        assert!(multi_cancelled.load(Ordering::Relaxed), "later guide call must trigger cancellation");
        assert!(multi_guide.samples.load(Ordering::SeqCst) > 24, "cancellation must occur after the initial batch");
        assert!(multi_result.is_none(), "partial output from completed flush must be discarded upon cancellation");
        assert_eq!(multi_mask, multi_before);
    }

    #[test]
    fn constant_clipped_halo_does_not_sample_a_mixed_tile_guide() {
        struct NoGuide;
        impl Sampler for NoGuide {
            fn rgba(&self, _: Rect) -> Vec<[f32; 4]> {
                panic!("constant halo must not read the guide");
            }
        }
        let canvas = Rect::new(10, 10, 30, 30);
        let mut mask = Surface::new(PixelFormat::GRAY8);
        mask.fill_rect(canvas, &[1.0]);
        let params = RefineParams { radius: 4.0, feather: 1.0, ..Default::default() };
        let output = refine_surface(&NoGuide, &mask, canvas, &params, None).unwrap().unwrap();
        assert!(output.to_interleaved(canvas).iter().all(|v| *v == 255));
    }

    #[test]
    fn sparse_brushed_refine_matches_dense_for_add_and_restore() {
        let canvas = Rect::new(-10, -5, 530, 270);
        let source = Surface::with_default(PixelFormat::RGBA8, &[0.2, 0.4, 0.7, 1.0]);
        let sampler = crate::segment::SurfaceSampler(&source);
        let mut mask = Surface::new(PixelFormat::GRAY8);
        mask.fill_rect(Rect::new(12, 17, 300, 230), &[1.0]);
        mask.fill_rect(Rect::new(80, 70, 140, 110), &[0.0]);
        let strokes = [
            EdgeStroke { points: vec![(295.0, 40.0), (320.0, 200.0)], size: 20.0, add: true },
            EdgeStroke { points: vec![(310.0, 100.0), (300.0, 160.0)], size: 12.0, add: false },
        ];
        let brush = EdgeBrush::new(&strokes, canvas).unwrap();
        let params = RefineParams { radius: 4.0, smart_radius: true, feather: 2.0, smooth: 5.0, ..Default::default() };
        let dense = refine_mask_brushed(&sampler, &surface_reader(&mask), mask.content_bounds(), canvas, &params, Some(&brush)).unwrap();
        let sparse = refine_surface(&sampler, &mask, canvas, &params, Some(&brush)).unwrap().unwrap();
        assert_eq!(sparse.to_interleaved(canvas), region_surface(&dense).to_interleaved(canvas));
    }

    #[test]
    fn sparse_refine_handles_reveal_all_without_input_tiles() {
        let canvas = Rect::new(0, 0, 100_000, 100_000);
        let source = Surface::new(PixelFormat::RGBA8);
        let sampler = crate::segment::SurfaceSampler(&source);
        let mask = Surface::with_default(PixelFormat::GRAY8, &[1.0]);
        let output = refine_surface(&sampler, &mask, canvas, &RefineParams::default(), None).expect("allocation").expect("selected");
        assert_eq!(output.sample_channel(0, 0, 0), 1.0);
        assert_eq!(output.sample_channel(99_999, 99_999, 0), 1.0);
        assert_eq!(output.sample_channel(100_000, 100_000, 0), 0.0);
        assert!(std::sync::Arc::ptr_eq(
            output.tile(photocraft_geom::TileCoord::new(10, 10)).unwrap(),
            output.tile(photocraft_geom::TileCoord::new(20, 20)).unwrap()
        ));
    }

    /// Horizontal blend from `a` (left) to `b` (right) across a Gaussian-blurred edge at x = 40.
    fn blurred_edge(w: usize, h: usize, sigma: f32) -> (RgbImage, Vec<f32>) {
        let (a, b) = ([0.9f32, 0.8, 0.2], [0.1f32, 0.2, 0.6]);
        // True foreground fraction (a = foreground) = 1 − Φ((x − 40) / σ).
        let erf = |x: f32| {
            let t = 1.0 / (1.0 + 0.327_591_1 * x.abs());
            let y = 1.0 - (((((1.061_405_4 * t - 1.453_152_1) * t) + 1.421_413_7) * t - 0.284_496_74) * t + 0.254_829_6) * t * (-x * x).exp();
            if x >= 0.0 { y } else { -y }
        };
        let alpha: Vec<f32> = (0..w).map(|x| 0.5 * (1.0 - erf((x as f32 + 0.5 - 40.0) / (sigma * std::f32::consts::SQRT_2)))).collect();
        let img = RgbImage::from_fn(w, h, |x, _| [0, 1, 2].map(|c| a[c] * alpha[x] + b[c] * (1.0 - alpha[x])));
        (img, alpha)
    }

    #[test]
    fn max_square_matches_naive() {
        let (w, h) = (17, 11);
        let src: Vec<f32> = (0..w * h).map(|i| ((i * 37) % 23) as f32).collect();
        for r in [1usize, 2, 5] {
            for max in [true, false] {
                let fast = max_square(&src, w, h, r, max);
                for y in 0..h {
                    for x in 0..w {
                        let mut v = if max { f32::MIN } else { f32::MAX };
                        for yy in y.saturating_sub(r)..(y + r + 1).min(h) {
                            for xx in x.saturating_sub(r)..(x + r + 1).min(w) {
                                v = if max { v.max(src[yy * w + xx]) } else { v.min(src[yy * w + xx]) };
                            }
                        }
                        assert_eq!(fast[y * w + x], v, "r={r} max={max} ({x},{y})");
                    }
                }
            }
        }
    }

    #[test]
    fn box_mean_matches_naive() {
        let (w, h) = (13, 9);
        let src: Vec<f32> = (0..w * h).map(|i| ((i * 7) % 11) as f32).collect();
        let fast = box_mean(&src, w, h, 2);
        for y in 0..h {
            for x in 0..w {
                let (mut s, mut n) = (0.0, 0.0);
                for yy in y.saturating_sub(2)..(y + 3).min(h) {
                    for xx in x.saturating_sub(2)..(x + 3).min(w) {
                        s += src[yy * w + xx];
                        n += 1.0;
                    }
                }
                assert!((fast[y * w + x] - s / n).abs() < 1e-4);
            }
        }
    }

    #[test]
    fn guided_filter_matting_softens_blurred_edge() {
        let (w, h) = (80usize, 20usize);
        let (img, truth) = blurred_edge(w, h, 3.0);
        let m: Vec<f32> = (0..w * h).map(|i| if (i % w) < 40 { 1.0 } else { 0.0 }).collect();
        let p = RefineParams { radius: 10.0, ..Default::default() };
        let a = refine_buffer(Some(&img), &m, w, h, &p);
        let row = &a[10 * w..11 * w];
        let soft = row.iter().filter(|v| **v > 0.05 && **v < 0.95).count();
        assert!(soft >= 6, "only {soft} soft pixels: {row:?}");
        for x in 0..w {
            assert!((row[x] - truth[x]).abs() < 0.12, "x={x}: {} vs {}", row[x], truth[x]);
            if x > 0 {
                assert!(row[x] <= row[x - 1] + 0.02, "not monotone at {x}");
            }
        }
        // Outside the band the mask is untouched.
        assert_eq!(row[5], 1.0);
        assert_eq!(row[75], 0.0);
        // Smart radius keeps a sharp edge sharp.
        let sharp = RgbImage::from_fn(w, h, |x, _| if x < 40 { [0.9, 0.8, 0.2] } else { [0.1, 0.2, 0.6] });
        let s = refine_buffer(Some(&sharp), &m, w, h, &RefineParams { radius: 10.0, smart_radius: true, ..Default::default() });
        let soft = s[10 * w..11 * w].iter().filter(|v| **v > 0.05 && **v < 0.95).count();
        assert!(soft <= 2, "sharp edge became soft: {soft}");
    }

    #[test]
    fn contrast_matches_the_measured_soft_edge_at_fifty_percent() {
        let input: [u8; 12] = [0, 34, 50, 70, 92, 115, 140, 163, 185, 205, 221, 255];
        let mask = input.map(|v| f32::from(v) / 255.0);
        let refine = |contrast| refine_buffer(None, &mask, mask.len(), 1, &RefineParams { contrast, ..Default::default() });
        assert_eq!(refine(0.0), mask);

        let bytes: Vec<u8> = refine(50.0).into_iter().map(|v| (v * 255.0).round() as u8).collect();
        assert_eq!(bytes, [0, 0, 0, 2, 14, 69, 186, 241, 253, 255, 255, 255]);

        let edge = |contrast| {
            let refined = refine(contrast);
            (refined[5], refined[6])
        };
        let (mut lower, mut upper) = edge(0.0);
        for contrast in [25.0, 50.0, 75.0, 99.0, 100.0] {
            let (low, high) = edge(contrast);
            assert!(low <= lower && high >= upper, "contrast {contrast}: {low}, {high}");
            (lower, upper) = (low, high);
        }
        assert_eq!((lower, upper), (0.0, 1.0));
    }

    #[test]
    fn feather_contrast_and_shift() {
        let (w, h) = (60usize, 10usize);
        let m: Vec<f32> = (0..w * h).map(|i| if (i % w) < 30 { 1.0 } else { 0.0 }).collect();
        let f = refine_buffer(None, &m, w, h, &RefineParams { feather: 6.0, ..Default::default() });
        assert!(f[5 * w + 29] > 0.5 && f[5 * w + 29] < 0.8 && f[5 * w + 31] > 0.1);
        let c = refine_buffer(None, &f, w, h, &RefineParams { contrast: 100.0, ..Default::default() });
        assert!(c[5 * w + 29] == 1.0 && c[5 * w + 31] == 0.0);
        // Shift Edge leaves a hard edge where it is, at any amount: only soft coverage moves.
        for shift_edge in [-100.0, -50.0, 50.0, 100.0] {
            let s = refine_buffer(None, &m, w, h, &RefineParams { shift_edge, ..Default::default() });
            assert_eq!(s, m, "Shift Edge {shift_edge}% moved a hard edge");
        }
        // Coverage before → after, read off the reference application's feathered edges.
        for (shift_edge, before, after) in [
            (-100.0, 0.898, 0.153),
            (-100.0, 0.612, 0.031),
            (-100.0, 0.965, 0.357),
            (-50.0, 0.537, 0.141),
            (-50.0, 0.898, 0.557),
            (100.0, 0.102, 0.847),
            (100.0, 0.388, 0.969),
        ] {
            let flat = vec![before; w * h];
            let s = refine_buffer(None, &flat, w, h, &RefineParams { shift_edge, ..Default::default() });
            assert!((s[5 * w + 30] - after).abs() < 0.01, "{shift_edge}%: {before} became {}, expected {after}", s[5 * w + 30]);
        }
        // So a feathered edge moves: at −100% its half-covered point lands where it was 98%.
        let soft = refine_buffer(None, &m, w, h, &RefineParams { feather: 6.0, ..Default::default() });
        let pulled = refine_buffer(None, &m, w, h, &RefineParams { feather: 6.0, shift_edge: -100.0, ..Default::default() });
        let half = |v: &[f32]| (0..w).find(|x| v[5 * w + x] < 0.5).unwrap_or(w);
        assert!(half(&pulled) < half(&soft), "−100% did not pull the soft edge in");
        let sm = refine_buffer(None, &m, w, h, &RefineParams { smooth: 50.0, ..Default::default() });
        assert!(sm[5 * w + 10] == 1.0 && sm[5 * w + 50] == 0.0);
    }

    #[test]
    fn feather_edge_matches_the_measured_reference_coverage() {
        // A straight hard edge between x31 (outside) and x32 (inside), 8-bit coverage (#16715).
        let (w, h) = (96usize, 6usize);
        let m: Vec<f32> = (0..w * h).map(|i| if (i % w) >= 32 { 1.0 } else { 0.0 }).collect();
        let at = |feather: f32, x: usize| {
            let r = refine_buffer(None, &m, w, h, &RefineParams { feather, ..Default::default() });
            (r[3 * w + x] * 255.0).round()
        };
        for (feather, x31, x32) in [(0.5, 55.0, 200.0), (1.0, 80.0, 175.0), (2.0, 99.0, 156.0), (4.0, 115.0, 140.0)] {
            assert!((at(feather, 31) - x31).abs() <= 3.0, "feather {feather}: x31 = {}", at(feather, 31));
            assert!((at(feather, 32) - x32).abs() <= 3.0, "feather {feather}: x32 = {}", at(feather, 32));
        }
        for (x, expected) in (29..=34).zip([70.0, 92.0, 115.0, 140.0, 163.0, 185.0]) {
            assert!((at(4.0, x) - expected).abs() <= 3.0, "feather 4, x{x} = {}", at(4.0, x));
        }
        assert!((0..w).all(|x| at(0.0, x) == if x >= 32 { 255.0 } else { 0.0 }), "feather 0 changed the hard edge");
        // The edge only softens further as Feather grows, including past the measured table.
        let mut last = 0.0;
        for feather in [0.25, 0.5, 1.0, 2.0, 3.0, 4.0, 4.5, 6.0, 10.0] {
            let width = RefineParams { feather, ..Default::default() }.feather_sigma();
            assert!(width > last, "feather {feather}: sigma {width} did not grow past {last}");
            last = width;
        }
    }

    #[test]
    fn refine_mask_tiles_match_single_buffer() {
        // Tiled processing gives the same result as processing the whole image at once.
        let (w, h) = (600usize, 300usize);
        let (img, _) = blurred_edge(w, h, 2.0);
        let s = ImageSampler { img: &img, origin: (0, 0) };
        let mut mask = vec![0u8; w * h];
        for y in 0..h {
            for x in 0..w {
                let (dx, dy) = (x as f32 - 40.0, y as f32 - 150.0);
                mask[y * w + x] = if dx * dx * 0.05 + dy * dy < 120.0 * 120.0 || x < 40 { 255 } else { 0 };
            }
        }
        let reg = Region { bbox: Rect::new(0, 0, w as i32, h as i32), mask };
        let p = RefineParams { radius: 6.0, feather: 2.0, contrast: 10.0, ..Default::default() };
        let canvas = reg.bbox;
        let out = refine_mask(&s, &region_reader(&reg), canvas, canvas, &p).unwrap();
        let whole: Vec<f32> = reg.mask.iter().map(|v| *v as f32 / 255.0).collect();
        let full = refine_buffer(Some(&img), &whole, w, h, &p);
        let mut maxd = 0.0f32;
        for y in 0..h {
            for x in 0..w {
                maxd = maxd.max((out.at(x as i32, y as i32) - full[y * w + x]).abs());
            }
        }
        assert!(maxd <= 1.5 / 255.0, "tiles differ by {maxd}");
    }

    #[test]
    fn decontaminate_and_masked_copy_any_depth() {
        for sample in [SampleType::U8, SampleType::U16, SampleType::F32] {
            let fmt = PixelFormat::RGBA8.with_sample(sample);
            let mut s = Surface::new(fmt);
            // Foreground red on the left, background blue on the right; fringe pixel at x = 10 is a mix.
            s.fill_rect(Rect::new(0, 0, 10, 8), &[1.0, 0.0, 0.0, 1.0]);
            s.fill_rect(Rect::new(10, 0, 20, 8), &[0.5, 0.0, 0.5, 1.0]);
            s.fill_rect(Rect::new(11, 0, 20, 8), &[0.0, 0.0, 1.0, 1.0]);
            let mask: Vec<u8> = (0..20 * 8)
                .map(|i| match i % 20 {
                    x if x < 10 => 255,
                    10 => 128,
                    _ => 0,
                })
                .collect();
            let a = Region { bbox: Rect::new(0, 0, 20, 8), mask };
            let d = decontaminate(&s, &a, 3.0, 100.0);
            let sparse_alpha = region_surface(&a);
            let sparse_d = decontaminate_surface(&s, &sparse_alpha, 3.0, 100.0);
            for (expected, actual) in d.read_region(a.bbox).iter().zip(sparse_d.read_region(a.bbox)) {
                assert!((expected - actual).abs() < 1e-5, "{sample:?}: decontamination changed");
            }
            let sparse_c = masked_copy_surface(&d, &sparse_alpha, a.bbox);
            assert_eq!(sparse_c.to_interleaved(a.bbox), masked_copy(&d, &a).to_interleaved(a.bbox));
            let p = d.pixel(10, 4);
            assert!(p[0] > 0.9 && p[2] < 0.1, "{sample:?}: {p:?}");
            assert_eq!(d.pixel(15, 4), s.pixel(15, 4));
            let c = masked_copy(&d, &a);
            assert_eq!(c.format(), fmt);
            assert!((c.pixel(10, 4)[3] - 128.0 / 255.0).abs() < 0.01);
            assert_eq!(c.pixel(15, 4)[3], 0.0);
            assert_eq!(c.pixel(3, 3)[0], 1.0);
        }
        // Sources without alpha gain an alpha channel.
        let mut g = Surface::new(PixelFormat::GRAY8);
        g.fill_rect(Rect::new(0, 0, 4, 4), &[0.5]);
        let a = Region { bbox: Rect::new(0, 0, 2, 4), mask: vec![255; 8] };
        let c = masked_copy(&g, &a);
        assert_eq!(c.format(), PixelFormat::GRAYA8);
        assert_eq!(c.pixel(3, 1)[1], 0.0);
        assert!((c.pixel(1, 1)[0] - 0.5).abs() < 0.01 && c.pixel(1, 1)[1] == 1.0);
    }

    // refine_mask and refine_mask_brushed are test-only, so these live here, not in tests/it.
    #[test]
    fn brushed_refine_survives_extreme_params() {
        let canvas = Rect::new(0, 0, 64, 64);
        let img = RgbImage::new(64, 64);
        let sampler = ImageSampler { img: &img, origin: (0, 0) };
        let stroke = EdgeStroke { points: vec![(32.0, 32.0)], size: 20.0, add: true };
        let brush = EdgeBrush::new(&[stroke], canvas);
        let mask = |r: Rect| vec![1.0_f32; r.width() as usize * r.height() as usize];
        let p = RefineParams { radius: 1e30, feather: f32::MAX, smooth: f32::MAX, ..RefineParams::default() };
        let _ = refine_mask_brushed(&sampler, &mask, Rect::new(16, 16, 48, 48), canvas, &p, brush.as_ref());
    }

    #[test]
    fn feather_nan_leaves_the_mask_unblurred() {
        // A NaN feather must act as no feather, not turn every refined pixel into NaN (unselected).
        let canvas = Rect::new(0, 0, 64, 64);
        let img = RgbImage::new(64, 64);
        let sampler = ImageSampler { img: &img, origin: (0, 0) };
        // A selected square on an unselected canvas, so the tiles are mixed and actually refined.
        let content = Rect::new(16, 16, 48, 48);
        let mask = |r: Rect| (r.y0..r.y1).flat_map(|y| (r.x0..r.x1).map(move |x| if content.contains(x, y) { 1.0_f32 } else { 0.0 })).collect();
        let p = RefineParams { radius: 0.0, smooth: 0.0, feather: f32::NAN, ..RefineParams::default() };
        let out = refine_mask(&sampler, &mask, content, canvas, &p).expect("refined mask");
        assert!(out.at(32, 32) > 0.99, "centre coverage {}", out.at(32, 32));
    }

    #[test]
    fn proxy_scale_caps_guided_filter_radius_in_full_size_pixels() {
        let full = RefineParams { radius: 100.0, ..RefineParams::default() };
        let proxy = RefineParams { radius: 25.0, ..RefineParams::default() };
        assert_eq!(full.gf_radius_at(1), 64);
        assert_eq!(proxy.gf_radius_at(4), 16);
        assert_eq!(RefineParams { radius: 10.0, ..RefineParams::default() }.gf_radius_at(4), 10);
        assert_eq!(RefineParams { radius: 100.0, ..RefineParams::default() }.gf_radius_at(128), 1);
    }
}

#[cfg(test)]
#[path = "matting_smooth_straight_tests.rs"]
mod matting_smooth_straight_tests;

#[cfg(test)]
mod native_matte_tests {
    use super::*;
    use photocraft_color::{ColorMode, SampleType};
    use photocraft_raster::{Interrupt, from_rgba_into, to_rgba};
    #[test]
    /// Compare checked row output to independently evaluated native unpremultiplication across depth/model encodings
    /// and restricted areas.
    fn native_black_matte_matches_independent_existing_equation_all_depths_and_models() {
        for mode in [ColorMode::Rgb, ColorMode::Grayscale] {
            for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
                let format = PixelFormat::new(mode, depth, true);
                let rect = Rect::new(-2, 3, 2, 4);
                let mut source = Surface::new(format);
                let colors = [[0.1, 0.2, 0.3, 0.5], [0.4, 0.2, 0.1, 0.], [0.2, 0.4, 0.6, 1.], [0.9, 0.2, 0.1, 0.25]];
                for (index, color) in colors.into_iter().enumerate() {
                    let mut values = [0.; 8];
                    let n = from_rgba_into(&format, color, &mut values);
                    let x = rect.x0 + index as i32;
                    source.write_region(Rect::new(x, 3, x + 1, 4), &values[..n]);
                }
                let before = source.read_region(rect);
                let result = remove_black_matte_with(&source, rect, &Interrupt::NONE).unwrap();
                for x in rect.x0..rect.x1 {
                    let mut expected = to_rgba(&format, &source.pixel(x, 3));
                    if expected[3] > 0. && expected[3] < 1. {
                        let alpha = expected[3];
                        for color in &mut expected[..3] {
                            *color /= alpha;
                            if depth != SampleType::F32 {
                                *color = color.clamp(0., 1.);
                            }
                        }
                    }
                    let mut values = [0.; 8];
                    let n = from_rgba_into(&format, expected, &mut values);
                    let actual = result.pixel(x, 3);
                    for (a, b) in actual.iter().zip(&values[..n]) {
                        assert!((a - b).abs() < 0.005, "{mode:?}/{depth:?}/{x}: {actual:?}");
                    }
                }
                assert_eq!(source.read_region(rect), before);
                let restricted = remove_black_matte_with(&source, Rect::new(-2, 3, -1, 4), &Interrupt::NONE).unwrap();
                assert_eq!(restricted.pixel(1, 3), source.pixel(1, 3));
            }
        }
    }
    #[test]
    /// Pin the established matte equations and preserve zero-coverage or hidden HDR data where the native rule leaves
    /// it unchanged.
    fn native_black_and_white_pixel_equations_and_hidden_hdr_are_unchanged() {
        let mut black = [0.1, 0.2, 0.3, 0.5];
        remove_matte_pixel(&mut black, false);
        assert_eq!(black, [0.2, 0.4, 0.6, 0.5]);
        let mut white = [0.6, 0.7, 0.8, 0.5];
        remove_matte_pixel(&mut white, true);
        for (a, b) in white.into_iter().zip([0.2, 0.4, 0.6, 0.5]) {
            assert!((a - b).abs() < 1e-6);
        }
        for alpha in [0., 1.] {
            for white in [false, true] {
                let mut p = [-2., 3., 0.4, alpha];
                let before = p;
                remove_matte_pixel(&mut p, white);
                assert_eq!(p, before);
            }
        }
    }
    #[test]
    /// Reject a sparsely populated huge extent before dense work, preserving its original tiles and pixels.
    fn sparse_hostile_geometry_is_rejected_before_dense_row_or_tile_allocation() {
        let mut source = Surface::new(PixelFormat::RGBA32F);
        source.fill_rect(Rect::new(0, 0, 1, 1), &[0.1, 0.2, 0.3, 0.5]);
        source.fill_rect(Rect::new(65535, 65535, 65536, 65536), &[0.1, 0.2, 0.3, 0.5]);
        let count = source.tile_count();
        assert!(matches!(remove_black_matte_with(&source, Rect::new(0, 0, 65536, 65536), &Interrupt::NONE), Err(Error::WorkspaceLimit)));
        assert_eq!(source.tile_count(), count);
        assert_eq!(source.pixel(0, 0), vec![0.1, 0.2, 0.3, 0.5]);
    }
    #[test]
    /// Keep non-alpha and empty-region inputs unchanged and require cancelled matte work to publish nothing.
    fn no_alpha_empty_bounds_and_cancel_are_atomic() {
        for mode in [ColorMode::Rgb, ColorMode::Grayscale] {
            for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
                let format = PixelFormat::new(mode, depth, false);
                let mut source = Surface::new(format);
                let r = Rect::new(0, 0, 2, 2);
                source.fill_rect(r, &vec![0.25; format.channels()]);
                assert_eq!(remove_black_matte_with(&source, r, &Interrupt::NONE).unwrap().read_region(r), source.read_region(r));
            }
        }
        let mut source = Surface::new(PixelFormat::RGBA32F);
        let r = Rect::new(0, 0, 2048, 4);
        source.fill_rect(r, &[0.1, 0.2, 0.3, 0.5]);
        assert_eq!(remove_black_matte_with(&source, Rect::EMPTY, &Interrupt::NONE).unwrap().read_region(r), source.read_region(r));
        use std::sync::atomic::{AtomicUsize, Ordering};
        let checks = AtomicUsize::new(0);
        let cancel = || checks.fetch_add(1, Ordering::Relaxed) >= 4;
        let before = source.read_region(r);
        assert!(matches!(remove_black_matte_with(&source, r, &Interrupt::cancel_only(&cancel)), Err(Error::Cancelled)));
        assert_eq!(source.read_region(r), before);
    }
}

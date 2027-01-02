//! Free Transform: projective warps of surfaces.
//!
//! A transform is described by where the four corners of a source rectangle land (a quad). Scale,
//! rotate, skew and flips are affine special cases; Distort and Perspective use the full
//! homography. Warping is an inverse mapping with premultiplied-alpha sampling (nearest, bilinear
//! or Photoshop's Keys bicubic), processed per destination tile (in parallel on native) so memory stays
//! bounded by the tile working set. Reductions are pre-filtered with a proper resize first, each
//! source axis by its own scale, so shrinking a layer neither aliases nor blurs the axis that keeps
//! its size; a perspective map with Bicubic filters each pixel for its own scale (`per_pixel`).

use photocraft_color::PixelFormat;
pub use photocraft_geom::Interpolation as Interp;
use photocraft_geom::Rect;
use photocraft_raster::{Interrupt, Surface};

use crate::resample::{CropKeys, Resample};

mod per_pixel;

/// 3×3 projective matrix, row-major: `[x', y', w'] = H · [x, y, 1]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Homography(pub [f64; 9]);

impl Homography {
    pub const IDENTITY: Homography = Homography([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);

    pub fn is_identity(&self) -> bool {
        let m = &self.0;
        if m[8].abs() < 1e-12 {
            return false;
        }
        let w = m[8];
        ((m[0] / w) - 1.0).abs() < 1e-9
            && ((m[4] / w) - 1.0).abs() < 1e-9
            && (m[1] / w).abs() < 1e-9
            && (m[2] / w).abs() < 1e-9
            && (m[3] / w).abs() < 1e-9
            && (m[5] / w).abs() < 1e-9
            && (m[6] / w).abs() < 1e-9
            && (m[7] / w).abs() < 1e-9
    }

    pub fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        let m = &self.0;
        let w = m[6] * x + m[7] * y + m[8];
        ((m[0] * x + m[1] * y + m[2]) / w, (m[3] * x + m[4] * y + m[5]) / w)
    }

    /// The homogeneous `w` of `(x, y)`: its sign is the side of the horizon the point maps to
    /// (0 on the horizon itself).
    pub fn w(&self, x: f64, y: f64) -> f64 {
        let m = &self.0;
        m[6] * x + m[7] * y + m[8]
    }

    /// The Jacobian at `(x, y)`, row-major: how far the image moves per step along x and y.
    fn jacobian(&self, x: f64, y: f64) -> [f64; 4] {
        let (m, w, (u, v)) = (&self.0, self.w(x, y), self.apply(x, y));
        [(m[0] - m[6] * u) / w, (m[1] - m[7] * u) / w, (m[3] - m[6] * v) / w, (m[4] - m[7] * v) / w]
    }

    /// The side of the horizon (+1 or −1) that most corners of `r` (`[x0, y0, x1, y1]`) map to,
    /// the centre's on a tie. A Distort dragged past the horizon maps the rest of the source to the
    /// far side, where it would show as a mirrored copy wrapped round infinity; drawing keeps to
    /// this side, as Photoshop's does (#4863).
    pub fn front_side(&self, r: [f64; 4]) -> f64 {
        let ahead = [(r[0], r[1]), (r[2], r[1]), (r[2], r[3]), (r[0], r[3])].iter().filter(|(x, y)| self.w(*x, *y) > 0.0).count();
        match ahead {
            3 | 4 => 1.0,
            0 | 1 => -1.0,
            _ if self.w((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0) >= 0.0 => 1.0,
            _ => -1.0,
        }
    }

    pub fn mul(&self, o: &Homography) -> Homography {
        let (a, b) = (&self.0, &o.0);
        let mut r = [0.0; 9];
        for i in 0..3 {
            for j in 0..3 {
                r[i * 3 + j] = (0..3).map(|k| a[i * 3 + k] * b[k * 3 + j]).sum();
            }
        }
        Homography(r)
    }

    pub fn inverse(&self) -> Option<Homography> {
        let m = &self.0;
        let c = [
            m[4] * m[8] - m[5] * m[7],
            m[2] * m[7] - m[1] * m[8],
            m[1] * m[5] - m[2] * m[4],
            m[5] * m[6] - m[3] * m[8],
            m[0] * m[8] - m[2] * m[6],
            m[2] * m[3] - m[0] * m[5],
            m[3] * m[7] - m[4] * m[6],
            m[1] * m[6] - m[0] * m[7],
            m[0] * m[4] - m[1] * m[3],
        ];
        let det = m[0] * c[0] + m[1] * c[3] + m[2] * c[6];
        if det.abs() < 1e-12 {
            return None;
        }
        Some(Homography(c.map(|v| v / det)))
    }

    /// Unit square → quad (corners in order: (0,0), (1,0), (1,1), (0,1)).
    fn square_to_quad(q: [[f64; 2]; 4]) -> Option<Homography> {
        let [[x0, y0], [x1, y1], [x2, y2], [x3, y3]] = q;
        let (sx, sy) = (x0 - x1 + x2 - x3, y0 - y1 + y2 - y3);
        if sx.abs() < 1e-12 && sy.abs() < 1e-12 {
            // Affine.
            return Some(Homography([x1 - x0, x3 - x0, x0, y1 - y0, y3 - y0, y0, 0.0, 0.0, 1.0]));
        }
        let (dx1, dx2, dy1, dy2) = (x1 - x2, x3 - x2, y1 - y2, y3 - y2);
        let den = dx1 * dy2 - dx2 * dy1;
        if den.abs() < 1e-12 {
            return None;
        }
        let g = (sx * dy2 - dx2 * sy) / den;
        let h = (dx1 * sy - sx * dy1) / den;
        Some(Homography([x1 - x0 + g * x1, x3 - x0 + h * x3, x0, y1 - y0 + g * y1, y3 - y0 + h * y3, y0, g, h, 1.0]))
    }

    /// The transform taking rectangle `r` (x0, y0, x1, y1) onto `quad` (corners clockwise from
    /// top-left). `None` for degenerate quads.
    pub fn rect_to_quad(r: [f64; 4], quad: [[f64; 2]; 4]) -> Option<Homography> {
        let (w, h) = (r[2] - r[0], r[3] - r[1]);
        if w <= 0.0 || h <= 0.0 {
            return None;
        }
        let to_unit = Homography([1.0 / w, 0.0, -r[0] / w, 0.0, 1.0 / h, -r[1] / h, 0.0, 0.0, 1.0]);
        Some(Self::square_to_quad(quad)?.mul(&to_unit))
    }

    /// Approximate linear scale of the mapping near `(x, y)` (sqrt of the Jacobian determinant).
    pub fn local_scale(&self, x: f64, y: f64) -> f64 {
        let e = 0.5;
        let (a, b) = (self.apply(x - e, y), self.apply(x + e, y));
        let (c, d) = (self.apply(x, y - e), self.apply(x, y + e));
        let (jx, jy) = ((b.0 - a.0, b.1 - a.1), (d.0 - c.0, d.1 - c.1));
        (jx.0 * jy.1 - jx.1 * jy.0).abs().sqrt()
    }
}

/// The Image Size filter a method reduces with, or `None` for Nearest and Bilinear, which sample
/// the source directly.
fn reducer(interp: Interp) -> Option<Resample> {
    match interp {
        Interp::Nearest | Interp::Bilinear => None,
        Interp::Bicubic => Some(Resample::Bicubic),
        Interp::BicubicSmoother => Some(Resample::BicubicSmoother),
        Interp::BicubicSharper => Some(Resample::BicubicSharper),
        Interp::BicubicAutomatic => Some(Resample::BicubicAutomatic),
    }
}

/// The scale per axis of an affine `h` that keeps the axes of `r` (no rotation or skew, maybe a
/// flip), or `None` for any other, including one with any projective term.
fn axis_scales(h: &Homography, r: Rect) -> Option<(f64, f64)> {
    let m = &normalized(h)?.0;
    // Rounding leaves a trace of skew in a half turn. It counts by how far it moves the pixels of
    // `r`, which may lie far from the origin.
    let still = |v: f64, a: i32, b: i32| v.abs() * f64::from(a).abs().max(f64::from(b).abs()) < 1e-4;
    // A box moved as a rectangle and a quad has a scale a rounding error off 1: it keeps its size.
    let whole = |k: f64| if (k - 1.0).abs() < 1e-9 { 1.0 } else { k };
    // No projective term at all: a tiny one dropped here would move pixels far from the origin by many pixels.
    (still(m[1], r.y0, r.y1) && still(m[3], r.x0, r.x1) && m[6] == 0.0 && m[7] == 0.0).then(|| (whole(m[0].abs()), whole(m[4].abs())))
}

/// Whether `h` keeps the axes of `r` without skew: a scale, flip, half turn or quarter turn, with
/// no projective term. Rounding leaves a trace of rotation in a quarter turn; it counts only by
/// how far it moves the pixels of `r`.
fn axis_keeping(h: &Homography, r: Rect) -> bool {
    let Some(Homography(m)) = normalized(h) else { return false };
    let still = |v: f64, a: i32, b: i32| v.abs() * f64::from(a).abs().max(f64::from(b).abs()) < 1e-4;
    m[6] == 0.0 && m[7] == 0.0 && ((still(m[1], r.y0, r.y1) && still(m[3], r.x0, r.x1)) || (still(m[0], r.x0, r.x1) && still(m[4], r.y0, r.y1)))
}

/// The scale to reduce the source's x and y axes by before an affine `h` samples it, 1 for one that
/// doesn't shrink; `None` for a perspective map, whose scale changes over `r`. `one` is `h`'s
/// single scale √|det J|, which a uniform scale, turned or not, keeps for both axes.
fn affine_scales(h: &Homography, r: Rect, one: f64) -> Option<(f64, f64)> {
    // A quad can leave the projective terms at rounding level: compare what they do to w over `r`.
    let corners = [(r.x0, r.y0), (r.x1, r.y0), (r.x1, r.y1), (r.x0, r.y1)].map(|(x, y)| (f64::from(x), f64::from(y)));
    let [w, ..] = corners.map(|(x, y)| h.w(x, y));
    if !w.is_finite() || w == 0.0 || corners.iter().any(|&(x, y)| (h.w(x, y) - w).abs() > 1e-9 * w.abs()) {
        return None;
    }
    let j = h.jacobian(corners[0].0, corners[0].1);
    let off = |a: f64, b: f64| (a.hypot(b) - one).abs() > 1e-6 * one;
    if !off(j[0], j[2]) && !off(j[1], j[3]) {
        return Some((one, one));
    }
    Some(axis_factors(j, |f| if f > 0.0 && f < 0.999 { f.max(1.0 / 64.0) } else { 1.0 }))
}

/// The reduction of each source axis under a map with the Jacobian `j`, kept in range by `keep`: the
/// length of the axis's image. A map that squashes along a slant (a turned squash, a skew that also
/// flattens) shrinks a direction between the axes more than either; there both axes come down
/// together until no direction is left to shrink below √(σmin / σmax), what a single factor
/// √|det J| leaves, or below 50 %, where a plain cubic starts to alias, whichever is lower.
fn axis_factors(j: [f64; 4], keep: impl Fn(f64) -> f64) -> (f64, f64) {
    let (fx, fy) = (keep(j[0].hypot(j[2])), keep(j[1].hypot(j[3])));
    let (most, least) = stretches(j);
    let (_, left) = stretches([j[0] / fx, j[1] / fy, j[2] / fx, j[3] / fy]);
    let target = if most > 0.0 { (least / most).sqrt().min(0.5) } else { 0.0 };
    if left < target { (keep(fx * left / target), keep(fy * left / target)) } else { (fx, fy) }
}

/// How far the 2×2 matrix `j` stretches a unit step at most and at least (its singular values);
/// zeros for one that isn't finite.
fn stretches(j: [f64; 4]) -> (f64, f64) {
    // Scaled by the largest entry, so the squares can't overflow.
    let m = j.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    if !(m > 0.0 && j.iter().all(|v| v.is_finite())) {
        return (0.0, 0.0);
    }
    let [a, b, c, d] = j.map(|v| v / m);
    let (f, det) = (a * a + b * b + c * c + d * d, (a * d - b * c).abs());
    let most = ((f + (f * f - 4.0 * det * det).max(0.0).sqrt()) / 2.0).sqrt();
    (most * m, det / most * m)
}

/// `h` scaled so its last entry is 1 (the same map), or `None` when that entry is zero or not finite.
fn normalized(h: &Homography) -> Option<Homography> {
    let w = h.0[8];
    (w.is_finite() && w.abs() > 1e-12).then(|| Homography(h.0.map(|v| v / w)))
}

/// The Keys kernel (`a`, stretch) one axis samples with after any reduction: Bicubic's own, or
/// Smoother's or Sharper's at full scale.
fn sampling_kernel(method: Resample) -> (f64, f64) {
    match method {
        Resample::BicubicSmoother => (-0.625, 1.15),
        Resample::BicubicSharper => (-1.0, 1.05),
        _ => (-0.75, 1.0),
    }
}

/// The normalised weights of the Keys kernel `(a, stretch)` for a sample at `t` (0..1) past
/// source pixel `i`: the taps from `i + 1 − n` to `i + n`, `n` = ⌈2·stretch⌉ (at most 3).
fn keys_taps(t: f64, (a, stretch): (f64, f64)) -> ([f64; 6], i32) {
    let n = ((2.0 * stretch).ceil() as i32).clamp(2, 3);
    let mut w = [0.0; 6];
    let mut total = 0.0;
    for (k, wk) in w.iter_mut().enumerate().take((2 * n) as usize) {
        let x = (t - (k as i32 + 1 - n) as f64) / stretch;
        *wk = crate::resample::keys_weight(x, a);
        total += *wk;
    }
    if total.abs() > 1e-12 {
        w.iter_mut().for_each(|v| *v /= total);
    }
    (w, n)
}

/// Adds the source around `(u, v)` to `acc`, each axis weighed by its Keys kernel `(a, stretch)`;
/// `at` reads channel `c` of a source pixel.
fn sample_keys([u, v]: [f64; 2], [kernel_x, kernel_y]: [(f64, f64); 2], at: &impl Fn(i32, i32, usize) -> f64, acc: &mut [f64]) {
    let (ix, iy) = (u.floor() as i32, v.floor() as i32);
    let ((wx, nx), (wy, ny)) = (keys_taps(u - ix as f64, kernel_x), keys_taps(v - iy as f64, kernel_y));
    for (j, wyj) in wy.iter().enumerate().take((2 * ny) as usize) {
        for (i, wxi) in wx.iter().enumerate().take((2 * nx) as usize) {
            let k = wxi * wyj;
            for (c, s) in acc.iter_mut().enumerate() {
                *s += at(ix + 1 - nx + i as i32, iy + 1 - ny + j as i32, c) * k;
            }
        }
    }
}

/// Photoshop's Bicubic: the Keys cubic at a = −0.75 (Catmull-Rom is −0.5), the weights of the
/// four source pixels around a sample `t` (0..1) past the second. Measured on Photoshop 27.11's
/// Free Transform: a 200 % step edge matches within 0.5 levels; Catmull-Rom was 6 off.
pub(crate) fn bicubic(t: f64) -> [f64; 4] {
    const A: f64 = -0.75;
    let near = |x: f64| (A + 2.0) * x * x * x - (A + 3.0) * x * x + 1.0;
    let far = |x: f64| A * (x * x * x - 5.0 * x * x + 8.0 * x - 4.0);
    [far(1.0 + t), near(t), near(1.0 - t), far(2.0 - t)]
}

/// The weighted sum of the 4 × 4 pixels of `N` channels that start at `px[0]`, in rows of `width`
/// pixels. It adds in the order of the clamped loop in [`sample_bicubic`], so both give the same bits.
#[inline(always)]
fn bicubic_rows<const N: usize>(px: &[f32], width: usize, wx: &[f64; 4], wy: &[f64; 4]) -> [f64; N] {
    let mut sum = [0.0f64; N];
    for (row, wyj) in px.chunks(width * N).zip(wy) {
        for (p, wxi) in row[..4 * N].as_chunks::<N>().0.iter().zip(wx) {
            let k = wxi * wyj;
            for (s, v) in sum.iter_mut().zip(p) {
                *s += f64::from(*v) * k;
            }
        }
    }
    sum
}

/// The [`bicubic`] sum of the source pixels around `(u, v)`. `px` holds the pixels of `foot`; where all
/// 16 are inside, whole rows are read with one check each instead of clamping every pixel.
#[inline]
fn sample_bicubic([u, v]: [f64; 2], px: &[f32], foot: Rect, clamped: &impl Fn(i32, i32, usize) -> f64, acc: &mut [f64]) {
    let n = acc.len();
    let (ix, iy) = (u.floor() as i32, v.floor() as i32);
    let (wx, wy) = (bicubic(u - ix as f64), bicubic(v - iy as f64));
    if ix > foot.x0 && iy > foot.y0 && ix < foot.x1.saturating_sub(2) && iy < foot.y1.saturating_sub(2) {
        let width = foot.width() as usize;
        let rows = &px[((iy - 1 - foot.y0) as usize * width + (ix - 1 - foot.x0) as usize) * n..];
        match n {
            2 => return acc.copy_from_slice(&bicubic_rows::<2>(rows, width, &wx, &wy)),
            4 => return acc.copy_from_slice(&bicubic_rows::<4>(rows, width, &wx, &wy)),
            5 => return acc.copy_from_slice(&bicubic_rows::<5>(rows, width, &wx, &wy)),
            _ => {}
        }
    }
    for (j, wyj) in wy.iter().enumerate() {
        for (i, wxi) in wx.iter().enumerate() {
            let k = wxi * wyj;
            for (c, s) in acc.iter_mut().enumerate() {
                *s += clamped(ix - 1 + i as i32, iy - 1 + j as i32, c) * k;
            }
        }
    }
}

/// Warp `src` (its content inside `src_rect`) by `h` (source → destination document space).
/// The result has the same format as `src`, with alpha added if `src` had none; pixels outside
/// the warped quad are transparent.
pub fn warp_surface(src: &Surface, src_rect: Rect, h: &Homography, interp: Interp) -> Result<Surface, photocraft_raster::AllocationError> {
    warp(src, src_rect, h, interp, None, &Interrupt::NONE, WarpMode::Transform { canvas: None })
}

/// [`warp_surface`] for a smart object's cached image, moved because its source can't be drawn. Which
/// scales have hard edges is only measured for pixel layers, so here only 8-bit reductions do (#25183).
pub fn warp_smart_cache(src: &Surface, src_rect: Rect, h: &Homography, interp: Interp) -> Result<Surface, photocraft_raster::AllocationError> {
    warp(src, src_rect, h, interp, None, &Interrupt::NONE, WarpMode::SmartCache)
}

/// [`warp_surface`] for content whose canvas is `canvas` (a smart object's source): a bicubic
/// downscale's pre-reduction repeats the canvas edge instead of fading into transparency, so an
/// opaque edge stays opaque where the placed edge falls on a pixel boundary (#16932).
/// Bicubic by a perspective map repeats the content's own edge instead and draws the outline by
/// coverage alone, which keeps that edge opaque too.
pub fn warp_surface_in_canvas(
    src: &Surface,
    src_rect: Rect,
    h: &Homography,
    interp: Interp,
    canvas: Rect,
) -> Result<Surface, photocraft_raster::AllocationError> {
    warp(src, src_rect, h, interp, None, &Interrupt::NONE, WarpMode::Transform { canvas: Some(canvas) })
}

/// [`warp_surface_in_canvas`] keeping only the destination pixels inside `clip`.
pub fn warp_surface_in_canvas_clipped(
    src: &Surface,
    src_rect: Rect,
    h: &Homography,
    interp: Interp,
    canvas: Rect,
    clip: Rect,
) -> Result<Surface, photocraft_raster::AllocationError> {
    warp(src, src_rect, h, interp, Some(clip), &Interrupt::NONE, WarpMode::Transform { canvas: Some(canvas) })
}

/// [`warp_surface_in_canvas`] reporting progress per destination tile; `Ok(None)` once `ctl` is
/// cancelled.
pub fn warp_surface_in_canvas_with(
    src: &Surface,
    src_rect: Rect,
    h: &Homography,
    interp: Interp,
    canvas: Rect,
    ctl: &Interrupt,
) -> Result<Option<Surface>, photocraft_raster::AllocationError> {
    let out = warp(src, src_rect, h, interp, None, ctl, WarpMode::Transform { canvas: Some(canvas) })?;
    Ok((!ctl.cancelled()).then_some(out))
}

/// [`warp_surface`] reporting progress per destination tile; `Ok(None)` once `ctl` is cancelled.
pub fn warp_surface_with(
    src: &Surface,
    src_rect: Rect,
    h: &Homography,
    interp: Interp,
    ctl: &Interrupt,
) -> Result<Option<Surface>, photocraft_raster::AllocationError> {
    let out = warp(src, src_rect, h, interp, None, ctl, WarpMode::Transform { canvas: None })?;
    Ok((!ctl.cancelled()).then_some(out))
}

/// [`warp_surface`] keeping only the destination pixels inside `clip`. The work is bounded by
/// `clip` even when part of the source lies at or beyond the map's horizon (a Perspective Crop of a
/// layer that reaches far past the crop quad), which would make the full warped extent unbounded.
pub fn warp_surface_clipped(src: &Surface, src_rect: Rect, h: &Homography, interp: Interp, clip: Rect) -> Result<Surface, photocraft_raster::AllocationError> {
    warp(src, src_rect, h, interp, Some(clip), &Interrupt::NONE, WarpMode::Transform { canvas: None })
}

/// Perspective Crop's clipped warp. Bilinear reductions average the source pixels covered by each
/// output pixel, as Image Size does. The ordinary transform entry points keep direct Bilinear sampling.
pub fn warp_surface_clipped_for_crop(
    src: &Surface,
    src_rect: Rect,
    h: &Homography,
    interp: Interp,
    clip: Rect,
) -> Result<Surface, photocraft_raster::AllocationError> {
    warp(src, src_rect, h, interp, Some(clip), &Interrupt::NONE, WarpMode::Crop { method: Resample::Bilinear, canvas: None })
}

/// Crop-only Image Size methods. Existing direct samplers (including crop Bilinear reduction)
/// stay unchanged. Higher depths and non-axis-aligned maps retain their existing Bicubic path.
pub fn warp_surface_clipped_for_crop_method(
    src: &Surface,
    src_rect: Rect,
    h: &Homography,
    method: Resample,
    clip: Rect,
) -> Result<Surface, photocraft_raster::AllocationError> {
    crop_method_warp(src, src_rect, h, method, clip, None)
}

/// Crop method with document-canvas edge sampling for legacy Bicubic and U8 Keys.
pub fn warp_surface_clipped_for_crop_method_in_canvas(
    src: &Surface,
    src_rect: Rect,
    h: &Homography,
    method: Resample,
    clip: Rect,
    canvas: Rect,
) -> Result<Surface, photocraft_raster::AllocationError> {
    crop_method_warp(src, src_rect, h, method, clip, Some(canvas))
}

fn crop_method_warp(
    src: &Surface,
    src_rect: Rect,
    h: &Homography,
    method: Resample,
    clip: Rect,
    canvas: Option<Rect>,
) -> Result<Surface, photocraft_raster::AllocationError> {
    let interp = match method {
        Resample::Nearest => Interp::Nearest,
        Resample::Bilinear => Interp::Bilinear,
        _ => Interp::Bicubic,
    };
    let m = h.0;
    let measured_map = m.iter().all(|v| v.is_finite()) && m[8] != 0.0 && m[1] == 0.0 && m[3] == 0.0 && m[6] == 0.0 && m[7] == 0.0;
    let method = if src.format().sample == photocraft_color::SampleType::U8 && measured_map {
        method
    } else {
        match method {
            Resample::BicubicSmoother | Resample::BicubicSharper => Resample::Bicubic,
            _ => method,
        }
    };
    warp(src, src_rect, h, interp, Some(clip), &Interrupt::NONE, WarpMode::Crop { method, canvas })
}

/// Crop warp retaining the legacy canvas-edge Bicubic pre-reduction.
pub fn warp_surface_clipped_for_crop_in_canvas(
    src: &Surface,
    src_rect: Rect,
    h: &Homography,
    interp: Interp,
    clip: Rect,
    canvas: Rect,
) -> Result<Surface, photocraft_raster::AllocationError> {
    warp(src, src_rect, h, interp, Some(clip), &Interrupt::NONE, WarpMode::Crop { method: Resample::Bilinear, canvas: Some(canvas) })
}

/// Is `q` (TL, TR, BR, BL) a usable Perspective Crop quad: finite, strictly convex with every
/// corner angle above ~0.06°, wound clockwise on screen (y down) and at least 1 px² in area?
pub fn convex_quad(q: &[[f64; 2]; 4]) -> bool {
    if q.iter().flatten().any(|v| !v.is_finite()) {
        return false;
    }
    let mut area2 = 0.0;
    for i in 0..4 {
        let (a, b, c) = (q[i], q[(i + 1) % 4], q[(i + 2) % 4]);
        let (e1, e2) = ([b[0] - a[0], b[1] - a[1]], [c[0] - b[0], c[1] - b[1]]);
        let cross = e1[0] * e2[1] - e1[1] * e2[0];
        // sin(turn) = cross / (|e1| |e2|): positive (clockwise on screen) and not a straight angle.
        if cross.is_nan() || cross <= 1e-3 * e1[0].hypot(e1[1]) * e2[0].hypot(e2[1]) {
            return false;
        }
        area2 += a[0] * b[1] - b[0] * a[1];
    }
    area2.is_finite() && area2 >= 2.0
}

/// Is `q` (TL, TR, BR, BL) a usable Perspective Crop quad in either winding: a [`convex_quad`],
/// or one wound counter-clockwise on screen (a box flipped on one axis, which crops mirrored,
/// #12489) with the same corner angle and area limits? Self-crossing, degenerate and non-finite
/// quads are not. The Perspective Warp steps keep the clockwise-only [`convex_quad`].
pub fn convex_quad_any_winding(q: &[[f64; 2]; 4]) -> bool {
    let [tl, tr, br, bl] = *q;
    convex_quad(q) || convex_quad(&[tl, bl, br, tr])
}

/// The output size a Perspective Crop of `q` (TL, TR, BR, BL) takes when none is given: the mean
/// length of the top and bottom edges by the mean length of the left and right edges.
pub fn quad_size(q: &[[f64; 2]; 4]) -> (f64, f64) {
    let len = |a: [f64; 2], b: [f64; 2]| (b[0] - a[0]).hypot(b[1] - a[1]);
    let [tl, tr, br, bl] = *q;
    ((len(tl, tr) + len(bl, br)) / 2.0, (len(tl, bl) + len(tr, br)) / 2.0)
}

/// Treat a depth change below two parts per thousand along either axis as effectively parallel.
/// This covers click error around almost rectangular quads and keeps the measured perspective cases.
const MIN_FORESHORTENING: f64 = 0.002;
/// How many times larger or smaller than the quad's longest edge an estimated side may be.
const MAX_ESTIMATE_RATIO: f64 = 4.0;

/// The free output size of a Perspective Crop of `q` (TL, TR, BR, BL) in an image centred on
/// `center`: the rectangle the quad shows in perspective, or its longest edges when the sides
/// are effectively parallel or the estimate has no real, plausible solution. Plausibility is
/// judged on the horizontal-only scale; a both-axis size past [`MAX_ESTIMATE_RATIO`] times the
/// longest edges is scaled down to that limit with its proportions kept, so a strongly
/// foreshortened quad still grows instead of dropping back to its edges.
pub fn quad_free_size(q: &[[f64; 2]; 4], center: [f64; 2]) -> (f64, f64) {
    let len = |a: [f64; 2], b: [f64; 2]| (b[0] - a[0]).hypot(b[1] - a[1]);
    let [tl, tr, br, bl] = *q;
    let (edge_w, edge_h) = (len(tl, tr).max(len(bl, br)), len(tl, bl).max(len(tr, br)));
    let near = |v: f64, edge: f64| v.is_finite() && v >= edge / MAX_ESTIMATE_RATIO && v <= edge * MAX_ESTIMATE_RATIO;
    match perspective_estimate(q, center) {
        Some((width, horizontal, aspect)) if near(horizontal, edge_w) && near(horizontal / aspect, edge_h) => {
            let width = width.min(edge_w * MAX_ESTIMATE_RATIO).min(edge_h * MAX_ESTIMATE_RATIO * aspect);
            (width, width / aspect)
        }
        _ => (edge_w, edge_h),
    }
}

/// The width, the horizontal-only width and the aspect ratio of the rectangle `q` shows. At each
/// corner the width keeps enough samples for both axes of the unit-square-to-quad map; the
/// horizontal-only width looks at the horizontal axis alone. The aspect ratio is recovered
/// with the principal point at `center` (Zhang and He,
/// "Whiteboard scanning and image enhancement", 2007). `None` when two sides are nearly parallel,
/// which leaves the focal length undefined.
fn perspective_estimate(q: &[[f64; 2]; 4], [cx, cy]: [f64; 2]) -> Option<(f64, f64, f64)> {
    let Homography([a, b, _, d, e, _, g, h, _]) = Homography::rect_to_quad([0.0, 0.0, 1.0, 1.0], *q)?;
    if g.abs().min(h.abs()) < MIN_FORESHORTENING {
        return None;
    }
    let (ux, uy, vx, vy) = (a - g * cx, d - g * cy, b - h * cx, e - h * cy);
    let focal2 = -(ux * vx + uy * vy) / (g * h);
    if !focal2.is_finite() || focal2 <= 0.0 {
        return None;
    }
    let focal = focal2.sqrt();
    let aspect = ux.hypot(uy).hypot(g * focal) / vx.hypot(vy).hypot(h * focal);
    let widths_at = |[s, t]: [f64; 2], [x, y]: [f64; 2]| {
        let depth = 1.0 + g * s + h * t;
        let horizontal = (a - x * g).hypot(d - y * g) / depth;
        let vertical = (b - x * h).hypot(e - y * h) / depth;
        (horizontal.max(vertical * aspect), horizontal)
    };
    let [tl, tr, br, bl] = *q;
    let corners = [widths_at([0.0, 0.0], tl), widths_at([1.0, 0.0], tr), widths_at([1.0, 1.0], br), widths_at([0.0, 1.0], bl)];
    let (width, horizontal) = corners.into_iter().fold((0.0, 0.0), |(w, hw), (cw, chw)| (f64::max(w, cw), f64::max(hw, chw)));
    Some((width, horizontal, aspect))
}

/// The homography taking the quad `q` (TL, TR, BR, BL) onto the rectangle (0, 0)–(`w`, `h`), corner
/// to corner: the inverse of the unit-square-to-quad map (Heckbert, "Fundamentals of Texture
/// Mapping and Image Warping", 1989, §2.2.3) scaled to the rectangle. `None` when `q` isn't a
/// [`convex_quad_any_winding`] or the size isn't positive. A quad wound counter-clockwise maps
/// mirrored, each corner onto its own rectangle corner.
pub fn quad_to_rect(q: &[[f64; 2]; 4], w: f64, h: f64) -> Option<Homography> {
    if !(convex_quad_any_winding(q) && w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
        return None;
    }
    Homography::rect_to_quad([0.0, 0.0, w, h], *q)?.inverse()
}

/// The destination rectangle [`warp_surface`] fills for `src_rect` under `h`: the warped corners
/// plus a pixel for filter support, each side clamped to ±2²⁰. `None` when a corner maps to
/// infinity (the result is then empty). Use [`warp_output_size`] to price the full result before
/// admitting a transform: clipping these bounds must not hide an excessive scale.
pub fn warp_output_bounds(src_rect: Rect, h: &Homography) -> Option<Rect> {
    corner_bounds(&warp_corners(src_rect, h)?, 1)
}

/// Unclipped output dimensions, including the same filter support as [`warp_output_bounds`].
/// Position does not affect the price, so translating a small layer far away stays cheap.
/// Unrepresentable or non-finite dimensions saturate at `u64::MAX`, allowing a caller to refuse
/// the warp with a saturating pixel-budget comparison. Empty and singular inputs have no output.
pub fn warp_output_size(src_rect: Rect, h: &Homography) -> Option<(u64, u64)> {
    let corners = warp_corners(src_rect, h)?;
    if !corners.iter().all(|(x, y)| x.is_finite() && y.is_finite()) {
        return Some((u64::MAX, u64::MAX));
    }
    let x0 = corners.iter().map(|c| c.0).fold(f64::MAX, f64::min).floor();
    let y0 = corners.iter().map(|c| c.1).fold(f64::MAX, f64::min).floor();
    let x1 = corners.iter().map(|c| c.0).fold(f64::MIN, f64::max).ceil();
    let y1 = corners.iter().map(|c| c.1).fold(f64::MIN, f64::max).ceil();
    // Float-to-integer casts saturate, including when the finite endpoints' difference overflows.
    Some((((x1 - x0) as u64).saturating_add(2), ((y1 - y0) as u64).saturating_add(2)))
}

/// The farthest from the origin (px) [`warp_surface`] places a pixel: each side of
/// [`warp_output_bounds`] is clamped to ±2²⁰.
pub const WARP_REACH: i32 = 1 << 20;

/// Would [`warp_surface`] clip the result of warping `src_rect` by `h`: does a warped corner land
/// past [`WARP_REACH`], whether the result is that large or only placed that far out? A caller
/// refuses such a warp rather than lose the pixels beyond it. Empty and singular inputs have no
/// output to clip.
pub fn warp_output_clipped(src_rect: Rect, h: &Homography) -> bool {
    let Some(corners) = warp_corners(src_rect, h) else { return false };
    let lim = f64::from(WARP_REACH);
    let within = |v: f64| v.is_finite() && v.floor() >= -lim && v.ceil() <= lim;
    !corners.iter().all(|&(x, y)| within(x) && within(y))
}

fn warp_corners(src_rect: Rect, h: &Homography) -> Option<[(f64, f64); 4]> {
    if src_rect.is_empty() || h.inverse().is_none() {
        return None;
    }
    Some(
        [(src_rect.x0, src_rect.y0), (src_rect.x1, src_rect.y0), (src_rect.x1, src_rect.y1), (src_rect.x0, src_rect.y1)]
            .map(|(x, y)| h.apply(x as f64, y as f64)),
    )
}

/// The pixel rectangle over the warped corners, with the requested filter support, each side
/// clamped to [`WARP_REACH`]; `None` when a corner is not finite.
fn corner_bounds(corners: &[(f64, f64); 4], support: i32) -> Option<Rect> {
    if !corners.iter().all(|c| c.0.is_finite() && c.1.is_finite()) {
        return None;
    }
    let lim = f64::from(WARP_REACH);
    let bx0 = corners.iter().map(|c| c.0).fold(f64::MAX, f64::min).floor().max(-lim) as i32 - support;
    let by0 = corners.iter().map(|c| c.1).fold(f64::MAX, f64::min).floor().max(-lim) as i32 - support;
    let bx1 = corners.iter().map(|c| c.0).fold(f64::MIN, f64::max).ceil().min(lim) as i32 + support;
    let by1 = corners.iter().map(|c| c.1).fold(f64::MIN, f64::max).ceil().min(lim) as i32 + support;
    Some(Rect::new(bx0, by0, bx1, by1))
}

/// The destination rectangle of a smooth rotation, skew, distort or perspective: columns from the
/// rounded leftmost to the rounded rightmost corner, rows from the row holding the top corner to
/// the row holding the bottom one. A sliver past the rounded column edge is dropped and the
/// coverage of a corner never spills into the next column or row: the reference application's
/// bounds for these transforms (measured for rotations, skews, a distort and a perspective, #17885).
/// A result too narrow to round to a column keeps the columns it touches.
fn rotated_bounds(corners: &[(f64, f64); 4]) -> Option<Rect> {
    if !corners.iter().all(|c| c.0.is_finite() && c.1.is_finite()) {
        return None;
    }
    // A quarter turn's sine and cosine leave its corners a hair off whole pixels: that adds no row.
    const HAIR: f64 = 1e-6;
    let lim = f64::from(WARP_REACH);
    let side = |v: f64| v.clamp(-lim, lim) as i32;
    let span = |axis: fn(&(f64, f64)) -> f64| {
        let lo = corners.iter().map(axis).fold(f64::MAX, f64::min);
        let hi = corners.iter().map(axis).fold(f64::MIN, f64::max);
        (lo, hi, side((lo + HAIR).floor()), side((hi - HAIR).ceil()))
    };
    let (x_lo, x_hi, touched_x0, touched_x1) = span(|c| c.0);
    let (_, _, y0, y1) = span(|c| c.1);
    let (x0, x1) = (side(x_lo.round()), side(x_hi.round()));
    Some(if x0 < x1 { Rect::new(x0, y0, x1, y1) } else { Rect::new(touched_x0, y0, touched_x1, y1) })
}

/// The pixel rectangle between the rounded corner extents, each side clamped to [`WARP_REACH`];
/// `None` when a corner is not finite. An ordinary axis-aligned Free Transform scale uses these
/// bounds with hard, opaque edge pixels (#25183). Halves round up, also below zero, as measured:
/// an edge at -5.5 is drawn at -5.
fn rounded_bounds(corners: &[(f64, f64); 4]) -> Option<Rect> {
    if !corners.iter().all(|c| c.0.is_finite() && c.1.is_finite()) {
        return None;
    }
    let lim = f64::from(WARP_REACH);
    let bx0 = (corners.iter().map(|c| c.0).fold(f64::MAX, f64::min) + 0.5).floor().clamp(-lim, lim) as i32;
    let by0 = (corners.iter().map(|c| c.1).fold(f64::MAX, f64::min) + 0.5).floor().clamp(-lim, lim) as i32;
    let bx1 = (corners.iter().map(|c| c.0).fold(f64::MIN, f64::max) + 0.5).floor().clamp(-lim, lim) as i32;
    let by1 = (corners.iter().map(|c| c.1).fold(f64::MIN, f64::max) + 0.5).floor().clamp(-lim, lim) as i32;
    Some(Rect::new(bx0, by0, bx1, by1))
}

/// A convex quad clipped against four pixel edges needs at most twelve stored vertices,
/// including coincident boundary intersections. Keep this scratch on the stack, not per-pixel heap allocations.
#[derive(Clone, Copy)]
struct CropPolygon {
    points: [(f64, f64); 12],
    len: usize,
}

impl CropPolygon {
    fn quad(points: [(f64, f64); 4]) -> Self {
        let mut polygon = Self { points: [(0.0, 0.0); 12], len: 4 };
        polygon.points[..4].copy_from_slice(&points);
        polygon
    }

    fn push(&mut self, point: (f64, f64)) -> Result<(), photocraft_raster::AllocationError> {
        let slot = self.points.get_mut(self.len).ok_or(photocraft_raster::AllocationError::SizeOverflow)?;
        *slot = point;
        self.len += 1;
        Ok(())
    }

    fn clip(&mut self, distance: impl Fn((f64, f64)) -> f64) -> Result<(), photocraft_raster::AllocationError> {
        let points = self.points.get(..self.len).ok_or(photocraft_raster::AllocationError::SizeOverflow)?;
        let Some(mut previous) = points.last().copied() else { return Ok(()) };
        let mut previous_distance = distance(previous);
        let mut out = Self { points: [(0.0, 0.0); 12], len: 0 };
        for &current in points {
            let current_distance = distance(current);
            if (previous_distance >= 0.0) != (current_distance >= 0.0) {
                let t = previous_distance / (previous_distance - current_distance);
                out.push(((current.0 - previous.0).mul_add(t, previous.0), (current.1 - previous.1).mul_add(t, previous.1)))?;
            }
            if current_distance >= 0.0 {
                out.push(current)?;
            }
            previous = current;
            previous_distance = current_distance;
        }
        *self = out;
        Ok(())
    }

    fn area(&self) -> Result<f64, photocraft_raster::AllocationError> {
        let points = self.points.get(..self.len).ok_or(photocraft_raster::AllocationError::SizeOverflow)?;
        let Some(&(x, y)) = points.first() else { return Ok(0.0) };
        // Translate before the cross products: a small footprint may sit far from the origin.
        let twice: f64 = points.windows(2).map(|p| (p[0].0 - x) * (p[1].1 - y) - (p[0].1 - y) * (p[1].0 - x)).sum();
        let area = twice.abs() * 0.5;
        if area.is_finite() { Ok(area) } else { Err(photocraft_raster::AllocationError::SizeOverflow) }
    }
}

#[derive(Clone, Copy)]
struct CropBilinearPlan {
    points: [(f64, f64); 4],
    /// Inward edge half-planes relative to points[0]: (normal x, normal y, offset).
    planes: [(f64, f64, f64); 4],
    bounds: Rect,
    lo: [f64; 2],
    hi: [f64; 2],
    inverse_area: f64,
    axis_aligned: bool,
    samples: usize,
}

impl CropBilinearPlan {
    fn weight(&self, x: i32, y: i32) -> Result<f64, photocraft_raster::AllocationError> {
        let (x, y) = (f64::from(x), f64::from(y));
        if self.axis_aligned {
            // Fully covered source pixels retain uniform box weights. Fractional boundary pixels
            // contribute only their actual area; outside-source area is never clamped onto an edge.
            let width = (self.hi[0].min(x + 1.0) - self.lo[0].max(x)).max(0.0);
            let height = (self.hi[1].min(y + 1.0) - self.lo[1].max(y)).max(0.0);
            return Ok(width * height * self.inverse_area);
        }
        // Classify the unit cell against the quad first. Only an edge that crosses the cell
        // can change its coverage, so clip the cell against those edges alone.
        let (dx, dy) = (x - self.points[0].0, y - self.points[0].1);
        let mut distances = [0.0; 4];
        let mut boundary = 0u8;
        for (i, &(nx, ny, offset)) in self.planes.iter().enumerate() {
            let distance = nx.mul_add(dx, ny.mul_add(dy, offset));
            if distance + nx.max(0.0) + ny.max(0.0) <= 0.0 {
                return Ok(0.0);
            }
            if distance + nx.min(0.0) + ny.min(0.0) < 0.0 {
                distances[i] = distance;
                boundary |= 1 << i;
            }
        }
        if boundary == 0 {
            return Ok(self.inverse_area);
        }
        let mut cell = CropPolygon::quad([(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]);
        for (i, (&(nx, ny, _), distance)) in self.planes.iter().zip(distances).enumerate() {
            if boundary & (1 << i) != 0 {
                cell.clip(|(u, v)| nx.mul_add(u, ny.mul_add(v, distance)))?;
                if cell.len < 3 {
                    return Ok(0.0);
                }
            }
        }
        Ok(cell.area()?.min(1.0) * self.inverse_area)
    }
}

fn crop_bilinear_plan(inv: &Homography, x: i32, y: i32, src: Rect) -> Result<Option<CropBilinearPlan>, photocraft_raster::AllocationError> {
    let (x, y) = (f64::from(x), f64::from(y));
    let corners = [(x, y), (x + 1.0, y), (x + 1.0, y + 1.0), (x, y + 1.0)];
    let points = corners.map(|(x, y)| inv.apply(x, y));
    // Leave room for endpoint arithmetic before converting a hostile projective coordinate to an integer.
    const LIMIT: f64 = (i64::MAX / 4) as f64;
    if src.is_empty() || points.iter().any(|(u, v)| !u.is_finite() || !v.is_finite() || u.abs() > LIMIT || v.abs() > LIMIT) {
        return Err(photocraft_raster::AllocationError::SizeOverflow);
    }
    let lo = [points.iter().map(|p| p.0).fold(f64::INFINITY, f64::min), points.iter().map(|p| p.1).fold(f64::INFINITY, f64::min)];
    let hi = [points.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max), points.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max)];
    if hi[0] - lo[0] <= 2.0 + 1e-9 && hi[1] - lo[1] <= 2.0 + 1e-9 {
        return Ok(None);
    }
    // A projective horizon inside this pixel has no bounded convex source footprint.
    let w = corners.map(|(x, y)| inv.w(x, y));
    if !w.iter().all(|v| v.is_finite() && *v > 0.0) && !w.iter().all(|v| v.is_finite() && *v < 0.0) {
        return Err(photocraft_raster::AllocationError::SizeOverflow);
    }
    let area = CropPolygon::quad(points).area()?;
    if area <= 0.0 || !area.recip().is_finite() {
        return Err(photocraft_raster::AllocationError::SizeOverflow);
    }
    let bounds = Rect::new(
        lo[0].floor().clamp(f64::from(src.x0), f64::from(src.x1)) as i32,
        lo[1].floor().clamp(f64::from(src.y0), f64::from(src.y1)) as i32,
        hi[0].ceil().clamp(f64::from(src.x0), f64::from(src.x1)) as i32,
        hi[1].ceil().clamp(f64::from(src.y0), f64::from(src.y1)) as i32,
    );
    let width = usize::try_from(i64::from(bounds.x1) - i64::from(bounds.x0)).map_err(|_| photocraft_raster::AllocationError::SizeOverflow)?;
    let height = usize::try_from(i64::from(bounds.y1) - i64::from(bounds.y0)).map_err(|_| photocraft_raster::AllocationError::SizeOverflow)?;
    let samples = width.checked_mul(height).ok_or(photocraft_raster::AllocationError::SizeOverflow)?;
    let axis_aligned = points.iter().zip(points.iter().cycle().skip(1)).all(|(a, b)| a.0 == b.0 || a.1 == b.1);
    let mut planes = [(0.0, 0.0, 0.0); 4];
    if !axis_aligned {
        let [a, b, c, d] = points;
        let signed = (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0) + (c.0 - a.0) * (d.1 - a.1) - (c.1 - a.1) * (d.0 - a.0);
        let winding = if signed >= 0.0 { 1.0 } else { -1.0 };
        for ((a, b), plane) in points.iter().zip(points.iter().cycle().skip(1)).zip(&mut planes) {
            let (nx, ny) = ((a.1 - b.1) * winding, (b.0 - a.0) * winding);
            *plane = (nx, ny, nx.mul_add(points[0].0 - a.0, ny * (points[0].1 - a.1)));
        }
    }
    Ok(Some(CropBilinearPlan { points, planes, bounds, lo, hi, inverse_area: area.recip(), axis_aligned, samples }))
}

/// Weights already include source coverage, normalized by the whole mapped footprint (transparent outside).
fn sample_crop_bilinear(plan: CropBilinearPlan, at: &impl Fn(i32, i32, usize) -> f64, acc: &mut [f64]) -> Result<(), photocraft_raster::AllocationError> {
    for y in plan.bounds.y0..plan.bounds.y1 {
        for x in plan.bounds.x0..plan.bounds.x1 {
            let weight = plan.weight(x, y)?;
            if weight <= 0.0 {
                continue;
            }
            for (channel, value) in acc.iter_mut().enumerate() {
                *value += at(x, y, channel) * weight;
            }
        }
    }
    Ok(())
}

/// Which entry point [`warp`] serves.
#[derive(Clone, Copy)]
enum WarpMode {
    /// Free Transform and the other ordinary warps: Bilinear samples directly and the Bicubic
    /// pre-reduction fades into transparency outside the layer. With the content's `canvas`
    /// (a smart object's source), the pre-reduction repeats the canvas edge instead (#16932).
    Transform { canvas: Option<Rect> },
    /// A smart object's cached image standing in for its source: Free Transform's sampling, with
    /// hard scale edges only for an 8-bit reduction.
    SmartCache,
    /// Perspective Crop with its Image Size `method`. With the document's `canvas`, the Bicubic
    /// pre-reduction repeats the canvas edge (#18072).
    Crop { method: Resample, canvas: Option<Rect> },
}

/// Price a crop Keys footprint before visiting source pixels. The caller shares this
/// source-visit budget across its destination tile, including deeply reduced sparse inputs.
fn sample_crop_keys(
    keys: CropKeys,
    position: [f64; 2],
    scale: [f64; 2],
    src_rect: Rect,
    at: &impl Fn(i32, i32, usize) -> f64,
    acc: &mut [f64],
    samples: &mut usize,
) -> Result<(), photocraft_raster::AllocationError> {
    let [u, v] = position;
    let [sx, sy] = scale;
    let n = acc.len();
    let xs = keys.spans(u, sx, (src_rect.x0, src_rect.x1 - 1))?;
    let ys = keys.spans(v, sy, (src_rect.y0, src_rect.y1 - 1))?;
    let count = |spans: &[crate::resample::CropKeySpan]| -> usize {
        spans.iter().filter(|s| s.weight != 0.0).fold(0usize, |n, s| n.saturating_add((i64::from(s.end) - i64::from(s.start)).max(0) as usize))
    };
    *samples = (*samples).saturating_add(count(&xs).saturating_mul(count(&ys)));
    if *samples > 1 << 26 {
        return Err(photocraft_raster::AllocationError::SizeOverflow);
    }
    for ys in ys.iter().filter(|s| s.weight != 0.0) {
        for xs in xs.iter().filter(|s| s.weight != 0.0) {
            for yy in ys.start..ys.end {
                for xx in xs.start..xs.end {
                    for (c, value) in acc.iter_mut().enumerate().take(n) {
                        *value += at(xx, yy, c) * xs.weight * ys.weight;
                    }
                }
            }
        }
    }
    Ok(())
}

/// Reuse Image Size's initial box averages for deep reductions. Retain at most
/// the current 24 kernel rows, each bounded by 24 taps per destination tile column.
#[derive(Default)]
struct CropBoxCache {
    rows: Vec<CropBoxRow>,
    samples: usize,
}

struct CropBoxRow {
    bounds: (i32, i32),
    boxes: std::collections::HashMap<(i32, i32), [f64; 8]>,
}

impl CropBoxCache {
    fn sum(
        &mut self,
        x: crate::resample::CropKeySpan,
        y: crate::resample::CropKeySpan,
        at: &impl Fn(i32, i32, usize) -> f64,
        channels: usize,
    ) -> Result<[f64; 8], photocraft_raster::AllocationError> {
        use photocraft_raster::AllocationError;
        let bounds = (y.start, y.end);
        let row = match self.rows.iter().position(|row| row.bounds == bounds) {
            Some(i) => i,
            None => {
                if self.rows.len() >= 24 {
                    return Err(AllocationError::SizeOverflow);
                }
                self.rows.try_reserve(1).map_err(|_| AllocationError::NotEnoughMemory { bytes: 24 * std::mem::size_of::<CropBoxRow>() })?;
                self.rows.push(CropBoxRow { bounds, boxes: std::collections::HashMap::new() });
                self.rows.len() - 1
            }
        };
        let row = self.rows.get_mut(row).ok_or(AllocationError::SizeOverflow)?;
        let key = (x.start, x.end);
        if let Some(sum) = row.boxes.get(&key) {
            return Ok(*sum);
        }
        // Capacity limits memoization, not valid input. Today's axis-aligned maps
        // repeat X across destination rows; a future map may shift it while retaining Y.
        const BOXES: usize = 24 * photocraft_geom::TILE_SIZE as usize;
        let memoize = row.boxes.len() < BOXES;
        if channels > 8 {
            return Err(AllocationError::SizeOverflow);
        }
        let width = usize::try_from(i64::from(x.end) - i64::from(x.start)).map_err(|_| AllocationError::SizeOverflow)?;
        let height = usize::try_from(i64::from(y.end) - i64::from(y.start)).map_err(|_| AllocationError::SizeOverflow)?;
        self.samples = width.checked_mul(height).and_then(|n| self.samples.checked_add(n)).ok_or(AllocationError::SizeOverflow)?;
        if self.samples > 1 << 26 {
            return Err(AllocationError::SizeOverflow);
        }
        if memoize {
            row.boxes.try_reserve(1).map_err(|_| AllocationError::NotEnoughMemory { bytes: BOXES * std::mem::size_of::<((i32, i32), [f64; 8])>() })?;
        }
        let mut sum = [0.0; 8];
        for yy in y.start..y.end {
            for xx in x.start..x.end {
                for (c, value) in sum.iter_mut().take(channels).enumerate() {
                    *value += at(xx, yy, c);
                }
            }
        }
        if memoize {
            row.boxes.insert(key, sum);
        }
        Ok(sum)
    }
}

fn sample_cached_crop_keys(
    keys: CropKeys,
    position: [f64; 2],
    scale: [f64; 2],
    src_rect: Rect,
    at: &impl Fn(i32, i32, usize) -> f64,
    acc: &mut [f64],
    cache: &mut CropBoxCache,
) -> Result<(), photocraft_raster::AllocationError> {
    if scale[0] >= 0.25 && scale[1] >= 0.25 {
        return sample_crop_keys(keys, position, scale, src_rect, at, acc, &mut cache.samples);
    }
    let xs = keys.spans(position[0], scale[0], (src_rect.x0, src_rect.x1 - 1))?;
    let ys = keys.spans(position[1], scale[1], (src_rect.y0, src_rect.y1 - 1))?;
    cache.rows.retain(|row| ys.iter().any(|y| y.weight != 0.0 && row.bounds == (y.start, y.end)));
    for y in ys.iter().filter(|s| s.weight != 0.0) {
        for x in xs.iter().filter(|s| s.weight != 0.0) {
            let sum = cache.sum(*x, *y, at, acc.len())?;
            for (value, sum) in acc.iter_mut().zip(sum) {
                *value += sum * x.weight * y.weight;
            }
        }
    }
    Ok(())
}

/// A Keys kernel can reach content even when its centre misses the direct sampler's one-pixel margin.
/// This is a conservative support check: span generation and the selected edge policy still decide each weight.
fn crop_keys_overlap(keys: CropKeys, position: [f64; 2], scale: [f64; 2], content: Rect) -> bool {
    let [u, v] = position;
    let [rx, ry] = [keys.reach(scale[0]), keys.reach(scale[1])];
    u + rx >= f64::from(content.x0) && v + ry >= f64::from(content.y0) && u - rx < f64::from(content.x1) && v - ry < f64::from(content.y1)
}

/// The source footprint of destination tile `t`: its corners mapped back (of the part in front of
/// the inverse horizon, when the forward w keeps one sign `side`), padded by `halo` for the filter,
/// within `src_rect`; all of `src_rect` for a tile straddling the horizon. Empty when no part of
/// the tile samples the source.
fn footprint(t: &Rect, inv: &Homography, side: Option<f64>, w_lo: f64, src_rect: Rect, halo: i32) -> Rect {
    let tc = [(t.x0, t.y0), (t.x1, t.y0), (t.x1, t.y1), (t.x0, t.y1)].map(|(x, y)| (x as f64, y as f64));
    let wc = tc.map(|(x, y)| inv.0[6] * x + inv.0[7] * y + inv.0[8]);
    let poly = match side {
        // Sutherland-Hodgman against `s * w >= w_lo`.
        Some(s) => {
            let d = wc.map(|w| s * w - w_lo);
            let mut poly = Vec::with_capacity(5);
            for (i, (&p, &dp)) in tc.iter().zip(&d).enumerate() {
                let (q, dq) = (tc[(i + 1) % 4], d[(i + 1) % 4]);
                if dp >= 0.0 {
                    poly.push(p);
                }
                if (dp >= 0.0) != (dq >= 0.0) {
                    let k = dp / (dp - dq);
                    poly.push((p.0 + (q.0 - p.0) * k, p.1 + (q.1 - p.1) * k));
                }
            }
            poly
        }
        None => tc.to_vec(),
    };
    if poly.is_empty() {
        return Rect::EMPTY;
    }
    let fp: Vec<(f64, f64)> = poly.iter().map(|&(x, y)| inv.apply(x, y)).collect();
    let fx0 = (fp.iter().map(|c| c.0).fold(f64::MAX, f64::min).floor() as i32).saturating_sub(halo);
    let fy0 = (fp.iter().map(|c| c.1).fold(f64::MAX, f64::min).floor() as i32).saturating_sub(halo);
    let fx1 = (fp.iter().map(|c| c.0).fold(f64::MIN, f64::max).ceil() as i32).saturating_add(halo);
    let fy1 = (fp.iter().map(|c| c.1).fold(f64::MIN, f64::max).ceil() as i32).saturating_add(halo);
    // Without a one-signed forward w, a tile straddling the inverse horizon has no bounded footprint.
    let straddles = side.is_none() && wc.iter().any(|w| *w <= 0.0) && wc.iter().any(|w| *w >= 0.0);
    if straddles { src_rect } else { Rect::new(fx0, fy0, fx1, fy1).intersect(&src_rect) }
}

/// A cancelled `ctl` skips the remaining tiles; the caller discards the result.
fn warp(
    src: &Surface,
    src_rect: Rect,
    h: &Homography,
    interp: Interp,
    clip: Option<Rect>,
    ctl: &Interrupt,
    mode: WarpMode,
) -> Result<Surface, photocraft_raster::AllocationError> {
    let (crop_method, canvas) = match mode {
        WarpMode::Transform { canvas } => (None, canvas),
        WarpMode::SmartCache => (None, None),
        WarpMode::Crop { method, canvas } => (Some(method), canvas),
    };
    let crop_bilinear = crop_method == Some(Resample::Bilinear) && interp == Interp::Bilinear;
    let sx = (h.0[0] / h.0[8]).abs();
    let sy = (h.0[4] / h.0[8]).abs();
    let crop_keys = crop_method
        .filter(|m| matches!(m, Resample::BicubicSmoother | Resample::BicubicSharper))
        .filter(|_| sx.is_finite() && sy.is_finite() && sx > 0.0 && sy > 0.0)
        .map(|m| CropKeys::new(m, if sy != 1.0 { sy } else { sx }));
    let mut fmt = src.format();
    let converted;
    let mut src = if fmt.alpha {
        src
    } else {
        fmt = PixelFormat::new(fmt.mode, fmt.sample, true);
        converted = src.try_convert(fmt)?;
        &converted
    };
    let out = Surface::new(fmt);
    if src_rect.is_empty() || clip.is_some_and(|c| c.is_empty()) {
        return Ok(out);
    }
    // A plain move has no scale for the variants to filter by: it keeps Bicubic's sampling.
    let interp = if axis_scales(h, src_rect) == Some((1.0, 1.0)) { interp.without_variants() } else { interp };
    // A transform that keeps the axes (a scale and a move) with Smoother, Sharper or Automatic is
    // drawn as the reference application draws it: Image Size's passes into the snapped box.
    if clip.is_none() && canvas.is_none() && crop_method.is_none() {
        let filter = match interp {
            Interp::BicubicSmoother => Some(crate::scale_axes::Filter::Smoother),
            Interp::BicubicSharper => Some(crate::scale_axes::Filter::Sharper),
            Interp::BicubicAutomatic => Some(crate::scale_axes::Filter::Automatic),
            _ => None,
        };
        if let (Some(filter), Some((sx, sy)), Some(n)) = (filter, axis_scales(h, src_rect), normalized(h))
            && n.0[0] > 0.0
            && n.0[4] > 0.0
        {
            let m = &n.0;
            let place = [sx, sy, m[0] * f64::from(src_rect.x0) + m[2], m[4] * f64::from(src_rect.y0) + m[5]];
            if let Some(done) = crate::scale_axes::scale(src, src_rect, place, filter, ctl) {
                return Ok(done);
            }
            // It also declines once cancelled: don't start the general path's reductions then.
            if ctl.cancelled() {
                return Ok(out);
            }
        }
    }
    // The given box's corners: a turned or distorted result keeps the columns between them, rounded
    // (#17885), and a hard-edged scale its rounded extents (#25183), wherever a pre-reduction below
    // moves its own rectangle's edges.
    let given = [(src_rect.x0, src_rect.y0), (src_rect.x1, src_rect.y0), (src_rect.x1, src_rect.y1), (src_rect.x0, src_rect.y1)]
        .map(|(x, y)| h.apply(x as f64, y as f64));
    // A move written as a quad has a scale a rounding error off 1: only on whole pixels is it drawn
    // like a scale, which leaves no ghost of that error. A fractional one keeps its soft edges.
    let on_pixels = given.iter().all(|c| (c.0 - c.0.round()).abs() < 1e-6 && (c.1 - c.1.round()).abs() < 1e-6);
    // An ordinary axis-aligned scale has hard, opaque edges at its rounded corner extents rather
    // than soft fractional edge coverage, measured for reductions and enlargements at every depth
    // (#25183, #28926). Keep pure translations, Nearest, canvas-aware warps (Smart Objects /
    // Convert to Layers) and Perspective Crop's own samplers on their existing paths. A box that
    // rounds to no pixel (a line scaled under about half a pixel wide, not measured) stays on the
    // soft path at every depth, so it keeps faint pixels instead of ending up empty (#34372).
    // Nearest picks single source pixels and can still lose it.
    let reduced_8_bit = fmt.sample == photocraft_color::SampleType::U8 && sx <= 1.0 && sy <= 1.0;
    let rounded = rounded_bounds(&given);
    let rounded_fits = rounded.is_some_and(|b| !b.is_empty());
    let hard_edged = match mode {
        WarpMode::SmartCache => reduced_8_bit && rounded_fits,
        _ => (axis_scales(h, src_rect) != Some((1.0, 1.0)) || on_pixels) && rounded_fits,
    };
    let hard_scale_edges = hard_edged
        && canvas.is_none()
        && crop_method.is_none()
        && !crop_bilinear
        && crop_keys.is_none()
        && interp != Interp::Nearest
        && h.0[8] != 0.0
        && h.0[1] == 0.0
        && h.0[3] == 0.0
        && h.0[6] == 0.0
        && h.0[7] == 0.0
        && h.0[0].is_finite()
        && h.0[4].is_finite()
        && h.0[8].is_finite()
        && sx > 0.0
        && sy > 0.0
        && (sx != 1.0 || sy != 1.0);
    let mut h = *h;
    let mut src_rect = src_rect;
    // Pre-reduce for large downscales (bicubic alone aliases below ~50%). With a clip, the scale
    // that matters is the one at the source point landing in the clip's centre.
    let (cx, cy) = match clip.and_then(|c| Some((c, h.inverse()?))) {
        Some((c, inv)) => inv.apply((c.x0 as f64 + c.x1 as f64) / 2.0, (c.y0 as f64 + c.y1 as f64) / 2.0),
        None => ((f64::from(src_rect.x0) + f64::from(src_rect.x1)) / 2.0, (f64::from(src_rect.y0) + f64::from(src_rect.y1)) / 2.0),
    };
    let scale = h.local_scale(cx, cy);
    let reduced;
    // Photoshop reduces with its Bicubic widened by 1 / scale (as Image Size does), so the source is
    // brought down by its scale first and the warp samples it at about 1:1; a plain
    // 4×4 kernel at 50 % aliased (Photoshop 27.11 Free Transform, 50 % of an impulse image).
    // Free Transform's Bilinear samples directly (exact at 50 % without a prefilter).
    // Perspective Crop's Bilinear reduction is averaged per output pixel below.
    // Bicubic Automatic picks Sharper or Smoother per axis on a transform that keeps the axes,
    // and is Bicubic on any other. The other bicubics keep their filter on both axes.
    let axes = axis_scales(&h, src_rect);
    let per_axis = |k: f64, m: Interp| match m {
        Interp::BicubicAutomatic if k < 1.0 => Resample::BicubicSharper,
        Interp::BicubicAutomatic if k > 1.0 => Resample::BicubicSmoother,
        Interp::BicubicAutomatic => Resample::Bicubic,
        m => reducer(m).unwrap_or(Resample::Bicubic),
    };
    let interp = if interp == Interp::BicubicAutomatic && axes.is_none() { Interp::Bicubic } else { interp };
    // Each axis has its own scale: one factor for both blurs the axis that shrinks less (#27069).
    // Perspective Crop keeps what it had: the one factor for Bicubic, and the axis scales of a map
    // that keeps the axes (else the one factor) for the other bicubics. So does a perspective map
    // with Smoother or Sharper; with Bicubic it is filtered per pixel below, with no reduction here.
    let scales = match crop_method {
        Some(_) if interp == Interp::Bicubic => None,
        Some(_) => axes,
        None => axes.or_else(|| affine_scales(&h, src_rect, scale)),
    };
    let per_pixel = interp == Interp::Bicubic && crop_method.is_none() && scales.is_none();
    let (kx, ky) = if per_pixel { (1.0, 1.0) } else { scales.unwrap_or((scale, scale)) };
    let (method_x, method_y) = (per_axis(kx, interp), per_axis(ky, interp));
    if crop_keys.is_none() && reducer(interp).is_some() {
        // Each shrinking axis is first reduced with its filter, as Image Size reduces it; the
        // sampling below then reads the reduced image at about 1:1.
        // With the document's canvas, or an axis-aligned scale with hard edges (#25183), the
        // reduction repeats the edge instead of mixing in the default pixel, so an opaque edge
        // keeps its colour and opacity (#18072); other warps keep transparent outside.
        let (fx, fy) = ((kx < 0.999 && kx > 0.0).then(|| kx.max(1.0 / 64.0)), (ky < 0.999 && ky > 0.0).then(|| ky.max(1.0 / 64.0)));
        if fx.is_some() || fy.is_some() {
            let (fx, fy) = (fx.unwrap_or(1.0), fy.unwrap_or(1.0));
            // A flipped reduction has hard edges too, so its colour must reach them (#25183).
            let resized = |s: &Surface, r: Rect, fx: f64, fy: f64, method: Resample| {
                crate::resample::resize_until(s, fx, fy, method, canvas.or_else(|| hard_scale_edges.then_some(r)), ctl)
            };
            let mut r = src.clone();
            if fx < 1.0 {
                r = resized(&r, src_rect, fx, 1.0, method_x);
            }
            if fy < 1.0 {
                r = resized(&r, crate::resample::scaled_rect(src_rect, fx, 1.0), 1.0, fy, method_y);
            }
            reduced = r;
            src = &reduced;
            h = h.mul(&Homography([1.0 / fx, 0.0, 0.0, 0.0, 1.0 / fy, 0.0, 0.0, 0.0, 1.0]));
            src_rect = crate::resample::scaled_rect(src_rect, fx, fy);
        }
    }
    if ctl.cancelled() {
        return Ok(out);
    }
    // An axis reduced above is read at about 1:1 with plain Bicubic, as Bicubic reads its reduced
    // image, and so is one that keeps its size; one that grows samples with its filter's own kernel.
    let plain = |k: f64| k < 0.999 || (axes.is_some() && k <= 1.0);
    let (kernel_x, kernel_y) = (
        if plain(kx) { sampling_kernel(Resample::Bicubic) } else { sampling_kernel(method_x) },
        if plain(ky) { sampling_kernel(Resample::Bicubic) } else { sampling_kernel(method_y) },
    );
    let Some(inv) = h.inverse() else { return Ok(out) };
    // Destination bounds: the warped corners (plus a pixel for filter support).
    let corners = [(src_rect.x0, src_rect.y0), (src_rect.x1, src_rect.y0), (src_rect.x1, src_rect.y1), (src_rect.x0, src_rect.y1)]
        .map(|(x, y)| h.apply(x as f64, y as f64));
    // A sampled pixel's inverse w is 1 / (forward w at its source point). While the forward w keeps one sign over the source
    // (plus the margin the sampler reads), every sampled pixel lies at least `w_lo` from the inverse horizon, so clipping a tile
    // there keeps its footprint exact and bounded even when a steep Distort brings that horizon into the tile (#2271).
    let (sx0, sy0, sx1, sy1) = (src_rect.x0 as f64 - 1.0, src_rect.y0 as f64 - 1.0, src_rect.x1 as f64 + 1.0, src_rect.y1 as f64 + 1.0);
    let fwd_w = [(sx0, sy0), (sx1, sy0), (sx1, sy1), (sx0, sy1)].map(|(x, y)| h.0[6] * x + h.0[7] * y + h.0[8]);
    let side = [1.0, -1.0].into_iter().find(|&s| fwd_w.iter().all(|&c| s * c > 0.0));
    let w_lo = 1.0 / fwd_w.iter().fold(0.0f64, |m, c| m.max(c.abs()));
    // A box that rounds to no pixel may hold no pixel centre: the sampler below then reaches as far
    // as its coverage does (#34372).
    let thin = side.is_some() && crop_method.is_none() && rounded.is_some_and(|b| b.is_empty());
    // The interval-product coverage below is exact only when the footprint stays a rectangle in
    // source space, i.e. the map keeps the axes. A sheared thin map keeps the previous coverage.
    let thin_axis_keeping = thin && axis_keeping(&h, src_rect);
    // A source straddling the horizon draws only its front side: the inverse w at a pixel has the
    // sign of the forward w at the source point it samples, and the other side would show as a
    // mirrored copy wrapped round infinity (#4863).
    // A clip wholly on one side of the inverse horizon only samples that side, so that side is drawn
    // (a Perspective Crop low on a converging photo has most of the layer beyond its horizon, #7557).
    let clip_w = clip.map(|c| [(c.x0, c.y0), (c.x1, c.y0), (c.x1, c.y1), (c.x0, c.y1)].map(|(x, y)| inv.w(x as f64, y as f64)));
    let clip_side = clip_w.and_then(|cw| [1.0, -1.0].into_iter().find(|&s| cw.iter().all(|&w| s * w > 0.0)));
    let front =
        side.is_none().then(|| clip_side.unwrap_or_else(|| h.front_side([src_rect.x0 as f64, src_rect.y0 as f64, src_rect.x1 as f64, src_rect.y1 as f64])));
    // A box moved with a scale a rounding error above 1 antialiases only destination cells that
    // intersect it. Evaluating the zero-coverage boundary in inverse coordinates can
    // round it slightly above zero, leaving colour after the stored alpha rounds back to zero.
    let exact_scale_support = !hard_scale_edges
        && clip.is_none()
        && canvas.is_none()
        && crop_method.is_none()
        && interp != Interp::Nearest
        && h.0[1] == 0.0
        && h.0[3] == 0.0
        && h.0[6] == 0.0
        && h.0[7] == 0.0
        && h.0[0] / h.0[8] >= 1.0
        && h.0[4] / h.0[8] >= 1.0
        && (sx > 1.0 || sy > 1.0);
    let axis_aligned = h.0[1] == 0.0 && h.0[3] == 0.0 && h.0[6] == 0.0 && h.0[7] == 0.0;
    let bounds = if hard_scale_edges { rounded_bounds(&given) } else { corner_bounds(&corners, i32::from(!exact_scale_support)) };
    // The pixels a smooth turn, skew, distort or perspective keeps. The tiles still cover `bounds`:
    // the filter footprint is estimated per tile, so the kept pixels have the values they had.
    // Like `bounds`, the corners only bound the result while the whole source is in front of the horizon.
    let keep =
        (side.is_some() && canvas.is_none() && crop_method.is_none() && interp != Interp::Nearest && !axis_aligned).then(|| rotated_bounds(&given)).flatten();
    let dst = match (clip, bounds) {
        // The warped corners only bound the result while the whole source is in front of the horizon.
        (Some(c), Some(b)) if side.is_some() => b.intersect(&c),
        (Some(c), _) => c,
        (None, Some(b)) => b,
        (None, None) => return Ok(out),
    };
    if dst.is_empty() {
        return Ok(out);
    }
    let n = fmt.channels();
    let a = n - 1;
    let tile_count = dst.tiles().count();
    let tile_bytes = tile_count.checked_mul(std::mem::size_of::<Rect>()).ok_or(photocraft_raster::AllocationError::SizeOverflow)?;
    let mut tiles = Vec::new();
    tiles.try_reserve_exact(tile_count).map_err(|_| photocraft_raster::AllocationError::NotEnoughMemory { bytes: tile_bytes })?;
    tiles.extend(dst.tiles().map(|tc| tc.rect().intersect(&dst)).filter(|r| !r.is_empty()));
    let src_ref: &Surface = src;
    if per_pixel {
        let tiles: Vec<(Rect, Rect)> = tiles
            .into_iter()
            .map(|t| (keep.map_or(t, |k| t.intersect(&k)), footprint(&t, &inv, side, w_lo, src_rect, 3)))
            .filter(|(t, foot)| !t.is_empty() && !foot.is_empty())
            .collect();
        let out = per_pixel::warp(src_ref, &per_pixel::Map { h: &h, inv: &inv, src_rect, front: side.or(front), side, w_lo }, &tiles, ctl)?;
        return Ok(if ctl.cancelled() { Surface::new(fmt) } else { out });
    }
    // Tiles finished so far, for progress reported per tile (from any worker thread).
    let finished = std::sync::atomic::AtomicUsize::new(0);
    let total = tiles.len().max(1);
    let keys_rect = canvas.map_or(src_rect, |c| c.union(&src_rect));
    let edge = if crop_keys.is_some() { keys_rect } else { src_rect };
    // Pixels behind the horizon, and those a smooth turn or distort drops past its bounds, stay empty.
    let skipped = |x: i32, y: i32| keep.is_some_and(|k| !k.contains(x, y)) || front.is_some_and(|s| s * inv.w(x as f64 + 0.5, y as f64 + 0.5) <= 0.0);
    let work = |t: &Rect| -> Result<Option<(Rect, Vec<f32>)>, photocraft_raster::AllocationError> {
        if ctl.cancelled() {
            return Ok(None);
        }
        let k = finished.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        // Short of 100 %: the result is still pruned and handed back after the last tile.
        ctl.progress(0.98 * k as f32 / total as f32);
        let halo = crop_keys.map_or(3, |k| k.reach(sx).max(k.reach(sy)).ceil().min(f64::from(i32::MAX)) as i32);
        let foot = footprint(t, &inv, side, w_lo, src_rect, halo);
        if foot.is_empty() || !src_ref.has_tiles_in(foot) {
            return Ok(None);
        }
        // Premultiplied source window.
        // The crop sampler can visit the sparse surface directly when a highly reduced tile would
        // need more than 64 MB of dense source samples. Other interpolation paths keep their reads.
        let dense =
            crop_keys.is_none() && (!crop_bilinear || u64::from(foot.width()).saturating_mul(u64::from(foot.height())).saturating_mul(n as u64) <= (1 << 24));
        let mut px = if dense { src_ref.try_read_region(foot)? } else { Vec::new() };
        for p in px.chunks_exact_mut(n) {
            let al = p[a];
            for v in &mut p[..a] {
                *v *= al;
            }
        }
        let fw = foot.width() as usize;
        let cached = std::cell::Cell::new((None, [0.0f32; 8]));
        let at = |x: i32, y: i32, c: usize| -> f64 {
            if !dense {
                if cached.get().0 != Some((x, y)) {
                    let mut sample = [0.0f32; 8];
                    src_ref.read_pixel(x, y, &mut sample[..n]);
                    let alpha = sample[a];
                    for channel in sample.iter_mut().take(a) {
                        *channel *= alpha;
                    }
                    cached.set((Some((x, y)), sample));
                }
                f64::from(cached.get().1[c])
            } else if x < foot.x0 || y < foot.y0 || x >= foot.x1 || y >= foot.y1 {
                0.0
            } else {
                px[((y - foot.y0) as usize * fw + (x - foot.x0) as usize) * n + c] as f64
            }
        };
        // Samples past the source rect repeat its edge, so a stretched edge row or column keeps its
        // colour and opacity (the "pixel stretch", #3773); the outline is antialiased by coverage
        // instead. `foot_u`/`foot_v` are a destination pixel's extent in source pixels.
        let clamped = |x: i32, y: i32, c: usize| at(x.clamp(src_rect.x0, src_rect.x1 - 1), y.clamp(src_rect.y0, src_rect.y1 - 1), c);
        // Like Image Size, canvas-aware Keys sampling repeats only the outer canvas/content edge.
        // Interior taps read the surface's default pixel instead of stretching a small layer's ink.
        let keys_at = |x: i32, y: i32, c: usize| at(x.clamp(keys_rect.x0, keys_rect.x1 - 1), y.clamp(keys_rect.y0, keys_rect.y1 - 1), c);
        let (mx, my) = ((t.x0 + t.x1) as f64 / 2.0, (t.y0 + t.y1) as f64 / 2.0);
        let (o, dx, dy) = (inv.apply(mx, my), inv.apply(mx + 1.0, my), inv.apply(mx, my + 1.0));
        let extent = |e: f64| if e.is_finite() && e > 1e-12 { e } else { 1.0 };
        let foot_u = extent((dx.0 - o.0).abs() + (dy.0 - o.0).abs());
        let foot_v = extent((dx.1 - o.1).abs() + (dy.1 - o.1).abs());
        // How far outside the source, in source pixels, a destination centre is still sampled: half
        // a pixel. A thin box reaches half a destination footprint, where coverage ends, short of it
        // by a hair so that a rounding error leaves no colour under a zero alpha.
        let reach = |foot: f64| if thin { (foot / 2.0 - 1e-6).max(0.5) } else { 0.5 };
        let (reach_u, reach_v) = (reach(foot_u), reach(foot_v));
        let lo = (src_rect.x0 as f64 - 0.5 - reach_u, src_rect.y0 as f64 - 0.5 - reach_v);
        let hi = (src_rect.x1 as f64 - 0.5 + reach_u, src_rect.y1 as f64 - 0.5 + reach_v);
        let w = t.width() as usize;
        let len = w.checked_mul(t.height() as usize).and_then(|v| v.checked_mul(n)).ok_or(photocraft_raster::AllocationError::SizeOverflow)?;
        let bytes = len.checked_mul(std::mem::size_of::<f32>()).ok_or(photocraft_raster::AllocationError::SizeOverflow)?;
        let mut outp = Vec::new();
        outp.try_reserve_exact(len).map_err(|_| photocraft_raster::AllocationError::NotEnoughMemory { bytes })?;
        outp.resize(len, 0.0f32);
        let mut any = false;
        let mut crop_samples = 0usize;
        let mut crop_boxes = CropBoxCache::default();
        let mut acc = [0.0f64; 8];
        for y in t.y0..t.y1 {
            for x in t.x0..t.x1 {
                if skipped(x, y) {
                    continue;
                }
                let (u, v) = inv.apply(x as f64 + 0.5, y as f64 + 0.5);
                let (u, v) = (u - 0.5, v - 0.5);
                // A thin box reaches samples far outside the source (half a destination footprint,
                // which a tiny scale makes huge). Every tap that far out repeats the same edge pixel,
                // so the tap position is held a few pixels outside the source: the weights and the
                // colour are the same, and the integer tap arithmetic cannot overflow.
                let (su, sv) = (u.clamp(src_rect.x0 as f64 - 4.0, src_rect.x1 as f64 + 4.0), v.clamp(src_rect.y0 as f64 - 4.0, src_rect.y1 as f64 + 4.0));
                let crop = if crop_bilinear { crop_bilinear_plan(&inv, x, y, src_rect)? } else { None };
                let overlaps = match crop_keys {
                    Some(keys) => crop_keys_overlap(keys, [u, v], [sx, sy], src_rect),
                    None => !(u < lo.0 || v < lo.1 || u > hi.0 || v > hi.1),
                };
                if crop.is_none() && !overlaps {
                    continue;
                }
                if let Some(plan) = crop {
                    // Bound hostile near-horizon footprints before any source-pixel iteration. The bound
                    // is per destination tile, independent of the source rectangle's size or sparsity.
                    crop_samples = crop_samples.checked_add(plan.samples).ok_or(photocraft_raster::AllocationError::SizeOverflow)?;
                    if crop_samples > 1 << 26 {
                        return Err(photocraft_raster::AllocationError::SizeOverflow);
                    }
                }
                acc[..n].fill(0.0);
                match interp {
                    Interp::Nearest => {
                        let (ix, iy) = ((u + 0.5).floor() as i32, (v + 0.5).floor() as i32);
                        for (c, s) in acc.iter_mut().enumerate().take(n) {
                            *s = at(ix, iy, c);
                        }
                    }
                    Interp::Bilinear => {
                        if let Some(plan) = crop {
                            sample_crop_bilinear(plan, &at, &mut acc[..n])?;
                        } else {
                            let (ix, iy) = (su.floor() as i32, sv.floor() as i32);
                            let (fx, fy) = (su - ix as f64, sv - iy as f64);
                            for (dy, wy) in [(0, 1.0 - fy), (1, fy)] {
                                for (dx, wx) in [(0, 1.0 - fx), (1, fx)] {
                                    for (c, s) in acc.iter_mut().enumerate().take(n) {
                                        *s += clamped(ix + dx, iy + dy, c) * wx * wy;
                                    }
                                }
                            }
                        }
                    }
                    Interp::BicubicSmoother | Interp::BicubicSharper | Interp::BicubicAutomatic => {
                        sample_keys([su, sv], [kernel_x, kernel_y], &clamped, &mut acc[..n]);
                    }
                    Interp::Bicubic => {
                        if let Some(keys) = crop_keys {
                            sample_cached_crop_keys(keys, [u, v], [sx, sy], keys_rect, &keys_at, &mut acc[..n], &mut crop_boxes)?;
                        } else {
                            sample_bicubic([su, sv], &px, foot, &clamped, &mut acc[..n]);
                        }
                    }
                }
                if interp != Interp::Nearest && crop.is_none() && !hard_scale_edges {
                    // Planned crop reductions already include coverage in their intersection weights.
                    // Axis-aligned scales use hard edges at their rounded destination bounds (#25183).
                    // Canvas-aware Keys weights include interior transparency, so their coverage uses
                    // only the outer edge. Other direct samplers retain their content-edge coverage.
                    let (uc, vc) = (u + 0.5, v + 0.5);
                    let (cu, cv) = if thin_axis_keeping {
                        // A box that rounds to no pixel: the destination pixel's footprint may hold
                        // the whole source, so the coverage is the part of the footprint the source
                        // fills, whatever the placement.
                        let share =
                            |c: f64, foot: f64, lo: i32, hi: i32| ((c + foot / 2.0).min(f64::from(hi)) - (c - foot / 2.0).max(f64::from(lo))).max(0.0) / foot;
                        (share(uc, foot_u, edge.x0, edge.x1).clamp(0.0, 1.0), share(vc, foot_v, edge.y0, edge.y1).clamp(0.0, 1.0))
                    } else {
                        (
                            ((uc - edge.x0 as f64).min(edge.x1 as f64 - uc) / foot_u + 0.5).clamp(0.0, 1.0),
                            ((vc - edge.y0 as f64).min(edge.y1 as f64 - vc) / foot_v + 0.5).clamp(0.0, 1.0),
                        )
                    };
                    for s in acc.iter_mut().take(n) {
                        *s *= cu * cv;
                    }
                }
                let al = acc[a].clamp(0.0, 1.0);
                if al <= 0.0 {
                    continue;
                }
                any = true;
                let o = ((y - t.y0) as usize * w + (x - t.x0) as usize) * n;
                for c in 0..a {
                    // Un-premultiply by the unclamped alpha: bicubic overshoots it past 1 next to
                    // partly transparent pixels, and dividing by the clamped 1 would lighten the
                    // colour by the overshoot (#6203). Integer storage clips on write; float
                    // colours retain their signed/HDR range.
                    outp[o + c] = (acc[c] / acc[a]) as f32;
                }
                outp[o + a] = al as f32;
            }
        }
        photocraft_raster::scratch::give(px);
        Ok(any.then_some((*t, outp)))
    };
    // Each tile is written as soon as it is warped, so only the tiles in flight hold their `f32`
    // pixels: kept until the last one was done, they cost 16 bytes a pixel of an RGBA result on
    // top of the result's own (#7807).
    let out = std::sync::Mutex::new(out);
    let warp_and_write = |tile: &Rect| -> Result<(), photocraft_raster::AllocationError> {
        if let Some((r, v)) = work(tile)? {
            out.lock().unwrap_or_else(std::sync::PoisonError::into_inner).try_write_region(r, &v)?;
        }
        Ok(())
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        use rayon::prelude::*;
        tiles.into_par_iter().try_for_each(|tile| warp_and_write(&tile))?;
    }
    #[cfg(target_arch = "wasm32")]
    for tile in tiles {
        warp_and_write(&tile)?;
    }
    if ctl.cancelled() {
        return Ok(Surface::new(fmt));
    }
    let mut out = out.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner);
    out.prune();
    Ok(out)
}

#[cfg(test)]
mod perspective_free_size_fallback_tests;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod per_direction_tests;

#[cfg(test)]
mod perspective_bilinear_reduction_tests;

#[cfg(test)]
mod perspective_crop_deep_keys_tests;

#[cfg(test)]
mod perspective_free_size_scale_tests;

#[cfg(test)]
#[path = "transform_bounds_tests.rs"]
mod transform_bounds_tests;

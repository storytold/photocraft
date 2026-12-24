//! Format-neutral DNG correction data used by PhotoCraft's develop pipeline.

/// One GainMap opcode: a grid of gains, bilinearly interpolated, applied to
/// the pixels of an area (in active-area coordinates) at a row / column pitch.
#[derive(Debug, Clone, PartialEq)]
pub struct GainMap {
    pub top: usize,
    pub left: usize,
    pub bottom: usize,
    pub right: usize,
    pub plane: usize,
    pub planes: usize,
    pub row_pitch: usize,
    pub col_pitch: usize,
    pub points_v: usize,
    pub points_h: usize,
    /// Spacing and origin of the map points, in image-relative coordinates (0..1).
    pub spacing_v: f64,
    pub spacing_h: f64,
    pub origin_v: f64,
    pub origin_h: f64,
    pub map_planes: usize,
    /// `points_v × points_h × map_planes` gains.
    pub gains: Vec<f32>,
}

impl GainMap {
    /// Gains along the map's horizontal points for image-relative row `rv`
    /// and map plane `mp` (vertical interpolation done).
    pub fn row(&self, rv: f64, mp: usize) -> Vec<f32> {
        let mp = mp.min(self.map_planes.saturating_sub(1));
        let fv = ((rv - self.origin_v) / self.spacing_v).clamp(0.0, (self.points_v - 1) as f64);
        let i0 = (fv.floor() as usize).min(self.points_v - 1);
        let i1 = (i0 + 1).min(self.points_v - 1);
        let t = (fv - i0 as f64) as f32;
        (0..self.points_h)
            .map(|j| {
                let a = self.gains.get((i0 * self.points_h + j) * self.map_planes + mp).copied().unwrap_or(1.0);
                let b = self.gains.get((i1 * self.points_h + j) * self.map_planes + mp).copied().unwrap_or(1.0);
                a + (b - a) * t
            })
            .collect()
    }

    /// Interpolates a [`GainMap::row`] at image-relative column `rh`.
    #[inline]
    pub fn at(&self, row: &[f32], rh: f64) -> f32 {
        let fh = ((rh - self.origin_h) / self.spacing_h).clamp(0.0, (self.points_h - 1) as f64);
        let j0 = (fh.floor() as usize).min(self.points_h - 1);
        let j1 = (j0 + 1).min(self.points_h - 1);
        let t = (fh - j0 as f64) as f32;
        let (a, b) = (row.get(j0).copied().unwrap_or(1.0), row.get(j1).copied().unwrap_or(1.0));
        a + (b - a) * t
    }

    /// Bilinearly interpolates the gain at image-relative row `rv` and column `rh` for map
    /// plane `mp`, touching only the four surrounding grid points. This avoids building the
    /// whole `points_h`-wide row per image row, which made development work proportional to
    /// image height times horizontal map size even when each output row needs few values.
    #[inline]
    pub fn at_rv(&self, rv: f64, mp: usize, rh: f64) -> f32 {
        let mp = mp.min(self.map_planes.saturating_sub(1));
        let fv = ((rv - self.origin_v) / self.spacing_v).clamp(0.0, (self.points_v - 1) as f64);
        let i0 = (fv.floor() as usize).min(self.points_v - 1);
        let i1 = (i0 + 1).min(self.points_v - 1);
        let tv = (fv - i0 as f64) as f32;
        let fh = ((rh - self.origin_h) / self.spacing_h).clamp(0.0, (self.points_h - 1) as f64);
        let j0 = (fh.floor() as usize).min(self.points_h - 1);
        let j1 = (j0 + 1).min(self.points_h - 1);
        let th = (fh - j0 as f64) as f32;
        let g = |i: usize, j: usize| self.gains.get((i * self.points_h + j) * self.map_planes + mp).copied().unwrap_or(1.0);
        let top = g(i0, j0) + (g(i0, j1) - g(i0, j0)) * th;
        let bot = g(i1, j0) + (g(i1, j1) - g(i1, j0)) * th;
        top + (bot - top) * tv
    }

    /// `true` if the map covers active-area pixel (`ax`, `ay`).
    #[inline]
    pub fn covers(&self, ax: usize, ay: usize) -> bool {
        ay >= self.top
            && ay < self.bottom
            && ax >= self.left
            && ax < self.right
            && (ay - self.top).is_multiple_of(self.row_pitch)
            && (ax - self.left).is_multiple_of(self.col_pitch)
    }
}

/// One MapPolynomial opcode: `out = Σ cᵢ · inⁱ` on the linear reference values (0..1, after the
/// black and white levels) of an area, in active-area coordinates, and a plane range, at a row /
/// column pitch. Input and output are clipped to 0..1.
#[derive(Debug, Clone, PartialEq)]
pub struct MapPolynomial {
    pub top: usize,
    pub left: usize,
    pub bottom: usize,
    pub right: usize,
    pub plane: usize,
    pub planes: usize,
    pub row_pitch: usize,
    pub col_pitch: usize,
    /// `c₀ … c_degree` (degree at most 8).
    pub coefficients: Vec<f64>,
}

impl MapPolynomial {
    /// The polynomial at `x`, both clipped to 0..1. A polynomial with no coefficients, or with
    /// a coefficient that is not finite, is not a correction at all: it leaves `x` unchanged
    /// rather than turning every covered sample black.
    #[inline]
    pub fn eval(&self, x: f64) -> f64 {
        let x = x.clamp(0.0, 1.0);
        if !x.is_finite() {
            return 0.0;
        }
        if self.coefficients.is_empty() || self.coefficients.iter().any(|c| !c.is_finite()) {
            return x;
        }
        let y = self.coefficients.iter().rev().fold(0.0, |acc, c| acc * x + c);
        // Finite coefficients can still overflow to ±∞; that saturates like any
        // other out-of-range result instead of discarding the correction.
        if y.is_nan() { x } else { y.clamp(0.0, 1.0) }
    }

    /// `true` if the opcode covers active-area pixel (`ax`, `ay`) in sample `s`.
    #[inline]
    pub(crate) fn covers(&self, ax: usize, ay: usize, s: usize) -> bool {
        s >= self.plane
            && s - self.plane < self.planes
            && ay >= self.top
            && ay < self.bottom
            && ax >= self.left
            && ax < self.right
            && (ay - self.top).is_multiple_of(self.row_pitch)
            && (ax - self.left).is_multiple_of(self.col_pitch)
    }
}

#[cfg(test)]
mod polynomial_tests {
    use super::*;

    fn polynomial(coefficients: Vec<f64>) -> MapPolynomial {
        MapPolynomial { top: 0, left: 0, bottom: 1, right: 1, plane: 0, planes: 1, row_pitch: 1, col_pitch: 1, coefficients }
    }

    #[test]
    fn a_valid_polynomial_still_maps_and_clips() {
        let p = polynomial(vec![0.0, 2.0]);
        assert_eq!(p.eval(0.25), 0.5);
        assert_eq!(p.eval(0.75), 1.0, "clipped above");
        assert_eq!(p.eval(-1.0), 0.0, "input clipped below");
    }

    /// A NaN or infinite coefficient used to make every covered sample black,
    /// whatever its value; an invalid opcode now leaves the sample unchanged.
    #[test]
    fn non_finite_coefficients_leave_the_sample_unchanged() {
        for coefficients in [vec![f64::NAN, 1.0], vec![0.0, f64::INFINITY], vec![0.0, f64::NEG_INFINITY], Vec::new()] {
            let p = polynomial(coefficients);
            assert_eq!(p.eval(0.25), 0.25);
            assert_eq!(p.eval(1.0), 1.0);
        }
        assert_eq!(polynomial(vec![0.0, 1.0]).eval(f64::NAN), 0.0, "a NaN sample stays black");
    }

    /// Finite coefficients that overflow saturate in the direction they overflow,
    /// rather than being discarded as invalid.
    #[test]
    fn overflowing_finite_coefficients_saturate() {
        assert_eq!(polynomial(vec![1e308, 1e308]).eval(1.0), 1.0);
        assert_eq!(polynomial(vec![-1e308, -1e308]).eval(1.0), 0.0);
    }
}

/// Most `WarpRectilinear` passes one develop applies. Each is a full-frame resample; real files
/// carry one (two at most), and a hostile list may repeat it thousands of times. The rest are
/// left out and reported.
pub(crate) const MAX_WARPS: usize = 8;

/// One `WarpRectilinear` opcode (DNG 1.7, chapter 7, opcode ID 1; `OpcodeList3`): the lens
/// distortion correction, applied to the demosaiced image of the active area.
///
/// For every destination pixel the source position is, about the optical centre
/// `(cx, cy)` and with `m` the distance from it to the farthest image corner,
/// `Δx = (x - cx) / m`, `Δy = (y - cy) / m`, `r² = Δx² + Δy²`,
/// `f = kr0 + kr1·r² + kr2·r⁴ + kr3·r⁶`,
/// `x' = cx + m·(f·Δx + kt0·2ΔxΔy + kt1·(r² + 2Δx²))`,
/// `y' = cy + m·(f·Δy + kt1·2ΔxΔy + kt0·(r² + 2Δy²))`.
#[derive(Debug, Clone, PartialEq)]
pub struct WarpRectilinear {
    /// `[kr0, kr1, kr2, kr3, kt0, kt1]` per plane; a single set applies to every plane.
    pub planes: Vec<[f64; 6]>,
    /// Optical centre relative to the image: (0, 0) is the top-left pixel, (1, 1) the bottom-right.
    pub center: [f64; 2],
}

impl WarpRectilinear {
    /// The coefficients for `plane`, falling back to the first set.
    fn coefficients(&self, plane: usize) -> Option<&[f64; 6]> {
        self.planes.get(plane).or_else(|| self.planes.first())
    }

    /// Source position, in image pixel coordinates, of destination pixel (`x`, `y`) for the
    /// coefficients `k`, about centre (`cx`, `cy`) at radius `m`. `None` when not finite.
    #[inline]
    fn source(k: &[f64; 6], cx: f64, cy: f64, m: f64, x: f64, y: f64) -> Option<(f64, f64)> {
        let [kr0, kr1, kr2, kr3, kt0, kt1] = *k;
        let dx = (x - cx) / m;
        let dy = (y - cy) / m;
        let r2 = dx * dx + dy * dy;
        let f = kr0 + r2 * (kr1 + r2 * (kr2 + r2 * kr3));
        let sx = cx + m * (f * dx + kt0 * 2.0 * dx * dy + kt1 * (r2 + 2.0 * dx * dx));
        let sy = cy + m * (f * dy + kt1 * 2.0 * dx * dy + kt0 * (r2 + 2.0 * dy * dy));
        (sx.is_finite() && sy.is_finite()).then_some((sx, sy))
    }

    /// Warps an interleaved RGB frame of `w × h` pixels (3 samples a pixel, linear), the opcode's
    /// whole image. Sources outside the frame read its nearest edge; a source that is not finite
    /// keeps the pixel in place. `None` (nothing to warp) for an empty or short frame, no
    /// coefficients or a radius that is zero or not finite.
    pub(crate) fn apply(&self, src: &[f32], w: usize, h: usize) -> Option<Vec<f32>> {
        let len = w.checked_mul(h)?.checked_mul(3)?;
        if w == 0 || h == 0 || src.len() < len || self.planes.is_empty() {
            return None;
        }
        let (x1, y1) = ((w - 1) as f64, (h - 1) as f64);
        let (cx, cy) = (self.center[0] * x1, self.center[1] * y1);
        let (mx, my) = (cx.abs().max((x1 - cx).abs()), cy.abs().max((y1 - cy).abs()));
        let m = mx.hypot(my);
        if !(m.is_finite() && m > 0.0 && cx.is_finite() && cy.is_finite()) {
            return None;
        }
        let ks: [&[f64; 6]; 3] = [self.coefficients(0)?, self.coefficients(1)?, self.coefficients(2)?];
        let shared = ks[0] == ks[1] && ks[1] == ks[2];
        // Bilinear sample of channel `c` at (`fx`, `fy`), clamped to the frame.
        let sample = |fx: f64, fy: f64, c: usize| -> f32 {
            let (fx, fy) = (fx.clamp(0.0, x1), fy.clamp(0.0, y1));
            let (x0, y0) = (fx.floor() as usize, fy.floor() as usize);
            let (xa, ya) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
            let (tx, ty) = ((fx - x0 as f64) as f32, (fy - y0 as f64) as f32);
            let at = |x: usize, y: usize| src.get((y * w + x) * 3 + c).copied().unwrap_or(0.0);
            let top = at(x0, y0) + (at(xa, y0) - at(x0, y0)) * tx;
            let bottom = at(x0, ya) + (at(xa, ya) - at(x0, ya)) * tx;
            top + (bottom - top) * ty
        };
        let band = crate::par::band_rows(w * 3);
        let mut out = vec![0f32; len];
        crate::par::chunks_mut(&mut out, band * w * 3, |b, chunk| {
            for (r, row) in chunk.chunks_exact_mut(w * 3).enumerate() {
                let y = (b * band + r) as f64;
                for (x, px) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                    let x = x as f64;
                    let at = |k: &[f64; 6]| Self::source(k, cx, cy, m, x, y).unwrap_or((x, y));
                    if shared {
                        let (fx, fy) = at(ks[0]);
                        for (c, v) in px.iter_mut().enumerate() {
                            *v = sample(fx, fy, c);
                        }
                    } else {
                        for (c, v) in px.iter_mut().enumerate() {
                            let (fx, fy) = at(ks[c]);
                            *v = sample(fx, fy, c);
                        }
                    }
                }
            }
        });
        Some(out)
    }
}

#[cfg(test)]
mod warp_tests {
    use super::*;

    fn near(a: &[f32], b: &[f32]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-4)
    }

    /// A frame whose red channel is the column, green the row, blue constant.
    fn coords(w: usize, h: usize) -> Vec<f32> {
        (0..w * h).flat_map(|i| [(i % w) as f32, (i / w) as f32, 7.0]).collect()
    }

    #[test]
    fn identity_keeps_every_pixel() {
        let src = coords(9, 7);
        let warp = WarpRectilinear { planes: vec![[1.0, 0.0, 0.0, 0.0, 0.0, 0.0]], center: [0.3, 0.6] };
        let out = warp.apply(&src, 9, 7).unwrap();
        assert!(out.iter().zip(&src).all(|(a, b)| (a - b).abs() < 1e-4), "within float rounding");
    }

    /// Per-plane coefficients move each channel by its own scale (lateral chromatic aberration).
    #[test]
    fn each_plane_takes_its_own_coefficients() {
        let src = coords(9, 9);
        let warp = WarpRectilinear {
            planes: vec![[0.5, 0.0, 0.0, 0.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0, 0.0, 0.0]],
            center: [0.5, 0.5],
        };
        let out = warp.apply(&src, 9, 9).unwrap();
        // Destination (8, 4): red reads column 4 + 0.5·4 = 6, green stays at row 4.
        assert!(near(&out[(4 * 9 + 8) * 3..][..3], &[6.0, 4.0, 7.0]));
        // Between pixels the sample is bilinear: destination (7, 4) reads column 5.5.
        assert!(near(&out[(4 * 9 + 7) * 3..][..1], &[5.5]));
    }

    /// Sources past the frame read its edge.
    #[test]
    fn sources_outside_the_frame_read_the_edge() {
        let src = coords(9, 9);
        let warp = WarpRectilinear { planes: vec![[2.0, 0.0, 0.0, 0.0, 0.0, 0.0]], center: [0.5, 0.5] };
        let out = warp.apply(&src, 9, 9).unwrap();
        assert!(near(&out[(4 * 9 + 8) * 3..][..3], &[8.0, 4.0, 7.0]));
        assert!(near(&out[(4 * 9) * 3..][..3], &[0.0, 4.0, 7.0]));
    }

    #[test]
    fn degenerate_inputs_are_not_warped() {
        let warp = WarpRectilinear { planes: vec![[1.0, 0.0, 0.0, 0.0, 0.0, 0.0]], center: [0.5, 0.5] };
        assert_eq!(warp.apply(&[1.0, 2.0, 3.0], 1, 1), None, "zero radius");
        assert_eq!(warp.apply(&[], 0, 0), None, "empty frame");
        assert_eq!(warp.apply(&[1.0, 2.0], 4, 4), None, "short buffer");
        assert_eq!(warp.apply(&coords(4, 4), usize::MAX, 2), None, "overflowing size");
        let empty = WarpRectilinear { planes: Vec::new(), center: [0.5, 0.5] };
        assert_eq!(empty.apply(&coords(4, 4), 4, 4), None);
        let far = WarpRectilinear { planes: vec![[1.0, 0.0, 0.0, 0.0, 0.0, 0.0]], center: [f64::MAX, 0.5] };
        assert_eq!(far.apply(&coords(4, 4), 4, 4), None, "infinite radius");
        let wild = WarpRectilinear { planes: vec![[1e300, 1e300, 1e300, 1e300, 1e300, 1e300]], center: [0.5, 0.5] };
        let src = coords(4, 4);
        assert_eq!(wild.apply(&src, 4, 4).map(|o| o.len()), Some(src.len()));
    }
}

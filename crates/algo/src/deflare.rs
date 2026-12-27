//! Reduce Lens Flare: fades lens ghosts and streaks inside a selection.
//!
//! A ghost is light the lens reflects onto the picture, so it adds a smooth, semi-transparent
//! glow on top of the scene. Inside the selection that glow is estimated as the smooth part of
//! the excess brightness over the background, and subtracted in linear light. Only the smooth
//! excess goes, so the texture under the ghost stays. The background is the pixels around the
//! selection, lightly blurred, and filled into the selection by push-pull interpolation (Gortler
//! et al., "The Lumigraph", 1996): each pixel of the hole takes its colour from the nearest
//! surrounding ones, so a dark object on one side of a ghost darkens only that side.

use photocraft_color::convert::{linear_to_srgb, srgb_to_linear};

use crate::fxutil::gauss_blur_n;

/// The blur of the background around the selection, as a fraction of the image's diagonal: it
/// smooths the texture out of the colour the fill carries in.
const RING: f32 = 0.006;
/// How smooth the subtracted glow is, as a fraction of the image's diagonal: wide enough to
/// keep texture out of it, narrow enough to follow a ghost's edge.
const GLOW: f32 = 0.0015;
/// The least [`GLOW`] blur in pixels: a small image still keeps its texture out of the glow.
const MIN_GLOW: f32 = 1.0;
/// The selection edge's feather, as a fraction of the image's diagonal.
const FEATHER: f32 = 0.004;
/// How much of the selection's surroundings the fill reads, as a fraction of the image's
/// diagonal.
const CONTEXT: f32 = 0.03;

/// How far outside the selection the filter reads, in pixels, for an image whose diagonal is
/// `diag` pixels.
pub fn reach(diag: f32) -> i32 {
    (CONTEXT * diag).ceil() as i32 + 1
}

/// Fills `v` (3 values a pixel, `w` × `h`) where its weight `wt` (0..=1) is below 1, from the
/// pixels around: push-pull interpolation. Each level halves the size with weighted 2 × 2
/// averages until the holes close, then each finer level blends its own values over the coarser
/// level's, sampled bilinearly, by its weight.
fn push_pull(v: &[f32], wt: &[f32], w: usize, h: usize) -> Vec<f32> {
    if w <= 1 && h <= 1 {
        return v.to_vec();
    }
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let mut cv = vec![0.0f32; cw * ch * 3];
    let mut cwt = vec![0.0f32; cw * ch];
    for y in 0..h {
        for x in 0..w {
            let (i, c) = (y * w + x, (y / 2) * cw + x / 2);
            cwt[c] += wt[i];
            for k in 0..3 {
                cv[c * 3 + k] += v[i * 3 + k] * wt[i];
            }
        }
    }
    for (c, t) in cwt.iter_mut().enumerate() {
        if *t > 0.0 {
            for k in 0..3 {
                cv[c * 3 + k] /= *t;
            }
        }
        *t = t.min(1.0);
    }
    let coarse = push_pull(&cv, &cwt, cw, ch);
    let at = |x: usize, y: usize, k: usize| coarse[(y.min(ch - 1) * cw + x.min(cw - 1)) * 3 + k];
    let mut out = vec![0.0f32; w * h * 3];
    for y in 0..h {
        let fy = ((y as f32 + 0.5) / 2.0 - 0.5).max(0.0);
        let (y0, ty) = (fy as usize, fy.fract());
        for x in 0..w {
            let fx = ((x as f32 + 0.5) / 2.0 - 0.5).max(0.0);
            let (x0, tx) = (fx as usize, fx.fract());
            let i = y * w + x;
            for k in 0..3 {
                let top = at(x0, y0, k) * (1.0 - tx) + at(x0 + 1, y0, k) * tx;
                let bottom = at(x0, y0 + 1, k) * (1.0 - tx) + at(x0 + 1, y0 + 1, k) * tx;
                let up = top * (1.0 - ty) + bottom * ty;
                out[i * 3 + k] = v[i * 3 + k] * wt[i] + up * (1.0 - wt[i]);
            }
        }
    }
    out
}

/// Fades the flare inside `sel` (coverage 0..=1 per pixel) from straight RGBA `px` (`w` × `h`, a
/// part of an image whose diagonal is `diag` pixels), with `amount` (0..=1) as its strength.
/// `gamma` is the values' transfer curve: 0 for sRGB's, else a power (1 for linear light). Alpha is
/// untouched. Returns `false`, with `px` unchanged, when nothing is selected or no opaque pixel
/// is left outside the selection to tell the background from the flare.
pub fn reduce(px: &mut [[f32; 4]], sel: &[f32], w: usize, h: usize, diag: f32, amount: f32, gamma: f32) -> bool {
    let n = w * h;
    if n == 0 || px.len() < n || sel.len() < n || !amount.is_finite() || !diag.is_finite() || diag <= 0.0 {
        return false;
    }
    let sel: Vec<f32> = sel[..n].iter().map(|s| if s.is_finite() { s.clamp(0.0, 1.0) } else { 0.0 }).collect();
    if sel.iter().all(|&s| s == 0.0) {
        return false;
    }
    let amount = amount.clamp(0.0, 1.0);
    if amount == 0.0 {
        return true;
    }
    let decode = |v: f32| {
        let v = if v.is_finite() { v } else { 0.0 };
        match gamma {
            1.0 => v,
            g if g > 0.0 => v.clamp(0.0, 1.0).powf(g),
            _ => srgb_to_linear(v.clamp(0.0, 1.0)),
        }
    };
    let encode = |v: f32| match gamma {
        1.0 => v,
        g if g > 0.0 => v.min(1.0).powf(1.0 / g),
        _ => linear_to_srgb(v.min(1.0)),
    };
    let lin: Vec<f32> = px[..n].iter().flat_map(|p| [decode(p[0]), decode(p[1]), decode(p[2])]).collect();
    // The background: the unselected pixels lightly blurred (divided by how much of them the blur
    // saw), then filled into the selection. Transparent pixels have no colour to give it.
    let alpha: Vec<f32> = px[..n].iter().map(|p| if p[3].is_finite() { p[3].clamp(0.0, 1.0) } else { 0.0 }).collect();
    let keep: Vec<f32> = sel.iter().zip(&alpha).map(|(s, a)| (1.0 - s) * a).collect();
    if keep.iter().all(|&k| k <= 0.0) {
        return false;
    }
    let mut weighted: Vec<f32> = lin.as_chunks::<3>().0.iter().zip(&keep).flat_map(|(p, k)| [p[0] * k, p[1] * k, p[2] * k]).collect();
    let mut seen = keep.clone();
    gauss_blur_n(&mut weighted, w, h, 3, RING * diag);
    gauss_blur_n(&mut seen, w, h, 1, RING * diag);
    let around: Vec<f32> = weighted.iter().enumerate().map(|(i, &v)| if seen[i / 3] > 1e-4 { v / seen[i / 3] } else { 0.0 }).collect();
    // Pixels whose visible surroundings are mostly outside the selection keep their own background;
    // the rest is filled. Measured against the opacity, so a faint layer is as sure as a solid one.
    let mut opacity = alpha.clone();
    gauss_blur_n(&mut opacity, w, h, 1, RING * diag);
    let sure: Vec<f32> = seen.iter().zip(&opacity).map(|(&t, &a)| if t > 1e-4 { (2.0 * t / a - 1.0).clamp(0.0, 1.0) } else { 0.0 }).collect();
    if sure.iter().all(|&s| s <= 0.0) {
        return false;
    }
    let background = push_pull(&around, &sure, w, h);
    // The glow: the smooth part of what rises above that background, weighted by opacity so the
    // colour hidden under transparent pixels doesn't count.
    let smooth = (GLOW * diag).max(MIN_GLOW);
    let mut glow: Vec<f32> = lin.iter().zip(&background).enumerate().map(|(i, (&v, &b))| (v - b).max(0.0) * alpha[i / 3]).collect();
    let mut covered = alpha;
    gauss_blur_n(&mut glow, w, h, 3, smooth);
    gauss_blur_n(&mut covered, w, h, 1, smooth);
    for (i, g) in glow.iter_mut().enumerate() {
        *g = if covered[i / 3] > 1e-4 { *g / covered[i / 3] } else { 0.0 };
    }
    let mut soft = sel;
    gauss_blur_n(&mut soft, w, h, 1, FEATHER * diag);
    for (i, p) in px[..n].iter_mut().enumerate() {
        let k = soft[i] * amount;
        if k <= 0.0 {
            continue;
        }
        for c in 0..3 {
            let v = lin[i * 3 + c];
            // Never below black, except a value that already was (32-bit colours outside the gamut).
            let out = (v - glow[i * 3 + c] * k).max(v.min(0.0));
            p[c] = encode(out);
        }
    }
    true
}

#[cfg(test)]
#[path = "deflare_tests.rs"]
mod tests;

//! Reduce Glare: removes the veil of scattered light that a bright light source (the sun, a lamp)
//! lays over a photo, which washes out the scene around it.
//!
//! Glare adds light, so the work is done in linear light. The light source (the clipped pixels)
//! is spread with a glare spread function: a sum of Gaussians whose wider lobes weigh more, a
//! rough 1/r falloff (Talvala et al., "Veiling Glare in High Dynamic Range Imaging", SIGGRAPH
//! 2007). Its strength per channel is fitted so the veil is never brighter than the darkest
//! content near it, and the veil is subtracted. The veil is smooth, so it is measured on a small
//! copy of the image and scaled back up. The light source itself is put back at the end, so the
//! sun stays the brightest thing in the picture.

use photocraft_color::convert::{linear_to_srgb, srgb_to_linear};

use crate::fxutil::{box_blur_n, gauss_blur_n};

/// Longest side, in pixels, of the copy the veil is measured on.
const GRID: usize = 320;
/// Linear luma at and above which a pixel belongs to the light source.
const SOURCE_LUMA: f32 = 0.9;
/// The light source must cover at least this fraction of the image, so stray specular sparkles
/// alone don't count as one.
const MIN_SOURCE: f32 = 1e-4;
/// The glare spread function's lobes, as fractions of the grid's diagonal; each lobe weighs its
/// own width.
const LOBES: [f32; 5] = [0.01, 0.03, 0.08, 0.2, 0.45];
/// The largest share of a pixel's light the veil may take, so the glow next to the source fades
/// instead of turning into a hole.
const MAX_SHARE: f32 = 0.6;
/// Width of the fade from the kept light source to the cleared picture, as a fraction of the
/// diagonal. A narrower fade draws a visible ring around the sun.
const SOURCE_FADE: f32 = 0.03;

fn luma(p: [f32; 3]) -> f32 {
    0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2]
}

/// Removes veiling glare from straight RGBA `px` (`w` × `h`), with `amount` (0..=1) as its
/// strength. `gamma` is the values' transfer curve: 0 for sRGB's, else a power (1 for linear light).
/// Alpha is untouched. Returns whether a light source was found; without one, `px` is unchanged.
pub fn reduce(px: &mut [[f32; 4]], w: usize, h: usize, amount: f32, gamma: f32) -> bool {
    let n = w * h;
    if n == 0 || px.len() < n || !amount.is_finite() {
        return false;
    }
    let amount = amount.clamp(0.0, 1.0);
    let decode = |v: f32| {
        let v = if v.is_finite() { v.max(0.0) } else { 0.0 };
        match gamma {
            1.0 => v,
            g if g > 0.0 => v.min(1.0).powf(g),
            _ => srgb_to_linear(v.min(1.0)),
        }
    };
    let encode = |v: f32| match gamma {
        1.0 => v,
        g if g > 0.0 => v.min(1.0).powf(1.0 / g),
        _ => linear_to_srgb(v.min(1.0)),
    };
    let lin: Vec<[f32; 3]> = px[..n].iter().map(|p| [decode(p[0]), decode(p[1]), decode(p[2])]).collect();
    let source = light_source(&lin, &px[..n], w, h);
    let count = source.iter().filter(|&&s| s > 0.0).count();
    if (count as f32) < MIN_SOURCE * n as f32 {
        return false;
    }
    if amount == 0.0 {
        return true;
    }
    let veil = veil(&lin, &px[..n], &source, w, h, amount);
    let keep = source_mask(&source, w, h);
    for (i, p) in px[..n].iter_mut().enumerate() {
        let k = keep[i];
        for c in 0..3 {
            let l = lin[i][c];
            let v = veil[i][c].min(MAX_SHARE * l);
            // Subtract the veil, then stretch so the scene's white stays white.
            let clear = (l - v).max(0.0) / (1.0 - v).clamp(0.2, 1.0);
            let out = clear * (1.0 - k) + l * k;
            p[c] = encode(out);
        }
    }
    true
}

/// 1 where a visible pixel is at least [`SOURCE_LUMA`] bright, after a 3 × 3 opening that drops
/// single-pixel sparkles.
fn light_source(lin: &[[f32; 3]], px: &[[f32; 4]], w: usize, h: usize) -> Vec<f32> {
    let bright: Vec<bool> = lin.iter().zip(px).map(|(l, p)| p[3] > 0.0 && luma(*l) >= SOURCE_LUMA).collect();
    let eroded = morph(&bright, w, h, false);
    morph(&eroded, w, h, true).into_iter().map(|b| if b { 1.0 } else { 0.0 }).collect()
}

/// A 3 × 3 dilation (`grow`) or erosion of `m`, edges clamped.
fn morph(m: &[bool], w: usize, h: usize, grow: bool) -> Vec<bool> {
    let mut out = vec![false; m.len()];
    for y in 0..h {
        for x in 0..w {
            let mut hit = !grow;
            for yy in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for xx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    let v = m[yy * w + xx];
                    if grow { hit |= v } else { hit &= v }
                }
            }
            out[y * w + x] = hit;
        }
    }
    out
}

/// The veil to subtract at every pixel, in linear light.
fn veil(lin: &[[f32; 3]], px: &[[f32; 4]], source: &[f32], w: usize, h: usize, amount: f32) -> Vec<[f32; 3]> {
    let scale = (GRID as f32 / w.max(h) as f32).min(1.0);
    let (sw, sh) = (((w as f32 * scale).ceil() as usize).max(1), ((h as f32 * scale).ceil() as usize).max(1));
    // Box-averaged small copy: colour in 0..3, weighted by alpha so the colour hidden under
    // transparent pixels doesn't count, and the light source's coverage in 3.
    let mut small = vec![0.0f32; sw * sh * 4];
    let mut weight = vec![0.0f32; sw * sh];
    let mut seen = vec![0.0f32; sw * sh];
    for y in 0..h {
        let cy = y * sh / h;
        for x in 0..w {
            let cell = cy * sw + x * sw / w;
            let i = y * w + x;
            let alpha = if px[i][3].is_finite() { px[i][3].clamp(0.0, 1.0) } else { 0.0 };
            for c in 0..3 {
                small[cell * 4 + c] += lin[i][c] * alpha;
            }
            seen[cell] += alpha;
            small[cell * 4 + 3] += source[i];
            weight[cell] += 1.0;
        }
    }
    for (cell, wt) in weight.iter().enumerate() {
        let (colour, source) = small[cell * 4..cell * 4 + 4].split_at_mut(3);
        for v in colour {
            // A cell with nothing visible never sets the floor.
            *v = if seen[cell] > 0.0 { *v / seen[cell] } else { f32::INFINITY };
        }
        source[0] /= wt.max(1.0);
    }
    let diag = ((sw * sw + sh * sh) as f32).sqrt();
    let coverage: Vec<f32> = small.as_chunks::<4>().0.iter().map(|p| p[3]).collect();
    // The glare spread function: the source spread by each lobe, wider lobes weighing more.
    let mut gsf = vec![0.0f32; sw * sh];
    for lobe in LOBES {
        let mut spread = coverage.clone();
        gauss_blur_n(&mut spread, sw, sh, 1, lobe * diag);
        for (g, s) in gsf.iter_mut().zip(&spread) {
            *g += s * lobe;
        }
    }
    let peak = gsf.iter().copied().fold(0.0f32, f32::max);
    if peak <= 0.0 {
        return vec![[0.0; 3]; w * h];
    }
    gsf.iter_mut().for_each(|g| *g /= peak);
    // The local floor: the veil can't be brighter than the darkest content near it.
    let r = ((0.02 * diag) as usize).max(2);
    let mut floor = vec![0.0f32; sw * sh * 3];
    let mut known = vec![0.0f32; sw * sh];
    for c in 0..3 {
        let plane: Vec<f32> = small.as_chunks::<4>().0.iter().map(|p| p[c]).collect();
        let low = min_filter(&plane, sw, sh, r);
        for (i, v) in low.into_iter().enumerate() {
            floor[i * 3 + c] = if v.is_finite() { v } else { 0.0 };
            known[i] = if v.is_finite() { 1.0 } else { 0.0 };
        }
    }
    // Divided by how much of a known floor the blur saw, so transparent areas don't darken it.
    gauss_blur_n(&mut floor, sw, sh, 3, r as f32);
    gauss_blur_n(&mut known, sw, sh, 1, r as f32);
    for (i, v) in floor.iter_mut().enumerate() {
        *v = if known[i / 3] > 1e-4 { *v / known[i / 3] } else { 0.0 };
    }
    // Each channel's strength: a low quantile of floor ÷ spread where the spread is felt and the
    // source isn't, so the veil fits under almost all of the content.
    let felt: Vec<usize> = (0..sw * sh).filter(|&i| gsf[i] > 0.05 && coverage[i] < 0.01 && seen[i] > 0.0).collect();
    if felt.len() < 20 {
        return vec![[0.0; 3]; w * h];
    }
    let mut strength = [0.0f32; 3];
    for (c, s) in strength.iter_mut().enumerate() {
        let mut ratios: Vec<f32> = felt.iter().map(|&i| floor[i * 3 + c] / gsf[i]).collect();
        let k = ratios.len() / 20;
        *s = *ratios.select_nth_unstable_by(k, f32::total_cmp).1;
    }
    let small_veil: Vec<[f32; 3]> = (0..sw * sh).map(|i| std::array::from_fn(|c| (gsf[i] * strength[c]).min(0.9 * floor[i * 3 + c]) * amount)).collect();
    upsample(&small_veil, sw, sh, w, h)
}

/// A square minimum filter of radius `r`, as two one-dimensional passes, edges clamped.
fn min_filter(plane: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    let mut rows = vec![0.0f32; plane.len()];
    for y in 0..h {
        for x in 0..w {
            rows[y * w + x] = (x.saturating_sub(r)..=(x + r).min(w - 1)).map(|xx| plane[y * w + xx]).fold(f32::INFINITY, f32::min);
        }
    }
    let mut out = vec![0.0f32; plane.len()];
    for y in 0..h {
        for x in 0..w {
            out[y * w + x] = (y.saturating_sub(r)..=(y + r).min(h - 1)).map(|yy| rows[yy * w + x]).fold(f32::INFINITY, f32::min);
        }
    }
    out
}

/// Bilinear upsampling of the `sw` × `sh` grid to `w` × `h`, sampling cell centres.
fn upsample(small: &[[f32; 3]], sw: usize, sh: usize, w: usize, h: usize) -> Vec<[f32; 3]> {
    let axis = |i: usize, from: usize, to: usize| {
        let f = ((i as f32 + 0.5) * from as f32 / to as f32 - 0.5).clamp(0.0, (from - 1) as f32);
        let lo = f.floor() as usize;
        (lo, (lo + 1).min(from - 1), f - lo as f32)
    };
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        let (y0, y1, fy) = axis(y, sh, h);
        for x in 0..w {
            let (x0, x1, fx) = axis(x, sw, w);
            out.push(std::array::from_fn(|c| {
                let top = small[y0 * sw + x0][c] * (1.0 - fx) + small[y0 * sw + x1][c] * fx;
                let bottom = small[y1 * sw + x0][c] * (1.0 - fx) + small[y1 * sw + x1][c] * fx;
                top * (1.0 - fy) + bottom * fy
            }));
        }
    }
    out
}

/// How much of the original to keep at each pixel: 1 over the whole light source, fading out around
/// it over [`SOURCE_FADE`]. The blur of a large source is about half at its edge, so it is doubled to
/// meet the source there without a step.
fn source_mask(source: &[f32], w: usize, h: usize) -> Vec<f32> {
    let mut grown = source.to_vec();
    box_blur_n(&mut grown, w, h, 1, 3);
    grown.iter_mut().for_each(|v| *v = if *v > 0.0 { 1.0 } else { 0.0 });
    let diag = ((w * w + h * h) as f32).sqrt();
    gauss_blur_n(&mut grown, w, h, 1, SOURCE_FADE * diag);
    grown.into_iter().zip(source).map(|(v, &s)| (2.0 * v).clamp(0.0, 1.0).max(s)).collect()
}

#[cfg(test)]
#[path = "glare_tests.rs"]
mod tests;

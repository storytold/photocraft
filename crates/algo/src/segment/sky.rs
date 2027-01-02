//! Select › Sky: classical sky segmentation (no learned model).
//!
//! 1. At a reduced working resolution every pixel gets a *sky likelihood*: a colour prior
//!    (blue and bright, or bright and unsaturated for overcast / cloud, or a bright warm glow
//!    for sunsets) times a smoothness term (sky has little gradient energy).
//! 2. Seeds are likely-sky pixels in the top rows, falling back to substantial high-confidence
//!    components in the upper half when the top is obstructed. The sky region grows from them
//!    through 4-connected neighbours that stay likely-sky and change colour gradually.
//! 3. Sky seen through gaps (between branches) is not connected to the top: likely-sky pixels
//!    that fit a colour model (GMM) of the grown sky are added too. Small holes are filled.
//! 4. Ground the growth reached through a faint stretch of the skyline (snow, haze, water) is cut
//!    off again, see `cut_leaks`.
//! 5. The binary working-resolution mask is upsampled and refined at full resolution with a
//!    guided filter (He, Sun & Tang, "Guided Image Filtering", ECCV 2010) on the luminance, tile
//!    by tile and only where the mask is mixed, which gives soft edges around foliage.

use photocraft_geom::Rect;

use super::gmm::Gmm;
use super::{Region, RgbImage, Sampler, clean_mask, scale_for, subsample, trim_region};
use crate::matting::{box_mean, guided_filter_gray};

/// Working-resolution budget (pixels).
pub const WORK_PX: usize = 160_000;

/// Sky selection options.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkyParams {
    /// 0–100: higher is stricter (fewer, more certain sky pixels).
    pub threshold: f32,
    /// 0–100: edge softness of the refined mask.
    pub softness: f32,
}

impl Default for SkyParams {
    /// Default parameters (threshold 50, softness 50).
    fn default() -> Self {
        Self { threshold: 50.0, softness: 50.0 }
    }
}

/// Hermite interpolation between `e0` and `e1` with cubic smoothing.
#[inline]
fn smooth(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Rec. 601 perceptual luminance of an RGB triple.
#[inline]
fn luma(p: [f32; 3]) -> f32 {
    0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2]
}

/// Euclidean distance between two RGB colours.
#[inline]
fn rgb_dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// Colour prior: how sky-like a colour is on its own (0–1).
pub fn colour_prior(p: [f32; 3]) -> f32 {
    let [r, g, b] = p;
    let y = luma(p);
    let mx = r.max(g).max(b);
    let mn = r.min(g).min(b);
    let sat = if mx > 1e-4 { (mx - mn) / mx } else { 0.0 };
    // Blue sky: blue dominates red clearly and isn't far below green (excludes foliage).
    let blue = smooth(0.02, 0.12, b - r) * smooth(-0.12, 0.0, b - g) * smooth(0.18, 0.4, y);
    // Overcast / clouds / haze: bright and nearly neutral.
    let white = smooth(0.5, 0.75, y) * (1.0 - smooth(0.12, 0.3, sat));
    // Sunset glow: bright and warm, kept weaker (warm walls are common too).
    let warm = 0.6 * smooth(0.55, 0.8, y) * smooth(0.0, 0.1, r - b) * (1.0 - smooth(0.05, 0.25, g - b - 0.2));
    blue.max(white).max(warm)
}

/// Per-pixel sky likelihood of a working-resolution image (colour prior × smoothness).
pub fn likelihood(img: &RgbImage) -> Vec<f32> {
    let (w, h) = (img.w, img.h);
    let y: Vec<f32> = img.px.iter().map(|p| luma(*p)).collect();
    let at = |x: isize, yy: isize| y[(yy.clamp(0, h as isize - 1) as usize) * w + x.clamp(0, w as isize - 1) as usize];
    let mut grad = vec![0.0f32; w * h];
    for yy in 0..h as isize {
        for x in 0..w as isize {
            let gx = (at(x + 1, yy - 1) + 2.0 * at(x + 1, yy) + at(x + 1, yy + 1)) - (at(x - 1, yy - 1) + 2.0 * at(x - 1, yy) + at(x - 1, yy + 1));
            let gy = (at(x - 1, yy + 1) + 2.0 * at(x, yy + 1) + at(x + 1, yy + 1)) - (at(x - 1, yy - 1) + 2.0 * at(x, yy - 1) + at(x + 1, yy - 1));
            grad[yy as usize * w + x as usize] = (gx * gx + gy * gy).sqrt() / 8.0;
        }
    }
    let tex = box_mean(&grad, w, h, 2);
    img.px.iter().zip(&tex).map(|(p, t)| colour_prior(*p) * (1.0 - smooth(0.015, 0.07, *t))).collect()
}

/// Binary sky mask at working resolution (`None` when no plausible sky region is found).
pub fn sky_mask_low(img: &RgbImage, threshold: f32) -> Option<Vec<bool>> {
    let (w, h) = (img.w, img.h);
    if w < 2 || h < 2 {
        return None;
    }
    let like = likelihood(img);
    let t = 0.12 + 0.6 * (threshold.clamp(0.0, 100.0) / 100.0);
    // Seeds: likely sky in the top rows.
    let top = (h / 40).max(1);
    let mut mask = vec![false; w * h];
    let mut stack = Vec::new();
    for i in 0..top * w {
        if like[i] > t {
            mask[i] = true;
            stack.push(i);
        }
    }
    let max_step = 0.12f32;
    if stack.len() * 20 < top * w {
        // An overhang can hide the entire top band. Discard the sparse top seeds before
        // looking for more certain, connected sky patches below it.
        mask.fill(false);
        stack = obstructed_sky_seeds(img, &like, t + 0.1, max_step);
        if stack.is_empty() {
            return None;
        }
        for &i in &stack {
            if let Some(m) = mask.get_mut(i) {
                *m = true;
            }
        }
    }
    let seeds = mask.clone();
    // Region growing with a gradual-change constraint.
    while let Some(i) = stack.pop() {
        let (x, y) = (i % w, i / w);
        let n = [(x > 0).then(|| i - 1), (x + 1 < w).then(|| i + 1), (y > 0).then(|| i - w), (y + 1 < h).then(|| i + w)];
        for j in n.into_iter().flatten() {
            if mask[j] || like[j] <= t {
                continue;
            }
            let (a, b) = (img.px[i], img.px[j]);
            if rgb_dist(a, b) < max_step {
                mask[j] = true;
                stack.push(j);
            }
        }
    }
    // Sky seen through gaps: likely-sky pixels that fit the grown sky's colours.
    let samples: Vec<[f32; 3]> = img.px.iter().zip(&mask).filter(|(_, m)| **m).map(|(p, _)| *p).collect();
    if samples.len() >= 16
        && let Some(g) = Gmm::fit(&subsample(&samples, 4000), 3, 1e-4)
    {
        let mut nl: Vec<f32> = subsample(&samples, 2000).iter().map(|p| g.neg_log(*p)).collect();
        nl.sort_by(f32::total_cmp);
        let cut = nl[(nl.len() * 95 / 100).min(nl.len() - 1)];
        for (i, m) in mask.iter_mut().enumerate() {
            if !*m && like[i] > t + 0.1 && g.neg_log(img.px[i]) <= cut {
                *m = true;
            }
        }
    }
    let mask = cut_leaks(img, mask, &seeds);
    let mask = clean_mask(&mask, w, h, 0.002, 0.01);
    if is_backdrop(img, &mask, top) {
        return None;
    }
    mask.iter().any(|v| *v).then_some(mask)
}

/// Gradient magnitude over all three channels (Sobel, per pixel step). Unlike the luma texture
/// in [`likelihood`] it is not smoothed, so it also sees thin edges and pure colour changes.
fn colour_gradient(img: &RgbImage) -> Vec<f32> {
    let (w, h) = (img.w, img.h);
    let at = |x: usize, y: usize| img.px.get(y * w + x).copied().unwrap_or_default();
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        let (y0, y1) = (y.saturating_sub(1), (y + 1).min(h - 1));
        for x in 0..w {
            let (x0, x1) = (x.saturating_sub(1), (x + 1).min(w - 1));
            let (nw, n, ne) = (at(x0, y0), at(x, y0), at(x1, y0));
            let (we, ea) = (at(x0, y), at(x1, y));
            let (sw, s, se) = (at(x0, y1), at(x, y1), at(x1, y1));
            let mut sum = 0.0f32;
            for c in 0..3 {
                let gx = (ne[c] + 2.0 * ea[c] + se[c]) - (nw[c] + 2.0 * we[c] + sw[c]);
                let gy = (sw[c] + 2.0 * s[c] + se[c]) - (nw[c] + 2.0 * n[c] + ne[c]);
                sum += gx * gx + gy * gy;
            }
            out.push(sum.sqrt() / 8.0);
        }
    }
    out
}

/// Grows `mask` by one pixel in all eight directions, staying inside `within`.
fn dilate_within(mask: &[bool], within: &[bool], w: usize, h: usize) -> Vec<bool> {
    let set = |x: usize, y: usize| mask.get(y * w + x).copied().unwrap_or(false);
    within
        .iter()
        .enumerate()
        .map(|(i, inside)| {
            let (x, y) = (i % w, i / w);
            *inside && (y.saturating_sub(1)..=(y + 1).min(h - 1)).any(|yy| (x.saturating_sub(1)..=(x + 1).min(w - 1)).any(|xx| set(xx, yy)))
        })
        .collect()
}

/// For every pixel, whether `sky` has a pixel in the same column at or below it.
fn sky_at_or_below(sky: &[bool], w: usize, h: usize) -> Vec<bool> {
    let mut out = sky.to_vec();
    for i in (0..w * h.saturating_sub(1)).rev() {
        let below = out.get(i + w).copied().unwrap_or(false);
        if let Some(o) = out.get_mut(i) {
            *o |= below;
        }
    }
    out
}

/// The pixels that have `sky` above them in their column and, in their row, on both sides no more
/// than `max_gap` pixels apart.
fn between_sky(sky: &[bool], w: usize, h: usize, max_gap: usize) -> Vec<bool> {
    let mut out = vec![false; w * h];
    let mut above = vec![false; w];
    for (row, o) in sky.chunks_exact(w).zip(out.chunks_exact_mut(w)) {
        let mut last = None;
        for (x, _) in row.iter().enumerate().filter(|(_, s)| **s) {
            if let Some(l) = last
                && x - l <= max_gap
                && let (Some(gap), Some(above)) = (o.get_mut(l..x), above.get(l..x))
            {
                gap.copy_from_slice(above);
            }
            last = Some(x);
        }
        for (a, s) in above.iter_mut().zip(row) {
            *a |= *s;
        }
    }
    out
}

/// How many pixels of each of the `n` regions labelled in `lab` are set in `set`.
fn count_in_regions(lab: &[u32], n: usize, set: impl Iterator<Item = bool>) -> Vec<usize> {
    let mut out = vec![0usize; n];
    for (l, _) in lab.iter().zip(set).filter(|(_, s)| *s) {
        if let Some(c) = out.get_mut(*l as usize) {
            *c += 1;
        }
    }
    out
}

/// Takes out of `mask` what the region growing reached by leaking through a faint stretch of the
/// skyline: snow, haze, water and pale buildings are as smooth and sky-coloured as the sky, and a
/// gap of one pixel in the edge around them is enough.
///
/// The calm parts of the mask (no edge by the sky's own standard) are shrunk, which closes narrow
/// gaps, and split into connected regions. The regions holding `seeds` are sky. So are those with
/// the colours of the sky found so far (blue behind a cloud bank or between branches), those with
/// sky below them (a cloud has that, ground does not) and the sun's disc. The rest is a leak.
fn cut_leaks(img: &RgbImage, mask: Vec<bool>, seeds: &[bool]) -> Vec<bool> {
    /// Gaps in the skyline up to twice this wide are closed.
    const SHRINK: usize = 2;
    /// Gradient a clear sky may have.
    const CALM: f32 = 0.02;
    /// Gradient no sky may have, however cloudy it is.
    const CALM_MAX: f32 = 0.06;
    let (w, h) = (img.w, img.h);
    let grad = colour_gradient(img);
    // A cloudy sky has stronger gradients of its own: measure them near the top.
    let band = (h / 10).max(1) * w;
    let mut top: Vec<f32> = grad.iter().zip(&mask).take(band).filter(|(_, m)| **m).map(|(g, _)| *g).collect();
    top.sort_by(f32::total_cmp);
    let own = top.get(top.len() * 9 / 10).copied().unwrap_or(0.0);
    let limit = (2.0 * own).clamp(CALM, CALM_MAX);
    let all = vec![true; w * h];
    let mut rough: Vec<bool> = grad.iter().zip(&mask).map(|(g, m)| !*m || *g >= limit).collect();
    for _ in 0..SHRINK {
        rough = dilate_within(&rough, &all, w, h);
    }
    let core: Vec<bool> = rough.iter().map(|r| !r).collect();
    let (lab, sizes) = super::components4(&core, w, h);
    let in_regions = |set: &mut dyn Iterator<Item = bool>| count_in_regions(&lab, sizes.len(), set);
    let pixels = |sky: &[bool]| -> Vec<bool> { lab.iter().map(|l| sky.get(*l as usize).copied().unwrap_or(false)).collect() };
    // Region 0 is everything outside the core; it never becomes sky.
    let mut sky: Vec<bool> = in_regions(&mut seeds.iter().copied()).iter().enumerate().map(|(l, n)| l != 0 && *n > 0).collect();
    // Nothing calm enough to tell sky from ground by: leave the mask as it is.
    if !sky.contains(&true) {
        return mask;
    }
    // Each round can add the colours of the regions found in the one before.
    for _ in 0..8 {
        let found = pixels(&sky);
        let samples: Vec<[f32; 3]> = img.px.iter().zip(&found).filter(|(_, f)| **f).map(|(p, _)| *p).collect();
        let Some(g) = Gmm::fit(&subsample(&samples, 4000), 3, 1e-4) else { break };
        let mut nl: Vec<f32> = subsample(&samples, 2000).iter().map(|p| g.neg_log(*p)).collect();
        nl.sort_by(f32::total_cmp);
        let Some(cut) = nl.get(nl.len() * 99 / 100) else { break };
        let open = |i: usize| core.get(i) == Some(&true) && found.get(i) == Some(&false);
        let alike = in_regions(&mut img.px.iter().enumerate().map(|(i, p)| open(i) && g.neg_log(*p) <= *cut));
        let floating = in_regions(&mut sky_at_or_below(&found, w, h).into_iter());
        let mut grew = false;
        for (l, s) in sky.iter_mut().enumerate().skip(1).filter(|(_, s)| !**s) {
            let count = |v: &[usize]| v.get(l).copied().unwrap_or(0);
            let size = count(&sizes);
            if count(&alike) * 10 >= size * 3 || count(&floating) * 2 >= size {
                *s = true;
                grew = true;
            }
        }
        if !grew {
            break;
        }
    }
    // The sun: small, burnt out and with sky on both sides and above, cut off by its own glow.
    let found = pixels(&sky);
    let around = in_regions(&mut between_sky(&found, w, h, w).into_iter());
    let white = in_regions(&mut img.px.iter().map(|p| p.iter().all(|c| *c >= 0.9)));
    for (l, s) in sky.iter_mut().enumerate().skip(1) {
        let count = |v: &[usize]| v.get(l).copied().unwrap_or(0);
        let size = count(&sizes);
        *s |= size * 50 <= w * h && count(&around) * 2 >= size && count(&white) * 10 >= size * 9;
    }
    let mut reached = pixels(&sky);
    // Undo the shrinking, and take in the edge pixels themselves.
    for _ in 0..SHRINK + 2 {
        reached = dilate_within(&reached, &mask, w, h);
    }
    // The glow between the sun and the horizon.
    let glow = between_sky(&reached, w, h, w / 40);
    for ((r, g), m) in reached.iter_mut().zip(glow).zip(&mask) {
        *r |= g && *m;
    }
    let rest: Vec<bool> = mask.iter().zip(&reached).map(|(m, r)| *m && !*r).collect();
    let (lab, sizes) = super::components4(&rest, w, h);
    let floating = count_in_regions(&lab, sizes.len(), sky_at_or_below(&reached, w, h).into_iter());
    let speck = mask.iter().filter(|m| **m).count() / 1000;
    let keep: Vec<bool> = floating.iter().zip(&sizes).enumerate().map(|(l, (n, size))| l != 0 && (*size <= speck || *n * 2 >= *size)).collect();
    reached.iter().zip(&lab).map(|(r, l)| *r || keep.get(*l as usize).copied().unwrap_or(false)).collect()
}

/// Without border evidence, require a connected patch of at least 0.5% of the image (and
/// 16 pixels). Searching only the upper half avoids using water or blue ground as seeds;
/// counting each component separately keeps scattered bright specks from passing the gate.
/// Adjacent pixels must satisfy the same gradual colour constraint (`max_step`) as region growing.
fn obstructed_sky_seeds(img: &RgbImage, like: &[f32], threshold: f32, max_step: f32) -> Vec<usize> {
    let (w, h) = (img.w, img.h);
    let Some(area) = w.checked_mul(h) else { return Vec::new() };
    let Some(upper) = w.checked_mul(h.div_ceil(2)) else { return Vec::new() };
    if img.px.len() < upper {
        return Vec::new();
    }
    let Some(like) = like.get(..upper) else { return Vec::new() };
    let minimum = area.div_ceil(200).max(16);
    let mut seen = vec![false; upper];
    let mut seeds = Vec::new();
    let mut component = Vec::new();
    for (start, &score) in like.iter().enumerate() {
        if score <= threshold || seen.get(start).copied().unwrap_or(true) {
            continue;
        }
        component.clear();
        component.push(start);
        if let Some(s) = seen.get_mut(start) {
            *s = true;
        }
        let mut cursor = 0;
        while let Some(&i) = component.get(cursor) {
            cursor += 1;
            let x = i % w;
            let neighbours = [(x > 0).then(|| i - 1), (x + 1 < w).then(|| i + 1), i.checked_sub(w), i.checked_add(w).filter(|j| *j < upper)];
            for j in neighbours.into_iter().flatten() {
                if like.get(j).is_some_and(|v| *v > threshold)
                    && let Some(s) = seen.get_mut(j)
                    && !*s
                {
                    let (a, b) = (img.px[i], img.px[j]);
                    if rgb_dist(a, b) < max_step {
                        *s = true;
                        component.push(j);
                    }
                }
            }
        }
        if component.len() >= minimum {
            seeds.extend_from_slice(&component);
        }
    }
    seeds
}

/// A neutral region that also covers most of the bottom rows is a studio or product backdrop,
/// not an overcast sky (which never reaches the bottom of a photo); blue sky is never one.
fn is_backdrop(img: &RgbImage, mask: &[bool], rows: usize) -> bool {
    let (w, h) = (img.w, img.h);
    let bottom = (h - rows.min(h)) * w..h * w;
    let Some(bottom_rows) = mask.get(bottom) else { return false };
    let covered = bottom_rows.iter().filter(|m| **m).count();
    if covered * 10 < bottom_rows.len() * 6 {
        return false;
    }
    let (mut sat, mut n) = (0.0f32, 0usize);
    for (p, _) in img.px.iter().zip(mask).filter(|(_, m)| **m) {
        let (mx, mn) = (p[0].max(p[1]).max(p[2]), p[0].min(p[1]).min(p[2]));
        sat += if mx > 1e-4 { (mx - mn) / mx } else { 0.0 };
        n += 1;
    }
    n > 0 && sat / (n as f32) < 0.1
}

/// Selects the sky over `canvas`. `None` if no sky was found.
pub fn select_sky(sampler: &dyn Sampler, canvas: Rect, p: SkyParams) -> Option<Region> {
    if canvas.width() < 4 || canvas.height() < 4 {
        return None;
    }
    let step = scale_for(canvas, WORK_PX);
    let img = sampler.rgb_scaled(canvas, step);
    let (lw, lh) = (img.w, img.h);
    let low = sky_mask_low(&img, p.threshold)?;
    let lowf: Vec<f32> = low.iter().map(|v| if *v { 1.0 } else { 0.0 }).collect();
    let soft = p.softness.clamp(0.0, 100.0) / 100.0;
    let r = ((step as f32 * (1.0 + 2.0 * soft)).ceil() as usize).max(3);
    let eps = 1e-4 + 4e-3 * soft;
    // Contrast after filtering: soft 0 → narrow ramp, 1 → the filter output as is.
    let k = 0.08 + 0.42 * soft;
    let (w, h) = (canvas.width() as usize, canvas.height() as usize);
    let coarse = |x: i32, y: i32| -> f32 {
        // Bilinear upsample of the working mask (pixel centres).
        let fx = ((x - canvas.x0) as f32 + 0.5) / step as f32 - 0.5;
        let fy = ((y - canvas.y0) as f32 + 0.5) / step as f32 - 0.5;
        let (x0, y0) = (fx.floor(), fy.floor());
        let (ax, ay) = (fx - x0, fy - y0);
        let g = |xx: f32, yy: f32| lowf[(yy.clamp(0.0, lh as f32 - 1.0) as usize) * lw + xx.clamp(0.0, lw as f32 - 1.0) as usize];
        let top = g(x0, y0) * (1.0 - ax) + g(x0 + 1.0, y0) * ax;
        let bot = g(x0, y0 + 1.0) * (1.0 - ax) + g(x0 + 1.0, y0 + 1.0) * ax;
        top * (1.0 - ay) + bot * ay
    };
    const T: i32 = 256;
    let mut tiles = Vec::new();
    let mut ty = canvas.y0;
    while ty < canvas.y1 {
        let mut tx = canvas.x0;
        while tx < canvas.x1 {
            tiles.push(Rect::new(tx, ty, (tx + T).min(canvas.x1), (ty + T).min(canvas.y1)));
            tx += T;
        }
        ty += T;
    }
    let ri = r as i32;
    let run = |t: &Rect| -> (Rect, Vec<u8>) {
        let win = t.inflate(ri).intersect(&canvas);
        let (ww, wh) = (win.width() as usize, win.height() as usize);
        let pm: Vec<f32> = (0..ww * wh).map(|i| coarse(win.x0 + (i % ww) as i32, win.y0 + (i / ww) as i32)).collect();
        let lo = pm.iter().copied().fold(f32::MAX, f32::min);
        let hi = pm.iter().copied().fold(f32::MIN, f32::max);
        let crop = |v: &[f32]| -> Vec<u8> {
            let mut o = Vec::with_capacity(t.width() as usize * t.height() as usize);
            for y in t.y0..t.y1 {
                for x in t.x0..t.x1 {
                    let q = v[(y - win.y0) as usize * ww + (x - win.x0) as usize];
                    o.push((smooth(0.5 - k, 0.5 + k, q) * 255.0).round() as u8);
                }
            }
            o
        };
        if hi <= 0.0 || lo >= 1.0 {
            return (*t, vec![if lo >= 1.0 { 255 } else { 0 }; t.width() as usize * t.height() as usize]);
        }
        let guide: Vec<f32> = sampler.rgb(win).px.iter().map(|q| luma(*q)).collect();
        let q = guided_filter_gray(&guide, &pm, ww, wh, r, eps);
        (*t, crop(&q))
    };
    #[cfg(not(target_arch = "wasm32"))]
    let parts: Vec<(Rect, Vec<u8>)> = {
        use rayon::prelude::*;
        tiles.par_iter().map(run).collect()
    };
    #[cfg(target_arch = "wasm32")]
    let parts: Vec<(Rect, Vec<u8>)> = tiles.iter().map(run).collect();
    let mut mask = vec![0u8; w * h];
    for (t, v) in parts {
        let tw = t.width() as usize;
        for (row, y) in (t.y0..t.y1).enumerate() {
            let o = (y - canvas.y0) as usize * w + (t.x0 - canvas.x0) as usize;
            mask[o..o + tw].copy_from_slice(&v[row * tw..(row + 1) * tw]);
        }
    }
    trim_region(Region { bbox: canvas, mask })
}

#[cfg(test)]
mod tests {
    use super::super::ImageSampler;
    use super::*;

    /// Blue gradient sky over textured ground, with a dark round "tree" crown on a trunk
    /// reaching into the sky.
    pub(crate) fn landscape(w: usize, h: usize) -> RgbImage {
        let horizon = h * 3 / 5;
        RgbImage::from_fn(w, h, |x, y| {
            let (cx, cy, rr) = (w as f32 * 0.7, h as f32 * 0.35, h as f32 * 0.18);
            let in_crown = ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt() < rr;
            let in_trunk = (x as f32 - cx).abs() < 3.0 && y as f32 > cy && y < horizon;
            let n = (((x * 7919 + y * 104_729) % 97) as f32 / 97.0 - 0.5) * 0.25;
            if in_crown {
                [0.1 + n * 0.5, 0.35 + n, 0.1 + n * 0.5]
            } else if in_trunk {
                [0.3 + n * 0.3, 0.2, 0.1]
            } else if y < horizon {
                let t = y as f32 / horizon as f32;
                [0.25 + 0.4 * t, 0.5 + 0.3 * t, 0.9 + 0.05 * t]
            } else {
                [0.35 + n, 0.3 + n, 0.15 + n * 0.5]
            }
        })
    }

    #[test]
    fn finds_sky_and_not_ground_or_tree() {
        let img = landscape(160, 100);
        let r = select_sky(&ImageSampler { img: &img, origin: (0, 0) }, Rect::new(0, 0, 160, 100), SkyParams::default()).expect("sky");
        assert!(r.at(10, 5) > 0.9, "top-left sky");
        assert!(r.at(80, 50) > 0.9, "sky near the horizon");
        assert!(r.at(10, 80) < 0.1, "ground");
        assert!(r.at(112, 35) < 0.1, "tree crown");
        assert!(r.bbox.y1 <= 64, "{:?}", r.bbox);
    }

    #[test]
    fn no_sky_in_a_ground_only_image() {
        let img = RgbImage::from_fn(64, 64, |x, y| {
            let n = (((x * 7919 + y * 104_729) % 97) as f32 / 97.0 - 0.5) * 0.3;
            [0.35 + n, 0.3 + n, 0.12]
        });
        assert!(select_sky(&ImageSampler { img: &img, origin: (0, 0) }, Rect::new(0, 0, 64, 64), SkyParams::default()).is_none());
    }

    #[test]
    fn overcast_sky_is_found() {
        let img = RgbImage::from_fn(64, 64, |_, y| if y < 30 { [0.85, 0.86, 0.88] } else { [0.2, 0.3, 0.1] });
        let r = select_sky(&ImageSampler { img: &img, origin: (0, 0) }, Rect::new(0, 0, 64, 64), SkyParams::default()).expect("sky");
        assert!(r.at(30, 10) > 0.9 && r.at(30, 50) < 0.1);
    }

    #[test]
    fn finds_obstructed_blue_and_overcast_sky_in_disconnected_openings() {
        for sky in [[0.35, 0.6, 0.95], [0.85, 0.86, 0.88]] {
            // A dark arch with two openings: neither sky component touches an image edge.
            let img =
                RgbImage::from_fn(
                    160,
                    100,
                    |x, y| {
                        if (15..65).contains(&y) && ((15..65).contains(&x) || (95..145).contains(&x)) { sky } else { [0.12, 0.2, 0.1] }
                    },
                );
            for threshold in [0.0, 50.0, 100.0] {
                let p = SkyParams { threshold, ..SkyParams::default() };
                let r = select_sky(&ImageSampler { img: &img, origin: (0, 0) }, Rect::new(0, 0, 160, 100), p).expect("sky beneath arch");
                assert!(r.at(40, 30) > 0.9 && r.at(120, 30) > 0.9, "both disconnected openings: {sky:?}, {threshold}");
                assert!(r.at(40, 55) > 0.9, "growth beyond the upper-half seed search");
                assert!(r.at(40, 5) < 0.1, "overhead obstruction");
                assert!(r.at(80, 30) < 0.1, "arch pillar");
                assert!(r.at(40, 85) < 0.1, "ground");
            }
        }
    }

    #[test]
    fn obstructed_fallback_rejects_small_patches_and_lower_half_objects() {
        for colour in [[0.35, 0.6, 0.95], [0.9, 0.9, 0.92]] {
            let img = RgbImage::from_fn(160, 100, |x, y| {
                if ((20..26).contains(&x) && (20..26).contains(&y)) || ((20..140).contains(&x) && (65..95).contains(&y)) { colour } else { [0.12, 0.2, 0.1] }
            });
            assert!(sky_mask_low(&img, 50.0).is_none(), "small upper patch and large lower object: {colour:?}");
        }
    }

    #[test]
    fn obstructed_neutral_backdrop_is_still_rejected() {
        let img = RgbImage::from_fn(160, 100, |_, y| if y < 12 { [0.12, 0.2, 0.1] } else { [0.95, 0.95, 0.94] });
        assert!(sky_mask_low(&img, 50.0).is_none());
    }

    #[test]
    fn fallback_requires_individually_large_four_connected_components() {
        let (w, h) = (80, 80);
        let img = RgbImage { w, h, px: vec![[0.35, 0.6, 0.95]; w * h] };
        // Enough total likely pixels to pass the area gate, but no large component.
        let mut like: Vec<f32> = (0..w * h).map(|i| if i % w % 4 == 0 && i / w % 4 == 0 { 1.0 } else { 0.0 }).collect();
        assert!(obstructed_sky_seeds(&img, &like, 0.5, 0.12).is_empty());
        // Adjacent row ends must not join across the horizontal image boundary.
        like.fill(0.0);
        for y in 10..20 {
            for x in 0..2 {
                like[y * w + x] = 1.0;
                like[(y - 1) * w + w - 1 - x] = 1.0;
            }
        }
        assert!(obstructed_sky_seeds(&img, &like, 0.5, 0.12).is_empty());
    }

    #[test]
    fn obstructed_fallback_excludes_attached_differently_coloured_patch() {
        let (w, h) = (160, 100);
        // Minimum qualifying component size: area.div_ceil(200).max(16) = 16000 / 200 = 80.
        // Sky component is 40x40 = 1600 pixels in rows 15..55, cols 20..60 (qualifies).
        // Attached differently coloured patch is 2x5 = 10 pixels in rows 20..25, cols 60..62 (< 80 min).
        // Both patches have high likelihood, but their colour distance exceeds max_step (0.12).
        let img = RgbImage::from_fn(w, h, |x, y| {
            if (15..55).contains(&y) && (20..60).contains(&x) {
                [0.35, 0.6, 0.95]
            } else if (20..25).contains(&y) && (60..62).contains(&x) {
                [0.85, 0.86, 0.88]
            } else {
                [0.12, 0.2, 0.1]
            }
        });
        let mask = sky_mask_low(&img, 50.0).expect("sky mask");
        assert!(mask[30 * w + 40], "qualifying blue sky must be in mask");
        for y in 20..25 {
            for x in 60..62 {
                assert!(!mask[y * w + x], "attached patch at ({x}, {y}) must be excluded from mask");
            }
        }
    }

    /// #4634: a near-white studio backdrop around a product is not an overcast sky, but blue sky
    /// reaching the bottom (a photo taken upward) still is.
    #[test]
    fn a_white_backdrop_is_not_sky_but_a_blue_sky_down_to_the_bottom_is() {
        let disc = |x: usize, y: usize| ((x as f32 - 75.0).powi(2) + (y as f32 - 50.0).powi(2)).sqrt() < 30.0;
        let img = RgbImage::from_fn(150, 100, |x, y| if disc(x, y) { [0.12, 0.12, 0.12] } else { [0.95, 0.95, 0.94] });
        assert!(select_sky(&ImageSampler { img: &img, origin: (0, 0) }, Rect::new(0, 0, 150, 100), SkyParams::default()).is_none());
        let img = RgbImage::from_fn(150, 100, |x, y| if disc(x, y) { [0.12, 0.3, 0.1] } else { [0.35, 0.6, 0.95] });
        let r = select_sky(&ImageSampler { img: &img, origin: (0, 0) }, Rect::new(0, 0, 150, 100), SkyParams::default()).expect("blue sky");
        assert!(r.at(5, 95) > 0.9 && r.at(75, 50) < 0.1);
    }

    /// A smooth pale mountain or a lake is as sky-like in colour as the sky, so only the edge
    /// between them keeps it out, also where haze leaves a gap in that edge.
    #[test]
    fn smooth_sky_coloured_ground_behind_a_skyline_is_not_sky() {
        let (w, h) = (240, 150);
        for ground in [[0.86, 0.85, 0.88], [0.36, 0.6, 0.74]] {
            let img = RgbImage::from_fn(w, h, |x, y| {
                let t = y as f32 / h as f32;
                let sky = [0.3 + 0.5 * t, 0.52 + 0.35 * t, 0.86 + 0.08 * t];
                if y < 80 {
                    return sky;
                }
                // Haze fades the skyline away around x = 120.
                let haze = (1.0 - (x as f32 - 120.0).abs() / 12.0).clamp(0.0, 1.0);
                let below = (1.0 - (y as f32 - 80.0) / 30.0).clamp(0.0, 1.0);
                std::array::from_fn(|c| ground[c] + (sky[c] - ground[c]) * haze * below)
            });
            let mask = sky_mask_low(&img, 50.0).expect("sky");
            assert!(mask[40 * w + 20] && mask[70 * w + 200], "sky above the skyline: {ground:?}");
            for (x, y) in [(20, 100), (200, 100), (120, 135), (60, 145)] {
                assert!(!mask[y * w + x], "ground at ({x}, {y}): {ground:?}");
            }
        }
    }

    /// Blue sky under a hard-edged cloud bank that spans the picture is still sky: an edge alone
    /// does not end it.
    #[test]
    fn sky_below_a_cloud_bank_is_kept() {
        let (w, h) = (240, 150);
        let img = RgbImage::from_fn(w, h, |x, y| {
            let wave = (x as f32 * 0.08).sin() * 5.0;
            let y = y as f32;
            if y > 120.0 {
                [0.2, 0.25, 0.1]
            } else if y > 35.0 + wave && y < 65.0 + wave {
                [0.93, 0.93, 0.95]
            } else {
                [0.4, 0.62, 0.92]
            }
        });
        let mask = sky_mask_low(&img, 50.0).expect("sky");
        for y in [10, 100] {
            assert!(mask[y * w + 120], "row {y}");
        }
        assert!(!mask[140 * w + 120], "ground");
    }

    /// The sun's disc is cut off from the sky by the steep glow around it, with no more than a
    /// strip of sky below it, but it belongs to the sky.
    #[test]
    fn the_sun_low_over_the_horizon_is_sky() {
        let (w, h) = (240, 150);
        let img = RgbImage::from_fn(w, h, |x, y| {
            if y >= 100 {
                return [0.86, 0.8, 0.8];
            }
            let d = ((x as f32 - 120.0).powi(2) + (y as f32 - 84.0).powi(2)).sqrt();
            let glow = (1.0 - (d - 9.0) / 9.0).clamp(0.0, 1.0);
            [0.72, 0.78, 0.86].map(|c: f32| c + (1.0 - c) * glow)
        });
        let mask = sky_mask_low(&img, 50.0).expect("sky");
        assert!(mask[84 * w + 120], "sun");
        assert!(mask[40 * w + 120] && mask[84 * w + 40], "sky around it");
        assert!(!mask[130 * w + 120], "ground");
    }

    /// A cloud that stands on the horizon looks like a snowy hill, except that other clouds have
    /// its colour and sky below them.
    #[test]
    fn a_cloud_on_the_horizon_is_sky_when_others_float() {
        let (w, h) = (240, 150);
        let img = RgbImage::from_fn(w, h, |x, y| {
            let (x, y) = (x as f32, y as f32);
            if y >= 110.0 {
                return [0.2, 0.25, 0.1];
            }
            // Two round clouds with a soft rim: one floating, one standing on the horizon.
            let cloud = |cx: f32, cy: f32, r: f32| ((r - ((x - cx).powi(2) + (y - cy).powi(2)).sqrt()) / 12.0 + 0.5).clamp(0.0, 1.0);
            let c = cloud(170.0, 50.0, 22.0).max(cloud(50.0, 105.0, 35.0));
            [0.45, 0.66, 0.93].map(|v: f32| v + (0.9 - v) * c)
        });
        let mask = sky_mask_low(&img, 50.0).expect("sky");
        assert!(mask[50 * w + 170], "floating cloud");
        assert!(mask[95 * w + 50], "cloud on the horizon");
        assert!(!mask[130 * w + 50], "ground");
    }

    #[test]
    fn colour_prior_ranks_sky_over_foliage() {
        assert!(colour_prior([0.4, 0.6, 0.95]) > 0.8);
        assert!(colour_prior([0.15, 0.4, 0.15]) < 0.1);
        assert!(colour_prior([0.9, 0.9, 0.92]) > 0.8);
    }
}

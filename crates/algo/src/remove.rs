//! The Remove Tool: fill what a brush stroke painted over from its surroundings.
//!
//! * [`close_loops`]: a stroke drawn around an object also removes what it encloses (every pixel
//!   that can't reach the grid's border without crossing the stroke).
//! * [`dilate`]: the hole grows by a few pixels so an object's soft edge and halo go with it.
//! * [`remove_with`]: the hole is completed by [`crate::nonlocal::complete_with`] (patch-based,
//!   with texture features so the fill keeps the grain of its surroundings, thin wires included).
//! * [`hole_radius`]: how thick a hole is, which sets how many scales the completion uses.
//!
//! Buffers are interleaved `w × h × ch` normalised floats (any model/depth) with `w × h` masks;
//! deterministic.

use crate::nonlocal::{Params, complete_with_direction};
use crate::poisson::membrane_fill_with;
use photocraft_raster::{Cancelled, Interrupt};
use std::collections::VecDeque;

/// `mask` plus everything it encloses: the cells from which no path of unmasked cells (4-connected)
/// reaches the grid's border. A mask of the wrong length is returned unchanged.
pub fn close_loops(w: usize, h: usize, mask: &[bool]) -> Vec<bool> {
    if w == 0 || h == 0 || mask.len() != w.saturating_mul(h) {
        return mask.to_vec();
    }
    let mut outside = vec![false; mask.len()];
    let mut stack: Vec<usize> = Vec::new();
    let visit = |i: usize, outside: &mut Vec<bool>, stack: &mut Vec<usize>| {
        if !mask[i] && !outside[i] {
            outside[i] = true;
            stack.push(i);
        }
    };
    for x in 0..w {
        visit(x, &mut outside, &mut stack);
        visit((h - 1) * w + x, &mut outside, &mut stack);
    }
    for y in 0..h {
        visit(y * w, &mut outside, &mut stack);
        visit(y * w + w - 1, &mut outside, &mut stack);
    }
    while let Some(i) = stack.pop() {
        let (x, y) = (i % w, i / w);
        if x > 0 {
            visit(i - 1, &mut outside, &mut stack);
        }
        if x + 1 < w {
            visit(i + 1, &mut outside, &mut stack);
        }
        if y > 0 {
            visit(i - w, &mut outside, &mut stack);
        }
        if y + 1 < h {
            visit(i + w, &mut outside, &mut stack);
        }
    }
    outside.iter().map(|o| !*o).collect()
}

/// `mask` grown by `r` cells (a square structuring element, clipped to the grid).
pub fn dilate(w: usize, h: usize, mask: &[bool], r: usize) -> Vec<bool> {
    crate::square_dilate::dilate_square(w, h, mask, r)
}

/// The largest chessboard distance from a hole cell to the nearest cell outside the hole (cells
/// beyond the grid don't count as outside: a hole at the canvas edge is not thinner for it).
/// `u32::MAX` when no cell lies outside the hole, 0 for a mask of the wrong size.
pub fn hole_radius(w: usize, h: usize, hole: &[bool]) -> u32 {
    if hole.len() != w.saturating_mul(h) {
        return 0;
    }
    let mut d: Vec<u32> = hole.iter().map(|m| if *m { u32::MAX } else { 0 }).collect();
    let relax = |d: &mut Vec<u32>, i: usize, j: usize| {
        let v = d[j].saturating_add(1);
        if v < d[i] {
            d[i] = v;
        }
    };
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if x > 0 {
                relax(&mut d, i, i - 1);
            }
            if y > 0 {
                relax(&mut d, i, i - w);
                if x > 0 {
                    relax(&mut d, i, i - w - 1);
                }
                if x + 1 < w {
                    relax(&mut d, i, i - w + 1);
                }
            }
        }
    }
    for y in (0..h).rev() {
        for x in (0..w).rev() {
            let i = y * w + x;
            if x + 1 < w {
                relax(&mut d, i, i + 1);
            }
            if y + 1 < h {
                relax(&mut d, i, i + w);
                if x + 1 < w {
                    relax(&mut d, i, i + w + 1);
                }
                if x > 0 {
                    relax(&mut d, i, i + w - 1);
                }
            }
        }
    }
    d.iter().zip(hole).filter(|(_, m)| **m).map(|(v, _)| *v).max().unwrap_or(0)
}

/// Holes covering less than this share of their bounding box (a long stroke, scattered marks) are
/// completed tile by tile, so the work follows the hole rather than its bounding box.
const SPARSE: f64 = 0.25;
/// Smallest tile side, in pixels.
const MIN_TILE: usize = 256;

/// Fill `hole` in `img` from the pixels around it. Returns the full buffer (unchanged outside the
/// hole); a buffer or mask of the wrong size comes back unchanged. When nothing around the hole is
/// fully known (a hole about as big as `img`), it is diffused from its edges instead.
///
/// A sparse hole is filled in tiles eight times its thickness (at least [`MIN_TILE`] pixels), row
/// by row, each with a margin of six times its thickness (at least 48 pixels): each tile sees the
/// ones before it as filled, so the fill runs on across tile edges.
pub fn remove_with(w: usize, h: usize, ch: usize, img: &[f32], hole: &[bool], seed: u64, ctl: &Interrupt) -> Result<Vec<f32>, Cancelled> {
    remove_with_strokes((w, h), (ch, None), img, hole, &[], seed, ctl)
}

/// Borrowed image and hole mask passed to internal helpers.
struct Canvas<'a> {
    w: usize,
    h: usize,
    ch: usize,
    alpha: Option<usize>,
    img: &'a [f32],
    hole: &'a [bool],
}

/// Stroke polyline with an optional precomputed straight-stroke direction (shared across tiles).
struct PreparedStroke<'a> {
    pts: &'a [(f32, f32)],
    forced_dir: Option<(f32, f32)>,
}

/// Full-canvas straight-stroke hint and bounding box reused across tiles.
struct PrecomputedStroke {
    forced_dir: Option<(f32, f32)>,
    bbox: Option<(f32, f32, f32, f32)>,
}

/// Tile-shifted stroke points paired with their optional full-canvas straight direction.
struct ShiftedStroke {
    pts: Vec<(f32, f32)>,
    forced_dir: Option<(f32, f32)>,
}

/// Finite, deduplicated stroke vertices and their cumulative `f64` arc lengths.
struct SimplifiedStroke {
    pts: Vec<(f32, f32)>,
    cum: Vec<f64>,
}

/// Like [`remove_with`], using the stroke polylines (in the same pixel coordinates as `img`) to
/// guide structure continuation along each stroke's direction so edges and lines carry straight
/// through the hole instead of shifting or disappearing. `alpha` names an optional alpha channel
/// index to exclude from luminance/structure measurements. Single-point strokes, closed loops, and
/// empty stroke lists fall back to undirected completion.
pub fn remove_with_strokes(
    (w, h): (usize, usize),
    (ch, alpha): (usize, Option<usize>),
    img: &[f32],
    hole: &[bool],
    strokes: &[&[(f32, f32)]],
    seed: u64,
    ctl: &Interrupt,
) -> Result<Vec<f32>, Cancelled> {
    let n = w.saturating_mul(h);
    if ch == 0 || hole.len() != n || img.len() != n.saturating_mul(ch) {
        return Ok(img.to_vec());
    }
    let alpha = alpha.filter(|&a| a < ch && ch > 1);
    let (mut bx0, mut by0, mut bx1, mut by1, mut count) = (w, h, 0, 0, 0usize);
    for (i, _) in hole.iter().enumerate().filter(|(_, m)| **m) {
        let (x, y) = (i % w, i / w);
        (bx0, by0, bx1, by1, count) = (bx0.min(x), by0.min(y), bx1.max(x + 1), by1.max(y + 1), count + 1);
    }
    if count == 0 {
        return Ok(img.to_vec());
    }
    let thickness = hole_radius(w, h, hole).min(1 << 20) as usize;
    let tile = (8 * thickness).max(MIN_TILE);
    let area = (bx1 - bx0) * (by1 - by0);
    let full_canvas = Canvas { w, h, ch, alpha, img, hole };
    if count as f64 >= SPARSE * area as f64 || (bx1 - bx0).max(by1 - by0) <= 2 * tile {
        let prepared: Vec<PreparedStroke<'_>> = strokes.iter().map(|&pts| PreparedStroke { pts, forced_dir: None }).collect();
        return fill(&full_canvas, &prepared, thickness, seed, ctl);
    }
    // Precompute straight-stroke refined directions and bounding boxes once on the full canvas so
    // every tile shares consistent direction and skips strokes outside its reach.
    let pad = (thickness + 16) as f32;
    let mut precomputed = Vec::with_capacity(strokes.len());
    for &raw in strokes {
        ctl.check()?;
        precomputed.push(PrecomputedStroke { forced_dir: precompute_straight_dir(&full_canvas, raw, thickness, ctl)?, bbox: stroke_bbox(raw) });
    }
    let margin = (6 * thickness).max(48);
    let mut out = img.to_vec();
    let mut left = hole.to_vec();
    let origins: Vec<(usize, usize)> = (by0..by1).step_by(tile).flat_map(|y| (bx0..bx1).step_by(tile).map(move |x| (x, y))).collect();
    for (k, &(tx0, ty0)) in origins.iter().enumerate() {
        ctl.check()?;
        let (tx1, ty1) = ((tx0 + tile).min(bx1), (ty0 + tile).min(by1));
        if !(ty0..ty1).any(|y| left[y * w + tx0..y * w + tx1].iter().any(|m| *m)) {
            continue;
        }
        let (x0, y0, x1, y1) = (tx0.saturating_sub(margin), ty0.saturating_sub(margin), (tx1 + margin).min(w), (ty1 + margin).min(h));
        let ww = x1 - x0;
        let sub_img: Vec<f32> = (y0..y1).flat_map(|y| out[(y * w + x0) * ch..(y * w + x1) * ch].iter().copied()).collect();
        let sub_hole: Vec<bool> = (y0..y1).flat_map(|y| left[y * w + x0..y * w + x1].iter().copied()).collect();
        let (fx0, fy0, fx1, fy1) = (x0 as f32 - pad, y0 as f32 - pad, x1 as f32 + pad, y1 as f32 + pad);
        let mut shifted: Vec<ShiftedStroke> = Vec::new();
        for (&st, info) in strokes.iter().zip(&precomputed) {
            let Some((sx0, sy0, sx1, sy1)) = info.bbox else { continue };
            if sx1 < fx0 || sx0 > fx1 || sy1 < fy0 || sy0 > fy1 {
                continue;
            }
            shifted.push(ShiftedStroke { pts: st.iter().map(|&(px, py)| (px - x0 as f32, py - y0 as f32)).collect(), forced_dir: info.forced_dir });
        }
        let sub_strokes: Vec<PreparedStroke<'_>> = shifted.iter().map(|s| PreparedStroke { pts: s.pts.as_slice(), forced_dir: s.forced_dir }).collect();
        let cancel = || ctl.cancelled();
        let progress = |f: f32| ctl.progress((k as f32 + f) / origins.len() as f32);
        let canvas = Canvas { w: ww, h: y1 - y0, ch, alpha, img: &sub_img, hole: &sub_hole };
        let filled = fill(&canvas, &sub_strokes, thickness, seed.wrapping_add(k as u64), &Interrupt::new(&cancel, &progress))?;
        for y in ty0..ty1 {
            for x in tx0..tx1 {
                let i = y * w + x;
                if left[i] {
                    let j = (y - y0) * ww + (x - x0);
                    out[i * ch..(i + 1) * ch].copy_from_slice(&filled[j * ch..(j + 1) * ch]);
                    left[i] = false;
                }
            }
        }
    }
    Ok(out)
}

/// Complete one hole, or diffuse it when there is no fully-known patch to copy from.
fn fill(c: &Canvas<'_>, strokes: &[PreparedStroke<'_>], thickness: usize, seed: u64, ctl: &Interrupt) -> Result<Vec<f32>, Cancelled> {
    let dir = build_direction_field(c, strokes, thickness, ctl)?;
    match complete_with_direction((c.w, c.h), (c.ch, c.alpha), c.img, c.hole, &Params { seed, ..Params::default() }, dir.as_deref(), ctl)? {
        Some(out) => Ok(out),
        None => membrane_fill_with(c.w, c.h, c.ch, c.img, c.hole, ctl),
    }
}

/// Finite bounding box `(x0, y0, x1, y1)` of a stroke's finite points.
fn stroke_bbox(raw: &[(f32, f32)]) -> Option<(f32, f32, f32, f32)> {
    let mut it = raw.iter().copied().filter(|(x, y)| x.is_finite() && y.is_finite());
    let first = it.next()?;
    let (mut x0, mut y0, mut x1, mut y1) = (first.0, first.1, first.0, first.1);
    for (x, y) in it {
        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
    }
    Some((x0, y0, x1, y1))
}

/// Filter finite points and deduplicate consecutive points closer than 1 px (preserving the last
/// point), returning the simplified points and cumulative `f64` arc lengths.
fn simplify_stroke(raw: &[(f32, f32)]) -> Option<SimplifiedStroke> {
    let mut pts: Vec<(f32, f32)> = Vec::new();
    let mut cum: Vec<f64> = Vec::new();
    let mut last_finite: Option<(f32, f32)> = None;
    for &(x, y) in raw {
        if !x.is_finite() || !y.is_finite() {
            continue;
        }
        last_finite = Some((x, y));
        match pts.last().copied() {
            None => {
                pts.push((x, y));
                cum.push(0.0);
            }
            Some(prev) => {
                let d = (f64::from(x) - f64::from(prev.0)).hypot(f64::from(y) - f64::from(prev.1));
                if d.is_finite() && d >= 1.0 {
                    let next = cum.last().copied().unwrap_or(0.0) + d;
                    if !next.is_finite() {
                        return None;
                    }
                    pts.push((x, y));
                    cum.push(next);
                }
            }
        }
    }
    if let (Some(prev), Some(end)) = (pts.last().copied(), last_finite)
        && prev != end
    {
        let d = (f64::from(end.0) - f64::from(prev.0)).hypot(f64::from(end.1) - f64::from(prev.1));
        if d.is_finite() && d > 0.0 {
            let next = cum.last().copied().unwrap_or(0.0) + d;
            if !next.is_finite() {
                return None;
            }
            pts.push(end);
            cum.push(next);
        }
    }
    (pts.len() >= 2).then_some(SimplifiedStroke { pts, cum })
}

/// Precompute the refined unit tangent for a straight stroke on the full canvas, if applicable.
fn precompute_straight_dir(c: &Canvas<'_>, raw: &[(f32, f32)], thickness: usize, ctl: &Interrupt) -> Result<Option<(f32, f32)>, Cancelled> {
    let Some(SimplifiedStroke { pts, cum }) = simplify_stroke(raw) else { return Ok(None) };
    let total_len = cum.last().copied().unwrap_or(0.0);
    if !total_len.is_finite() || total_len < 4.0 {
        return Ok(None);
    }
    let first = pts[0];
    let last = pts[pts.len() - 1];
    let cdx = f64::from(last.0) - f64::from(first.0);
    let cdy = f64::from(last.1) - f64::from(first.1);
    let chord = cdx.hypot(cdy);
    if !chord.is_finite() || chord < 0.4 * total_len {
        return Ok(None);
    }
    let chord_u = ((cdx / chord) as f32, (cdy / chord) as f32);
    if !chord_u.0.is_finite() || !chord_u.1.is_finite() {
        return Ok(None);
    }
    let chord_n = (-f64::from(chord_u.1), f64::from(chord_u.0));
    let max_dev = pts
        .iter()
        .map(|p| ((f64::from(p.0) - f64::from(first.0)) * chord_n.0 + (f64::from(p.1) - f64::from(first.1)) * chord_n.1).abs())
        .fold(0.0f64, f64::max);
    if !max_dev.is_finite() || max_dev > (1.5 * thickness as f64).max(12.0) {
        return Ok(None);
    }
    let mid = (((f64::from(first.0) + f64::from(last.0)) * 0.5) as f32, ((f64::from(first.1) + f64::from(last.1)) * 0.5) as f32);
    if !mid.0.is_finite() || !mid.1.is_finite() {
        return Ok(Some(chord_u));
    }
    Ok(Some(refine_chord_direction(c, mid, chord_u, chord as f32, thickness, max_dev as f32, ctl)?))
}

/// Sample the colour-channel mean intensity of `c` at `(fx, fy)` (excluding any alpha channel) if
/// it is in bounds, outside `hole`, and finite.
fn sample_known_luma(c: &Canvas<'_>, fx: f32, fy: f32) -> Option<f32> {
    if !fx.is_finite() || !fy.is_finite() || fx < -0.5 || fy < -0.5 || fx > c.w as f32 || fy > c.h as f32 {
        return None;
    }
    let x = fx.round() as i32;
    let y = fy.round() as i32;
    if x < 0 || y < 0 || x as usize >= c.w || y as usize >= c.h {
        return None;
    }
    let idx = y as usize * c.w + x as usize;
    if c.hole[idx] {
        return None;
    }
    let base = idx * c.ch;
    let (mut sum, mut cnt) = (0.0f32, 0usize);
    for ch_i in 0..c.ch {
        if c.alpha == Some(ch_i) {
            continue;
        }
        sum += c.img[base + ch_i];
        cnt += 1;
    }
    if cnt == 0 {
        return None;
    }
    let mean = sum / cnt as f32;
    mean.is_finite().then_some(mean)
}

/// Refine a straight stroke's unit tangent `u` by aligning the known 1D cross-stroke profiles just
/// outside its two hole ends. A hand-drawn stroke that drifts a few degrees off a straight edge or
/// thin line snaps onto the exact edge/line axis; flat or noisy ends keep `u` unchanged.
fn refine_chord_direction(
    c: &Canvas<'_>,
    mid: (f32, f32),
    u: (f32, f32),
    chord: f32,
    thickness: usize,
    max_dev: f32,
    ctl: &Interrupt,
) -> Result<(f32, f32), Cancelled> {
    let n = (-u.1, u.0);
    let corridor = max_dev + thickness as f32 + 6.0;
    let max_along = 0.5 * chord + thickness as f32 + 12.0;
    let reach_x = max_along * u.0.abs() + corridor * n.0.abs();
    let reach_y = max_along * u.1.abs() + corridor * n.1.abs();
    if !reach_x.is_finite() || !reach_y.is_finite() {
        return Ok(u);
    }
    let x0 = (mid.0 - reach_x).floor().max(0.0) as usize;
    let y0 = (mid.1 - reach_y).floor().max(0.0) as usize;
    let x1 = ((mid.0 + reach_x).ceil() as isize).saturating_add(1).clamp(0, c.w as isize) as usize;
    let y1 = ((mid.1 + reach_y).ceil() as isize).saturating_add(1).clamp(0, c.h as isize) as usize;
    if x0 >= x1 || y0 >= y1 {
        return Ok(u);
    }
    let (mut s_min, mut s_max) = (f32::INFINITY, f32::NEG_INFINITY);
    for y in y0..y1 {
        if (y - y0).is_multiple_of(64) {
            ctl.check()?;
        }
        let dy = y as f32 - mid.1;
        let row = y * c.w;
        for x in x0..x1 {
            if !c.hole[row + x] {
                continue;
            }
            let dx = x as f32 - mid.0;
            if (dx * n.0 + dy * n.1).abs() <= corridor {
                let s = dx * u.0 + dy * u.1;
                if s.abs() <= max_along {
                    s_min = s_min.min(s);
                    s_max = s_max.max(s);
                }
            }
        }
    }
    if !s_min.is_finite() || !s_max.is_finite() || s_max <= s_min + 2.0 {
        return Ok(u);
    }
    let s_a = s_min - 3.0;
    let s_b = s_max + 3.0;
    let span = s_b - s_a;
    let e_a = (mid.0 + s_a * u.0, mid.1 + s_a * u.1);
    let e_b = (mid.0 + s_b * u.0, mid.1 + s_b * u.1);
    let half_w = (thickness as i32 + 6).clamp(8, 48);
    let len = (2 * half_w + 1) as usize;
    let mut prof_a = Vec::with_capacity(len);
    let mut prof_b = Vec::with_capacity(len);
    for k in -half_w..=half_w {
        let kf = k as f32;
        prof_a.push(sample_known_luma(c, e_a.0 + kf * n.0, e_a.1 + kf * n.1));
        prof_b.push(sample_known_luma(c, e_b.0 + kf * n.0, e_b.1 + kf * n.1));
    }
    let grad_energy = |p: &[Option<f32>]| -> f32 {
        let (mut s, mut cnt) = (0.0f32, 0usize);
        for pair in p.windows(2) {
            if let (Some(v0), Some(v1)) = (pair[0], pair[1]) {
                let g = v1 - v0;
                s += g * g;
                cnt += 1;
            }
        }
        if cnt == 0 { 0.0 } else { s / cnt as f32 }
    };
    if grad_energy(&prof_a) < 0.002 || grad_energy(&prof_b) < 0.002 {
        return Ok(u);
    }
    let max_shift = (half_w / 2).min((span * 0.25) as i32).clamp(1, 16);
    let eval_shift = |shift: i32| -> Option<f32> {
        let (mut sum_a, mut sum_b, mut cnt) = (0.0f32, 0.0f32, 0usize);
        for (k, &pa) in prof_a.iter().enumerate() {
            let kb = k as i32 + shift;
            if kb < 0 || kb as usize >= len {
                continue;
            }
            if let (Some(a), Some(b)) = (pa, prof_b[kb as usize]) {
                sum_a += a;
                sum_b += b;
                cnt += 1;
            }
        }
        if cnt < 8 {
            return None;
        }
        let (mean_a, mean_b) = (sum_a / cnt as f32, sum_b / cnt as f32);
        let (mut val_err, mut grad_err, mut gcnt) = (0.0f32, 0.0f32, 0usize);
        for (k, &pa) in prof_a.iter().enumerate() {
            let kb = k as i32 + shift;
            if kb < 0 || kb as usize >= len {
                continue;
            }
            let kbu = kb as usize;
            if let (Some(a), Some(b)) = (pa, prof_b[kbu]) {
                let dv = (a - mean_a) - (b - mean_b);
                val_err += dv * dv;
                if k + 1 < len
                    && kbu + 1 < len
                    && let (Some(a1), Some(b1)) = (prof_a[k + 1], prof_b[kbu + 1])
                {
                    let dg = (a1 - a) - (b1 - b);
                    grad_err += dg * dg;
                    gcnt += 1;
                }
            }
        }
        let g_term = if gcnt == 0 { 0.0 } else { grad_err / gcnt as f32 };
        let total = g_term + 0.25 * (val_err / cnt as f32);
        total.is_finite().then_some(total)
    };
    let Some(zero_cost) = eval_shift(0) else { return Ok(u) };
    let (mut best_shift, mut best_cost) = (0i32, zero_cost);
    for shift in -max_shift..=max_shift {
        if let Some(cost) = eval_shift(shift)
            && cost < best_cost
        {
            best_cost = cost;
            best_shift = shift;
        }
    }
    if best_shift == 0 || best_cost >= 0.75 * zero_cost {
        return Ok(u);
    }
    let rx = span * u.0 + best_shift as f32 * n.0;
    let ry = span * u.1 + best_shift as f32 * n.1;
    let rlen = rx.hypot(ry);
    Ok(if rlen.is_finite() && rlen > 1e-4 { (rx / rlen, ry / rlen) } else { u })
}

/// Build a per-pixel unit stroke tangent field over `c.w × c.h` from `strokes`. Returns `Ok(None)`
/// when no stroke has a clear open direction (empty, single dots, or closed loops).
fn build_direction_field(c: &Canvas<'_>, strokes: &[PreparedStroke<'_>], thickness: usize, ctl: &Interrupt) -> Result<Option<Vec<(f32, f32)>>, Cancelled> {
    let (w, h) = (c.w, c.h);
    if strokes.is_empty() || w == 0 || h == 0 {
        return Ok(None);
    }
    let n = w * h;
    let mut dir = vec![(0.0f32, 0.0f32); n];
    let mut dist = vec![u32::MAX; n];
    let mut queue = VecDeque::new();
    let mut seeded = false;

    for stroke in strokes {
        ctl.check()?;
        let Some(SimplifiedStroke { pts, cum }) = simplify_stroke(stroke.pts) else { continue };
        let total_len = cum.last().copied().unwrap_or(0.0);
        if !total_len.is_finite() || total_len < 4.0 {
            continue;
        }
        let first = pts[0];
        let last = pts[pts.len() - 1];
        let cdx = f64::from(last.0) - f64::from(first.0);
        let cdy = f64::from(last.1) - f64::from(first.1);
        let chord = cdx.hypot(cdy);
        // Closed loops and tight scribbles have no single continuation direction.
        if !chord.is_finite() || chord < 0.4 * total_len {
            continue;
        }
        let chord_u = ((cdx / chord) as f32, (cdy / chord) as f32);
        if !chord_u.0.is_finite() || !chord_u.1.is_finite() {
            continue;
        }
        let chord_n = (-f64::from(chord_u.1), f64::from(chord_u.0));
        let max_dev = pts
            .iter()
            .map(|p| ((f64::from(p.0) - f64::from(first.0)) * chord_n.0 + (f64::from(p.1) - f64::from(first.1)) * chord_n.1).abs())
            .fold(0.0f64, f64::max);
        let is_straight = stroke.forced_dir.is_some() || (max_dev.is_finite() && max_dev <= (1.5 * thickness as f64).max(12.0));
        let straight_u = if let Some(forced) = stroke.forced_dir {
            forced
        } else if is_straight {
            let mid = (((f64::from(first.0) + f64::from(last.0)) * 0.5) as f32, ((f64::from(first.1) + f64::from(last.1)) * 0.5) as f32);
            if mid.0.is_finite() && mid.1.is_finite() {
                refine_chord_direction(c, mid, chord_u, chord as f32, thickness, max_dev as f32, ctl)?
            } else {
                chord_u
            }
        } else {
            chord_u
        };

        // Resample the stroke at ~2 px steps (capped at 2048 samples) to seed the field.
        let step = (total_len / 2048.0).max(2.0);
        let n_samples = ((total_len / step).ceil() as usize).clamp(1, 2048);
        let sigma = (3.0 * thickness as f64).max(48.0);
        let inv_2s2 = 0.5 / (sigma * sigma);
        let radius = 4.0 * sigma;
        let seg_count = pts.len() - 1;
        let mut seg_idx = 0usize;
        let mut win_lo = 0usize;
        let mut win_hi = 0usize;
        for k in 0..=n_samples {
            if k.is_multiple_of(256) {
                ctl.check()?;
            }
            let s = (k as f64 * step).min(total_len);
            while seg_idx + 1 < seg_count && cum[seg_idx + 1] < s {
                seg_idx += 1;
            }
            let seg_len = (cum[seg_idx + 1] - cum[seg_idx]).max(1e-6);
            let frac = ((s - cum[seg_idx]) / seg_len).clamp(0.0, 1.0);
            let px = f64::from(pts[seg_idx].0) + frac * (f64::from(pts[seg_idx + 1].0) - f64::from(pts[seg_idx].0));
            let py = f64::from(pts[seg_idx].1) + frac * (f64::from(pts[seg_idx + 1].1) - f64::from(pts[seg_idx].1));
            if !px.is_finite() || !py.is_finite() || px < -0.5 || py < -0.5 || px > w as f64 || py > h as f64 {
                continue;
            }
            let ix = px.round() as i32;
            let iy = py.round() as i32;
            if ix < 0 || iy < 0 || ix as usize >= w || iy as usize >= h {
                continue;
            }
            let u = if is_straight {
                straight_u
            } else {
                // Exploit monotonic `cum`: advance sliding window covering `[s - 4σ, s + 4σ]`.
                while win_lo < seg_count && cum[win_lo + 1] < s - radius {
                    win_lo += 1;
                }
                while win_hi < seg_count && cum[win_hi] <= s + radius {
                    win_hi += 1;
                }
                let (mut tx, mut ty) = (0.0f64, 0.0f64);
                for j in win_lo..win_hi {
                    let seg_l = cum[j + 1] - cum[j];
                    if seg_l <= 0.0 {
                        continue;
                    }
                    let lo = cum[j].max(s - radius);
                    let hi = cum[j + 1].min(s + radius);
                    if hi <= lo {
                        continue;
                    }
                    let ux = (f64::from(pts[j + 1].0) - f64::from(pts[j].0)) / seg_l;
                    let uy = (f64::from(pts[j + 1].1) - f64::from(pts[j].1)) / seg_l;
                    let subs = ((hi - lo) / (0.5 * sigma)).ceil().clamp(1.0, 16.0) as usize;
                    let dl = (hi - lo) / subs as f64;
                    let mut w_sum = 0.0f64;
                    for m in 0..subs {
                        let ds = (lo + (m as f64 + 0.5) * dl) - s;
                        w_sum += (-ds * ds * inv_2s2).exp() * dl;
                    }
                    tx += w_sum * ux;
                    ty += w_sum * uy;
                }
                let tlen = tx.hypot(ty);
                if tlen.is_finite() && tlen > 1e-4 { ((tx / tlen) as f32, (ty / tlen) as f32) } else { chord_u }
            };
            if !u.0.is_finite() || !u.1.is_finite() {
                continue;
            }
            let idx = iy as usize * w + ix as usize;
            if dist[idx] != 0 {
                dist[idx] = 0;
                dir[idx] = u;
                queue.push_back(idx);
                seeded = true;
            }
        }
    }

    if !seeded {
        return Ok(None);
    }
    spread_direction_field(w, h, &mut dir, &mut dist, &mut queue, (thickness + 16) as u32, ctl)?;
    Ok(Some(dir))
}

/// Propagate seeded stroke tangents to the hole and its target patch ring using 8-neighbour
/// (chessboard) BFS so `max_dist` matches `hole_radius` and tile padding at any angle.
fn spread_direction_field(
    w: usize,
    h: usize,
    dir: &mut [(f32, f32)],
    dist: &mut [u32],
    queue: &mut VecDeque<usize>,
    max_dist: u32,
    ctl: &Interrupt,
) -> Result<(), Cancelled> {
    let mut popped = 0usize;
    while let Some(idx) = queue.pop_front() {
        popped += 1;
        if popped.is_multiple_of(4096) {
            ctl.check()?;
        }
        let d = dist[idx];
        if d >= max_dist {
            continue;
        }
        let u = dir[idx];
        let (x, y) = ((idx % w) as i32, (idx / w) as i32);
        let nd = d + 1;
        for dy in -1i32..=1 {
            let ny = y + dy;
            if ny < 0 || ny as usize >= h {
                continue;
            }
            for dx in -1i32..=1 {
                if dx == 0 && dy == 0 {
                    continue;
                }
                let nx = x + dx;
                if nx < 0 || nx as usize >= w {
                    continue;
                }
                let nb = ny as usize * w + nx as usize;
                if nd < dist[nb] {
                    dist[nb] = nd;
                    dir[nb] = u;
                    queue.push_back(nb);
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(w: usize, h: usize, f: impl Fn(usize, usize) -> bool) -> Vec<bool> {
        (0..w * h).map(|i| f(i % w, i / w)).collect()
    }

    #[test]
    fn a_ring_closes_into_a_disc_and_an_open_line_does_not() {
        let (w, h) = (40, 40);
        let ring = grid(w, h, |x, y| {
            let d = (x as f32 - 20.0).hypot(y as f32 - 20.0);
            (10.0..12.0).contains(&d)
        });
        let closed = close_loops(w, h, &ring);
        assert!(closed[20 * w + 20], "the centre is enclosed");
        assert!(!closed[2 * w + 2], "the outside stays outside");
        let line = grid(w, h, |x, y| y == 20 && (5..35).contains(&x));
        assert_eq!(close_loops(w, h, &line), line, "an open stroke encloses nothing");
    }

    #[test]
    fn a_loop_open_at_one_pixel_encloses_nothing() {
        let (w, h) = (20, 20);
        let mut sq = grid(w, h, |x, y| (x == 5 || x == 14 || y == 5 || y == 14) && (5..=14).contains(&x) && (5..=14).contains(&y));
        sq[5 * w + 9] = false;
        assert!(!close_loops(w, h, &sq)[10 * w + 10]);
    }

    #[test]
    fn dilate_grows_by_the_radius() {
        let (w, h) = (11, 11);
        let dot = grid(w, h, |x, y| (x, y) == (5, 5));
        let d = dilate(w, h, &dot, 2);
        assert_eq!(d.iter().filter(|m| **m).count(), 25);
        assert!(d[3 * w + 3] && d[7 * w + 7] && !d[2 * w + 5]);
        assert_eq!(dilate(w, h, &dot, 0), dot);
    }

    #[test]
    fn radius_measures_the_thickest_part() {
        let (w, h) = (30, 30);
        let line = grid(w, h, |x, y| y == 10 && (5..25).contains(&x));
        assert_eq!(hole_radius(w, h, &line), 1);
        let block = grid(w, h, |x, y| (5..16).contains(&x) && (5..16).contains(&y));
        assert_eq!(hole_radius(w, h, &block), 6);
        assert_eq!(hole_radius(w, h, &vec![true; w * h]), u32::MAX);
        assert_eq!(hole_radius(w, h, &[true]), 0, "a mask of the wrong size");
    }

    /// A hole in a horizontal gradient is filled close to the gradient, both thin and wide.
    #[test]
    fn removes_thin_and_wide_holes_from_a_gradient() {
        let (w, h, ch) = (64, 48, 2);
        let truth: Vec<f32> = (0..w * h).flat_map(|i| [(i % w) as f32 / w as f32, 1.0]).collect();
        for hole in [grid(w, h, |x, y| y == 24 && (10..54).contains(&x)), grid(w, h, |x, y| (24..40).contains(&x) && (16..32).contains(&y))] {
            let mut img = truth.clone();
            for (i, m) in hole.iter().enumerate() {
                if *m {
                    img[i * ch] = 1.0;
                }
            }
            let out = remove_with(w, h, ch, &img, &hole, 7, &Interrupt::NONE).unwrap();
            for (i, m) in hole.iter().enumerate() {
                if *m {
                    assert!((out[i * ch] - truth[i * ch]).abs() < 0.12, "pixel {i}: {} vs {}", out[i * ch], truth[i * ch]);
                } else {
                    assert_eq!(out[i * ch..(i + 1) * ch], img[i * ch..(i + 1) * ch], "outside the hole is untouched");
                }
            }
        }
    }

    /// A long, thin diagonal hole goes tile by tile; every cell is filled, the rest is untouched.
    #[test]
    fn a_long_thin_hole_is_filled_in_tiles() {
        // Just past the two tiles (512 px) up to which `remove_with` fills a hole in one go; the assertion below copies that limit.
        let (w, h, ch) = (760, 600, 1);
        let img: Vec<f32> = (0..w * h).map(|i| 0.3 + 0.4 * (((i % w) / 7 + (i / w) / 5) % 2) as f32).collect();
        let hole = grid(w, h, |x, y| (x as f32 - y as f32 * 1.2 - 20.0).abs() < 3.0 && (30..570).contains(&y));
        let mut holed = img.clone();
        hole.iter().enumerate().filter(|(_, m)| **m).for_each(|(i, _)| holed[i] = 1.0);
        let rows = hole.iter().enumerate().filter(|(_, m)| **m).map(|(i, _)| i / w);
        assert!(rows.clone().max().unwrap() - rows.min().unwrap() > 2 * MIN_TILE, "the hole is filled in one go");
        let out = remove_with(w, h, ch, &holed, &hole, 3, &Interrupt::NONE).unwrap();
        for (i, m) in hole.iter().enumerate() {
            if *m {
                assert!((0.29..=0.71).contains(&out[i]), "cell {i} not filled from the stripes: {}", out[i]);
            } else {
                assert_eq!(out[i], holed[i]);
            }
        }
    }

    #[test]
    fn hostile_sizes_return_the_input() {
        let img = vec![0.5f32; 12];
        assert_eq!(remove_with(2, 2, 3, &img, &[true], 1, &Interrupt::NONE).unwrap(), img);
        assert_eq!(remove_with(2, 2, 0, &img, &[true; 4], 1, &Interrupt::NONE).unwrap(), img);
        assert_eq!(remove_with(3, 2, 2, &img, &[false; 6], 1, &Interrupt::NONE).unwrap(), img);
        assert!(close_loops(0, 0, &[]).is_empty());
        assert_eq!(dilate(3, 3, &[true], 1), vec![true]);
    }

    /// Distance from `(x, y)` to a polyline segment list.
    fn polyline_dist(pts: &[(f32, f32)], x: f32, y: f32) -> f32 {
        let mut best = f32::INFINITY;
        for seg in pts.windows(2) {
            let (ax, ay) = seg[0];
            let (bx, by) = seg[1];
            let (dx, dy) = (bx - ax, by - ay);
            let len2 = dx * dx + dy * dy;
            let t = if len2 > 0.0 { (((x - ax) * dx + (y - ay) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
            best = best.min((x - (ax + t * dx)).hypot(y - (ay + t * dy)));
        }
        best
    }

    /// #6554: a 6 px dark horizontal line on a smoothly varying background crossed by a wobbly
    /// stroke continues through the middle of the hole instead of being erased to background.
    #[test]
    fn wobbly_stroke_continues_thin_dark_line_through_hole() {
        let (w, h, ch) = (300, 160, 1);
        let line_y = 80usize;
        // Smooth cloud-like background (0.55..0.85) with a 6 px black line at y = 77..=82.
        let img: Vec<f32> = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                if (line_y - 3..line_y + 3).contains(&y) {
                    0.0
                } else {
                    0.70 + 0.12 * (x as f32 * 0.035).sin() * (y as f32 * 0.04).cos() + 0.05 * (x as f32 * 0.015 + y as f32 * 0.02).cos()
                }
            })
            .collect();
        // Same relative geometry as the #6554 repro: [[250,190],[300,206],[350,194]], size 30.
        let stroke = [(100.0f32, 70.0), (150.0, 86.0), (200.0, 74.0)];
        let hole = grid(w, h, |x, y| polyline_dist(&stroke, x as f32, y as f32) <= 15.0);

        let undirected = remove_with(w, h, ch, &img, &hole, 0x0052_e30e, &Interrupt::NONE).unwrap();
        let directed = remove_with_strokes((w, h), (ch, None), &img, &hole, &[&stroke], 0x0052_e30e, &Interrupt::NONE).unwrap();

        let center_x = 150usize;
        let line_band = |buf: &[f32]| -> f32 { (line_y - 2..=line_y + 1).map(|y| buf[y * w + center_x]).sum::<f32>() / 4.0 };
        let bg_band = |buf: &[f32]| -> f32 {
            let above: f32 = (line_y - 12..line_y - 6).map(|y| buf[y * w + center_x]).sum::<f32>() / 6.0;
            let below: f32 = (line_y + 6..line_y + 12).map(|y| buf[y * w + center_x]).sum::<f32>() / 6.0;
            0.5 * (above + below)
        };
        let dir_line = line_band(&directed);
        let dir_bg = bg_band(&directed);
        let undir_line = line_band(&undirected);
        assert!(dir_line < 0.20, "directed fill should continue the dark line through the hole centre (got {dir_line:.3})");
        assert!(dir_bg > 0.50, "background above/below the line should stay bright (got {dir_bg:.3})");
        assert!(dir_line < undir_line - 0.25, "directed fill ({dir_line:.3}) should preserve the line far better than undirected ({undir_line:.3})");
    }

    /// #6554: painting along a vertical dark-to-light edge (both on the edge and offset onto the
    /// light side) keeps the edge position accurate instead of shifting it by several pixels.
    #[test]
    fn stroke_along_vertical_edge_preserves_edge_position() {
        let (w, h, ch) = (180, 260, 1);
        let edge_x = 90usize;
        let img: Vec<f32> = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                if x < edge_x {
                    0.04
                } else {
                    // Subtle vertical wood-grain texture on the bright side.
                    let grain = 0.04 * (x as f32 * 0.6).sin() + 0.02 * (y as f32 * 0.15 + x as f32 * 0.2).cos();
                    (0.75 + grain).clamp(0.0, 1.0)
                }
            })
            .collect();

        let measure_edge = |buf: &[f32]| -> (f32, f32) {
            let (mut sum_off, mut max_off, mut n) = (0.0f32, 0.0f32, 0usize);
            for y in 60..200 {
                if let Some(x) = (edge_x - 20..edge_x + 20).find(|&x| buf[y * w + x] >= 0.40) {
                    let off = (x as f32 - edge_x as f32).abs();
                    sum_off += off;
                    max_off = max_off.max(off);
                    n += 1;
                }
            }
            (sum_off / n.max(1) as f32, max_off)
        };

        for (label, sx) in [("on-edge", edge_x as f32), ("offset-onto-light", (edge_x + 10) as f32)] {
            let stroke = [(sx, 40.0f32), (sx, 220.0)];
            let hole = grid(w, h, |x, y| polyline_dist(&stroke, x as f32, y as f32) <= 10.0);
            let undirected = remove_with(w, h, ch, &img, &hole, 0x0052_e30e, &Interrupt::NONE).unwrap();
            let directed = remove_with_strokes((w, h), (ch, None), &img, &hole, &[&stroke], 0x0052_e30e, &Interrupt::NONE).unwrap();
            let (u_mean, _u_max) = measure_edge(&undirected);
            let (d_mean, d_max) = measure_edge(&directed);
            assert!(d_mean < 1.0, "{label}: directed mean edge offset {d_mean:.2} px should stay under 1 px");
            assert!(d_max <= 2.0, "{label}: directed max edge offset {d_max:.2} px should stay within 2 px");
            assert!(d_mean < u_mean, "{label}: directed mean ({d_mean:.2} px) should beat undirected ({u_mean:.2} px)");
        }
    }

    /// Single-point, closed-loop, out-of-bounds, and non-finite strokes fall back cleanly to
    /// undirected completion, and directed completion is deterministic for a given seed.
    #[test]
    fn degenerate_and_loop_strokes_fall_back_and_directed_is_deterministic() {
        let (w, h, ch) = (64, 64, 1);
        let img: Vec<f32> = (0..w * h).map(|i| if i % w < 32 { 0.1 } else { 0.8 }).collect();
        let hole = grid(w, h, |x, y| (24..40).contains(&x) && (24..40).contains(&y));
        let base = remove_with(w, h, ch, &img, &hole, 42, &Interrupt::NONE).unwrap();

        let dot = [(32.0f32, 32.0)];
        let loop_stroke: Vec<(f32, f32)> = (0..=16)
            .map(|k| {
                let a = k as f32 * std::f32::consts::TAU / 16.0;
                (32.0 + 8.0 * a.cos(), 32.0 + 8.0 * a.sin())
            })
            .collect();
        let bad = [(f32::NAN, 10.0), (f32::INFINITY, 20.0)];
        let outside = [(-50.0f32, -50.0), (-20.0, -50.0)];

        for fallback in [&dot[..], &loop_stroke[..], &bad[..], &outside[..]] {
            let got = remove_with_strokes((w, h), (ch, None), &img, &hole, &[fallback], 42, &Interrupt::NONE).unwrap();
            assert_eq!(got, base, "degenerate/loop stroke should match undirected remove_with");
        }

        let dir_stroke = [(32.0f32, 24.0), (32.0, 40.0)];
        let a = remove_with_strokes((w, h), (ch, None), &img, &hole, &[&dir_stroke], 42, &Interrupt::NONE).unwrap();
        let b = remove_with_strokes((w, h), (ch, None), &img, &hole, &[&dir_stroke], 42, &Interrupt::NONE).unwrap();
        assert_eq!(a, b, "repeating the same directed stroke must be bit-identical");
    }

    /// Hostile huge finite stroke coordinates that overflow `f32` differences must never inject
    /// NaN into the direction field or poison completion.
    #[test]
    fn huge_finite_stroke_coords_stay_finite_and_clean() {
        let (w, h, ch) = (48, 48, 1);
        let img: Vec<f32> = (0..w * h).map(|i| (i % w) as f32 / w as f32).collect();
        let hole = grid(w, h, |x, y| (18..30).contains(&x) && (18..30).contains(&y));
        let huge = [(-3e38_f32, 0.0), (3e38_f32, 0.0)];
        let out = remove_with_strokes((w, h), (ch, None), &img, &hole, &[&huge], 7, &Interrupt::NONE).unwrap();
        assert!(out.iter().all(|v| v.is_finite()), "huge finite stroke must not produce non-finite output");
        for (i, m) in hole.iter().enumerate() {
            if *m {
                assert!((out[i] - img[i]).abs() < 0.15, "cell {i}: {} vs {}", out[i], img[i]);
            }
        }
    }

    /// A wide stroke (size 60) along a horizontal gradient keeps the gradient accurate instead of
    /// letting an unbounded perpendicular penalty copy the wrong end colour.
    #[test]
    fn wide_stroke_over_horizontal_gradient_follows_gradient() {
        let (w, h, ch) = (220, 140, 1);
        let truth: Vec<f32> = (0..w * h).map(|i| (i % w) as f32 / w as f32).collect();
        let stroke = [(60.0f32, 70.0), (160.0, 70.0)];
        let hole = grid(w, h, |x, y| polyline_dist(&stroke, x as f32, y as f32) <= 30.0);
        let mut img = truth.clone();
        for (i, &m) in hole.iter().enumerate() {
            if m {
                img[i] = 1.0;
            }
        }
        let out = remove_with_strokes((w, h), (ch, None), &img, &hole, &[&stroke], 7, &Interrupt::NONE).unwrap();
        let (mut sum_err, mut max_err, mut n) = (0.0f32, 0.0f32, 0usize);
        for (i, &m) in hole.iter().enumerate() {
            if m {
                let err = (out[i] - truth[i]).abs();
                sum_err += err;
                max_err = max_err.max(err);
                n += 1;
            }
        }
        let mean_err = sum_err / n.max(1) as f32;
        assert!(mean_err < 0.05, "wide stroke gradient mean error {mean_err:.3} should stay small");
        assert!(max_err < 0.15, "wide stroke gradient max error {max_err:.3} should stay bounded");
    }

    /// A Remove stroke drawn perpendicularly across a thin dark line must preserve the crossing
    /// line instead of overwriting it with the background at the stroke ends.
    #[test]
    fn perpendicular_stroke_preserves_crossing_thin_line() {
        let (w, h, ch) = (300, 300, 1);
        let stroke = [(150.0f32, 80.0), (150.0, 220.0)];
        let hole = grid(w, h, |x, y| polyline_dist(&stroke, x as f32, y as f32) <= 15.0);

        for (label, textured) in [("flat", false), ("textured", true)] {
            let img: Vec<f32> = (0..w * h)
                .map(|i| {
                    let (x, y) = (i % w, i / w);
                    if (147..=152).contains(&y) {
                        0.0
                    } else if textured {
                        0.76 + 0.06 * (x as f32 * 0.07).sin() * (y as f32 * 0.07).cos()
                    } else {
                        0.8
                    }
                })
                .collect();
            let directed = remove_with_strokes((w, h), (ch, None), &img, &hole, &[&stroke], 0x0052_e30e, &Interrupt::NONE).unwrap();
            let mut sum = 0.0f32;
            let mut cnt = 0usize;
            for y in 147..=152 {
                for x in 0..w {
                    let i = y * w + x;
                    if hole[i] {
                        sum += directed[i];
                        cnt += 1;
                    }
                }
            }
            let mean = sum / cnt.max(1) as f32;
            assert!(mean < 0.15, "{label}: perpendicular stroke erased crossing line (mean luma {mean:.3})");
        }
    }

    /// A wide 45° diagonal stroke must propagate its direction across the entire hole (including
    /// the outer band) and keep a diagonal edge accurately in place.
    #[test]
    fn wide_diagonal_stroke_guides_full_hole_and_preserves_edge() {
        let (w, h, ch) = (260, 260, 1);
        let img: Vec<f32> = (0..w * h).map(|i| if (i % w) < (i / w) { 0.05 } else { 0.80 }).collect();
        let stroke = [(70.0f32, 70.0), (190.0, 190.0)];
        let hole = grid(w, h, |x, y| polyline_dist(&stroke, x as f32, y as f32) <= 30.0);
        let thickness = hole_radius(w, h, &hole) as usize;
        let canvas = Canvas { w, h, ch, alpha: None, img: &img, hole: &hole };
        let prepared = [PreparedStroke { pts: &stroke, forced_dir: None }];
        let dir = build_direction_field(&canvas, &prepared, thickness, &Interrupt::NONE).unwrap().unwrap();
        let unguided = hole.iter().enumerate().filter(|(i, m)| **m && dir[*i] == (0.0, 0.0)).count();
        assert_eq!(unguided, 0, "every hole cell of a wide 45° stroke must receive a direction");

        let out = remove_with_strokes((w, h), (ch, None), &img, &hole, &[&stroke], 7, &Interrupt::NONE).unwrap();
        let (mut sum_off, mut n) = (0.0f32, 0usize);
        for y in 95usize..165 {
            if let Some(x) = (y.saturating_sub(25)..(y + 25).min(w)).find(|&x| out[y * w + x] >= 0.42) {
                sum_off += (x as f32 - y as f32).abs();
                n += 1;
            }
        }
        assert_eq!(n, 70, "every inspected row must retain the diagonal edge");
        let mean_off = sum_off / n as f32;
        assert!(mean_off < 1.5, "wide 45° diagonal stroke mean edge offset {mean_off:.2} px should stay small");
    }

    /// Long curved-stroke segments must contribute their local tangent inside the smoothing window
    /// rather than falling back to the global chord because their midpoint is far away.
    #[test]
    fn sparse_curved_stroke_uses_local_segment_tangent() {
        let (w, h, ch) = (1100, 1100, 1);
        let img = vec![0.5f32; w * h];
        let sparse = [(50.0f32, 50.0), (1050.0, 50.0), (1050.0, 1050.0)];
        let mut dense = Vec::new();
        for k in 0..=100 {
            dense.push((50.0 + k as f32 * 10.0, 50.0));
        }
        for k in 1..=100 {
            dense.push((1050.0, 50.0 + k as f32 * 10.0));
        }
        let hole = grid(w, h, |x, y| (48..=52).contains(&y) && (50..=250).contains(&x));
        let canvas = Canvas { w, h, ch, alpha: None, img: &img, hole: &hole };
        let f_sparse = build_direction_field(&canvas, &[PreparedStroke { pts: &sparse, forced_dir: None }], 3, &Interrupt::NONE).unwrap().unwrap();
        let f_dense = build_direction_field(&canvas, &[PreparedStroke { pts: &dense, forced_dir: None }], 3, &Interrupt::NONE).unwrap().unwrap();
        let idx = 50 * w + 150;
        assert!((f_sparse[idx].0 - 1.0).abs() < 1e-3 && f_sparse[idx].1.abs() < 1e-3, "sparse tangent at (150,50) was {:?}", f_sparse[idx]);
        assert!(
            (f_sparse[idx].0 - f_dense[idx].0).abs() < 1e-3 && (f_sparse[idx].1 - f_dense[idx].1).abs() < 1e-3,
            "sparse {:?} vs dense {:?}",
            f_sparse[idx],
            f_dense[idx]
        );
    }

    /// Straight-stroke refinement excludes the alpha channel from luma profiles so a constant
    /// opaque alpha does not dilute faint-edge gradient energy below the flatness threshold.
    #[test]
    fn refine_chord_direction_excludes_alpha_channel() {
        let (w, h) = (120, 120);
        // Faint tilted edge (contrast 0.26) at x = 60 + 0.08 * (y - 60): energy is above the
        // 0.002 threshold in RGB (~0.0024) but would drop below it (~0.0014) if constant alpha
        // diluted it by (3/4)^2.
        let mut rgb = Vec::with_capacity(w * h * 3);
        let mut rgba = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            let edge = 60.0 + 0.08 * (y as f32 - 60.0);
            for x in 0..w {
                let v = if (x as f32) < edge { 0.37 } else { 0.63 };
                rgb.extend_from_slice(&[v, v, v]);
                rgba.extend_from_slice(&[v, v, v, 1.0]);
            }
        }
        let stroke = [(60.0f32, 25.0), (60.0, 95.0)];
        let hole = grid(w, h, |x, y| polyline_dist(&stroke, x as f32, y as f32) <= 8.0);
        let c_rgb = Canvas { w, h, ch: 3, alpha: None, img: &rgb, hole: &hole };
        let c_rgba = Canvas { w, h, ch: 4, alpha: Some(3), img: &rgba, hole: &hole };
        let u_rgb = refine_chord_direction(&c_rgb, (60.0, 60.0), (0.0, 1.0), 70.0, 8, 0.0, &Interrupt::NONE).unwrap();
        let u_rgba = refine_chord_direction(&c_rgba, (60.0, 60.0), (0.0, 1.0), 70.0, 8, 0.0, &Interrupt::NONE).unwrap();
        assert_eq!(u_rgb, u_rgba, "RGBA with alpha excluded must refine identically to RGB");
        assert!(u_rgba.0.abs() > 0.03, "faint tilted edge should still snap onto the edge axis (got {u_rgba:?})");
    }
}

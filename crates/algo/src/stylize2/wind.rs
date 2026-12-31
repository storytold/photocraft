//! Scatter each source streak once, retaining the old nearest-source tie rule.

use super::{read_px, wind_reach};
use crate::fxutil::{MAXC, luma};
use crate::image::Image;
use crate::noise::hash01;
use crate::{Ctx, WindMethod};
use photocraft_color::ColorMode;
use photocraft_geom::Rect;

const MAX_ROW: usize = 1_048_576;

/// How bright `px` counts for a streak: a fully transparent pixel is white, whatever colour is stored in it (#32460).
pub(super) fn brightness(ctx: &Ctx, px: &[f32]) -> f32 {
    if clear(ctx, px) { 1.0 } else { luma(ctx, px) }
}

fn clear(ctx: &Ctx, px: &[f32]) -> bool {
    ctx.alpha && px.last().is_some_and(|a| *a <= 0.0)
}

/// Blends the streak of `source` into `px`. A transparent source has no colour to carry: it only thins `px` out.
/// A transparent `px` stays clear, also below a sample brighter than white (32 bit): nothing is painted beside the painted area.
pub(super) fn carry(ctx: &Ctx, px: &mut [f32], source: &[f32], weight: f32) {
    if clear(ctx, px) {
        return;
    }
    let from = if clear(ctx, source) { px.len().saturating_sub(1) } else { 0 };
    for (v, s) in px.iter_mut().zip(source).skip(from) {
        // A full streak takes the sample over exactly.
        *v = if weight == 1.0 { *s } else { *v + (*s - *v) * weight };
    }
}

/// How strongly a streak starts at a pixel of luma `source` whose downwind neighbour has luma
/// `next`: only where the picture gets darker downwind (#32455).
///
/// In RGB a drop of two levels of luma (Blast: one) starts a full streak, so that it still shows in
/// 8 bits; the cutoffs lie half a level lower to allow for rounding. The other modes' cutoffs are
/// not known: there any drop starts a streak that grows with the contrast.
pub(super) fn edge_strength(mode: ColorMode, method: WindMethod, source: f32, next: f32) -> f32 {
    let drop = source - next;
    let (cutoff, ramp) = if method == WindMethod::Blast { (0.5, 8.0) } else { (1.5, 4.0) };
    if mode == ColorMode::Rgb {
        if drop * 255.0 >= cutoff { 1.0 } else { 0.0 }
    } else if drop > 0.0 {
        (drop * ramp).min(1.0)
    } else {
        0.0
    }
}

/// Monotonic convex fade at step `k` (1-indexed) of `max_k`, starting from `w0` and stepping
/// unevenly downward so every pixel moves nearer to the dark colour.
fn wind_fade(s: i32, y: i32, k: i32, max_k: i32, w0: f32, seed: u32) -> f32 {
    let curve = |step: i32| {
        if step > max_k { 0.0 } else { w0 * (1.0 - (step - 1) as f32 / max_k as f32).powf(1.2) }
    };
    let cur = curve(k);
    if k <= 1 {
        return cur;
    }
    let prev = curve(k - 1);
    let u = 0.15 + 0.7 * hash01(s, y, 100 + k as u32, seed);
    cur * (1.0 - u) + prev * u
}

/// Length in pixels of a streak starting at `(s, y)`, or `None` when that row stays unchanged.
pub(super) fn streak_len(method: WindMethod, s: i32, y: i32, drop: f32, lmax: i32, seed: u32) -> Option<f32> {
    match method {
        WindMethod::Wind => {
            if hash01(s, y, 43, seed) < 0.37 {
                return None;
            }
            let contrast = if drop.is_nan() { 0.0 } else { (drop * 2.0).clamp(0.0, 1.0).powf(0.72) };
            let full = 7.0 + hash01(s, y, 44, seed).powf(1.6) * 34.0;
            // Nearest whole pixel, so the longest sampled streak reaches the full `lmax`.
            Some((full * contrast).round().clamp(1.0, lmax as f32))
        }
        // Blast reaches about 50–75% of rows with an edge (#32457). Use five equal bins
        // for 10..50 pixels and three for no streak. The relative frequencies are unknown.
        WindMethod::Blast => match (hash01(s, y, 44, seed) * 8.0) as u32 {
            steps @ 1..=5 => Some((steps * 10) as f32),
            _ => None,
        },
        WindMethod::Stagger => None,
    }
}

/// Weight of a streak from `(s, y)` at `k` pixels downwind (`1 <= k <= len.floor()`).
pub(super) fn streak_weight(method: WindMethod, s: i32, y: i32, k: i32, len: f32, edge: f32, seed: u32) -> f32 {
    match method {
        WindMethod::Wind => {
            let r = hash01(s, y, 45, seed);
            let w0 = if r < 0.25 {
                0.5
            } else if r < 0.75 {
                0.75
            } else {
                0.875
            };
            let max_k = (len.floor() as i32).max(1);
            edge * wind_fade(s, y, k, max_k, w0, seed)
        }
        WindMethod::Blast => edge,
        WindMethod::Stagger => 0.0,
    }
}

pub(super) fn streaks(src: &Image, out: Rect, ctx: &Ctx, method: WindMethod, from_right: bool, seed: u32) -> Option<Vec<f32>> {
    if method == WindMethod::Stagger || src.ch == 0 || src.ch > MAXC {
        return None;
    }
    let n = src.ch;
    let w = out.width() as usize;
    if w == 0 || w > MAX_ROW || out.is_empty() {
        return None;
    }
    let lmax = wind_reach(method) as i32;
    let d = if from_right { -1 } else { 1 };
    // Include the upstream halo. Each source is compared with its downwind neighbour.
    let start = if from_right { out.x1.checked_add(lmax - 1)? } else { out.x0.checked_sub(lmax)? };
    // A halo ending at the exclusive coordinate limit needs the bounded direct scan.
    if start == i32::MAX {
        return None;
    }
    // The last pixel of `out` has nothing downwind of it to streak into.
    let sources = w.checked_add(lmax as usize)? - 1;
    // Per target: how much its best streak brightens it, that streak's weight, and its distance.
    let mut best = Vec::new();
    best.try_reserve_exact(w).ok()?;
    best.resize(w, (0.0f32, 0.0f32, lmax + 1));
    let mut targets = Vec::new();
    targets.try_reserve_exact(w).ok()?;
    let mut res = src.crop(out);
    let mut tmp = [0.0f32; MAXC];
    for y in out.y0..out.y1 {
        best.fill((0.0, 0.0, lmax + 1));
        targets.clear();
        read_px(src, start, y, &mut tmp[..n]);
        let mut source = brightness(ctx, &tmp[..n]);
        for step in 0..sources {
            let s = i32::try_from(i64::from(start) + i64::from(d) * i64::try_from(step).ok()?).ok()?;
            let next = s.checked_add(d)?;
            read_px(src, next, y, &mut tmp[..n]);
            let next_luma = brightness(ctx, &tmp[..n]);
            let bright = std::mem::replace(&mut source, next_luma);
            let drop = bright - next_luma;
            let edge = edge_strength(ctx.mode, method, bright, next_luma);
            if edge <= 0.0 {
                continue;
            }
            let Some(len) = streak_len(method, s, y, drop, lmax, seed) else {
                continue;
            };
            if targets.is_empty() {
                for x in out.x0..out.x1 {
                    read_px(src, x, y, &mut tmp[..n]);
                    targets.push(brightness(ctx, &tmp[..n]));
                }
            }
            for k in 1..=(len.floor() as i32).min(lmax) {
                let x = s.checked_add(d * k)?;
                if x < out.x0 || x >= out.x1 {
                    continue;
                }
                let weight = streak_weight(method, s, y, k, len, edge, seed);
                let i = (x - out.x0) as usize;
                let gain = weight * (bright - *targets.get(i)?);
                let hit = best.get_mut(i)?;
                // A streak never lowers a pixel's luma. Sources are visited downwind; equal gains prefer
                // the smallest k.
                if gain > hit.0 || (gain > 0.0 && gain == hit.0 && k < hit.2) {
                    *hit = (gain, weight, k);
                }
            }
        }
        let row = (y - out.y0) as usize * w * n;
        for (x, &(gain, weight, k)) in best.iter().enumerate() {
            if gain > 0.0 {
                let sx = i32::try_from(i64::from(out.x0) + x as i64 - i64::from(d * k)).ok()?;
                read_px(src, sx, y, &mut tmp[..n]);
                let px = res.get_mut(row + x * n..row + (x + 1) * n)?;
                carry(ctx, px, &tmp[..n], weight);
            }
        }
    }
    Some(res)
}

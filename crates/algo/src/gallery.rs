//! Blur Gallery: Tilt-Shift and Iris (spatially varying Gaussian blur), Field
//! (the same with even discs), Spin (rotational blur inside ellipses) and Path
//! (motion along paths).
//!
//! Spatially varying blur interpolates between a stack of levels (no blur and a
//! geometric series up to the maximum). A Gaussian level is computed with a
//! radius-independent box cascade, a disc in cells that grow with it ([`disc`]).

use photocraft_geom::Rect;
use photocraft_raster::Interrupt;

mod disc;
mod field_bands;
mod sample;
mod spin_plan;
mod spin_rings;
mod streak;

pub(crate) use disc::reach as disc_reach;
pub(crate) use field_bands::{BAND_BUDGET, Bands, Layer, apply as apply_field_bands};

use crate::fxutil::{MAXC, add_sample_premul, gauss_blur_n, gauss_box_radii, premul_window, smoothstep, unpremul_px, xy};
use crate::image::{Image, premultiply};
use crate::{BlurPath, Ctx, FieldPin, IrisPin, SpinPin};

#[cfg(test)]
#[path = "field_blur_kernel_tests.rs"]
mod field_blur_kernel_tests;
#[cfg(test)]
#[path = "field_blur_two_pin_tests.rs"]
mod field_blur_two_pin_tests;
#[cfg(test)]
mod path_curve_tests;
#[cfg(test)]
mod path_streak_tests;
#[cfg(test)]
mod path_strobe_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod tilt_shift_tests;

/// Gaussian σ for a gallery blur amount in px.
fn sigma_of(blur: f32) -> f32 {
    blur.clamp(0.0, 500.0) * 0.6
}

/// Pixels read beyond an output tile for a maximum blur amount.
pub(crate) fn reach(blur: f32) -> f32 {
    3.0 * sigma_of(blur) + 2.0
}

const LEVELS: usize = 6;

/// Hat weights below this go to the neighbouring level. Float rounding in Field Blur's map of amounts (its
/// weighted mean) leaves an amount a few ulps off a level; without the snap a whole level would be
/// blurred for a weight near 1e-7. The output moves by at most this fraction of a level step.
const MIN_WEIGHT: f32 = 1e-5;

/// The levels, σs or radii: 0, then smax / 2^(LEVELS-1) … smax.
fn level_sigmas(smax: f32) -> [f32; LEVELS + 1] {
    std::array::from_fn(|k| if k == 0 { 0.0 } else { smax / 2f32.powi((LEVELS - k) as i32) })
}

/// Hat-function weight of level `k` for σ or radius `s`.
fn hat_weight(lv: &[f32; LEVELS + 1], k: usize, s: f32) -> f32 {
    let c = lv[k];
    if k > 0 && s >= lv[k - 1] && s <= c {
        (s - lv[k - 1]) / (c - lv[k - 1]).max(1e-6)
    } else if k + 1 < lv.len() && s >= c && s <= lv[k + 1] {
        (lv[k + 1] - s) / (lv[k + 1] - c).max(1e-6)
    } else if k + 1 == lv.len() && s >= c {
        1.0
    } else {
        0.0
    }
}

/// [`hat_weight`] where a weight within [`MIN_WEIGHT`] of 0 or 1 snaps to it.
fn snapped_weight(lv: &[f32; LEVELS + 1], k: usize, s: f32) -> f32 {
    match hat_weight(lv, k, s) {
        w if w < MIN_WEIGHT => 0.0,
        w if w > 1.0 - MIN_WEIGHT => 1.0,
        w => w,
    }
}

/// Blurs `src` over `out` with a per-pixel σ (`sigma(x, y)`, ≤ `smax`). Bit-identical to the frozen references of Iris
/// and Tilt-Shift.
fn variable_blur(src: &Image, out: Rect, ctx: &Ctx, smax: f32, sigma: impl Fn(f32, f32) -> f32) -> Vec<f32> {
    let n = src.ch;
    if n == 0 || out.is_empty() {
        return Vec::new();
    }
    if smax < 0.3 {
        return src.crop(out);
    }
    let win = src.rect;
    let (ww, wh) = (win.width() as usize, win.height() as usize);
    let (ow, oh) = (out.width() as usize, out.height() as usize);
    let Some(row_len) = ww.checked_mul(n).filter(|&len| len > 0) else { return Vec::new() };
    let Some(source_len) = row_len.checked_mul(wh) else { return Vec::new() };
    let Some(pixels) = ow.checked_mul(oh) else { return Vec::new() };
    let Some(samples) = pixels.checked_mul(n) else { return Vec::new() };
    if src.data.len() != source_len {
        return Vec::new();
    }
    let lv = level_sigmas(smax);
    let sig: Vec<f32> = (0..pixels)
        .map(|i| {
            let (x, y) = xy(out, i);
            sigma(x as f32 + 0.5, y as f32 + 0.5).clamp(0.0, smax)
        })
        .collect();
    let weight = |k: usize, s: f32| hat_weight(&lv, k, s);
    // The window is exactly src.rect: read interleaved channels together,
    // retaining the same multiplication and alpha order as premul_window.
    let mut p = src.data.clone();
    premultiply(&mut p, n, ctx.alpha);
    let mut acc = vec![0.0f32; samples];
    let mut buf = Vec::new();
    for (k, &lvk) in lv.iter().enumerate() {
        if !sig.iter().any(|&s| weight(k, s) > 0.0) {
            continue;
        }
        let (level, lw): (&[f32], usize) = if k == 0 {
            (&p, ww)
        } else {
            // Each level needs its own box-cascade reach,
            // not the maximum blur's trailing halo. Keep the original top/left:
            // moving the running sums' start changes floating-point cancellation.
            let trim = win.intersect(&out) == out;
            let reach = if !trim || lvk < 0.3 { 0 } else { gauss_box_radii(lvk).iter().sum::<usize>() };
            let reach = i32::try_from(reach).unwrap_or(i32::MAX);
            let lw = if trim { (i64::from(out.x1.saturating_add(reach).min(win.x1)) - i64::from(win.x0)) as usize } else { ww };
            let lh = if trim { (i64::from(out.y1.saturating_add(reach).min(win.y1)) - i64::from(win.y0)) as usize } else { wh };
            buf.clear();
            if buf.capacity() == 0 {
                // Match the old single full-window allocation. Row appends must
                // not geometrically grow the capacity beyond that window.
                buf.reserve_exact(p.len());
            }
            if trim {
                for row in p.chunks_exact(row_len).take(lh) {
                    if let Some(row) = row.get(..lw * n) {
                        buf.extend_from_slice(row);
                    }
                }
            } else {
                buf.extend_from_slice(&p);
            }
            gauss_blur_n(&mut buf, lw, lh, n, lvk);
            (&buf, lw)
        };
        for (i, &s) in sig.iter().enumerate() {
            let wk = weight(k, s);
            if wk <= 0.0 {
                continue;
            }
            let (x, y) = xy(out, i);
            let o = (((y - win.y0) as usize) * lw + (x - win.x0) as usize) * n;
            if let (Some(dst), Some(px)) = (acc.get_mut(i * n..(i + 1) * n), level.get(o..o + n)) {
                for (dst, px) in dst.iter_mut().zip(px) {
                    *dst += px * wk;
                }
            }
        }
    }
    for px in acc.chunks_exact_mut(n) {
        unpremul_px(px, ctx.alpha);
    }
    acc
}

fn short_side(b: Rect) -> f32 {
    (b.width().min(b.height()) as f32).max(1.0)
}

/// Tilt-Shift: a sharp band through the centre at `angle`, blurring with
/// distance beyond `focus` over `transition` (both fractions of the shorter side).
#[allow(clippy::too_many_arguments)]
pub(crate) fn tilt_shift(src: &Image, out: Rect, ctx: &Ctx, blur: f32, centre: (f32, f32), angle: f32, focus: f32, transition: f32) -> Vec<f32> {
    let b = ctx.bounds;
    let ss = short_side(b);
    let (cx, cy) = (b.x0 as f32 + centre.0 * b.width() as f32, b.y0 as f32 + centre.1 * b.height() as f32);
    // Band normal (the band runs along `angle`).
    let (s, c) = angle.to_radians().sin_cos();
    let (nx, ny) = (s, c);
    // A NaN amount must not become the upper bound of f32::clamp below.
    let smax = sigma_of(blur).max(0.0);
    let (f0, f1) = (focus.max(0.0), focus.max(0.0) + transition.max(1e-3));
    variable_blur(src, out, ctx, smax, |x, y| {
        let d = ((x - cx) * nx + (y - cy) * ny).abs() / ss;
        smax * smoothstep(f0, f1, d)
    })
}

/// Normalized (super)elliptical distance of a point from an iris/spin pin.
#[allow(clippy::too_many_arguments)]
fn pin_distance(x: f32, y: f32, b: Rect, px: f32, py: f32, rx: f32, ry: f32, angle: f32, m: f32) -> (f32, f32, f32) {
    let ss = short_side(b);
    let (cx, cy) = (b.x0 as f32 + px * b.width() as f32, b.y0 as f32 + py * b.height() as f32);
    let angle_deg = if angle.is_finite() { angle } else { 0.0 };
    let (s, c) = angle_deg.to_radians().sin_cos();
    let (dx, dy) = (x - cx, y - cy);
    let (u, v) = (dx * c + dy * s, -dx * s + dy * c);
    let (u, v) = (u / (rx.max(1e-3) * ss), v / (ry.max(1e-3) * ss));
    let e = if (m - 2.0).abs() < 1e-3 { (u * u + v * v).sqrt() } else { (u.abs().powf(m) + v.abs().powf(m)).powf(1.0 / m) };
    if !e.is_finite() { (f32::INFINITY, 0.0, 0.0) } else { (e, u, v) }
}

/// Iris Blur: everything outside each pin's ellipse is blurred; the sharp
/// core is `feather` of the ellipse. Sharpness from any pin wins.
pub(crate) fn iris(src: &Image, out: Rect, ctx: &Ctx, pins: &[IrisPin]) -> Vec<f32> {
    let b = ctx.bounds;
    let smax = pins.iter().map(|p| sigma_of(p.blur)).fold(0.0, f32::max);
    if pins.is_empty() || smax < 0.3 {
        return src.crop(out);
    }
    // Small immutable per-tile preparation; allocation failure retains the
    // same arithmetic without the table. No additional image-sized cache.
    let mut prepared = Vec::new();
    let prepared = if prepared.try_reserve_exact(pins.len()).is_ok() {
        prepared.extend(pins.iter().map(|p| PreparedIris::new(p, b)));
        Some(prepared)
    } else {
        None
    };
    variable_blur(src, out, ctx, smax, |x, y| {
        if let Some(prepared) = &prepared {
            prepared.iter().map(|p| p.sigma(x, y)).fold(f32::MAX, f32::min)
        } else {
            pins.iter().map(|p| PreparedIris::new(p, b).sigma(x, y)).fold(f32::MAX, f32::min)
        }
    })
}

struct PreparedIris {
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
    sin: f32,
    cos: f32,
    exponent: f32,
    feather: f32,
    blur: f32,
}

impl PreparedIris {
    fn new(p: &IrisPin, b: Rect) -> Self {
        let ss = short_side(b);
        let angle = if p.angle.is_finite() { p.angle } else { 0.0 };
        let (sin, cos) = angle.to_radians().sin_cos();
        Self {
            cx: b.x0 as f32 + p.x * b.width() as f32,
            cy: b.y0 as f32 + p.y * b.height() as f32,
            rx: p.radius_x.max(1e-3) * ss,
            ry: p.radius_y.max(1e-3) * ss,
            sin,
            cos,
            exponent: 2.0 + p.roundness.clamp(0.0, 100.0) / 100.0 * 6.0,
            feather: p.feather.clamp(0.0, 0.999),
            blur: sigma_of(p.blur),
        }
    }

    fn sigma(&self, x: f32, y: f32) -> f32 {
        let (dx, dy) = (x - self.cx, y - self.cy);
        let (u, v) = ((dx * self.cos + dy * self.sin) / self.rx, (-dx * self.sin + dy * self.cos) / self.ry);
        // Outside the normalized bounding square, the superellipse distance
        // is at least one. The falloff is saturated: no sqrt/powf is needed.
        let e = if u.abs() >= 1.0 || v.abs() >= 1.0 {
            f32::INFINITY
        } else if (self.exponent - 2.0).abs() < 1e-3 {
            (u * u + v * v).sqrt()
        } else {
            (u.abs().powf(self.exponent) + v.abs().powf(self.exponent)).powf(1.0 / self.exponent)
        };
        let e = if e.is_finite() { e } else { f32::INFINITY };
        self.blur * smoothstep(self.feather, 1.0, e)
    }
}

/// Field Blur: blur amounts at pins, evenly from one to the other between two of them, else interpolated by inverse
/// squared distance.
pub(crate) fn field(src: &Image, out: Rect, ctx: &Ctx, pins: &[FieldPin]) -> Vec<f32> {
    let Some(map) = FieldMap::new(pins, ctx.bounds) else { return src.crop(out) };
    disc_blur(src, out, ctx, map.most, |x, y| map.amount(x, y))
}

/// Blurs `src` over `out` with a disc whose radius is `amount(x, y)` (≤ `most`). Only the pixels of `src` count.
fn disc_blur(src: &Image, out: Rect, ctx: &Ctx, most: f32, amount: impl Fn(f32, f32) -> f32) -> Vec<f32> {
    let (n, window) = (src.ch, src.rect);
    if n == 0 || out.is_empty() || src.data.len() != window.width() as usize * window.height() as usize * n {
        return Vec::new();
    }
    if disc::is_sharp(most) {
        return src.crop(out);
    }
    let levels = level_sigmas(most);
    let amounts: Vec<f32> = (0..out.width() as usize * out.height() as usize)
        .map(|i| {
            let (x, y) = xy(out, i);
            // Values that are no number leave a pixel sharp.
            Some(amount(x as f32 + 0.5, y as f32 + 0.5)).filter(|a| !a.is_nan()).unwrap_or(0.0).clamp(0.0, most)
        })
        .collect();
    let mut source = src.data.clone();
    premultiply(&mut source, n, ctx.alpha);
    let mut result = vec![0.0f32; amounts.len() * n];
    for (k, &radius) in levels.iter().enumerate() {
        if !amounts.iter().any(|&a| snapped_weight(&levels, k, a) > 0.0) {
            continue;
        }
        let blurred = if disc::is_sharp(radius) { None } else { disc::blur(&source, window, n, out, radius, &Interrupt::NONE) };
        let level = blurred.unwrap_or_else(|| premul_window(src, out, ctx.alpha));
        for ((result, level), &a) in result.chunks_exact_mut(n).zip(level.chunks_exact(n)).zip(&amounts) {
            let weight = snapped_weight(&levels, k, a);
            if weight > 0.0 {
                result.iter_mut().zip(level).for_each(|(to, v)| *to += v * weight);
            }
        }
    }
    result.chunks_exact_mut(n).for_each(|px| unpremul_px(px, ctx.alpha));
    result
}

/// Field Blur's map of blur amounts: a linear ramp along the line through two pins, held beyond them (#29872). More pins
/// were not measured; their amounts are weighted by inverse squared distance.
struct FieldMap {
    pins: Vec<(f32, f32, f32)>,
    most: f32,
}

impl FieldMap {
    /// `None` without pins.
    fn new(pins: &[FieldPin], b: Rect) -> Option<Self> {
        if pins.is_empty() {
            return None;
        }
        let amount = |p: &FieldPin| p.blur.clamp(0.0, 500.0);
        let most = pins.iter().map(amount).fold(0.0, f32::max);
        let pins = pins.iter().map(|p| (b.x0 as f32 + p.x * b.width() as f32, b.y0 as f32 + p.y * b.height() as f32, amount(p))).collect();
        Some(Self { pins, most })
    }

    fn amount(&self, x: f32, y: f32) -> f32 {
        if let [(ax, ay, a), (bx, by, b)] = self.pins[..] {
            let (dx, dy) = (bx - ax, by - ay);
            let along = ((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy);
            // Two pins on the same spot have no line through them.
            let along = if along.is_finite() { along.clamp(0.0, 1.0) } else { 0.5 };
            return a + (b - a) * along;
        }
        let (mut ws, mut s) = (0.0f32, 0.0f32);
        for &(px, py, amount) in &self.pins {
            let w = 1.0 / ((x - px).powi(2) + (y - py).powi(2) + 1.0);
            ws += w;
            s += w * amount;
        }
        s / ws
    }
}

/// Spin Blur: content inside each ellipse is blurred along arcs about its
/// centre (`blur_angle` degrees of rotation), feathered at the rim.
pub(crate) fn spin(src: &Image, out: Rect, ctx: &Ctx, pins: &[SpinPin]) -> Vec<f32> {
    match src.ch {
        1 => spin_impl::<1>(src, out, ctx, pins, true),
        2 => spin_impl::<2>(src, out, ctx, pins, true),
        3 => spin_impl::<3>(src, out, ctx, pins, true),
        4 => spin_impl::<4>(src, out, ctx, pins, true),
        5 => spin_impl::<5>(src, out, ctx, pins, true),
        _ => spin_impl::<0>(src, out, ctx, pins, true),
    }
}

/// Arcs up to this length, in px, are sampled for each pixel. Longer ones go through [`spin_rings`].
const SHORT_ARC: f32 = 32.0;

fn spin_impl<const N: usize>(src: &Image, out: Rect, ctx: &Ctx, pins: &[SpinPin], prepare: bool) -> Vec<f32> {
    let n = if N == 0 { src.ch } else { N };
    let b = ctx.bounds;
    let mut res = src.crop(out);
    let clip = b.intersect(&src.rect);
    if clip.is_empty() {
        return res;
    }
    let add = |x: f32, y: f32, acc: &mut [f32; MAXC]| {
        if N == 0 {
            add_sample_premul(src, x, y, clip, ctx.alpha, &mut acc[..n]);
        } else {
            sample::accumulate::<N>(src, x, y, clip, ctx.alpha, acc);
        }
    };
    // The blur fades toward the outline.
    let put = |px: &mut [f32], e: f32, blurred: &mut [f32]| {
        unpremul_px(blurred, ctx.alpha);
        let k = 1.0 - smoothstep(0.85, 1.0, e);
        px.iter_mut().zip(blurred).for_each(|(v, blurred)| *v += (*blurred - *v) * k);
    };
    let plans = prepare.then(|| spin_plan::prepare(pins)).flatten();
    let spins: Vec<_> = pins.iter().map(|p| (spin_rings::Ellipse::new(p, b), p.blur_angle.clamp(0.0, 360.0).to_radians())).collect();
    let mut far: Vec<Vec<spin_rings::Far>> = pins.iter().map(|_| Vec::new()).collect();
    for (i, px) in res.chunks_exact_mut(n).enumerate() {
        let (x, y) = xy(out, i);
        let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
        // The first spin around a pixel is the one that blurs it.
        let inside = pins.iter().enumerate().find_map(|(pi, p)| {
            let (e, u, v) = pin_distance(fx, fy, b, p.x, p.y, p.radius_x, p.radius_y, p.angle, 2.0);
            (e < 1.0).then_some((pi, e, u, v))
        });
        let Some((pi, e, u, v)) = inside else { continue };
        let (ellipse, theta) = &spins[pi];
        let radius = e * ellipse.long_radius();
        let arc = theta * radius;
        // A ring far larger than the canvas is next to nowhere on it, so a few samples do.
        if arc > SHORT_ARC && radius < 2.0 * (b.width() + b.height()) as f32 {
            far[pi].push(spin_rings::Far::new(i, ellipse, e, u, v));
            continue;
        }
        // At most half a pixel apart, and each in the middle of its part of the arc.
        let m = if arc.is_finite() { ((arc * 2.0).ceil() as usize).clamp(2, 64) } else { 2 };
        let rotations = plans.as_ref().and_then(|plans| plans.get(pi)).and_then(|plan| plan.rotations(m));
        let mut acc = [0.0f32; MAXC];
        for j in 0..m {
            let (sp, cp) = rotations.and_then(|table| table.get(j)).copied().unwrap_or_else(|| spin_plan::angle(*theta, m, j).sin_cos());
            // Rotate in the ellipse's normalized space, then map back.
            let (sx, sy) = ellipse.place(u * cp - v * sp, u * sp + v * cp);
            add(sx, sy, &mut acc);
        }
        for v in acc.iter_mut().take(n) {
            *v /= m as f32;
        }
        put(px, e, &mut acc[..n]);
    }
    for ((ellipse, theta), far) in spins.iter().zip(&mut far) {
        spin_rings::averages(far, ellipse, *theta, &add, |p, acc| put(&mut res[p.pixel * n..][..n], p.distance, &mut acc[..n]));
    }
    res
}

/// Path Blur: motion blur whose direction follows the nearest paths
/// (inverse-distance weighted tangents) and whose length is the path speed.
/// Taper lets the streak of every pixel fade toward both its ends.
pub(crate) fn path(src: &Image, out: Rect, ctx: &Ctx, paths: &[BlurPath], strobe_strength: u32, strobe_flashes: u32) -> Vec<f32> {
    if src.ch == 4 {
        path_impl::<4>(src, out, ctx, paths, strobe_strength, strobe_flashes)
    } else {
        path_impl::<0>(src, out, ctx, paths, strobe_strength, strobe_flashes)
    }
}

/// Join consecutive points with cubic Hermite curves. At a shared point the tangent bisects
/// the two chords. At either end reflect the other tangent in the chord, so three points on
/// a circle at equal spacing give its tangents. Use document pixels for angles on a non-square image.
/// What the rounding of fractions to pixels leaves over neither makes a point of its own nor turns a straight line.
/// A path of two points is a line whatever their distance, so its ends are never merged.
///
/// The pieces of a span weigh as one chord: the span counts `1 / (d² + 1)` for its closest piece. A path with a
/// curved span is one unit that blends the directions of the pieces of all its spans, the straight ones cut into
/// collinear pieces too, so a span that acquires a small turn does not change how the path is weighed. A path
/// without one has a unit per chord.
fn path_segments<'a>(p: &'a BlurPath, bounds: Rect, units: &mut Vec<MotionUnit<'a>>) -> bool {
    let (bw, bh) = (bounds.width() as f32, bounds.height() as f32);
    // Measured from the corner of the bounds: far from the origin, adding it first would round the shape away.
    let mut pts: Vec<_> = p.points.iter().map(|q| (q[0] * bw, q[1] * bh)).collect();
    // How far rounding can move a point, given the largest coordinate that went into it.
    let noise = |q: &[(f32, f32)]| 4.0 * f32::EPSILON * q.iter().fold(bw.max(bh), |m, q| m.max(q.0.abs()).max(q.1.abs()));
    if pts.len() > 2 {
        pts.dedup_by(|a, b| {
            let near = noise(&[*a, *b]);
            (a.0 - b.0).abs() <= near && (a.1 - b.1).abs() <= near
        });
    }
    let turn = |i: usize| {
        let (a, b, c) = (pts[i - 1], pts[i], pts[i + 1]);
        let (x, y) = (b.0 - a.0, b.1 - a.1);
        let (u, v) = (c.0 - b.0, c.1 - b.1);
        let cross = x * v - y * u;
        // A path that goes straight on, or back over itself, must not make a loop.
        if cross.abs() <= noise(&[a, b, c]) * (x.abs() + y.abs() + u.abs() + v.abs()) { 0.0 } else { 0.5 * cross.atan2(x * u + y * v) }
    };
    // Each span of the path as its pieces.
    let mut spans: Vec<Vec<MotionPiece>> = Vec::new();
    let mut curved = false;
    for (i, pair) in pts.windows(2).enumerate() {
        let [a, b] = [pair[0], pair[1]].map(|q| (bounds.x0 as f32 + q.0, bounds.y0 as f32 + q.1));
        let start = (i > 0).then(|| turn(i));
        let end = (i + 2 < pts.len()).then(|| turn(i + 1));
        let (left, right) = (-start.or(end).unwrap_or_default(), end.or(start).unwrap_or_default());
        curved |= left != 0.0 || right != 0.0;
        // A straight span runs through the same code: with both tangents along its chord, its pieces are collinear.
        let (x, y) = (b.0 - a.0, b.1 - a.1);
        let tangent = |angle: f32| {
            let (s, c) = angle.sin_cos();
            (c * x - s * y, s * x + c * y)
        };
        let (u, v) = (tangent(left), tangent(right));
        // Bound the work per input chord.
        const PIECES: usize = 8;
        let mut span = Vec::with_capacity(PIECES);
        let mut from = a;
        for j in 1..=PIECES {
            let t = j as f32 / PIECES as f32;
            let h = t * t * (3.0 - 2.0 * t);
            let (f, g) = (t * (1.0 - t) * (1.0 - t), -t * t * (1.0 - t));
            let to = ((1.0 - h) * a.0 + h * b.0 + f * u.0 + g * v.0, (1.0 - h) * a.1 + h * b.1 + f * u.1 + g * v.1);
            span.push((from, to));
            from = to;
        }
        spans.push(span);
    }
    if curved {
        units.push(MotionUnit { path: p, spans });
    } else {
        // Every span is straight: one chord each, as they were before the curves.
        units.extend(spans.into_iter().map(|span| MotionUnit { path: p, spans: vec![vec![(span[0].0, span[span.len() - 1].1)]] }));
    }
    curved
}

/// A part of a path with its own weight among the parts of all paths.
struct MotionUnit<'a> {
    path: &'a BlurPath,
    /// Its spans, each as the pieces it is cut into.
    spans: Vec<Vec<MotionPiece>>,
}

/// The start and end of a straight piece of a span.
type MotionPiece = ((f32, f32), (f32, f32));

fn path_impl<const N: usize>(src: &Image, out: Rect, ctx: &Ctx, paths: &[BlurPath], strobe_strength: u32, strobe_flashes: u32) -> Vec<f32> {
    #[inline]
    fn add_strobe_sample<const N: usize>(src: &Image, clip: Rect, alpha: bool, (x, y): (i32, i32), (ox, oy): (f32, f32), weight: f32, acc: &mut [f32; MAXC]) {
        if !(ox.is_finite() && oy.is_finite() && weight > 0.0) {
            return;
        }
        let n = if N == 0 { src.ch } else { N };
        let (fx0, fy0) = (ox.floor(), oy.floor());
        let (ax, ay) = (ox - fx0, oy - fy0);
        let (ix0, iy0) = (fx0 as i32, fy0 as i32);
        let x0 = x.saturating_add(ix0).clamp(clip.x0, clip.x1 - 1);
        let x1 = x.saturating_add(ix0.saturating_add(1)).clamp(clip.x0, clip.x1 - 1);
        let y0 = y.saturating_add(iy0).clamp(clip.y0, clip.y1 - 1);
        let y1 = y.saturating_add(iy0.saturating_add(1)).clamp(clip.y0, clip.y1 - 1);
        let w = src.rect.width() as usize;
        let rect = src.rect;
        for (sx, sy, k) in
            [(x0, y0, (1.0 - ax) * (1.0 - ay) * weight), (x1, y0, ax * (1.0 - ay) * weight), (x0, y1, (1.0 - ax) * ay * weight), (x1, y1, ax * ay * weight)]
        {
            if k <= 0.0 {
                continue;
            }
            let start = ((sy - rect.y0) as usize * w + (sx - rect.x0) as usize) * n;
            let Some(px) = src.data.get(start..start + n) else { continue };
            if !alpha {
                acc.iter_mut().zip(px).for_each(|(sum, v)| *sum += v * k);
                continue;
            }
            let Some((a, colour)) = px.split_last() else { continue };
            let wk = a * k;
            acc.iter_mut().zip(colour).for_each(|(sum, v)| *sum += v * wk);
            if let Some(sum) = acc.get_mut(colour.len()) {
                *sum += wk;
            }
        }
    }

    let n = if N == 0 { src.ch } else { N };
    let b = ctx.bounds;
    let mut units = Vec::new();
    let mut curved = false;
    for p in paths {
        curved |= path_segments(p, b, &mut units);
    }
    let mut res = src.crop(out);
    let clip = b.intersect(&src.rect);
    if units.is_empty() || clip.is_empty() {
        return res;
    }
    let strength_pct = strobe_strength.min(100);
    let strength = strength_pct as f32 / 100.0;
    let flashes = strobe_flashes.clamp(1, 100);
    let source = streak::Source { image: src, clip, alpha: ctx.alpha };
    let motion = |fx: f32, fy: f32| {
        let (mut dx, mut dy, mut len, mut taper, mut ws) = (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
        for MotionUnit { path: p, spans } in &units {
            // The directions of the pieces by their own inverse distances, and the weight of the spans by their closest piece.
            let (mut ux, mut uy, mut sum, mut count, mut w) = (0.0f32, 0.0f32, 0.0f32, 0usize, 0.0f32);
            for span in spans {
                let mut nearest = f32::INFINITY;
                for &((ax, ay), (bx, by)) in span {
                    let (sx, sy) = (bx - ax, by - ay);
                    let l2 = (sx * sx + sy * sy).max(1e-6);
                    let t = (((fx - ax) * sx + (fy - ay) * sy) / l2).clamp(0.0, 1.0);
                    let d2 = (fx - ax - sx * t).powi(2) + (fy - ay - sy * t).powi(2);
                    let near = 1.0 / (d2 + 1.0);
                    let l = l2.sqrt();
                    ux += near * sx / l;
                    uy += near * sy / l;
                    sum += near;
                    count += 1;
                    nearest = nearest.min(d2);
                }
                w += 1.0 / (nearest + 1.0);
            }
            // A unit of one piece, a chord of a straight path, has no mean direction to take.
            let share = if count == 1 { 1.0 } else { w / sum };
            dx += ux * share;
            dy += uy * share;
            len += w * p.speed.abs();
            taper += w * p.taper.clamp(0.0, 100.0) / 100.0;
            ws += w;
        }
        // Curves give the mean direction, of length 1 at most: weighing the pieces of a chord must not
        // make the sum look cancelled far from the path. Straight paths keep the sum.
        let scale = if curved { ws } else { 1.0 };
        ((dx / scale, dy / scale), len / ws, taper / ws)
    };
    let mut acc = [0.0f32; MAXC];
    for (i, px) in res.chunks_exact_mut(n).enumerate() {
        let (x, y) = xy(out, i);
        let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
        let (direction, len, taper) = motion(fx, fy);
        // No command asks for more than 500 px.
        let streak_len = len.min(1000.0);
        let Some(mut streak) = streak::Streak::new(direction, streak_len, taper) else { continue };
        if curved {
            streak.bend(|x, y| motion(fx + x, fy + y).0);
        }
        let add_streak = |acc: &mut [f32; MAXC]| {
            if curved { streak.add_to::<N, true>(acc, &source, (x, y)) } else { streak.add_to::<N, false>(acc, &source, (x, y)) }
        };
        acc.fill(0.0);
        if strength_pct == 0 {
            let total = add_streak(&mut acc);
            for v in acc.iter_mut().take(n) {
                *v /= total;
            }
        } else {
            if strength_pct < 100 {
                let total = add_streak(&mut acc);
                let scale = (1.0 - strength) / total;
                for v in acc.iter_mut().take(n) {
                    *v *= scale;
                }
            }
            let (dx, dy) = direction;
            let dir_len = dx.hypot(dy);
            let (ux, uy) = (dx / dir_len, dy / dir_len);
            let copy_weight = strength / flashes as f32;
            if flashes == 1 {
                add_strobe_sample::<N>(src, clip, ctx.alpha, (x, y), (0.0, 0.0), copy_weight, &mut acc);
            } else {
                let denom = (flashes - 1) as f32;
                for k in 0..flashes {
                    let s = (k as f32 / denom - 0.5) * streak_len;
                    add_strobe_sample::<N>(src, clip, ctx.alpha, (x, y), (ux * s, uy * s), copy_weight, &mut acc);
                }
            }
        }
        unpremul_px(&mut acc[..n], ctx.alpha);
        px.copy_from_slice(&acc[..n]);
    }
    res
}

#[cfg(test)]
mod prepared_spin_tests;
#[cfg(test)]
#[path = "spin_blur_even_arc_tests.rs"]
mod spin_blur_even_arc_tests;

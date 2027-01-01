//! Blur Gallery: Tilt-Shift, Iris, Field (spatially varying Gaussian blur),
//! Spin (rotational blur inside ellipses) and Path (motion along paths).
//!
//! Spatially varying blur interpolates between a stack of Gaussian levels
//! (σ = 0 and a geometric series up to the maximum), each computed with a
//! radius-independent box cascade, so cost grows with the number of levels,
//! not the blur size.

use photocraft_geom::Rect;

mod field_bands;
mod sample;
mod spin_plan;
mod spin_rings;
mod streak;

pub(crate) use field_bands::{BAND_BUDGET, Bands, Layer, apply as apply_field_bands};

use crate::fxutil::{MAXC, add_sample_premul, gauss_blur_n, gauss_box_radii, premul_window, smoothstep, unpremul_px, xy};
use crate::image::{Image, premultiply};
use crate::{BlurPath, Ctx, FieldPin, IrisPin, SpinPin};

#[cfg(test)]
#[path = "field_blur_two_pin_tests.rs"]
mod field_blur_two_pin_tests;
#[cfg(test)]
mod path_streak_tests;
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

/// Hat weights below this go to the neighbouring level. Float rounding in a σ map (Field's
/// weighted mean) leaves σ a few ulps off a level; without the snap a whole level would be
/// blurred for a weight near 1e-7. The output moves by at most this fraction of a level step.
const MIN_WEIGHT: f32 = 1e-5;

/// How the level blend relates to earlier output.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Blend {
    /// Iris and Tilt-Shift: bit-identical to their frozen references (trimmed level windows,
    /// exact hat weights).
    Frozen,
    /// Field: hat weights within [`MIN_WEIGHT`] of 0 or 1 snap to it.
    Snapped,
}

/// Level σs: 0, then smax / 2^(LEVELS-1) … smax.
fn level_sigmas(smax: f32) -> [f32; LEVELS + 1] {
    std::array::from_fn(|k| if k == 0 { 0.0 } else { smax / 2f32.powi((LEVELS - k) as i32) })
}

/// Hat-function weight of level `k` for σ `s`.
fn hat_weight(lv: &[f32; LEVELS + 1], k: usize, s: f32, blend: Blend) -> f32 {
    let c = lv[k];
    let w = if k > 0 && s >= lv[k - 1] && s <= c {
        (s - lv[k - 1]) / (c - lv[k - 1]).max(1e-6)
    } else if k + 1 < lv.len() && s >= c && s <= lv[k + 1] {
        (lv[k + 1] - s) / (lv[k + 1] - c).max(1e-6)
    } else if k + 1 == lv.len() && s >= c {
        1.0
    } else {
        0.0
    };
    match blend {
        Blend::Frozen => w,
        Blend::Snapped if w < MIN_WEIGHT => 0.0,
        Blend::Snapped if w > 1.0 - MIN_WEIGHT => 1.0,
        Blend::Snapped => w,
    }
}

/// Blurs `src` over `out` with a per-pixel σ (`sigma(x, y)`, ≤ `smax`).
fn variable_blur(src: &Image, out: Rect, ctx: &Ctx, smax: f32, blend: Blend, sigma: impl Fn(f32, f32) -> f32) -> Vec<f32> {
    let trim_levels = blend == Blend::Frozen;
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
    if trim_levels && src.data.len() != source_len {
        return Vec::new();
    }
    let lv = level_sigmas(smax);
    let sig: Vec<f32> = (0..pixels)
        .map(|i| {
            let (x, y) = xy(out, i);
            sigma(x as f32 + 0.5, y as f32 + 0.5).clamp(0.0, smax)
        })
        .collect();
    let weight = |k: usize, s: f32| hat_weight(&lv, k, s, blend);
    let p = if trim_levels {
        // The window is exactly src.rect: read interleaved channels together,
        // retaining the same multiplication and alpha order as premul_window.
        let mut p = src.data.clone();
        premultiply(&mut p, n, ctx.alpha);
        p
    } else {
        premul_window(src, win, ctx.alpha)
    };
    let mut acc = vec![0.0f32; samples];
    let mut buf = Vec::new();
    for (k, &lvk) in lv.iter().enumerate() {
        if !sig.iter().any(|&s| weight(k, s) > 0.0) {
            continue;
        }
        let (level, lw): (&[f32], usize) = if k == 0 {
            (&p, ww)
        } else {
            // Iris and Tilt-Shift opt in. Each level needs its own box-cascade reach,
            // not the maximum blur's trailing halo. Keep the original top/left:
            // moving the running sums' start changes floating-point cancellation.
            let trim = trim_levels && win.intersect(&out) == out;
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
    variable_blur(src, out, ctx, smax, Blend::Frozen, |x, y| {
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
    variable_blur(src, out, ctx, smax, Blend::Frozen, |x, y| {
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
    variable_blur(src, out, ctx, map.smax, Blend::Snapped, |x, y| map.sigma(x, y))
}

/// Field Blur's σ map: a linear ramp along the line through two pins, held beyond them (#29872). More pins were not
/// measured; their σs are weighted by inverse squared distance.
struct FieldMap {
    pins: Vec<(f32, f32, f32)>,
    smax: f32,
}

impl FieldMap {
    /// `None` without pins.
    fn new(pins: &[FieldPin], b: Rect) -> Option<Self> {
        if pins.is_empty() {
            return None;
        }
        let smax = pins.iter().map(|p| sigma_of(p.blur)).fold(0.0, f32::max);
        let pins = pins.iter().map(|p| (b.x0 as f32 + p.x * b.width() as f32, b.y0 as f32 + p.y * b.height() as f32, sigma_of(p.blur))).collect();
        Some(Self { pins, smax })
    }

    fn sigma(&self, x: f32, y: f32) -> f32 {
        if let [(ax, ay, a), (bx, by, b)] = self.pins[..] {
            let (dx, dy) = (bx - ax, by - ay);
            let along = ((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy);
            // Two pins on the same spot have no line through them.
            let along = if along.is_finite() { along.clamp(0.0, 1.0) } else { 0.5 };
            return a + (b - a) * along;
        }
        let (mut ws, mut s) = (0.0f32, 0.0f32);
        for &(px, py, sg) in &self.pins {
            let w = 1.0 / ((x - px).powi(2) + (y - py).powi(2) + 1.0);
            ws += w;
            s += w * sg;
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

/// Strobe parameters for one spin pin.
struct SpinStrobe {
    /// Blend weight in `0.0..=1.0`; `0.0` disables strobe completely.
    strength: f32,
    /// Angular width of each flash in radians (`0.0..=20°`).
    duration: f32,
    /// The direction of each flash centre along `[-theta/2, +theta/2]`, in radians.
    angles: Vec<f32>,
    /// Precomputed `(sin, cos)` of each of `angles`.
    centers: Vec<(f32, f32)>,
}

impl SpinStrobe {
    fn new(pin: &SpinPin, theta: f32) -> Self {
        let strength = if pin.strobe_strength.is_finite() { pin.strobe_strength.clamp(0.0, 100.0) / 100.0 } else { 0.0 };
        if strength <= 0.0 {
            return Self { strength: 0.0, duration: 0.0, angles: Vec::new(), centers: Vec::new() };
        }
        let theta = if theta.is_finite() { theta } else { 0.0 };
        let flashes = if pin.strobe_flashes.is_finite() { pin.strobe_flashes.round().clamp(1.0, 100.0) as usize } else { 4 };
        let duration = if pin.strobe_flash_duration.is_finite() { pin.strobe_flash_duration.clamp(0.0, 20.0).to_radians() } else { 1.0_f32.to_radians() };
        let mut angles = Vec::with_capacity(flashes);
        if flashes <= 1 {
            angles.push(0.0);
        } else {
            let half = theta * 0.5;
            // A full turn's ends meet: spread the flashes over it without doubling one.
            let gaps = if theta >= std::f32::consts::TAU - 1e-4 { flashes } else { flashes - 1 };
            let step = theta / gaps as f32;
            for f in 0..flashes {
                angles.push(-half + f as f32 * step);
            }
        }
        let centers = angles.iter().map(|a| a.sin_cos()).collect();
        Self { strength, duration, angles, centers }
    }

    /// The most samples a flash takes, so that all the flashes of a pixel take about 512.
    fn most_per_flash(&self) -> usize {
        (512 / self.centers.len().max(1)).clamp(1, 64)
    }

    /// The samples the arc of a flash at `radius` px takes to be half a pixel apart.
    fn wanted_per_flash(&self, radius: f32) -> usize {
        let flash_arc = self.duration * radius;
        if self.duration > 0.0 && flash_arc.is_finite() && flash_arc > 0.0 { ((flash_arc * 2.0).ceil() as usize).max(1) } else { 1 }
    }

    /// Whether a flash at `radius` px is wider than the samples a pixel can take for it, so that the source between them
    /// would be skipped. Those flashes are averaged along the ring, as the long arcs of the even blur are.
    fn undersampled(&self, radius: f32) -> bool {
        self.strength > 0.0 && self.wanted_per_flash(radius) > self.most_per_flash()
    }

    fn sample(&self, ellipse: &spin_rings::Ellipse, u: f32, v: f32, radius: f32, n: usize, add: &impl Fn(f32, f32, &mut [f32; MAXC])) -> [f32; MAXC] {
        let flashes = self.centers.len();
        let samples = self.wanted_per_flash(radius).min(self.most_per_flash());
        let mut acc = [0.0f32; MAXC];
        if samples == 1 {
            for &(sp, cp) in &self.centers {
                let (sx, sy) = ellipse.place(u * cp - v * sp, u * sp + v * cp);
                add(sx, sy, &mut acc);
            }
        } else {
            let step = self.duration / samples as f32;
            let (off_sin, off_cos) = (self.duration * (0.5 / samples as f32 - 0.5)).sin_cos();
            let (step_sin, step_cos) = step.sin_cos();
            for &(c_sin, c_cos) in &self.centers {
                let mut sp = c_sin * off_cos + c_cos * off_sin;
                let mut cp = c_cos * off_cos - c_sin * off_sin;
                for _ in 0..samples {
                    let (sx, sy) = ellipse.place(u * cp - v * sp, u * sp + v * cp);
                    add(sx, sy, &mut acc);
                    (sp, cp) = (sp * step_cos + cp * step_sin, cp * step_cos - sp * step_sin);
                }
            }
        }
        let total = (flashes * samples).max(1) as f32;
        for val in acc.iter_mut().take(n) {
            *val /= total;
        }
        acc
    }
}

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
    let spins: Vec<_> = pins
        .iter()
        .map(|p| {
            let theta = p.blur_angle.clamp(0.0, 360.0).to_radians();
            (spin_rings::Ellipse::new(p, b), theta, SpinStrobe::new(p, theta))
        })
        .collect();
    // The even blur of the pixel at `(u, v)` of spin `pi` whose arc is `arc` px, sampled along it.
    let short_arc = |pi: usize, u: f32, v: f32, arc: f32| {
        let (ellipse, theta, _) = &spins[pi];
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
        acc
    };
    let mut far: Vec<Vec<spin_rings::Far>> = pins.iter().map(|_| Vec::new()).collect();
    let far_radius = 2.0 * (b.width() + b.height()) as f32;
    for (i, px) in res.chunks_exact_mut(n).enumerate() {
        let (x, y) = xy(out, i);
        let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
        // The first spin around a pixel is the one that blurs it.
        let inside = pins.iter().enumerate().find_map(|(pi, p)| {
            let (e, u, v) = pin_distance(fx, fy, b, p.x, p.y, p.radius_x, p.radius_y, p.angle, 2.0);
            (e < 1.0).then_some((pi, e, u, v))
        });
        let Some((pi, e, u, v)) = inside else { continue };
        let (ellipse, theta, strobe) = &spins[pi];
        let radius = e * ellipse.long_radius();
        // A flash wider than its samples goes along the ring, whatever the strength.
        if strobe.undersampled(radius) && radius < far_radius {
            far[pi].push(spin_rings::Far::new(i, ellipse, e, u, v));
            continue;
        }
        if strobe.strength >= 1.0 {
            let mut flash = strobe.sample(ellipse, u, v, radius, n, &add);
            put(px, e, &mut flash[..n]);
            continue;
        }
        let arc = theta * radius;
        // A ring far larger than the canvas is next to nowhere on it, so a few samples do.
        if arc > SHORT_ARC && radius < far_radius {
            far[pi].push(spin_rings::Far::new(i, ellipse, e, u, v));
            continue;
        }
        let mut acc = short_arc(pi, u, v, arc);
        if strobe.strength > 0.0 {
            let flash = strobe.sample(ellipse, u, v, radius, n, &add);
            let s = strobe.strength;
            for (v, f) in acc.iter_mut().zip(flash).take(n) {
                *v = *v * (1.0 - s) + f * s;
            }
        }
        put(px, e, &mut acc[..n]);
    }
    for (pi, ((pin, (ellipse, theta, strobe)), far)) in pins.iter().zip(&spins).zip(&mut far).enumerate() {
        let wanted = |distance: f32| strobe.undersampled(distance * ellipse.long_radius());
        let flashes =
            (strobe.strength > 0.0 && strobe.duration > 0.0).then_some(spin_rings::Flashes { angles: &strobe.angles, width: strobe.duration, wanted: &wanted });
        spin_rings::averages(far, ellipse, *theta, flashes, &add, |p, acc, ring_flash| {
            if strobe.strength > 0.0 {
                let radius = p.distance * ellipse.long_radius();
                let (x, y) = xy(out, p.pixel);
                let (_, u, v) = pin_distance(x as f32 + 0.5, y as f32 + 0.5, b, pin.x, pin.y, pin.radius_x, pin.radius_y, pin.angle, 2.0);
                // A wide flash brought a pixel with a short arc here: its even blur stays the one sampled along the arc.
                if ring_flash.is_some() && theta * radius <= SHORT_ARC {
                    *acc = short_arc(pi, u, v, theta * radius);
                }
                let flash = ring_flash.unwrap_or_else(|| strobe.sample(ellipse, u, v, radius, n, &add));
                let s = strobe.strength;
                for (val, f) in acc.iter_mut().zip(flash).take(n) {
                    *val = *val * (1.0 - s) + f * s;
                }
            }
            put(&mut res[p.pixel * n..][..n], p.distance, &mut acc[..n]);
        });
    }
    res
}

/// Path Blur: motion blur whose direction follows the nearest paths
/// (inverse-distance weighted tangents) and whose length is the path speed.
/// Taper lets the streak of every pixel fade toward both its ends.
pub(crate) fn path(src: &Image, out: Rect, ctx: &Ctx, paths: &[BlurPath]) -> Vec<f32> {
    if src.ch == 4 { path_impl::<4>(src, out, ctx, paths) } else { path_impl::<0>(src, out, ctx, paths) }
}

fn path_impl<const N: usize>(src: &Image, out: Rect, ctx: &Ctx, paths: &[BlurPath]) -> Vec<f32> {
    let n = if N == 0 { src.ch } else { N };
    let b = ctx.bounds;
    let (bw, bh) = (b.width() as f32, b.height() as f32);
    // Segments in document space: (ax, ay, bx, by, path).
    let mut segs = Vec::new();
    for p in paths {
        let pts: Vec<(f32, f32)> = p.points.iter().map(|q| (b.x0 as f32 + q[0] * bw, b.y0 as f32 + q[1] * bh)).collect();
        segs.extend(pts.windows(2).map(|w| (w[0].0, w[0].1, w[1].0, w[1].1, p)));
    }
    let mut res = src.crop(out);
    let clip = b.intersect(&src.rect);
    if segs.is_empty() || clip.is_empty() {
        return res;
    }
    let source = streak::Source { image: src, clip, alpha: ctx.alpha };
    let mut acc = [0.0f32; MAXC];
    for (i, px) in res.chunks_exact_mut(n).enumerate() {
        let (x, y) = xy(out, i);
        let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
        let (mut dx, mut dy, mut len, mut taper, mut ws) = (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
        for &(ax, ay, bx, by, p) in &segs {
            let (sx, sy) = (bx - ax, by - ay);
            let l2 = (sx * sx + sy * sy).max(1e-6);
            let t = (((fx - ax) * sx + (fy - ay) * sy) / l2).clamp(0.0, 1.0);
            let d2 = (fx - ax - sx * t).powi(2) + (fy - ay - sy * t).powi(2);
            let w = 1.0 / (d2 + 1.0);
            let l = l2.sqrt();
            dx += w * sx / l;
            dy += w * sy / l;
            len += w * p.speed.abs();
            taper += w * p.taper.clamp(0.0, 100.0) / 100.0;
            ws += w;
        }
        // No command asks for more than 500 px.
        let Some(streak) = streak::Streak::new((dx, dy), (len / ws).min(1000.0), taper / ws) else { continue };
        acc.fill(0.0);
        let total = streak.add_to::<N>(&mut acc, &source, (x, y));
        for v in acc.iter_mut().take(n) {
            *v /= total;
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
#[cfg(test)]
#[path = "spin_blur_strobe_tests.rs"]
mod spin_blur_strobe_tests;

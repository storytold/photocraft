//! Distortions (inverse mapping + bilinear resampling): Twirl, Pinch,
//! Spherize, Wave, Ripple, Polar Coordinates. All are centred on the
//! reference bounds.

use photocraft_geom::Rect;

use crate::image::{Edge, Image};
use crate::noise::hash01;
use crate::other::edge_of;
use crate::{Ctx, PolarMode, RippleSize, SpherizeMode, UndefinedAreas, WaveType};

pub(crate) fn remap(src: &Image, out: Rect, ctx: &Ctx, edge: Edge, f: impl Fn(f32, f32) -> (f32, f32)) -> Vec<f32> {
    let n = src.ch;
    let mut res = Vec::with_capacity(out.width() as usize * out.height() as usize * n);
    let mut tmp = vec![0.0f32; n];
    for y in out.y0..out.y1 {
        for x in out.x0..out.x1 {
            let (sx, sy) = f(x as f32 + 0.5, y as f32 + 0.5);
            src.sample(sx, sy, edge, ctx.bounds, ctx.alpha, &mut tmp);
            res.extend_from_slice(&tmp);
        }
    }
    res
}

pub(crate) fn centre(b: Rect) -> (f32, f32, f32) {
    let (w, h) = (b.width() as f32, b.height() as f32);
    (b.x0 as f32 + w / 2.0, b.y0 as f32 + h / 2.0, w.min(h) / 2.0)
}

/// The bounds' centre and half width and height: Twirl, Pinch and Spherize act inside the ellipse
/// inscribed in the bounds, as Photoshop's do, so on a wide or tall image the effect reaches all
/// four edges instead of stopping at a circle fitted to the shorter side (#5643). A point maps to
/// unit-circle coordinates `(u, v)` and back.
fn ellipse(b: Rect) -> (f32, f32, f32, f32) {
    let (w, h) = (b.width() as f32, b.height() as f32);
    (b.x0 as f32 + w / 2.0, b.y0 as f32 + h / 2.0, w / 2.0, h / 2.0)
}

/// Copy the original samples exactly, retaining the remapper's repeated edges.
fn identity(src: &Image, out: Rect, ctx: &Ctx) -> Vec<f32> {
    if out.intersect(&ctx.bounds) == out {
        return src.crop(out);
    }
    let mut pixels = Vec::with_capacity(out.width() as usize * out.height() as usize * src.ch);
    for y in out.y0..out.y1 {
        for x in out.x0..out.x1 {
            for c in 0..src.ch {
                pixels.push(src.get_edge(x, y, c, Edge::Repeat, ctx.bounds));
            }
        }
    }
    pixels
}

pub(crate) fn twirl(src: &Image, out: Rect, ctx: &Ctx, angle: f32) -> Vec<f32> {
    if angle == 0.0 {
        return identity(src, out, ctx);
    }
    let (cx, cy, hx, hy) = ellipse(ctx.bounds);
    let a = angle.to_radians();
    remap(src, out, ctx, Edge::Repeat, |x, y| {
        if hx <= 0.0 || hy <= 0.0 {
            return (x, y);
        }
        let (u, v) = ((x - cx) / hx, (y - cy) / hy);
        let r = (u * u + v * v).sqrt();
        if r >= 1.0 {
            return (x, y);
        }
        let t = a * (1.0 - r);
        let (s, c) = t.sin_cos();
        (cx + (u * c - v * s) * hx, cy + (u * s + v * c) * hy)
    })
}

/// How far Pinch moves the place a pixel is read from, as a part of its distance `d` from the centre (1 on the edge of
/// the inscribed ellipse) at Amount 100: a curve through the values measured in the reference application (#31628).
fn pinch_shift(d: f32) -> f32 {
    0.795 * (1.0 - d * d).powf(2.05)
}

pub(crate) fn pinch(src: &Image, out: Rect, ctx: &Ctx, amount: f32) -> Vec<f32> {
    if amount == 0.0 {
        return identity(src, out, ctx);
    }
    let (cx, cy, hx, hy) = ellipse(ctx.bounds);
    let a = (amount / 100.0).clamp(-1.0, 1.0);
    remap(src, out, ctx, Edge::Repeat, |x, y| {
        if hx <= 0.0 || hy <= 0.0 {
            return (x, y);
        }
        let (u, v) = ((x - cx) / hx, (y - cy) / hy);
        let r = (u * u + v * v).sqrt();
        if r >= 1.0 {
            return (x, y);
        }
        let k = 1.0 + a * pinch_shift(r);
        (cx + u * k * hx, cy + v * k * hy)
    })
}

fn sphere_1d(rn: f32, a: f32) -> f32 {
    // rn in [0,1): positive amount magnifies the centre (samples closer in).
    let target = if a >= 0.0 { rn.asin() * 2.0 / std::f32::consts::PI } else { (rn * std::f32::consts::FRAC_PI_2).sin() };
    rn + a.abs() * (target - rn)
}

pub(crate) fn spherize(src: &Image, out: Rect, ctx: &Ctx, amount: f32, mode: SpherizeMode) -> Vec<f32> {
    if amount == 0.0 {
        return identity(src, out, ctx);
    }
    let (cx, cy, hx, hy) = ellipse(ctx.bounds);
    let a = (amount / 100.0).clamp(-1.0, 1.0);
    remap(src, out, ctx, Edge::Repeat, |x, y| {
        let (dx, dy) = (x - cx, y - cy);
        match mode {
            SpherizeMode::Normal => {
                if hx <= 0.0 || hy <= 0.0 {
                    return (x, y);
                }
                let (u, v) = (dx / hx, dy / hy);
                let r = (u * u + v * v).sqrt();
                if r >= 1.0 || r <= 0.0 {
                    return (x, y);
                }
                let k = sphere_1d(r, a) / r;
                (cx + u * k * hx, cy + v * k * hy)
            }
            SpherizeMode::HorizontalOnly => {
                if dx.abs() >= hx {
                    return (x, y);
                }
                (cx + dx.signum() * hx * sphere_1d(dx.abs() / hx, a), y)
            }
            SpherizeMode::VerticalOnly => {
                if dy.abs() >= hy {
                    return (x, y);
                }
                (x, cy + dy.signum() * hy * sphere_1d(dy.abs() / hy, a))
            }
        }
    })
}

/// The most Wave generators the renderer models: it clamps the setting to this, so a file asking
/// for more (the command allows up to 999) would render differently from how it was authored.
pub const MAX_WAVE_GENERATORS: u32 = 64;

/// Wave generator settings.
pub(crate) struct WaveSpec {
    pub generators: u32,
    pub wavelength: (f32, f32),
    pub amplitude: (f32, f32),
    pub wave_type: WaveType,
    pub undefined: UndefinedAreas,
    pub seed: u32,
}

fn shape(t: WaveType, position: f32, length: f32, phase: f32) -> f32 {
    // Triangle and Square start at the first pixel, not its half-pixel centre.
    let p = ((position - 0.5) / length).rem_euclid(1.0);
    match t {
        WaveType::Sine => (std::f32::consts::TAU * position / length + phase).sin(),
        WaveType::Triangle => (25.0 / 64.0) * (1.0 - 4.0 * (p - 0.5).abs()),
        WaveType::Square => {
            if p < 0.5 {
                25.0 / 32.0
            } else {
                -25.0 / 32.0
            }
        }
    }
}

/// Wave: displace `src` over `out` by the average of `w.generators` seeded waves (at most `MAX_WAVE_GENERATORS`) along each axis.
pub(crate) fn wave(src: &Image, out: Rect, ctx: &Ctx, w: WaveSpec) -> Vec<f32> {
    let n = w.generators.clamp(1, MAX_WAVE_GENERATORS);
    let lerp = |(a, b): (f32, f32), t: f32| a + (b - a).max(0.0) * t;
    // A sine generator spans two wavelengths per cycle and peaks at 25/32
    // of the amplitude setting (#32438).
    let (period, height) = if w.wave_type == WaveType::Sine { (2.0, 25.0 / 32.0) } else { (1.0, 1.0) };
    let gens: Vec<(f32, f32, f32, f32)> = (0..n)
        .map(|i| {
            let r = |k: u32| hash01(i as i32, k as i32, 7, w.seed);
            (lerp(w.wavelength, r(1)).max(1.0) * period, lerp(w.amplitude, r(2)) * height, r(3) * std::f32::consts::TAU, r(4) * std::f32::consts::TAU)
        })
        .collect();
    let b = ctx.bounds;
    // Wave wraps the sample position first, then repeats the last pixel across
    // the fractional part of the seam. Other distortions wrap each tap instead.
    let wrap = w.undefined == UndefinedAreas::Wrap;
    let edge = if wrap { Edge::Repeat } else { edge_of(w.undefined) };
    remap(src, out, ctx, edge, |x, y| {
        let (lx, ly) = (x - b.x0 as f32, y - b.y0 as f32);
        let (mut dx, mut dy) = (0.0, 0.0);
        for &(len, amp, p1, p2) in &gens {
            dx += amp * shape(w.wave_type, ly, len, p1);
            dy += amp * shape(w.wave_type, lx, len, p2);
        }
        let (sx, sy) = (x + dx / n as f32, y + dy / n as f32);
        if wrap { (wave_coordinate(sx, b.x0, b.width()), wave_coordinate(sy, b.y0, b.height())) } else { (sx, sy) }
    })
}

fn wave_coordinate(position: f32, start: i32, length: u32) -> f32 {
    let first = start as f32 + 0.5;
    let offset = position - first;
    // A round-off error just before the first centre must not jump to the last.
    if offset >= 0.0 && offset < length as f32 {
        position
    } else if offset < 0.0 && -offset <= f32::EPSILON * first.abs().max(1.0) {
        first
    } else {
        first + offset.rem_euclid(length.max(1) as f32)
    }
}

pub(crate) fn ripple(src: &Image, out: Rect, ctx: &Ctx, amount: f32, size: RippleSize) -> Vec<f32> {
    if amount == 0.0 {
        return identity(src, out, ctx);
    }
    let len = match size {
        RippleSize::Small => 8.0,
        RippleSize::Medium => 16.0,
        RippleSize::Large => 32.0,
    };
    let amp = amount / 100.0 * len / 8.0;
    let b = ctx.bounds;
    remap(src, out, ctx, Edge::Repeat, |x, y| {
        let (lx, ly) = (x - b.x0 as f32, y - b.y0 as f32);
        (x + amp * (std::f32::consts::TAU * ly / len).sin(), y + amp * (std::f32::consts::TAU * lx / len).sin())
    })
}

pub(crate) fn polar(src: &Image, out: Rect, ctx: &Ctx, mode: PolarMode) -> Vec<f32> {
    let b = ctx.bounds;
    let (w, h) = (b.width().max(1) as f32, b.height().max(1) as f32);
    let (cx, cy) = (b.x0 as f32 + w / 2.0, b.y0 as f32 + h / 2.0);
    let rmax = w.min(h) / 2.0;
    // Photoshop 27.11: the angle runs counter-clockwise from 12 o'clock, and points past the
    // source's edge repeat its edge pixels (the corners outside the circle are filled, not empty).
    // Photoshop evaluates the map at pixel corners and reads the source at the resulting index
    // (half a pixel from `remap`'s centres): within 2 levels on a whole test chart in both directions.
    remap(src, out, ctx, Edge::Repeat, |x, y| polar_map(x - 0.5, y - 0.5, mode, b, (w, h), (cx, cy), rmax))
}

fn polar_map(x: f32, y: f32, mode: PolarMode, b: Rect, (w, h): (f32, f32), (cx, cy): (f32, f32), rmax: f32) -> (f32, f32) {
    let (sx, sy) = match mode {
        PolarMode::RectangularToPolar => {
            // Output is polar: angle from 12 o'clock counter-clockwise → source x, radius → source y.
            let (dx, dy) = (x - cx, y - cy);
            // The 12 o'clock seam itself reads the source's right edge (360°, not 0°).
            let theta = (-dx).atan2(-dy);
            let theta = if theta <= 0.0 { theta + std::f32::consts::TAU } else { theta };
            let r = (dx * dx + dy * dy).sqrt();
            (b.x0 as f32 + theta / std::f32::consts::TAU * w, b.y0 as f32 + r / rmax * h)
        }
        PolarMode::PolarToRectangular => {
            // Photoshop's angle is one column ahead of its radius row (fitted exactly).
            let theta = (x + 1.0 - b.x0 as f32) / w * std::f32::consts::TAU;
            let r = (y - b.y0 as f32) / h * rmax;
            (cx - r * theta.sin(), cy - r * theta.cos())
        }
    };
    (sx + 0.5, sy + 0.5)
}

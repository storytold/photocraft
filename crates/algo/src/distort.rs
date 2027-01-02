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

/// The bounds' centre and half width and height: Twirl, Pinch and Spherize act inside the ellipse
/// inscribed in the bounds, as Photoshop's do, so on a wide or tall image the effect reaches all
/// four edges instead of stopping at a circle fitted to the shorter side (#5643). A point maps to
/// unit-circle coordinates `(u, v)` and back.
fn ellipse(b: Rect) -> (f32, f32, f32, f32) {
    let (w, h) = (b.width() as f32, b.height() as f32);
    (b.x0 as f32 + w / 2.0, b.y0 as f32 + h / 2.0, w / 2.0, h / 2.0)
}

/// Rotates unit-ellipse coordinates `(u, v)` (`+u` right, `+v` down) by `angle_rad` radians along Twirl's
/// falloff (#32296). Passing `-angle.to_radians()` maps output coordinates to the source coordinates the filter
/// samples; passing `+angle.to_radians()` maps a grid point to where Twirl sends it (#32297).
fn twirl_unit(u: f32, v: f32, angle_rad: f32) -> (f32, f32) {
    let r = (u * u + v * v).sqrt();
    if r >= 1.0 || r <= 0.0 || !r.is_finite() {
        return (u, v);
    }
    let (s, c) = (angle_rad * (1.0 - r).powi(2)).sin_cos();
    (u * c - v * s, v * c + u * s)
}

/// Where Twirl sends unit-square point `(u, v)` (`[-1, 1]^2`, `+u` right, `+v` down) at `angle` degrees (#32297).
pub fn twirl_point(u: f32, v: f32, angle: f32) -> (f32, f32) {
    if !angle.is_finite() || angle == 0.0 {
        return (u, v);
    }
    twirl_unit(u, v, angle.to_radians())
}

/// Twirl turns the picture clockwise for a positive `angle`: by all of it in the centre, by nothing at the edge of the
/// ellipse, and in between by the share measured for #32296. The centre is the middle of the pixel in the middle of the
/// bounds, and with an even size of the one right and below it, so that pixel stays in place.
pub(crate) fn twirl(src: &Image, out: Rect, ctx: &Ctx, angle: f32) -> Vec<f32> {
    // Sampling every pixel at its own place would still round soft colours and drop the colour of clear pixels.
    if angle == 0.0 {
        return src.crop(out);
    }
    let (b, (_, _, hx, hy)) = (ctx.bounds, ellipse(ctx.bounds));
    let middle = |start: i32, size: u32| start as f32 + (size / 2) as f32 + 0.5;
    let (cx, cy) = (middle(b.x0, b.width()), middle(b.y0, b.height()));
    let a = angle.to_radians();
    let n = src.ch;
    let mut res = Vec::with_capacity(out.width() as usize * out.height() as usize * n);
    let mut tmp = vec![0.0f32; n];
    for y in out.y0..out.y1 {
        for x in out.x0..out.x1 {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let (u, v) = if hx > 0.0 && hy > 0.0 { ((px - cx) / hx, (py - cy) / hy) } else { (0.0, 0.0) };
            let r = (u * u + v * v).sqrt();
            // The pixel in the middle and the ones from the edge of the ellipse on read from their own place:
            // they are copied, as sampling would round soft colours and drop the colour of clear pixels. A pixel of the
            // output area outside the bounds keeps its own colour too, as at angle 0, instead of the colour of the
            // nearest pixel inside the bounds.
            if r >= 1.0 || r <= 0.0 {
                res.extend((0..n).map(|c| src.get(x, y, c)));
                continue;
            }
            let (su, sv) = twirl_unit(u, v, -a);
            let (sx, sy) = (cx + su * hx, cy + sv * hy);
            src.sample(sx, sy, Edge::Repeat, ctx.bounds, ctx.alpha, &mut tmp);
            res.extend_from_slice(&tmp);
        }
    }
    res
}

/// How far Pinch moves the place a pixel is read from, as a part of its distance `d` from the centre (1 on the edge of
/// the inscribed ellipse) at Amount 100: a curve through the values measured in the reference application (#31628).
fn pinch_shift(d: f32) -> f32 {
    0.795 * (1.0 - d * d).powf(2.05)
}

/// Where Pinch at `amount` (-100 to 100) reads the point `(u, v)` from, both in the coordinates of the inscribed ellipse
/// (the centre at 0, its edge at distance 1), or `None` for a point on or outside the edge, which keeps its own place.
/// The filter and the grid in its dialog (#31629) both map through this.
pub fn pinch_source(u: f32, v: f32, amount: f32) -> Option<(f32, f32)> {
    let r = (u * u + v * v).sqrt();
    if r >= 1.0 {
        return None;
    }
    let k = 1.0 + (amount / 100.0).clamp(-1.0, 1.0) * pinch_shift(r);
    Some((u * k, v * k))
}

pub(crate) fn pinch(src: &Image, out: Rect, ctx: &Ctx, amount: f32) -> Vec<f32> {
    let (cx, cy, hx, hy) = ellipse(ctx.bounds);
    remap(src, out, ctx, Edge::Repeat, |x, y| {
        if hx <= 0.0 || hy <= 0.0 {
            return (x, y);
        }
        match pinch_source((x - cx) / hx, (y - cy) / hy, amount) {
            Some((su, sv)) => (cx + su * hx, cy + sv * hy),
            None => (x, y),
        }
    })
}

fn sphere_1d(rn: f32, a: f32) -> f32 {
    // rn in [0,1): positive amount magnifies the centre (samples closer in).
    let target = if a >= 0.0 { rn.asin() * 2.0 / std::f32::consts::PI } else { (rn * std::f32::consts::FRAC_PI_2).sin() };
    rn + a.abs() * (target - rn)
}

/// The centre and the half axes Spherize bends within, fitted to the values measured for #32042: the centre is the middle
/// of the pixel in the middle of the bounds, with an even size of the one right and below it, and the ellipse is smaller
/// by one pixel on its longer axis.
fn sphere(b: Rect) -> (f32, f32, f32, f32) {
    let (_, _, hx, hy) = ellipse(b);
    let middle = |start: i32, size: u32| start as f32 + (size / 2) as f32 + 0.5;
    let k = 1.0 - 1.0 / hx.max(hy).max(1.0);
    (middle(b.x0, b.width()), middle(b.y0, b.height()), hx * k, hy * k)
}

/// Where Spherize at `amount` (-100 to 100) in `mode` reads the point `(u, v)` from, both in the coordinates of its
/// ellipse (the centre at 0, its edge at distance 1), or `None` for a point that keeps its own place: on or outside the
/// edge, the centre itself, and with Horizontal Only or Vertical Only a point outside the band the mode bends. The filter
/// and the grid in its dialog (#32044) both map through this.
pub fn spherize_source(u: f32, v: f32, amount: f32, mode: SpherizeMode) -> Option<(f32, f32)> {
    let a = (amount / 100.0).clamp(-1.0, 1.0);
    match mode {
        SpherizeMode::Normal => {
            let r = (u * u + v * v).sqrt();
            if r >= 1.0 || r <= 0.0 {
                return None;
            }
            let k = sphere_1d(r, a) / r;
            Some((u * k, v * k))
        }
        SpherizeMode::HorizontalOnly => (u.abs() < 1.0).then(|| (u.signum() * sphere_1d(u.abs(), a), v)),
        SpherizeMode::VerticalOnly => (v.abs() < 1.0).then(|| (u, v.signum() * sphere_1d(v.abs(), a))),
    }
}

pub(crate) fn spherize(src: &Image, out: Rect, ctx: &Ctx, amount: f32, mode: SpherizeMode) -> Vec<f32> {
    let (cx, cy, hx, hy) = sphere(ctx.bounds);
    // The first and the last pixel of a row and a column stay, also along the shorter axis.
    let at_end = |at: f32, start: i32, end: i32| at <= start as f32 + 0.5 || at >= end as f32 - 0.5;
    let b = ctx.bounds;
    if (amount / 100.0).clamp(-1.0, 1.0) == 0.0 {
        // The way there and back over the ellipse would round the coordinates.
        return src.crop(out);
    }
    remap(src, out, ctx, Edge::Repeat, |x, y| {
        let (end_x, end_y) = (at_end(x, b.x0, b.x1), at_end(y, b.y0, b.y1));
        let stays = match mode {
            SpherizeMode::Normal => end_x || end_y,
            SpherizeMode::HorizontalOnly => end_x,
            SpherizeMode::VerticalOnly => end_y,
        };
        if stays {
            return (x, y);
        }
        match spherize_source((x - cx) / hx, (y - cy) / hy, amount, mode) {
            // Each mode moves only what it bends, so the other coordinate keeps its exact value.
            Some((su, sv)) => match mode {
                SpherizeMode::Normal => (cx + su * hx, cy + sv * hy),
                SpherizeMode::HorizontalOnly => (cx + su * hx, y),
                SpherizeMode::VerticalOnly => (x, cy + sv * hy),
            },
            None => (x, y),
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

/// Wave: displace `src` over `out` by the sum of `w.generators` seeded waves (at most `MAX_WAVE_GENERATORS`) along each axis.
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
        let (sx, sy) = (x + dx, y + dy);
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

/// A wave of Ripple: its height in pixels at Amount 100, then for the shift across and the shift down how many waves
/// fit into [`RIPPLE_PERIOD`] across and down, and the phase.
type RippleWave = (f32, (i32, i32, f32), (i32, i32, f32));

/// Ripple's pattern repeats after this many pixels.
const RIPPLE_PERIOD: i32 = 99;

// Fitted to the measured shifts of every pixel (#31797).
const RIPPLE_SMALL: [RippleWave; 8] = [
    (0.496, (4, -4, 4.209), (4, -4, 5.152)),
    (0.461, (20, -4, 3.65), (4, -20, 5.584)),
    (0.311, (0, -6, 1.859), (6, 0, 2.805)),
    (0.21, (28, -4, 3.2), (4, -28, 5.971)),
    (0.205, (4, -6, 3.334), (6, -4, 4.441)),
    (0.093, (28, -2, 3.974), (2, -28, 0.5)),
    (0.086, (24, -8, 0.903), (8, -24, 1.984)),
    (0.059, (12, -4, 4.271), (4, -12, 5.027)),
];
const RIPPLE_MEDIUM: [RippleWave; 12] = [
    (0.517, (7, -2, 5.053), (2, -7, 0.374)),
    (0.496, (1, -4, 3.449), (4, -1, 5.152)),
    (0.468, (4, -6, 4.099), (6, -4, 3.676)),
    (0.461, (5, -4, 6.127), (4, -5, 5.583)),
    (0.347, (2, -8, 4.966), (8, -2, 2.809)),
    (0.344, (3, -2, 0.79), (2, -3, 1.526)),
    (0.311, (0, 6, 1.282), (6, 0, 2.806)),
    (0.21, (7, -4, 4.153), (4, -7, 5.969)),
    (0.205, (1, -6, 2.573), (6, -1, 4.44)),
    (0.105, (3, -6, 1.195), (6, -3, 4.232)),
    (0.086, (6, -8, 2.62), (8, -6, 1.981)),
    (0.059, (3, -4, 1.988), (4, -3, 5.027)),
];
const RIPPLE_LARGE: [RippleWave; 5] = [
    (2.046, (1, -2, 2.703), (2, -1, 1.201)),
    (1.888, (3, -6, 2.078), (6, -3, 3.349)),
    (1.806, (2, -2, 5.977), (2, -2, 0.275)),
    (0.886, (3, -2, 2.668), (2, -3, 5.932)),
    (0.735, (0, 2, 1.567), (2, 0, 6.263)),
];

/// The shift of every place in Ripple's pattern at Amount 100, row by row. Every tile needs it, so it is made once.
fn ripple_pattern(size: RippleSize) -> &'static [(f32, f32)] {
    use std::sync::OnceLock;
    static SMALL: OnceLock<Vec<(f32, f32)>> = OnceLock::new();
    static MEDIUM: OnceLock<Vec<(f32, f32)>> = OnceLock::new();
    static LARGE: OnceLock<Vec<(f32, f32)>> = OnceLock::new();
    let (pattern, waves): (_, &[RippleWave]) = match size {
        RippleSize::Small => (&SMALL, &RIPPLE_SMALL),
        RippleSize::Medium => (&MEDIUM, &RIPPLE_MEDIUM),
        RippleSize::Large => (&LARGE, &RIPPLE_LARGE),
    };
    // Whole waves fit the period, so the angle can be reduced before it is a float.
    let wave = |(n, m, phase): (i32, i32, f32), x: i32, y: i32| {
        ((n * x + m * y).rem_euclid(RIPPLE_PERIOD) as f32 / RIPPLE_PERIOD as f32 * std::f32::consts::TAU + phase).sin()
    };
    let shift = |x, y| waves.iter().fold((0.0, 0.0), |(dx, dy), &(height, across, down)| (dx + height * wave(across, x, y), dy + height * wave(down, x, y)));
    pattern.get_or_init(|| (0..RIPPLE_PERIOD).flat_map(|y| (0..RIPPLE_PERIOD).map(move |x| (x, y))).map(|(x, y)| shift(x, y)).collect())
}

/// Ripple shifts each pixel by a fixed sum of waves that starts at the top left of the bounds.
pub(crate) fn ripple(src: &Image, out: Rect, ctx: &Ctx, amount: f32, size: RippleSize) -> Vec<f32> {
    let pattern = ripple_pattern(size);
    let (k, b) = (amount / 100.0, ctx.bounds);
    remap(src, out, ctx, Edge::Repeat, |x, y| {
        let place = |at: f32, start: i32| (at.floor() as i32).saturating_sub(start).rem_euclid(RIPPLE_PERIOD);
        let (dx, dy) = pattern.get((place(y, b.y0) * RIPPLE_PERIOD + place(x, b.x0)) as usize).copied().unwrap_or_default();
        (x + k * dx, y + k * dy)
    })
}

pub(crate) fn polar(src: &Image, out: Rect, ctx: &Ctx, mode: PolarMode) -> Vec<f32> {
    let b = ctx.bounds;
    let (w, h) = (b.width().max(1) as f32, b.height().max(1) as f32);
    let (cx, cy) = (b.x0 as f32 + w / 2.0, b.y0 as f32 + h / 2.0);
    // Photoshop 27.11: the angle runs counter-clockwise from 12 o'clock, and points past the
    // source's edge repeat its edge pixels (the corners outside the circle are filled, not empty).
    // Photoshop evaluates the map at pixel corners and reads the source at the resulting index
    // (half a pixel from `remap`'s centres): within 2 levels on a whole test chart in both directions.
    remap(src, out, ctx, Edge::Repeat, |x, y| polar_map(x - 0.5, y - 0.5, mode, b, (w, h), (cx, cy)))
}

/// The polar side of the map is the ellipse inscribed in the bounds, a circle only when they are square (#31638): its
/// distances count in half the width across and half the height down.
fn polar_map(x: f32, y: f32, mode: PolarMode, b: Rect, (w, h): (f32, f32), (cx, cy): (f32, f32)) -> (f32, f32) {
    let (hx, hy) = (w / 2.0, h / 2.0);
    let (sx, sy) = match mode {
        PolarMode::RectangularToPolar => {
            // Output is polar: angle from 12 o'clock counter-clockwise → source x, radius → source y.
            let (dx, dy) = (x - cx, (y - cy) * (hx / hy));
            // The 12 o'clock seam itself reads the source's right edge (360°, not 0°).
            let theta = (-dx).atan2(-dy);
            let theta = if theta <= 0.0 { theta + std::f32::consts::TAU } else { theta };
            let r = (dx * dx + dy * dy).sqrt();
            (b.x0 as f32 + theta / std::f32::consts::TAU * w, b.y0 as f32 + r / hx * h)
        }
        PolarMode::PolarToRectangular => {
            // Photoshop's angle is one column ahead of its radius row (fitted exactly).
            let theta = (x + 1.0 - b.x0 as f32) / w * std::f32::consts::TAU;
            let r = (y - b.y0 as f32) / h;
            (cx - r * hx * theta.sin(), cy - r * hy * theta.cos())
        }
    };
    (sx + 0.5, sy + 0.5)
}

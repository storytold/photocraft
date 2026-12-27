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

/// A distort setting held to the filter's own range (the engine clamps its parameters there
/// too): stored or direct `FilterParams` bypass that clamp, and a NaN or infinite setting
/// reaches `Image::sample` as a NaN coordinate, NaNing the affected output (the ellipse interior
/// for Twirl/Pinch/Spherize, everywhere for Ripple and Wave amplitude). A NaN setting has no
/// direction, so it takes 0 held to the range — it moves nothing where the range includes 0,
/// as Displace's non-finite scale does in `distort2`, and floors to the minimum for Wave's
/// positive-only wavelength ranges, exactly as a finite 0 does; an infinity does have a direction,
/// so it clamps to the range's end as the engine's clamp would — deliberately unlike Displace,
/// which zeroes infinities too. Finite over-range values likewise clamp to the range.
fn bounded(v: f32, lo: f32, hi: f32) -> f32 {
    if v.is_nan() { 0.0_f32.clamp(lo, hi) } else { v.clamp(lo, hi) }
}

/// A Wave amplitude endpoint. Unlike the wavelength endpoints, 0 amplitude is a meaningful
/// identity/no-op, so preserve it (and map NaN and any negative endpoint, including −∞, to it)
/// instead of flooring it to the dialog minimum; every positive value is held to the endpoint's
/// positive range (1–998 for the minimum endpoint, 1–999 for the maximum), so a positive
/// sub-minimum or over-range/infinite endpoint clamps as the engine's clamp would.
fn bounded_wave_amplitude(v: f32, hi: f32) -> f32 {
    if v <= 0.0 || v.is_nan() { 0.0 } else { v.clamp(1.0, hi) }
}

pub(crate) fn twirl(src: &Image, out: Rect, ctx: &Ctx, angle: f32) -> Vec<f32> {
    let (cx, cy, hx, hy) = ellipse(ctx.bounds);
    let a = bounded(angle, -999.0, 999.0).to_radians();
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
    let (cx, cy, hx, hy) = ellipse(ctx.bounds);
    let a = bounded(amount, -100.0, 100.0) / 100.0;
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
    let (cx, cy, hx, hy) = ellipse(ctx.bounds);
    let a = bounded(amount, -100.0, 100.0) / 100.0;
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
    // Wavelength endpoints held to the engine/dialog ranges (1–998 / 2–999), with NaN flooring
    // to the minimum as a finite 0 does. Amplitude endpoints use their own helper: 0 (and NaN or
    // any negative endpoint, mapped to 0) is the identity/no-op and must not floor to the dialog
    // minimum, while positive endpoints clamp to 1–998 / 1–999.
    let wavelength = (bounded(w.wavelength.0, 1.0, 998.0), bounded(w.wavelength.1, 2.0, 999.0));
    let amplitude = (bounded_wave_amplitude(w.amplitude.0, 998.0), bounded_wave_amplitude(w.amplitude.1, 999.0));
    let lerp = |(a, b): (f32, f32), t: f32| a + (b - a).max(0.0) * t;
    let gens: Vec<(f32, f32, f32, f32)> = (0..n)
        .map(|i| {
            let r = |k: u32| hash01(i as i32, k as i32, 7, w.seed);
            (lerp(wavelength, r(1)).max(1.0), lerp(amplitude, r(2)), r(3) * std::f32::consts::TAU, r(4) * std::f32::consts::TAU)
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
    let len = match size {
        RippleSize::Small => 8.0,
        RippleSize::Medium => 16.0,
        RippleSize::Large => 32.0,
    };
    let amp = bounded(amount, -999.0, 999.0) / 100.0 * len / 8.0;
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

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_color::ColorMode;

    /// Stored or direct parameters bypass the engine's clamp: a NaN setting must move nothing
    /// where 0 is in range — including Wave amplitude, whose 0 is the identity/no-op even
    /// though the dialog range is positive, and to which a negative amplitude endpoint (even
    /// −∞) likewise maps — and floor to the dialog minimum for Wave wavelengths, exactly as a
    /// finite 0 does there. A positive infinite or over-range setting must land on the range's
    /// end, not turn the affected output NaN (a NaN sample coordinate makes its bilinear
    /// weights NaN).
    #[test]
    fn non_finite_and_over_range_settings_stay_finite() {
        let rect = Rect::new(0, 0, 16, 12);
        let mut data = Vec::new();
        for y in 0..12 {
            for x in 0..16 {
                data.extend_from_slice(&[x as f32 / 15.0, y as f32 / 11.0, 0.5, 1.0]);
            }
        }
        let src = Image { rect, ch: 4, data };
        let ctx = Ctx { bounds: rect, mode: ColorMode::Rgb, alpha: true };
        let run_wave = |wavelength: (f32, f32), amplitude: (f32, f32)| {
            wave(&src, rect, &ctx, WaveSpec { generators: 3, wavelength, amplitude, wave_type: WaveType::Sine, undefined: UndefinedAreas::Repeat, seed: 9 })
        };
        // Wave amplitude 0 is the identity, and NaN or negative amplitude (even −∞) maps to
        // that same identity rather than flooring to the dialog minimum.
        assert_eq!(run_wave((10.0, 20.0), (0.0, 0.0)).as_slice(), src.data.as_slice());
        assert_eq!(run_wave((10.0, 20.0), (f32::NAN, f32::NAN)).as_slice(), src.data.as_slice());
        assert_eq!(run_wave((10.0, 20.0), (-5.0, -1.0)).as_slice(), src.data.as_slice());
        assert_eq!(run_wave((10.0, 20.0), (f32::NEG_INFINITY, f32::NEG_INFINITY)).as_slice(), src.data.as_slice());
        let cases: Vec<(Vec<f32>, Vec<f32>)> = vec![
            (twirl(&src, rect, &ctx, f32::NAN), twirl(&src, rect, &ctx, 0.0)),
            (twirl(&src, rect, &ctx, f32::MAX), twirl(&src, rect, &ctx, 999.0)),
            (twirl(&src, rect, &ctx, f32::NEG_INFINITY), twirl(&src, rect, &ctx, -999.0)),
            (pinch(&src, rect, &ctx, f32::NAN), pinch(&src, rect, &ctx, 0.0)),
            (spherize(&src, rect, &ctx, f32::NAN, SpherizeMode::Normal), spherize(&src, rect, &ctx, 0.0, SpherizeMode::Normal)),
            (ripple(&src, rect, &ctx, f32::NAN, RippleSize::Medium), ripple(&src, rect, &ctx, 0.0, RippleSize::Medium)),
            (ripple(&src, rect, &ctx, f32::INFINITY, RippleSize::Large), ripple(&src, rect, &ctx, 999.0, RippleSize::Large)),
            (run_wave((10.0, 20.0), (f32::NAN, f32::NAN)), run_wave((10.0, 20.0), (0.0, 0.0))),
            (run_wave((10.0, 20.0), (f32::NAN, 5.0)), run_wave((10.0, 20.0), (0.0, 5.0))),
            (run_wave((10.0, 20.0), (0.5, 0.5)), run_wave((10.0, 20.0), (1.0, 1.0))),
            (run_wave((10.0, 20.0), (2000.0, 2000.0)), run_wave((10.0, 20.0), (998.0, 999.0))),
            (run_wave((f32::NAN, f32::NAN), (5.0, 5.0)), run_wave((1.0, 2.0), (5.0, 5.0))),
            (run_wave((f32::INFINITY, f32::INFINITY), (5.0, 5.0)), run_wave((998.0, 999.0), (5.0, 5.0))),
            (run_wave((10.0, 20.0), (0.0, f32::INFINITY)), run_wave((10.0, 20.0), (0.0, 999.0))),
            (run_wave((10.0, 20.0), (-5.0, -1.0)), run_wave((10.0, 20.0), (0.0, 0.0))),
            (run_wave((10.0, 20.0), (f32::NEG_INFINITY, 5.0)), run_wave((10.0, 20.0), (0.0, 5.0))),
        ];
        for (got, expected) in cases {
            assert!(got.iter().all(|v| v.is_finite()));
            assert_eq!(got, expected);
        }
    }
}

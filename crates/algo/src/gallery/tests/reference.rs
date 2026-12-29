//! Iris Blur and Tilt-Shift worked out the direct way, to compare with: every disc is added up pixel by pixel.
use super::*;

/// The average of `src`'s premultiplied pixels under the disc of this radius around `(x, y)`.
fn disc(src: &Image, alpha: bool, x: i32, y: i32, radius: f32) -> Vec<f64> {
    let n = src.ch;
    let reach = radius.ceil() as i32 + 1;
    let around = Rect::new(x - reach, y - reach, x + reach + 1, y + reach + 1).intersect(&src.rect);
    let (mut sum, mut weights) = (vec![0.0f64; n], 0.0f64);
    for (px, py) in (around.y0..around.y1).flat_map(|py| (around.x0..around.x1).map(move |px| (px, py))) {
        let weight = if radius <= 0.6 {
            f32::from(u8::from((px, py) == (x, y)))
        } else {
            ((radius + 0.4 - ((px - x) as f32).hypot((py - y) as f32)) / 1.9).clamp(0.0, 1.0)
        };
        if weight > 0.0 {
            let opacity = if alpha { src.get(px, py, n - 1) } else { 1.0 };
            for (c, sum) in sum.iter_mut().enumerate() {
                let value = src.get(px, py, c) * if c + 1 < n || !alpha { opacity } else { 1.0 };
                *sum += f64::from(weight) * f64::from(value);
            }
            weights += f64::from(weight);
        }
    }
    sum.iter().map(|v| v / weights).collect()
}

/// Every pixel between its two nearest levels: 0 and `most` halved up to five times.
fn varying(src: &Image, out: Rect, ctx: &Ctx, most: f32, amount: impl Fn(f32, f32) -> f32) -> Vec<f32> {
    let levels: Vec<f32> = std::iter::once(0.0).chain((0..6).rev().map(|k| most / f32::from(1u8 << k))).collect();
    if most <= 0.6 {
        return src.crop(out);
    }
    let mut result = Vec::new();
    for (x, y) in (out.y0..out.y1).flat_map(|y| (out.x0..out.x1).map(move |x| (x, y))) {
        let amount = amount(x as f32 + 0.5, y as f32 + 0.5);
        let amount = if amount.is_nan() { 0.0 } else { amount.clamp(0.0, most) };
        let upper = levels.iter().position(|&level| amount <= level).unwrap_or(6);
        let (low, high) = (levels[upper.max(1) - 1], levels[upper]);
        let share = if high > low { (amount - low) / (high - low) } else { 0.0 };
        let (a, b) = (disc(src, ctx.alpha, x, y, low), disc(src, ctx.alpha, x, y, high));
        let mut pixel: Vec<f32> = a.iter().zip(&b).map(|(a, b)| (a + (b - a) * f64::from(share)) as f32).collect();
        unpremul_px(&mut pixel, ctx.alpha);
        result.extend(pixel);
    }
    result
}

pub(in crate::gallery) fn iris(src: &Image, out: Rect, ctx: &Ctx, pins: &[IrisPin]) -> Vec<f32> {
    let most = pins.iter().map(|p| p.blur.clamp(0.0, 500.0)).fold(0.0, f32::max);
    varying(src, out, ctx, most, |x, y| {
        let amount = |p: &IrisPin| {
            let exponent = 2.0 + p.roundness.clamp(0.0, 100.0) / 100.0 * 6.0;
            let (e, _, _) = pin_distance(x, y, ctx.bounds, p.x, p.y, p.radius_x, p.radius_y, p.angle, exponent);
            p.blur.clamp(0.0, 500.0) * smoothstep(p.feather.clamp(0.0, 0.999), 1.0, e)
        };
        pins.iter().map(amount).fold(f32::MAX, f32::min)
    })
}

#[allow(clippy::too_many_arguments)]
pub(in crate::gallery) fn tilt_shift(src: &Image, out: Rect, ctx: &Ctx, blur: f32, centre: (f32, f32), angle: f32, focus: f32, transition: f32) -> Vec<f32> {
    let (b, most) = (ctx.bounds, blur.clamp(0.0, 500.0));
    let (cx, cy) = (b.x0 as f32 + centre.0 * b.width() as f32, b.y0 as f32 + centre.1 * b.height() as f32);
    let (sin, cos) = angle.to_radians().sin_cos();
    let (start, end) = (focus.max(0.0), focus.max(0.0) + transition.max(1e-3));
    let most = if most.is_nan() { 0.0 } else { most };
    varying(src, out, ctx, most, |x, y| most * smoothstep(start, end, ((x - cx) * sin + (y - cy) * cos).abs() / short_side(b)))
}

/// Both give the same samples but for rounding.
#[track_caller]
pub(in crate::gallery) fn same(got: &[f32], want: &[f32], what: &dyn std::fmt::Debug) {
    assert_eq!(got.len(), want.len(), "{what:?}");
    for (i, (got, want)) in got.iter().zip(want).enumerate() {
        assert!((got - want).abs() < 2e-4 || (got.is_nan() && want.is_nan()), "{what:?}, sample {i}: {got}, not {want}");
    }
}

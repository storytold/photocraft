//! #18235: a binary sampled tip drawn at half its size takes the reference application's
//! half-size shape (`[0.75, 1, 1, 1, 1]` for a solid 10 px tip) instead of a crisp 2 × 2 box mip.

use photocraft_geom::Point;

use super::*;
use crate::tile::GrayTile;
use crate::{StrokePoint, render_stroke};

fn brush(w: u32, h: u32, size: f32, value: f32) -> BrushSettings {
    BrushSettings { size, spacing: 0.1, tip: TipShape::Sampled(GrayTile::from_fn(w, h, |_, _| value)).into(), ..BrushSettings::default() }
}

fn paint(b: &BrushSettings, x: f64, y: f64, format: PixelFormat) -> Surface {
    let mut target = Surface::with_default(format, &[1.0, 1.0, 1.0, 1.0]);
    render_stroke(&mut target, b, &[StrokePoint::new(x, y, 1.0)], None, false, 1.0);
    target
}

/// Row 30, columns 25..35, in levels of 255 (black ink on white).
fn row_levels(s: &Surface) -> Vec<f32> {
    (25..=35).map(|x| s.rgba(x, 30)[0] * 255.0).collect()
}

fn within_one_level(actual: &[f32], expected: &[f32], what: &str) {
    for (i, (a, e)) in actual.iter().zip(expected).enumerate() {
        assert!((a - e).abs() <= 1.0 + 1e-3, "{what}: column {} is {a}, the reference has {e} (row {actual:?})", 25 + i);
    }
}

#[test]
fn a_solid_ten_pixel_tip_at_size_five_matches_the_measured_rows() {
    // Measured in the reference application: 16-bit white document, one dab at y 30.5.
    let measured: [(f64, [f32; 11]); 5] = [
        (30.0, [255.0, 255.0, 63.75, 0.0, 0.0, 0.0, 0.0, 255.0, 255.0, 255.0, 255.0]),
        (30.25, [255.0, 255.0, 111.0, 15.75, 0.0, 0.0, 0.0, 192.0, 255.0, 255.0, 255.0]),
        (30.5, [255.0, 255.0, 159.0, 31.75, 0.0, 0.0, 0.0, 128.0, 255.0, 255.0, 255.0]),
        (30.75, [255.0, 255.0, 207.0, 47.75, 0.0, 0.0, 0.0, 64.0, 255.0, 255.0, 255.0]),
        (30.1, [255.0, 255.0, 82.51, 6.26, 0.0, 0.0, 0.0, 230.0, 255.0, 255.0, 255.0]),
    ];
    let b = brush(10, 10, 5.0, 1.0);
    // 8-bit gives the same values rounded.
    for format in [PixelFormat::RGBA16, PixelFormat::RGBA8] {
        for (x, expected) in measured {
            within_one_level(&row_levels(&paint(&b, x, 30.5, format)), &expected, &format!("{format:?} x {x}"));
        }
    }
}

#[test]
fn the_shape_shifts_by_the_fraction_without_losing_its_left_edge() {
    // The measured model: column 27 = 0.75 (1 − f), column 28 = 1 − 0.25 f, column 32 = f for x = 30 + f.
    // Near a whole pixel the left edge falls in the dab rectangle's margin; it must still paint.
    let b = brush(10, 10, 5.0, 1.0);
    for f in [0.05, 0.9, 0.95] {
        let s = paint(&b, 30.0 + f, 30.5, PixelFormat::RGBA16);
        let ink = |x: i32| 1.0 - s.rgba(x, 30)[0];
        let f = f as f32;
        for (x, expected) in [(26, 0.0), (27, 0.75 * (1.0 - f)), (28, 1.0 - 0.25 * f), (31, 1.0), (32, f), (33, 0.0)] {
            assert!((ink(x) - expected).abs() <= 1.0 / 255.0, "x 30+{f}: column {x} is {}, expected {expected}", ink(x));
        }
    }
}

fn bits(ctx: &BrushContext, d: &Dab) -> (Vec<u32>, Rect) {
    let mut out = Vec::new();
    ctx.rasterize(d, false, Rect::new(0, 0, 70, 70), &mut out);
    (out.iter().map(|v| v.to_bits()).collect(), ctx.dab_rect(d, false))
}

#[test]
fn defined_enlarged_other_reduced_sizes_and_grey_tips_keep_their_sampling() {
    // The pre-change mapping without the measured paths: a formatless context.
    for (w, value, size) in [(10, 1.0, 4.0), (10, 1.0, 6.0), (10, 1.0, 3.0), (12, 1.0, 5.0), (10, 0.5, 5.0)] {
        let b = brush(w, w, size, value);
        let d = Dab::round(Point::new(30.25, 30.5), size / 2.0, 1.0);
        let old = BrushContext::new(&b);
        for format in [PixelFormat::RGBA8, PixelFormat::RGBA16] {
            assert_eq!(bits(&old.clone().for_format(Some(format)), &d), bits(&old, &d), "{w} px tip ({value}) at {size} px, {format:?}");
        }
    }
    // Defined size and enlarged: the hotspot item's mapping, untouched by the half-size filter.
    let s = paint(&brush(10, 10, 10.0, 1.0), 30.5, 30.5, PixelFormat::RGBA16);
    for x in 23..37 {
        assert_eq!(1.0 - s.rgba(x, 30)[0], if (25..35).contains(&x) { 1.0 } else { 0.0 }, "{x}");
    }
}

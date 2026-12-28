//! #18235, #19087: a binary sampled tip drawn below its defined size takes the reference
//! application's shape (at half size `[0.75, 1, 1, 1, 1]` for a solid 10 px tip) and hot spot
//! instead of a centred 2 × 2 box mip.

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

/// Ink on row 30 (of 0..1) from column 30 + `from`, one dab at `(x, 30.5)` on 16-bit white.
fn assert_row(w: u32, h: u32, size: f32, x: f64, from: i32, expected: &[f32]) {
    // The reference stores a tip with small errors of its own (up to 0.02 on a solid one).
    const TOLERANCE: f32 = 0.02;
    let s = paint(&brush(w, h, size, 1.0), x, 30.5, PixelFormat::RGBA16);
    let ink = |i: i32| 1.0 - s.rgba(30 + i, 30)[0];
    for (i, e) in (from..).zip(expected) {
        assert!((ink(i) - e).abs() <= TOLERANCE, "{w}x{h}@{size}, x {x}: column 30{i:+} is {}, the reference has {e}", ink(i));
    }
    let end = from + expected.len() as i32;
    assert_eq!((ink(from - 1), ink(end)), (0.0, 0.0), "{w}x{h}@{size}, x {x}: nothing outside {from}..{end}");
}

#[test]
fn solid_tips_at_other_reduced_sizes_match_the_measured_rows() {
    // Measured in the reference application (#19087), 16-bit, dab at y 30.5.
    assert_row(10, 10, 9.0, 30.5, -5, &[0.463, 0.964, 0.992, 1.0, 1.0, 1.0, 1.0, 1.0, 0.967, 0.501]);
    assert_row(10, 10, 8.0, 30.5, -4, &[0.9, 0.963, 1.0, 1.0, 1.0, 1.0, 1.0, 0.849]);
    assert_row(10, 10, 8.0, 30.0, -5, &[0.433, 0.931, 0.994, 1.0, 1.0, 1.0, 1.0, 0.975, 0.498]);
    assert_row(10, 10, 7.0, 30.25, -4, &[0.628, 0.931, 1.0, 1.0, 1.0, 1.0, 0.936, 0.249]);
    assert_row(10, 10, 6.0, 30.75, -3, &[0.592, 0.925, 1.0, 1.0, 1.0, 1.0, 0.249]);
    // Two blurred levels blended.
    assert_row(10, 10, 4.0, 30.5, -2, &[0.7, 0.933, 0.961, 0.909, 0.149]);
    assert_row(20, 20, 7.0, 30.5, -4, &[0.327, 0.827, 1.0, 1.0, 1.0, 1.0, 1.0, 0.596, 0.096]);
    assert_row(20, 20, 5.0, 30.0, -3, &[0.625, 1.0, 1.0, 1.0, 1.0, 0.25]);
    // The size counts in whole pixels, halves up.
    assert_row(10, 10, 7.5, 30.5, -4, &[0.9, 0.963, 1.0, 1.0, 1.0, 1.0, 1.0, 0.849]);
    // An odd tip is symmetric around its middle pixel.
    assert_row(9, 9, 6.0, 30.5, -3, &[0.544, 0.917, 1.0, 1.0, 1.0, 0.916, 0.541]);
}

#[test]
fn a_reduced_even_tip_is_heavier_up_and_left_of_the_dab_position_like_the_defined_size() {
    // The hot spot is the centre of source pixel 5 of 10, so more than half of the tip lies before it.
    for size in [9.0, 7.0, 5.0, 4.0, 3.0] {
        let s = paint(&brush(10, 10, size, 1.0), 30.5, 30.5, PixelFormat::RGBA16);
        let ink = |x: i32, y: i32| 1.0 - s.rgba(x, y)[0];
        let (left, right): (f32, f32) = ((20..30).map(|x| ink(x, 30)).sum(), (31..41).map(|x| ink(x, 30)).sum());
        let (above, below): (f32, f32) = ((20..30).map(|y| ink(30, y)).sum(), (31..41).map(|y| ink(30, y)).sum());
        assert!(left > right && above > below, "size {size}: {left} {right}, {above} {below}");
    }
}

fn raster(ctx: &BrushContext, d: &Dab, rect: Rect) -> Vec<f32> {
    let mut out = Vec::new();
    ctx.rasterize(d, false, rect, &mut out);
    out
}

#[test]
fn the_dab_rectangle_holds_every_painted_pixel_of_a_reduced_tip() {
    let wide = Rect::new(0, 0, 70, 70);
    for (w, h) in [(10, 10), (9, 9), (20, 9), (9, 20), (33, 33), (40, 40), (1, 20), (3, 1)] {
        for size in [0.7, 1.0, 2.5, 4.0, 7.0, 13.0, 19.0, 32.5] {
            let ctx = BrushContext::new(&brush(w, h, size, 1.0)).for_format(Some(PixelFormat::RGBA16));
            for (x, y) in [(30.0, 30.5), (30.3, 30.6), (30.75, 30.0)] {
                let d = Dab::round(Point::new(x, y), size / 2.0, 1.0);
                let r = ctx.dab_rect(&d, false);
                let all = raster(&ctx, &d, wide);
                assert!(all.iter().any(|v| *v > 0.0) && all.iter().all(|v| (0.0..=1.0).contains(v)), "{w}x{h}@{size} paints");
                for (i, v) in all.iter().enumerate() {
                    let (px, py) = ((i % 70) as i32, (i / 70) as i32);
                    assert!(*v == 0.0 || (r.x0..r.x1).contains(&px) && (r.y0..r.y1).contains(&py), "{w}x{h}@{size}: {px},{py} outside {r:?}");
                }
            }
        }
    }
}

#[test]
fn far_and_non_finite_reduced_dabs_paint_nothing_without_a_panic() {
    let ctx = BrushContext::new(&brush(10, 10, 5.0, 1.0)).for_format(Some(PixelFormat::RGBA8));
    for c in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300, -1e300] {
        let d = Dab::round(Point::new(c, 30.0), 2.5, 1.0);
        let _ = ctx.dab_rect(&d, false);
        assert!(raster(&ctx, &d, Rect::new(0, 0, 40, 40)).iter().all(|v| *v == 0.0), "{c}");
    }
}

#[test]
fn reduced_grey_tips_and_float_documents_keep_their_sampling() {
    // The pre-change mapping without the measured paths: a formatless context.
    let wide = Rect::new(0, 0, 70, 70);
    for (value, size, format) in [(0.5, 5.0, PixelFormat::RGBA8), (0.5, 7.0, PixelFormat::RGBA16), (1.0, 7.0, PixelFormat::RGBA32F)] {
        let b = brush(10, 10, size, value);
        let d = Dab::round(Point::new(30.25, 30.5), size / 2.0, 1.0);
        let old = BrushContext::new(&b);
        let new = old.clone().for_format(Some(format));
        assert_eq!(raster(&new, &d, wide), raster(&old, &d, wide), "{value} at {size} px, {format:?}");
        assert_eq!(new.dab_rect(&d, false), old.dab_rect(&d, false));
    }
}

#[test]
fn a_one_pixel_tip_has_no_reduced_levels_and_reports_the_size_as_set() {
    let shown = |side| {
        let tip = TipShape::Sampled(crate::tile::GrayTile::from_fn(side, side, |_, _| 1.0)).into();
        crate::outline::sampled_cursor_size(&BrushSettings { size: 0.75, tip, ..Default::default() }, Some(PixelFormat::RGBA8))
    };
    assert_eq!(shown(1), 0.75);
    assert_eq!(shown(2), 1.0);
}

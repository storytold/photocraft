//! #31797: Ripple shifts the pixels in the measured pattern.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, RippleSize, apply_tiled};

const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 256, y1: 256 };
const SIZES: [RippleSize; 3] = [RippleSize::Small, RippleSize::Medium, RippleSize::Large];

/// The measured shifts at Amount 100 for Small, Medium and Large.
type Row = ((i32, i32), [(f32, f32); 3]);
const MEASURED: [Row; 10] = [
    ((32, 32), [(-0.42, -0.3), (0.2, 0.34), (0.84, -0.92)]),
    ((64, 64), [(-0.26, -0.19), (-0.36, -0.6), (-1.16, 0.64)]),
    ((100, 100), [(-0.85, -1.4), (-0.47, -1.06), (3.31, 1.42)]),
    ((128, 128), [(-0.16, 0.36), (0.8, 0.13), (0.05, 0.59)]),
    ((128, 64), [(0.19, 0.89), (-0.05, -0.4), (4.18, 3.72)]),
    ((64, 128), [(1.01, 0.81), (-0.37, 1.39), (-3.04, 1.11)]),
    ((200, 40), [(0.89, -0.11), (0.74, 0.54), (-0.87, -0.07)]),
    ((40, 200), [(0.23, 0.67), (0.2, -0.38), (-2.65, -4.61)]),
    ((180, 180), [(-0.51, -0.23), (-0.45, 1.53), (-2.8, 0.54)]),
    ((17, 151), [(0.83, 0.27), (-0.73, -0.87), (-0.49, 1.26)]),
];

/// The pixel at each place of the canvas after Ripple within `bounds`, on a layer that stores where each pixel was.
fn rippled(bounds: Rect, amount: f32, size: RippleSize) -> Surface {
    let mut surface = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    for (x, y) in (0..256).flat_map(|y| (0..256).map(move |x| (x, y))) {
        surface.write_pixel(x, y, &[x as f32 / 256.0, y as f32 / 256.0, 0.0, 1.0]);
    }
    apply_tiled(&surface, &FilterParams::Ripple { amount, size }, bounds, bounds, None, 256, Some(CANVAS))
}

/// How far from `(x, y)` its colour was taken.
fn shift(surface: &Surface, x: i32, y: i32) -> (f32, f32) {
    let px = surface.pixel(x, y);
    (px[0] * 256.0 - x as f32, px[1] * 256.0 - y as f32)
}

#[test]
fn the_shifts_match_the_measured_ones_and_grow_with_the_amount() {
    for (i, size) in SIZES.into_iter().enumerate() {
        for (amount, k) in [(100.0, 1.0), (-100.0, -1.0), (50.0, 0.5), (999.0, 9.99), (0.0, 0.0)] {
            let out = rippled(CANVAS, amount, size);
            for ((x, y), shifts) in MEASURED {
                let ((dx, dy), (want_x, want_y)) = (shift(&out, x, y), shifts[i]);
                // The table is rounded to 0.01 px, which counts ten times at Amount 999.
                let close = |got: f32, want: f32| (got - k * want).abs() <= 0.03 * k.abs().max(1.0);
                assert!(close(dx, want_x) && close(dy, want_y), "{size:?}, amount {amount}, ({x}, {y}): {dx} {dy}, not {k} * {want_x} {want_y}");
            }
        }
    }
}

#[test]
fn the_pattern_starts_at_the_corner_of_the_bounds() {
    let bounds = Rect::new(40, 30, 200, 180);
    for size in SIZES {
        let (whole, part) = (rippled(CANVAS, 100.0, size), rippled(bounds, 100.0, size));
        for (x, y) in [(20, 25), (64, 64), (99, 40), (120, 120)] {
            let ((a, b), (c, d)) = (shift(&whole, x, y), shift(&part, x + 40, y + 30));
            assert!((a - c).abs() < 0.01 && (b - d).abs() < 0.01, "{size:?}, ({x}, {y}): {a} {b} and {c} {d}");
        }
    }
}

#[test]
fn a_place_outside_the_bounds_takes_the_edge_pixel() {
    let bounds = Rect::new(40, 30, 200, 180);
    // The pattern repeats every 99 px. From 99 to 197 no shift at Amount 100 reaches the edge of the canvas.
    let free = rippled(CANVAS, 100.0, RippleSize::Large);
    for amount in [999.0, -999.0] {
        let out = rippled(bounds, amount, RippleSize::Large);
        let mut past = 0;
        for (x, y) in (30..180).flat_map(|y| (40..200).map(move |x| (x, y))) {
            let (dx, dy) = shift(&free, (x - 40) % 99 + 99, (y - 30) % 99 + 99);
            let from = (x as f32 + dx * amount / 100.0, y as f32 + dy * amount / 100.0);
            let edge = (from.0.clamp(40.0, 199.0), from.1.clamp(30.0, 179.0));
            let (dx, dy) = shift(&out, x, y);
            let got = (x as f32 + dx, y as f32 + dy);
            assert!((got.0 - edge.0).abs() < 0.05 && (got.1 - edge.1).abs() < 0.05, "({x}, {y}) comes from {got:?}, not {edge:?}");
            past += usize::from(from != edge);
        }
        assert!(past > 1000, "{past} pixels look past the edge");
    }
}

/// #31797: a red square on a transparent layer spreads as far as measured at Amount 999, Large.
#[test]
fn the_transparency_moves_with_the_colour() {
    let mut surface = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    surface.fill_rect(Rect::new(60, 108, 100, 148), &[1.0, 0.0, 0.0, 1.0]);
    let out = apply_tiled(&surface, &FilterParams::Ripple { amount: 999.0, size: RippleSize::Large }, CANVAS, CANVAS, None, 256, Some(CANVAS));
    let visible: Vec<(i32, i32)> = (0..256).flat_map(|y| (0..256).map(move |x| (x, y))).filter(|&(x, y)| out.pixel(x, y)[3] > 0.0).collect();
    assert!(visible.iter().all(|&(x, y)| out.pixel(x, y)[0] > 0.99), "the colour goes with the opacity");
    let (columns, rows) = (visible.iter().map(|p| p.0), visible.iter().map(|p| p.1));
    let seen = [columns.clone().min(), rows.clone().min(), columns.max(), rows.max()].map(|v| v.expect("something is visible"));
    for (got, want) in seen.into_iter().zip([22, 65, 162, 204]) {
        assert!((got - want).abs() <= 2, "{seen:?}, not 22, 65, 162, 204");
    }
}

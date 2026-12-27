//! #31926: a Shear curve with three or more points bends as the reference application's does.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, UndefinedAreas, apply_tiled};

const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 256, y1: 256 };

/// How far the curve through grid points `(h, v)` moves each row of a 256 px image, in pixels to the right.
fn shifts(grid: &[(f32, f32)]) -> impl Fn(i32) -> f32 {
    let mut surface = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    for x in 0..256 {
        surface.fill_rect(Rect::new(x, 0, x + 1, 256), &[x as f32 / 256.0, 0.0, 0.0, 1.0]);
    }
    let points = grid.iter().map(|(h, v)| [(v - 1.0) / 127.0, h / 64.0]).collect();
    let out = apply_tiled(&surface, &FilterParams::Shear { points, undefined: UndefinedAreas::Repeat }, CANVAS, CANVAS, None, 256, Some(CANVAS));
    move |y| 128.0 - out.pixel(128, y)[0] * 256.0
}

/// The points of a curve and the measured rows 32, 64, 96, 128, 160, 192 and 224.
type Measured = (&'static [(f32, f32)], [f32; 7]);

#[test]
fn the_measured_curves_move_the_rows_as_measured() {
    let measured: [Measured; 4] = [
        (&[(0.0, 1.0), (32.0, 34.0), (-32.0, 98.0), (0.0, 128.0)], [43.3, 64.0, 45.5, 1.9, -42.8, -64.1, -44.1]),
        (&[(0.0, 1.0), (32.0, 64.0), (0.0, 128.0)], [23.6, 44.2, 58.7, 64.0, 58.3, 43.5, 22.9]),
        (&[(0.0, 1.0), (32.0, 32.0), (0.0, 128.0)], [36.5, 64.7, 78.4, 78.6, 68.1, 49.6, 25.7]),
        (&[(32.0, 1.0), (0.0, 64.0), (32.0, 128.0)], [40.4, 19.8, 5.3, 0.0, 5.8, 20.5, 41.1]),
    ];
    for (grid, rows) in measured {
        let shift = shifts(grid);
        for (y, want) in (1..8).map(|k| k * 32).zip(rows) {
            assert!((shift(y) - want).abs() < 1.0, "{grid:?}, row {y}: {}, not {want}", shift(y));
        }
    }
}

#[test]
fn two_points_give_a_straight_line_from_the_first_row_to_the_last() {
    let shift = shifts(&[(-16.0, 1.0), (32.0, 128.0)]);
    for y in [0, 1, 60, 128, 254, 255] {
        let want = -32.0 + 96.0 * y as f32 / 255.0;
        assert!((shift(y) - want).abs() < 0.01, "row {y}: {}, not {want}", shift(y));
    }
}

#[test]
fn points_at_one_height_or_next_to_each_other_give_finite_numbers() {
    for grid in [
        &[(0.0, 1.0), (10.0, 64.0), (-20.0, 64.0), (0.0, 128.0)][..],
        &[(0.0, 1.0), (10.0, 64.0), (-20.0, 64.0002), (30.0, 64.0004), (0.0, 128.0)],
        &[(5.0, 40.0), (6.0, 40.0), (7.0, 40.0)],
        &[(9.0, 64.0)],
        &[],
    ] {
        let shift = shifts(grid);
        assert!((0..256).all(|y| shift(y).is_finite()), "{grid:?}");
    }
}

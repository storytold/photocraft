//! #32042: Spherize bends as measured up to the edge and leaves the outermost pixels and the centre in place.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, SpherizeMode, apply_tiled};

/// Where the pixel `(x, y)` of a canvas reads from after Spherize within `bounds`.
fn source(canvas: (i32, i32), bounds: Rect, amount: f32, mode: SpherizeMode) -> impl Fn(i32, i32) -> (f32, f32) {
    let canvas = Rect::new(0, 0, canvas.0, canvas.1);
    let mut surface = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    for (x, y) in (canvas.y0..canvas.y1).flat_map(|y| (canvas.x0..canvas.x1).map(move |x| (x, y))) {
        surface.write_pixel(x, y, &[x as f32 / 512.0, y as f32 / 512.0, 0.0, 1.0]);
    }
    let out = apply_tiled(&surface, &FilterParams::Spherize { amount, mode }, bounds, bounds, None, 256, Some(canvas));
    move |x, y| {
        let px = out.pixel(x, y);
        (px[0] * 512.0, px[1] * 512.0)
    }
}

const SQUARE: Rect = Rect { x0: 0, y0: 0, x1: 256, y1: 256 };

fn near(got: f32, want: f32) -> bool {
    (got - want).abs() < 0.03
}

#[test]
fn the_row_and_the_column_through_the_centre_match_the_measured_table() {
    let places = [0, 4, 8, 16, 32, 48, 64, 80, 96, 112, 120, 128];
    for (amount, row) in [
        (10.0, [0.0, 5.46, 10.00, 18.47, 34.67, 50.49, 66.12, 81.67, 97.14, 112.58, 120.28, 128.0]),
        (50.0, [0.0, 11.31, 17.98, 28.34, 45.35, 60.45, 74.65, 88.33, 101.70, 114.89, 121.45, 128.0]),
        (100.0, [0.0, 18.61, 27.97, 40.69, 58.71, 72.90, 85.30, 96.66, 107.41, 117.78, 122.90, 128.0]),
        (-50.0, [0.0, 2.54, 4.74, 9.59, 21.11, 34.93, 50.82, 68.47, 87.52, 107.52, 117.73, 128.0]),
        (-100.0, [0.0, 1.09, 1.47, 3.18, 10.22, 21.86, 37.64, 56.96, 79.04, 103.03, 115.46, 128.0]),
    ] {
        let normal = source((256, 256), SQUARE, amount, SpherizeMode::Normal);
        let across = source((256, 256), SQUARE, amount, SpherizeMode::HorizontalOnly);
        let down = source((256, 256), SQUARE, amount, SpherizeMode::VerticalOnly);
        for (at, want) in places.into_iter().zip(row) {
            assert!(near(normal(at, 128).0, want) && near(normal(128, at).1, want), "amount {amount}, {at}: {:?}", normal(at, 128));
            // One direction only bends every row or column alike and leaves the other coordinate.
            let ((x, y), (u, v)) = (across(at, 30), down(30, at));
            assert!(near(x, want) && near(y, 30.0) && near(v, want) && near(u, 30.0), "amount {amount}, {at}: {x} {y} {u} {v}");
        }
    }
}

#[test]
fn the_diagonal_matches_the_measured_table() {
    for (amount, row) in [(100.0, [32.0, 49.98, 82.65, 107.17, 117.76]), (-100.0, [32.0, 38.10, 47.18, 80.31, 103.19])] {
        let at = source((256, 256), SQUARE, amount, SpherizeMode::Normal);
        for (t, want) in [32, 40, 64, 96, 112].into_iter().zip(row) {
            let (x, y) = at(t, t);
            assert!((x - want).abs() < 0.4 && near(x, y), "amount {amount}, {t}: {x} {y}, not {want}");
        }
    }
}

#[test]
fn the_ends_and_the_centre_stay_in_every_shape_of_bounds() {
    let odd = [Rect::new(0, 0, 255, 255), Rect::new(40, 10, 141, 200)];
    let even = [SQUARE, Rect::new(0, 0, 512, 256), Rect::new(0, 0, 256, 512), Rect::new(64, 64, 192, 192), Rect::new(40, 10, 140, 200)];
    for bounds in even.into_iter().chain(odd) {
        let (cx, cy) = (bounds.x0 + bounds.width() as i32 / 2, bounds.y0 + bounds.height() as i32 / 2);
        for amount in [100.0, -100.0, 30.0] {
            for mode in [SpherizeMode::Normal, SpherizeMode::HorizontalOnly, SpherizeMode::VerticalOnly] {
                // Bounds at the corner end with the canvas; a selection has some of it on every side.
                let around = bounds.x0.min(8);
                let at = source((bounds.x1 + around, bounds.y1 + around), bounds, amount, mode);
                for (x, y) in [(bounds.x0, cy), (bounds.x1 - 1, cy), (cx, bounds.y0), (cx, bounds.y1 - 1), (cx, cy), (bounds.x0, bounds.y0)] {
                    let (u, v) = at(x, y);
                    assert!(near(u, x as f32) && near(v, y as f32), "{bounds:?}, {mode:?}, amount {amount}, ({x}, {y}) reads ({u}, {v})");
                }
            }
        }
    }
}

#[test]
fn amount_0_changes_nothing() {
    let area = Rect::new(0, 0, 80, 40);
    let mut surface = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    for (x, y) in (area.y0..area.y1).flat_map(|y| (area.x0..area.x1).map(move |x| (x, y))) {
        surface.write_pixel(x, y, &[f32::from(u8::from((x + y) % 2 == 0)), x as f32, 0.3, 1.0]);
    }
    for mode in [SpherizeMode::Normal, SpherizeMode::HorizontalOnly, SpherizeMode::VerticalOnly] {
        let out = apply_tiled(&surface, &FilterParams::Spherize { amount: 0.0, mode }, area, area, None, 256, Some(area));
        assert!(out.read_region(area) == surface.read_region(area), "{mode:?}");
    }
}

#[test]
fn wide_images_and_selections_match_the_measured_points() {
    let wide = source((512, 256), Rect::new(0, 0, 512, 256), 100.0, SpherizeMode::Normal);
    assert!(near(wide(256, 64).1, 85.32) && near(wide(256, 8).1, 28.47), "{:?} {:?}", wide(256, 64), wide(256, 8));
    assert!(wide(256, 1).1 > 2.0 && wide(256, 1).1 < wide(256, 4).1, "only the first row stays: {:?}", wide(256, 1));
    let selected = source((256, 256), Rect::new(64, 64, 192, 192), 100.0, SpherizeMode::Normal);
    assert!(near(selected(96, 128).0, 106.63) && near(selected(80, 128).0, 93.25), "{:?} {:?}", selected(96, 128), selected(80, 128));
}

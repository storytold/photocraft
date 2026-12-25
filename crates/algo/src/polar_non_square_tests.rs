//! #31638: Polar Coordinates bends an image or a selection into the ellipse inscribed in its bounds, not a circle.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, PolarMode, apply};

const TO_POLAR: PolarMode = PolarMode::RectangularToPolar;
const TO_RECT: PolarMode = PolarMode::PolarToRectangular;

/// A picture whose red tells the column and whose green the row, both counted in 256 steps, as in the measured ones.
fn positions(w: i32, h: i32) -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    let part = |at: i32, len: i32| (at * 256 / len) as f32 / 255.0;
    for (x, y) in (0..h).flat_map(|y| (0..w).map(move |x| (x, y))) {
        s.write_pixel(x, y, &[part(x, w), part(y, h), 0.0, 1.0]);
    }
    s
}

fn polar(s: &Surface, mode: PolarMode, bounds: Rect) -> Surface {
    apply(s, &FilterParams::PolarCoordinates { mode }, bounds, bounds, None)
}

/// Red and green on the 0 to 255 scale.
fn at(s: &Surface, x: i32, y: i32) -> [f32; 2] {
    let px = s.pixel(x, y);
    [px[0] * 255.0, px[1] * 255.0]
}

#[track_caller]
fn check(out: &Surface, measured: &[(i32, i32, [f32; 2])]) {
    for &(x, y, want) in measured {
        let got = at(out, x, y);
        assert!((got[0] - want[0]).abs() < 0.1 && (got[1] - want[1]).abs() < 0.1, "({x}, {y}): {got:?}, not {want:?}");
    }
}

#[test]
fn wide_and_tall_images_match_the_measured_values() {
    let (wide, tall) = (Rect::new(0, 0, 512, 256), Rect::new(0, 0, 256, 512));
    let (in_wide, in_tall) = (positions(512, 256), positions(256, 512));
    check(
        &polar(&in_wide, TO_POLAR, wide),
        &[
            (64, 128, [64.0, 192.0]),
            (128, 128, [64.0, 128.0]),
            (192, 128, [64.0, 64.0]),
            (256, 64, [255.0, 128.0]),
            (100, 50, [32.0, 220.61]),
            (400, 200, [160.0, 203.64]),
        ],
    );
    check(&polar(&in_tall, TO_POLAR, tall), &[(128, 128, [255.0, 128.0]), (128, 384, [128.0, 128.0]), (64, 256, [64.0, 128.0]), (50, 100, [32.0, 220.22])]);
    check(
        &polar(&in_wide, TO_RECT, wide),
        &[(128, 128, [64.0, 128.78]), (384, 128, [191.98, 127.21]), (100, 50, [104.0, 119.86]), (400, 200, [225.65, 107.28])],
    );
    check(&polar(&in_tall, TO_RECT, tall), &[(128, 256, [129.56, 191.95]), (128, 511, [131.13, 255.0]), (200, 400, [225.56, 106.0])]);
}

#[test]
fn a_selection_bends_inside_its_own_bounds() {
    let (all, bounds) = (Rect::new(0, 0, 256, 256), Rect::new(0, 64, 256, 192));
    let source = positions(256, 256);
    let mut selection = Surface::new(PixelFormat::GRAY8);
    selection.fill_rect(bounds, &[1.0]);
    let run = |mode| {
        let params = FilterParams::PolarCoordinates { mode };
        apply(&source, &params, crate::output_area(&params, all, bounds, Some(bounds)), bounds, Some(&selection))
    };
    let to_polar = run(TO_POLAR);
    check(&to_polar, &[(64, 128, [64.0, 128.0]), (0, 128, [64.0, 191.0]), (200, 100, [218.93, 155.21]), (96, 80, [13.11, 165.19])]);
    let to_rect = run(TO_RECT);
    check(&to_rect, &[(64, 128, [64.02, 128.78]), (128, 128, [129.56, 159.98]), (200, 100, [163.12, 124.05])]);
    for out in [&to_polar, &to_rect] {
        for (x, y) in (0..256).flat_map(|y| (0..256).map(move |x| (x, y))) {
            if y < bounds.y0 || y >= bounds.y1 {
                assert_eq!(out.pixel(x, y), source.pixel(x, y), "({x}, {y}) is not selected");
            } else {
                let row = at(out, x, y)[1];
                assert!((63.99..=191.01).contains(&row), "({x}, {y}) reads row {row}, outside the selection");
            }
        }
    }
}

/// A selection that is narrower than the image and starts right of its left edge reads only its own columns and rows.
#[test]
fn a_narrow_selection_reads_only_its_own_columns() {
    let (all, bounds) = (Rect::new(0, 0, 256, 256), Rect::new(40, 64, 200, 192));
    let source = positions(256, 256);
    let mut selection = Surface::new(PixelFormat::GRAY8);
    selection.fill_rect(bounds, &[1.0]);
    for mode in [TO_POLAR, TO_RECT] {
        let params = FilterParams::PolarCoordinates { mode };
        let out = apply(&source, &params, crate::output_area(&params, all, bounds, Some(bounds)), bounds, Some(&selection));
        for (x, y) in (0..256).flat_map(|y| (0..256).map(move |x| (x, y))) {
            if x < bounds.x0 || x >= bounds.x1 || y < bounds.y0 || y >= bounds.y1 {
                assert_eq!(out.pixel(x, y), source.pixel(x, y), "{mode:?} ({x}, {y}) is not selected");
            } else {
                let [column, row] = at(&out, x, y);
                assert!(
                    (39.99..=199.01).contains(&column) && (63.99..=191.01).contains(&row),
                    "{mode:?} ({x}, {y}) reads column {column}, row {row}, outside the selection"
                );
            }
        }
    }
}

/// A square image and a square selection keep their circle: the same as the formula with one radius for both ways.
#[test]
fn a_square_keeps_its_circle() {
    for bounds in [Rect::new(0, 0, 64, 64), Rect::new(9, 5, 40, 36)] {
        let source = positions(64, 64);
        let (side, half) = (bounds.width() as f32, bounds.width() as f32 / 2.0);
        for mode in [TO_POLAR, TO_RECT] {
            let out = polar(&source, mode, bounds);
            for (x, y) in (bounds.y0..bounds.y1).flat_map(|y| (bounds.x0..bounds.x1).map(move |x| (x, y))) {
                let (u, v) = ((x - bounds.x0) as f32, (y - bounds.y0) as f32);
                let (column, row) = if mode == TO_POLAR {
                    let (dx, dy) = (u - half, v - half);
                    let turn = (-dx).atan2(-dy) / std::f32::consts::TAU;
                    (if turn <= 0.0 { turn + 1.0 } else { turn } * side, dx.hypot(dy) * 2.0)
                } else {
                    let turn = (u + 1.0) / side * std::f32::consts::TAU;
                    (half - v / 2.0 * turn.sin(), half - v / 2.0 * turn.cos())
                };
                let edge = side - 1.0;
                let want = [bounds.x0 as f32 + column.clamp(0.0, edge), bounds.y0 as f32 + row.clamp(0.0, edge)];
                let got = at(&out, x, y).map(|value| value / 4.0);
                assert!((got[0] - want[0]).abs() < 0.02 && (got[1] - want[1]).abs() < 0.02, "{mode:?} ({x}, {y}): {got:?}, not {want:?}");
            }
        }
    }
}

#[test]
fn there_and_back_gives_a_wide_image_one_column_on() {
    let bounds = Rect::new(0, 0, 512, 256);
    let source = positions(512, 256);
    let back = polar(&polar(&source, TO_POLAR, bounds), TO_RECT, bounds);
    for y in (40..250).step_by(7) {
        for x in (8..504).step_by(11) {
            let (got, want) = (at(&back, x, y), at(&source, x + 1, y));
            assert!((got[0] - want[0]).abs() < 1.5 && (got[1] - want[1]).abs() < 1.5, "({x}, {y}): {got:?}, not {want:?}");
        }
    }
}

#[test]
fn a_line_one_pixel_wide_or_high_still_runs() {
    for (w, h) in [(1, 40), (40, 1), (1, 1)] {
        let bounds = Rect::new(0, 0, w, h);
        for mode in [TO_POLAR, TO_RECT] {
            let out = polar(&positions(w, h), mode, bounds);
            for (x, y) in (0..h).flat_map(|y| (0..w).map(move |x| (x, y))) {
                let px = out.pixel(x, y);
                assert!(px.iter().all(|v| v.is_finite()) && (px[3] - 1.0).abs() < 1e-5, "{mode:?} {w} x {h}: {px:?}");
            }
        }
    }
}

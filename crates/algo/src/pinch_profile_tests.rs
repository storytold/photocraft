//! #31628: how far Pinch moves the picture at each distance from the centre, against values measured in the reference
//! application.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, apply};

/// A picture whose red tells the column and whose green the row, both counted in 256 steps.
fn positions(w: i32, h: i32) -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    for (x, y) in pixels(Rect::new(0, 0, w, h)) {
        s.write_pixel(x, y, &[x as f32 * 256.0 / w as f32 / 255.0, y as f32 * 256.0 / h as f32 / 255.0, 0.0, 1.0]);
    }
    s
}

fn pixels(r: Rect) -> impl Iterator<Item = (i32, i32)> {
    (r.y0..r.y1).flat_map(move |y| (r.x0..r.x1).map(move |x| (x, y)))
}

fn pinch(s: &Surface, amount: f32, bounds: Rect) -> Surface {
    apply(s, &FilterParams::Pinch { amount }, bounds, bounds, None)
}

/// The column and the row the pixel (`x`, `y`) was read from.
fn read_from(s: &Surface, x: i32, y: i32) -> [f32; 2] {
    let px = s.pixel(x, y);
    [px[0] * 255.0, px[1] * 255.0]
}

const SQUARE: Rect = Rect { x0: 0, y0: 0, x1: 256, y1: 256 };

#[test]
fn the_middle_row_and_the_diagonal_match_the_measured_values() {
    let source = positions(256, 256);
    let columns = [0, 8, 16, 32, 48, 64, 80, 96, 112, 120, 128];
    for (amount, row) in [
        (10.0, [0.0, 7.86, 15.52, 30.56, 45.67, 61.18, 77.23, 93.80, 110.79, 119.38, 128.0]),
        (50.0, [0.0, 7.31, 13.60, 24.82, 36.39, 49.93, 66.15, 85.01, 105.94, 116.89, 128.0]),
        (100.0, [0.0, 6.62, 11.19, 17.64, 24.79, 35.87, 52.30, 74.02, 99.88, 113.80, 128.0]),
        (-50.0, [0.0, 8.68, 18.40, 39.18, 59.60, 78.05, 93.84, 106.99, 118.05, 123.10, 128.0]),
        (-100.0, [0.0, 9.37, 20.80, 46.35, 71.21, 92.12, 107.69, 117.97, 124.11, 126.19, 128.0]),
    ] {
        let out = pinch(&source, amount, SQUARE);
        for (x, want) in columns.into_iter().zip(row) {
            let [left, right] = [x, 255 - x].map(|x| read_from(&out, x, 128)[0]);
            assert!((left - want).abs() < 1.0, "Amount {amount}, column {x}: {left}, not {want}");
            assert!((left + right - 255.0).abs() < 0.01, "Amount {amount}, column {x}: {left} and {right} do not mirror");
        }
    }
    for (amount, diagonal) in [(100.0, [32.0, 39.77, 51.49, 76.86, 100.26]), (-100.0, [32.0, 40.22, 76.50, 115.14, 123.74])] {
        let out = pinch(&source, amount, SQUARE);
        for (t, want) in [32, 40, 64, 96, 112].into_iter().zip(diagonal) {
            let got = read_from(&out, t, t);
            assert!(got.iter().all(|v| (v - want).abs() < 1.0), "Amount {amount}, ({t}, {t}): {got:?}, not {want}");
        }
    }
}

/// The centre, the middles of the edges and all outside the ellipse stay; Amount 0 changes nothing.
#[test]
fn the_effect_ends_at_the_ellipse_and_leaves_the_centre() {
    for (w, h) in [(256, 256), (512, 256), (256, 512)] {
        let (source, bounds) = (positions(w, h), Rect::new(0, 0, w, h));
        for amount in [-100.0, 40.0, 100.0] {
            let out = pinch(&source, amount, bounds);
            for (x, y) in [(w / 2, h / 2), (w / 2, 0), (w / 2, h - 1), (0, h / 2), (w - 1, h / 2)] {
                let (got, own) = (read_from(&out, x, y), read_from(&source, x, y));
                assert!((got[0] - own[0]).abs() < 0.5 && (got[1] - own[1]).abs() < 0.5, "Amount {amount}, ({x}, {y}) of {w} x {h}: {got:?}");
            }
            for (x, y) in pixels(bounds) {
                let (u, v) = ((x as f32 + 0.5) / w as f32 * 2.0 - 1.0, (y as f32 + 0.5) / h as f32 * 2.0 - 1.0);
                if u * u + v * v > 1.0 {
                    assert_eq!(out.pixel(x, y), source.pixel(x, y), "Amount {amount}, ({x}, {y}) of {w} x {h} is outside");
                }
            }
        }
        let same = pinch(&source, 0.0, bounds);
        assert!(pixels(bounds).all(|(x, y)| same.pixel(x, y) == source.pixel(x, y)), "Amount 0 on {w} x {h}");
    }
}

/// A wide or tall image and a selection's bounds squeeze or place the square's picture.
#[test]
fn other_shapes_are_the_square_squeezed_into_their_bounds() {
    let square = pinch(&positions(256, 256), 100.0, SQUARE);
    let wide = pinch(&positions(512, 256), 100.0, Rect::new(0, 0, 512, 256));
    let tall = pinch(&positions(256, 512), 100.0, Rect::new(0, 0, 256, 512));
    for (x, y) in [(30, 128), (128, 64), (70, 90), (200, 160)] {
        let want = read_from(&square, x, y);
        for (name, got) in [("wide", read_from(&wide, 2 * x, y)), ("tall", read_from(&tall, x, 2 * y))] {
            assert!((got[0] - want[0]).abs() < 1.0 && (got[1] - want[1]).abs() < 1.0, "{name} ({x}, {y}): {got:?}, not {want:?}");
        }
    }
    let source = positions(400, 400);
    let bounds = Rect::new(100, 40, 356, 296);
    let placed = pinch(&source, 100.0, bounds);
    for (x, y) in [(30, 128), (128, 64), (70, 90), (200, 160)] {
        let (got, want) = (read_from(&placed, x + 100, y + 40).map(|v| v * 400.0 / 256.0), read_from(&square, x, y));
        assert!((got[0] - 100.0 - want[0]).abs() < 0.1 && (got[1] - 40.0 - want[1]).abs() < 0.1, "({x}, {y}): {got:?}, not {want:?}");
    }
}

//! #32296: Twirl turns the picture clockwise and by the measured amount at every distance from the centre.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, apply_tiled};

const SQUARE: Rect = Rect { x0: 0, y0: 0, x1: 256, y1: 256 };

fn pixels(area: Rect) -> impl Iterator<Item = (i32, i32)> {
    (area.y0..area.y1).flat_map(move |y| (area.x0..area.x1).map(move |x| (x, y)))
}

/// Where the pixel `(x, y)` of `canvas` reads from after Twirl within `bounds`.
fn source(canvas: Rect, bounds: Rect, angle: f32) -> impl Fn(i32, i32) -> (f32, f32) {
    let mut surface = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    for (x, y) in pixels(canvas) {
        surface.write_pixel(x, y, &[x as f32 / 512.0, y as f32 / 512.0, 0.0, 1.0]);
    }
    let out = apply_tiled(&surface, &FilterParams::Twirl { angle }, bounds, bounds, None, 256, Some(canvas));
    move |x, y| {
        let px = out.pixel(x, y);
        (px[0] * 512.0, px[1] * 512.0)
    }
}

fn distance(a: (f32, f32), b: (f32, f32)) -> f32 {
    (a.0 - b.0).abs().max((a.1 - b.1).abs())
}

/// The table of the issue: the row through the middle of a square of 256 px at x 16, 32, 48, 64, 80, 96, 112 and 124.
#[test]
fn the_middle_row_reads_from_the_measured_places() {
    type Row = [(f32, f32); 8];
    let table: [(f32, f32, Row); 5] = [
        (10.0, 0.1, [(16.0, 128.29), (32.0, 129.05), (48.02, 129.96), (64.05, 130.8), (80.11, 131.28), (96.15, 131.15), (112.14, 130.13), (124.05, 128.65)]),
        (50.0, 0.2, [(16.01, 129.53), (32.14, 133.25), (48.61, 137.83), (65.53, 141.91), (82.79, 144.11), (99.81, 143.15), (115.47, 137.95), (125.28, 130.93)]),
        (
            100.0,
            0.3,
            [(16.04, 131.06), (32.58, 138.49), (50.42, 147.53), (70.05, 155.17), (90.83, 158.37), (110.35, 154.69), (124.39, 143.58), (128.29, 131.98)],
        ),
        (
            360.0,
            1.0,
            [(16.54, 139.03), (39.38, 164.91), (77.53, 190.07), (128.51, 191.99), (165.48, 157.96), (157.33, 115.21), (126.03, 112.12), (124.24, 126.6)],
        ),
        (
            999.0,
            2.6,
            [(20.16, 158.28), (84.05, 213.35), (190.35, 178.11), (148.78, 67.46), (87.41, 153.61), (157.03, 114.54), (117.46, 140.04), (130.95, 125.3)],
        ),
    ];
    for (angle, tolerance, row) in table {
        let (turned, back) = (source(SQUARE, SQUARE, angle), source(SQUARE, SQUARE, -angle));
        for (x, want) in [16, 32, 48, 64, 80, 96, 112, 124].into_iter().zip(row) {
            assert!(distance(turned(x, 128), want) < tolerance, "{angle}, {x}: {:?}, not {want:?}", turned(x, 128));
            // A negative angle is the mirror image.
            let mirrored = (want.0, 256.0 - want.1);
            assert!(distance(back(x, 128), mirrored) < tolerance, "-{angle}, {x}: {:?}, not {mirrored:?}", back(x, 128));
        }
    }
}

#[test]
fn other_places_and_shapes_read_as_measured() {
    let wide = Rect::new(0, 0, 512, 256);
    let selected = Rect::new(0, 64, 256, 192);
    let (odd, mixed) = (Rect::new(0, 0, 255, 255), Rect::new(20, 30, 151, 230));
    for (canvas, bounds, points) in [
        (
            SQUARE,
            SQUARE,
            vec![
                ((128, 20), (123.37, 20.09)),
                ((128, 60), (102.43, 64.99)),
                ((200, 128), (195.97, 104.26)),
                ((128, 200), (151.72, 195.97)),
                ((64, 64), (55.12, 74.32)),
                ((112, 112), (107.21, 136.94)),
            ],
        ),
        (wide, wide, vec![((160, 128), (181.4, 158.4)), ((352, 128), (330.0, 97.6)), ((256, 64), (201.3, 70.05))]),
        (SQUARE, selected, vec![((128, 96), (100.82, 99.03)), ((64, 128), (70.05, 141.58))]),
        // Not measured.
        (odd, odd, vec![]),
        (SQUARE, mixed, vec![]),
    ] {
        let at = source(canvas, bounds, 100.0);
        for ((x, y), want) in points {
            assert!(distance(at(x, y), want) < 0.7, "{bounds:?}, ({x}, {y}): {:?}, not {want:?}", at(x, y));
        }
        // The middle stays, and so does everything from the edge of the ellipse on.
        let (cx, cy) = (bounds.x0 + bounds.width() as i32 / 2, bounds.y0 + bounds.height() as i32 / 2);
        for (x, y) in pixels(canvas) {
            let (u, v) = ((x - cx) as f32 / bounds.width() as f32, (y - cy) as f32 / bounds.height() as f32);
            if (x, y) == (cx, cy) || u.hypot(v) >= 0.5 {
                assert!(distance(at(x, y), (x as f32, y as f32)) < 0.01, "{bounds:?}: ({x}, {y}) moved to {:?}", at(x, y));
            }
        }
    }
}

#[test]
fn angle_zero_leaves_every_pixel_exactly() {
    let area = Rect::new(0, 0, 26, 26);
    let mut surface = Surface::new(PixelFormat::RGBA32F);
    for (x, y) in pixels(area) {
        // From clear pixels that keep a colour to opaque ones.
        surface.write_pixel(x, y, &[0.8, x as f32 / 30.0, y as f32 / 30.0, (x + y) as f32 / 50.0]);
    }
    let out = apply_tiled(&surface, &FilterParams::Twirl { angle: 0.0 }, area, area, None, 256, Some(area));
    for (x, y) in pixels(area) {
        assert_eq!(out.pixel(x, y), surface.pixel(x, y), "({x}, {y})");
    }
}

/// The middle and the pixels outside the ellipse are given back as they are, soft and clear ones too.
#[test]
fn the_pixels_that_stay_keep_their_exact_colour() {
    let area = Rect::new(0, 0, 26, 26);
    let mut surface = Surface::new(PixelFormat::RGBA32F);
    for (x, y) in pixels(area) {
        surface.write_pixel(x, y, &[0.8, x as f32 / 30.0, y as f32 / 30.0, (x + y) as f32 / 50.0]);
    }
    let out = apply_tiled(&surface, &FilterParams::Twirl { angle: 100.0 }, area, area, None, 256, Some(area));
    // The middle, a corner and the middle of an edge.
    for (x, y) in [(13, 13), (0, 0), (25, 25), (0, 13)] {
        assert_eq!(out.pixel(x, y), surface.pixel(x, y), "({x}, {y})");
    }
}

/// An output area larger than the bounds: what lies outside the bounds is given back as it is, not as the nearest pixel
/// inside them.
#[test]
fn pixels_outside_the_bounds_keep_their_own_colour() {
    let selected = Rect::new(64, 64, 192, 192);
    let mut surface = Surface::new(PixelFormat::RGBA32F);
    for (x, y) in pixels(SQUARE) {
        surface.write_pixel(x, y, &[x as f32 / 512.0, y as f32 / 512.0, 0.0, 1.0]);
    }
    for angle in [0.0, 100.0] {
        let out = apply_tiled(&surface, &FilterParams::Twirl { angle }, SQUARE, selected, None, 256, Some(SQUARE));
        for (x, y) in pixels(SQUARE).filter(|&(x, y)| !selected.contains(x, y)) {
            assert_eq!(out.pixel(x, y), surface.pixel(x, y), "{angle}: ({x}, {y})");
        }
    }
}

/// The square of the issue on a transparent layer: its alpha moves with its colour.
#[test]
fn the_outline_of_a_layer_turns_with_it() {
    let mut surface = Surface::new(PixelFormat::RGBA8);
    surface.fill_rect(Rect::new(60, 108, 100, 148), &[1.0, 0.0, 0.0, 1.0]);
    let out = apply_tiled(&surface, &FilterParams::Twirl { angle: 100.0 }, SQUARE, SQUARE, None, 256, Some(SQUARE));
    let (got, want) = (out.content_bounds(), Rect::new(57, 83, 128, 124));
    let off = [got.x0 - want.x0, got.y0 - want.y0, got.x1 - want.x1, got.y1 - want.y1];
    assert!(off.iter().all(|d| d.abs() <= 1), "{got:?}, not {want:?}");
    assert!(pixels(got).all(|(x, y)| out.pixel(x, y)[3] == 0.0 || out.pixel(x, y)[0] == 1.0), "no colour comes from the transparent part");
}

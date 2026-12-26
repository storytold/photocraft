//! #31303: Oil Paint keeps straight edges and thin lines hard, and smears where edges of different directions meet.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, apply_tiled};

const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 240, y1: 200 };
const CHECKER: Rect = Rect { x0: 16, y0: 112, x1: 136, y1: 176 };
const RED: [u8; 3] = [200, 50, 50];

/// Grey strips, a red square, an 8 px checker, and a black line 2 px wide across and down, on white.
fn picture(x: i32, y: i32) -> [u8; 3] {
    let gray = |v: u8| [v; 3];
    if y < 40 {
        gray((x / 60 * 60) as u8)
    } else if (56..96).contains(&y) && (16..80).contains(&x) {
        RED
    } else if CHECKER.contains(x, y) {
        gray(if (x / 8 + y / 8) % 2 == 0 { 40 } else { 220 })
    } else if ((186..188).contains(&y) && (20..150).contains(&x)) || ((200..202).contains(&x) && (52..190).contains(&y)) {
        gray(0)
    } else {
        gray(255)
    }
}

/// The picture after Oil Paint without lighting, as 8-bit values.
fn painted(stylization: f32, cleanliness: f32, tile: i32) -> impl Fn(i32, i32) -> [u8; 3] {
    let mut surface = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    for (x, y) in (CANVAS.y0..CANVAS.y1).flat_map(|y| (CANVAS.x0..CANVAS.x1).map(move |x| (x, y))) {
        let [r, g, b] = picture(x, y).map(|v| f32::from(v) / 255.0);
        surface.write_pixel(x, y, &[r, g, b, 1.0]);
    }
    let params = FilterParams::OilPaint { stylization, cleanliness, scale: 0.8, bristle_detail: 10.0, lighting: false, angle: -60.0, shine: 1.3 };
    let out = apply_tiled(&surface, &params, CANVAS, CANVAS, None, tile, Some(CANVAS));
    move |x, y| {
        let px = out.pixel(x, y);
        [px[0], px[1], px[2]].map(|v| (v * 255.0).round() as u8)
    }
}

#[test]
fn a_thin_line_and_straight_borders_stay_hard() {
    let at = painted(4.0, 2.3, 256);
    let same = |x: i32, y: i32, what: &str| assert_eq!(at(x, y), picture(x, y), "{what}, at ({x}, {y})");
    for along in 100..130 {
        for across in -4..6 {
            same(200 + across, along, "the line down");
            same(along - 20, 186 + across, "the line across");
        }
    }
    for across in -5..5 {
        for along in -3..4 {
            same(60 + across, 20 + along, "the border of two strips");
            same(16 + across, 76 + along, "the left side of the square");
            same(48 + along, 56 + across, "the top of the square");
        }
    }
}

/// How far the checker is from the picture, on average.
fn smear(stylization: f32, cleanliness: f32) -> f32 {
    let at = painted(stylization, cleanliness, 256);
    let mut sum = 0.0;
    for (x, y) in (CHECKER.y0..CHECKER.y1).flat_map(|y| (CHECKER.x0..CHECKER.x1).map(move |x| (x, y))) {
        sum += f32::from(at(x, y)[0].abs_diff(picture(x, y)[0]));
    }
    sum / (CHECKER.width() * CHECKER.height()) as f32
}

#[test]
fn a_checker_is_smeared_more_with_higher_stylization_and_cleanliness() {
    let grows = |values: [f32; 4]| values.is_sorted_by(|a, b| b - a > 2.0);
    let stylization = [0.1, 2.0, 4.0, 10.0].map(|value| smear(value, 2.3));
    assert!(stylization[0] > 0.0 && grows(stylization), "{stylization:?}");
    let cleanliness = [0.0, 2.3, 5.0, 10.0].map(|value| smear(4.0, value));
    assert!(grows(cleanliness), "{cleanliness:?}");
}

/// The intensity of this checker is the same everywhere, so no edge shows in it.
#[test]
fn cleanliness_smears_a_checker_of_equally_bright_colours() {
    let mut surface = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    for (x, y) in (CANVAS.y0..CANVAS.y1).flat_map(|y| (CANVAS.x0..CANVAS.x1).map(move |x| (x, y))) {
        surface.write_pixel(x, y, if (x / 8 + y / 8) % 2 == 0 { &[1.0, 0.0, 0.0, 1.0] } else { &[0.0, 1.0, 0.0, 1.0] });
    }
    let red_in_the_middle_of_a_cell = [0.0, 5.0, 10.0].map(|cleanliness| {
        let params = FilterParams::OilPaint { stylization: 0.1, cleanliness, scale: 0.8, bristle_detail: 10.0, lighting: false, angle: -60.0, shine: 1.3 };
        apply_tiled(&surface, &params, CANVAS, CANVAS, None, 256, Some(CANVAS)).pixel(100, 100)[0]
    });
    assert!(red_in_the_middle_of_a_cell.is_sorted_by(|a, b| a - b > 0.02), "{red_in_the_middle_of_a_cell:?}");
}

#[test]
fn tiles_join_without_a_seam_at_the_highest_values() {
    let (whole, tiles) = (painted(10.0, 10.0, 256), painted(10.0, 10.0, 32));
    for (x, y) in (CANVAS.y0..CANVAS.y1).flat_map(|y| (CANVAS.x0..CANVAS.x1).map(move |x| (x, y))) {
        let (a, b) = (whole(x, y), tiles(x, y));
        assert!((0..3).all(|c| a[c].abs_diff(b[c]) <= 1), "({x}, {y}): {a:?} and {b:?}");
    }
}

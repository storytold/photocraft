//! #31910: Shape Blur spreads a dot into the shape upright and mirrored from left to right.

use std::sync::Arc;

use photocraft_color::PixelFormat;
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, Image, apply_tiled};

const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 41, y1: 41 };
const CENTER: i32 = 20;

/// A white dot in the middle of black, blurred at radius 5 with a shape that covers the places `(x, y)` from -5 to 5
/// for which `inside` holds. Gives how bright the place `(x, y)` from the dot is.
fn spread(inside: impl Fn(i32, i32) -> bool, tile: i32) -> impl Fn(i32, i32) -> f32 {
    let mut surface = Surface::new(PixelFormat::GRAY8.with_sample(photocraft_color::SampleType::F32));
    surface.fill_rect(CANVAS, &[0.0]);
    surface.write_pixel(CENTER, CENTER, &[1.0]);
    let data = (-5..=5).flat_map(|y| (-5..=5).map(move |x| (x, y))).map(|(x, y)| f32::from(u8::from(inside(x, y)))).collect();
    let mask = Image { rect: Rect::new(0, 0, 11, 11), ch: 1, data };
    let out = apply_tiled(&surface, &FilterParams::CustomShapeBlur { radius: 5.0, kernel: Some(Arc::new(mask)) }, CANVAS, CANVAS, None, tile, Some(CANVAS));
    move |x, y| out.pixel(CENTER + x, CENTER + y)[0]
}

/// An arrow head that points right.
fn arrow(x: i32, y: i32) -> bool {
    x + 5 <= 10 - 2 * y.abs()
}

#[test]
fn an_arrow_to_the_right_comes_out_pointing_left() {
    let at = spread(arrow, 64);
    for (x, y) in (-5..=5).flat_map(|y| (-5..=5).map(move |x| (x, y))) {
        assert_eq!(at(x, y) > 0.0, arrow(-x, y), "({x}, {y})");
    }
    assert!(at(-5, 0) > 0.0 && at(5, 0) > 0.0 && at(5, 4) > 0.0 && at(-5, 4) == 0.0);
}

#[test]
fn a_shape_stays_upright_and_a_symmetric_one_unchanged() {
    let tree = |x: i32, y: i32| if y < 3 { x.abs() * 2 <= y + 5 } else { x == 0 };
    let at = spread(tree, 64);
    for (x, y) in (-5..=5).flat_map(|y| (-5..=5).map(move |x| (x, y))) {
        assert_eq!(at(x, y) > 0.0, tree(x, y), "({x}, {y})");
    }
}

#[test]
fn tiles_agree_with_the_whole_image() {
    let (whole, tiles) = (spread(arrow, 64), spread(arrow, 7));
    assert!((-20..=20).all(|y| (-20..=20).all(|x| whole(x, y) == tiles(x, y))));
}

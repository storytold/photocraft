//! #31105: a pattern's thumbnail shows one tile in its own shape.

use std::sync::Arc;

use egui::{Color32, ColorImage};
use photocraft_doc::Pattern;
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use super::{closed_swatch, pattern_image, repeated_pattern_image};

const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
const WHITE: [f32; 4] = [1.0; 4];
const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

/// A `w` by `h` pattern whose quarters hold `colors`: top left, top right, bottom left, bottom right.
fn quarters(w: u32, h: u32, colors: [[f32; 4]; 4]) -> Pattern {
    let mut tile = Surface::new(photocraft_color::PixelFormat::RGBA8);
    let (cx, cy) = (w as i32 / 2, h as i32 / 2);
    let (w, h) = (w as i32, h as i32);
    for (rect, color) in [Rect::new(0, 0, cx, cy), Rect::new(cx, 0, w, cy), Rect::new(0, cy, cx, h), Rect::new(cx, cy, w, h)].into_iter().zip(colors) {
        if !rect.is_empty() {
            tile.fill_rect(rect, &color);
        }
    }
    Pattern::new("Quarters", tile, w as u32, h as u32)
}

/// The rows and the columns of `image` with a pixel that is not clear.
fn covered(image: &ColorImage) -> (Vec<usize>, Vec<usize>) {
    let [w, h] = image.size;
    let shown = |x: usize, y: usize| image.pixels[y * w + x] != Color32::TRANSPARENT;
    ((0..h).filter(|&y| (0..w).any(|x| shown(x, y))).collect(), (0..w).filter(|&x| (0..h).any(|y| shown(x, y))).collect())
}

#[test]
fn a_tile_that_is_not_square_keeps_its_shape_in_the_middle_of_the_cell() {
    // One row high, so the upper quarters are empty.
    let wide = pattern_image(&quarters(16, 1, [WHITE, BLACK, WHITE, BLACK]));
    let [side, _] = wide.size;
    let (rows, columns) = covered(&wide);
    assert_eq!(columns.len(), side, "as wide as the cell");
    assert_eq!(rows.len() * 16, side, "and as high as the tile's shape asks");
    assert!(rows[0].abs_diff(side - 1 - rows[rows.len() - 1]) <= 1, "centred: {rows:?}");
    let at = |x: usize| wide.pixels[rows[0] * side + x];
    assert_eq!([at(0), at(side / 2 - 1), at(side / 2), at(side - 1)], [Color32::WHITE, Color32::WHITE, Color32::BLACK, Color32::BLACK]);

    let tall = pattern_image(&quarters(10, 40, [RED, BLUE, BLUE, RED]));
    let (rows, columns) = covered(&tall);
    assert_eq!((rows.len(), columns.len() * 4), (side, side));

    // However thin, the tile shows, and a very large one is sampled and not read whole.
    let thin = pattern_image(&quarters(1_000_000, 2, [RED; 4]));
    assert_eq!(covered(&thin).0.len(), 1);
}

#[test]
fn a_square_tile_fills_the_cell_once() {
    for size in [20, 64, 300] {
        let image = pattern_image(&quarters(size, size, [RED, BLUE, WHITE, BLACK]));
        let [side, _] = image.size;
        for (i, pixel) in image.pixels.iter().enumerate() {
            let expected = match (i % side < side / 2, i / side < side / 2) {
                (true, true) => Color32::RED,
                (false, true) => Color32::BLUE,
                (true, false) => Color32::WHITE,
                (false, false) => Color32::BLACK,
            };
            assert_eq!(*pixel, expected, "a {size} px tile at {}, {}", i % side, i / side);
        }
    }
}

/// How the closed field draws a pattern that is not square was not measured, so it stays filled with the pattern.
#[test]
fn the_closed_field_keeps_its_picture_for_a_pattern_that_is_not_square() {
    let wide = Arc::new(quarters(16, 2, [RED, BLUE, RED, BLUE]));
    assert!(closed_swatch(&wide).is_some());
    assert!(repeated_pattern_image(&wide).pixels.iter().all(|pixel| *pixel != Color32::TRANSPARENT));
    assert!(closed_swatch(&Arc::new(quarters(16, 16, [RED; 4]))).is_none(), "a square one shows its thumbnail");
}

//! Crystallize on a layer with transparency: every pixel keeps its own alpha, cells never
//! paint the empty colour of a transparent pixel into the shape, and tiling does not matter.

use super::crystallize;
use crate::Ctx;
use crate::image::Image;
use photocraft_color::ColorMode;
use photocraft_geom::Rect;

const GREY: f32 = 128.0 / 255.0;
const WIDTH: i32 = 200;

fn bounds() -> Rect {
    Rect::new(0, 0, WIDTH, 120)
}

fn inside(x: i32, y: i32) -> bool {
    (20..80).contains(&x) && (20..80).contains(&y)
}

/// A 200 x 120 RGBA layer: an opaque 60 x 60 square, grey on its left half and orange on its
/// right half, on transparency whose colour is `empty`.
fn square_layer(empty: [f32; 4]) -> Image {
    let mut image = Image::new(bounds(), 4);
    for (i, px) in image.data.chunks_exact_mut(4).enumerate() {
        let (x, y) = ((i as i32) % WIDTH, (i as i32) / WIDTH);
        if !inside(x, y) {
            px.copy_from_slice(&empty);
        } else if x < 50 {
            px.copy_from_slice(&[GREY, GREY, GREY, 1.0]);
        } else {
            px.copy_from_slice(&[1.0, GREY, 0.0, 1.0]);
        }
    }
    image
}

/// Pure grey, pure orange, or a mix of the two (green stays grey, so black or any other
/// colour fails). Alpha must be opaque.
fn on_grey_orange_line(px: &[f32]) -> bool {
    let eps = 1e-4;
    let t = (px[0] - GREY) / (1.0 - GREY);
    px[3] == 1.0 && (-eps..=1.0 + eps).contains(&t) && (px[1] - GREY).abs() < eps && (px[2] - GREY * (1.0 - t)).abs() < eps
}

#[test]
fn crystallize_transparent_layer_keeps_outline_without_black() {
    let ctx = Ctx { bounds: bounds(), mode: ColorMode::Rgb, alpha: true };
    let src = square_layer([0.0, 0.0, 0.0, 0.0]);
    let other_empty = square_layer([0.2, 0.9, 0.4, 0.0]);
    let tile = Rect::new(37, 11, 151, 93);

    for cell in [8.0, 20.0, 45.0, 90.0] {
        for seed in 0..4 {
            let out = crystallize(&src, bounds(), &ctx, cell, seed);
            assert_eq!(out.len(), src.data.len());

            for (i, px) in out.chunks_exact(4).enumerate() {
                let (x, y) = ((i as i32) % WIDTH, (i as i32) / WIDTH);
                assert_eq!(px[3].to_bits(), src.data[i * 4 + 3].to_bits(), "alpha at ({x}, {y}) cell {cell} seed {seed}");
                if inside(x, y) {
                    assert!(on_grey_orange_line(px), "({x}, {y}) = {px:?} cell {cell} seed {seed}");
                }
            }

            // The colour stored in fully transparent pixels has no effect on what is visible.
            let moved = crystallize(&other_empty, bounds(), &ctx, cell, seed);
            for (i, (a, b)) in out.chunks_exact(4).zip(moved.chunks_exact(4)).enumerate() {
                if a[3] > 0.0 {
                    assert_eq!(a, b, "visible pixel {i} cell {cell} seed {seed}");
                }
            }

            // A tile of the layer gives the same pixels as the whole layer.
            let part = crystallize(&src, tile, &ctx, cell, seed);
            let w = tile.width() as usize;
            for y in tile.y0..tile.y1 {
                for x in tile.x0..tile.x1 {
                    let p = ((y - tile.y0) as usize * w + (x - tile.x0) as usize) * 4;
                    let f = (y * WIDTH + x) as usize * 4;
                    for c in 0..4 {
                        assert_eq!(part[p + c].to_bits(), out[f + c].to_bits(), "({x}, {y}) channel {c} cell {cell} seed {seed}");
                    }
                }
            }
        }
    }
}

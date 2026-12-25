//! #31925: a Shear curve moves the rows by a share of the height, of the image or of the selection's box.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, UndefinedAreas, apply_tiled};

const QUARTER: [[f32; 2]; 2] = [[0.0, 0.25], [1.0, 0.25]];

/// An image whose columns all differ.
fn image(canvas: Rect) -> Surface {
    let mut surface = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    for x in canvas.x0..canvas.x1 {
        surface.fill_rect(Rect::new(x, canvas.y0, x + 1, canvas.y1), &[x as f32 / 512.0, 0.5, 0.0, 1.0]);
    }
    surface
}

fn sheared(source: &Surface, points: &[[f32; 2]], bounds: Rect) -> Surface {
    let params = FilterParams::Shear { points: points.to_vec(), undefined: UndefinedAreas::Wrap };
    apply_tiled(source, &params, bounds, bounds, None, 256, Some(bounds))
}

#[test]
fn the_content_moves_by_a_share_of_the_height() {
    for (width, height, shift) in [(256, 256, 32), (512, 256, 32), (256, 512, 64)] {
        let canvas = Rect::new(0, 0, width, height);
        let source = image(canvas);
        let out = sheared(&source, &QUARTER, canvas);
        for (x, y) in [(shift, 0), (shift + 9, height / 2), (width - 1, height - 1), (3, 7)] {
            let from = (x - shift).rem_euclid(width);
            assert!((out.pixel(x, y)[0] - source.pixel(from, y)[0]).abs() < 1e-4, "{width} x {height}, ({x}, {y}) shows column {from}");
        }
    }
}

/// Between two points that nearly touch the curve swings far out, here by more than 100 million widths.
#[test]
fn a_row_keeps_its_columns_however_far_it_moves() {
    let canvas = Rect::new(1, 0, 9, 32768);
    let out = sheared(&image(canvas), &[[0.0, 0.0], [0.5, 1.0], [0.500_001_1, -1.0], [1.0, 0.0]], canvas);
    for y in [4096, 8192, 24576] {
        let row: Vec<f32> = (canvas.x0..canvas.x1).map(|x| out.pixel(x, y)[0] * 512.0).collect();
        // Seven steps up by one column, and one back to the first.
        let steps = (0..8).filter(|i| (row[(i + 1) % 8] - row[*i] - 1.0).abs() < 0.01).count();
        assert!(steps >= 6, "row {y}: {row:?}");
    }
}

#[test]
fn a_selection_counts_with_its_own_box() {
    let canvas = Rect::new(0, 0, 256, 256);
    let source = image(canvas);
    for (bounds, shift) in [(Rect::new(40, 30, 168, 94), 8), (Rect::new(40, 30, 168, 158), 16)] {
        let out = sheared(&source, &QUARTER, bounds);
        for (x, y) in [(bounds.x0, bounds.y0), (bounds.x0 + 50, bounds.y0 + 20), (bounds.x1 - 1, bounds.y1 - 1)] {
            let from = bounds.x0 + (x - bounds.x0 - shift).rem_euclid(bounds.width() as i32);
            assert!((out.pixel(x, y)[0] - source.pixel(from, y)[0]).abs() < 1e-4, "{bounds:?}, ({x}, {y}) shows column {from}");
        }
        for (x, y) in [(bounds.x0 - 1, bounds.y0), (bounds.x1, bounds.y0 + 9), (bounds.x0 + 9, bounds.y1)] {
            assert_eq!(out.pixel(x, y), source.pixel(x, y), "outside, ({x}, {y})");
        }
    }
}

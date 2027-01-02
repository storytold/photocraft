//! #29791: Extrude Blocks shifts each cell's front face by
//! `(top-left corner - image centre) * height / 160`, independent of image size.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{ExtrudeType, FilterParams, apply_in, apply_tiled};

fn rgb8_with_white_cell(canvas: Rect, cell: Rect) -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, false));
    s.fill_rect(canvas, &[0.0, 0.0, 0.0]);
    s.fill_rect(cell, &[1.0, 1.0, 1.0]);
    s
}

fn blocks(size: f32, depth: f32) -> FilterParams {
    FilterParams::Extrude { kind: ExtrudeType::Blocks, size, depth, level_based: true, solid_front: false, mask_incomplete: false, seed: 1 }
}

/// Bounding box of all non-black pixels in `canvas`.
fn lit_bounds(s: &Surface, canvas: Rect) -> Rect {
    let (mut x0, mut y0, mut x1, mut y1) = (canvas.x1, canvas.y1, canvas.x0, canvas.y0);
    for y in canvas.y0..canvas.y1 {
        for x in canvas.x0..canvas.x1 {
            if s.pixel(x, y)[..3].iter().any(|&v| v > 0.0) {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x + 1);
                y1 = y1.max(y + 1);
            }
        }
    }
    Rect::new(x0, y0, x1, y1)
}

/// Measured shift `(dx, dy)` of a single lit cell `cell` on a black canvas.
fn measured_shift(s: &Surface, canvas: Rect, cell: Rect) -> (i32, i32) {
    let lit = lit_bounds(s, canvas);
    let dx = if lit.x0 < cell.x0 { lit.x0 - cell.x0 } else { lit.x1 - cell.x1 };
    let dy = if lit.y0 < cell.y0 { lit.y0 - cell.y0 } else { lit.y1 - cell.y1 };
    (dx, dy)
}

#[test]
fn white_cell_shifts_by_measured_formula_at_depth_30_and_100() {
    let canvas = Rect::new(0, 0, 256, 256);

    // Depth 30, white cell at (192, 192): (192 - 128) * 30 / 160 = 12 px.
    let cell_30 = Rect::new(192, 192, 224, 224);
    let out_30 = apply_in(&rgb8_with_white_cell(canvas, cell_30), &blocks(32.0, 30.0), canvas, canvas, None, canvas);
    let shift_30 = measured_shift(&out_30, canvas, cell_30);
    assert!((shift_30.0 - 12).abs() <= 1 && (shift_30.1 - 12).abs() <= 1, "depth 30 shift {shift_30:?}");

    // Depth 100, white cell at (160, 160): (160 - 128) * 100 / 160 = 20 px.
    let cell_100 = Rect::new(160, 160, 192, 192);
    let out_100 = apply_in(&rgb8_with_white_cell(canvas, cell_100), &blocks(32.0, 100.0), canvas, canvas, None, canvas);
    let shift_100 = measured_shift(&out_100, canvas, cell_100);
    assert!((shift_100.0 - 20).abs() <= 1 && (shift_100.1 - 20).abs() <= 1, "depth 100 shift {shift_100:?}");
}

#[test]
fn centre_corner_cell_stays_put_and_left_or_above_cells_move_left_or_up() {
    let canvas = Rect::new(0, 0, 256, 256);
    let params = blocks(32.0, 60.0);

    // Top-left corner at image centre (128, 128): does not move at all.
    let centre_cell = Rect::new(128, 128, 160, 160);
    let src_centre = rgb8_with_white_cell(canvas, centre_cell);
    let out_centre = apply_in(&src_centre, &params, canvas, canvas, None, canvas);
    assert_eq!(out_centre.read_region(canvas), src_centre.read_region(canvas), "centre-corner cell must not move");

    // Left of centre: moves left, not vertically.
    let left_cell = Rect::new(64, 128, 96, 160);
    let out_left = apply_in(&rgb8_with_white_cell(canvas, left_cell), &params, canvas, canvas, None, canvas);
    let shift_left = measured_shift(&out_left, canvas, left_cell);
    assert!(shift_left.0 < 0 && shift_left.1 == 0, "left cell shift {shift_left:?}");

    // Above centre: moves up, not horizontally.
    let above_cell = Rect::new(128, 64, 160, 96);
    let out_above = apply_in(&rgb8_with_white_cell(canvas, above_cell), &params, canvas, canvas, None, canvas);
    let shift_above = measured_shift(&out_above, canvas, above_cell);
    assert!(shift_above.0 == 0 && shift_above.1 < 0, "above cell shift {shift_above:?}");
}

#[test]
fn shift_does_not_depend_on_image_size() {
    let params = blocks(16.0, 30.0);

    // 32 px right of and below centre in a 128 x 128 image -> (96, 96).
    let small = Rect::new(0, 0, 128, 128);
    let small_cell = Rect::new(96, 96, 112, 112);
    let out_small = apply_in(&rgb8_with_white_cell(small, small_cell), &params, small, small, None, small);
    let shift_small = measured_shift(&out_small, small, small_cell);

    // 32 px right of and below centre in a 256 x 256 image -> (160, 160).
    let large = Rect::new(0, 0, 256, 256);
    let large_cell = Rect::new(160, 160, 176, 176);
    let out_large = apply_in(&rgb8_with_white_cell(large, large_cell), &params, large, large, None, large);
    let shift_large = measured_shift(&out_large, large, large_cell);

    assert!((shift_small.0 - 6).abs() <= 1 && (shift_small.1 - 6).abs() <= 1, "128x128 shift {shift_small:?}");
    assert_eq!(shift_small, shift_large, "same distance from centre must give same shift");
}

#[test]
fn depth_1_changes_pixels_near_a_corner() {
    let canvas = Rect::new(0, 0, 256, 256);
    let corner = Rect::new(0, 0, 32, 32);
    let src = rgb8_with_white_cell(canvas, corner);
    let out = apply_in(&src, &blocks(32.0, 1.0), canvas, canvas, None, canvas);
    assert_ne!(out.read_region(canvas), src.read_region(canvas), "depth 1 must change at least some pixels");
}

#[test]
fn tiling_is_independent_at_depth_255() {
    let canvas = Rect::new(0, 0, 256, 256);
    let mut src = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, false));
    src.fill_rect(canvas, &[0.0, 0.0, 0.0]);
    src.fill_rect(Rect::new(160, 160, 192, 192), &[1.0, 1.0, 1.0]);
    src.fill_rect(Rect::new(64, 64, 96, 96), &[0.6, 0.8, 0.4]);
    let params = blocks(32.0, 255.0);

    let reference = apply_tiled(&src, &params, canvas, canvas, None, 512, Some(canvas)).read_region(canvas);
    for tile in [17, 64, 128] {
        let tiled = apply_tiled(&src, &params, canvas, canvas, None, tile, Some(canvas)).read_region(canvas);
        assert_eq!(tiled, reference, "tile size {tile} differed from single-tile result at depth 255");
    }
}

#[test]
fn large_image_at_depth_255_completes_and_shifts_far_block() {
    let canvas = Rect::new(0, 0, 1024, 1024);
    let cell = Rect::new(640, 640, 672, 672); // 128 px from centre (512, 512); shift = 128 * 255 / 160 = 204 px.
    let src = rgb8_with_white_cell(canvas, cell);
    let out = apply_in(&src, &blocks(32.0, 255.0), canvas, canvas, None, canvas);
    let shift = measured_shift(&out, canvas, cell);
    assert!((shift.0 - 204).abs() <= 1 && (shift.1 - 204).abs() <= 1, "large image depth 255 shift {shift:?}");
}

#[test]
fn pyramids_stay_within_their_cells() {
    let canvas = Rect::new(0, 0, 256, 256);
    let cell = Rect::new(192, 192, 224, 224);
    let src = rgb8_with_white_cell(canvas, cell);
    let params =
        FilterParams::Extrude { kind: ExtrudeType::Pyramids, size: 32.0, depth: 100.0, level_based: true, solid_front: false, mask_incomplete: false, seed: 1 };
    let out = apply_in(&src, &params, canvas, canvas, None, canvas);
    assert_eq!(lit_bounds(&out, canvas), cell, "pyramids must not shift outside their cell");
}

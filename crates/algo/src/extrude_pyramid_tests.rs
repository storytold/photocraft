//! #29799: Extrude Pyramids shades each face by its height factor and moves the tip away from the image centre.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{ExtrudeType, FilterParams, apply_in};

fn rgb(sample: SampleType, canvas: Rect, fill: [f32; 3], cell: Option<(Rect, [f32; 3])>) -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, sample, false));
    s.fill_rect(canvas, &fill);
    if let Some((r, c)) = cell {
        s.fill_rect(r, &c);
    }
    s
}

fn rgb8(canvas: Rect, fill: [f32; 3], cell: Option<(Rect, [f32; 3])>) -> Surface {
    rgb(SampleType::U8, canvas, fill, cell)
}

fn pyramids(size: f32, depth: f32, level_based: bool) -> FilterParams {
    FilterParams::Extrude { kind: ExtrudeType::Pyramids, size, depth, level_based, solid_front: false, mask_incomplete: false, seed: 1 }
}

fn level(s: &Surface, x: i32, y: i32) -> i32 {
    (s.pixel(x, y)[0] * 255.0).round() as i32
}

/// Measure a cell's pyramid tip `(tx, ty)` from the extents of its four faces (`Top > Left > Right > Bottom`).
fn measured_tip(out: &Surface, cell: Rect) -> (f32, f32) {
    let mut vals: Vec<i32> = (cell.y0..cell.y1).flat_map(|y| (cell.x0..cell.x1).map(move |x| level(out, x, y))).collect();
    vals.sort_unstable();
    vals.dedup();
    assert_eq!(vals.len(), 4, "expected 4 distinct face levels in {cell:?}, got {vals:?}");
    let (bottom, right, left, top) = (vals[0], vals[1], vals[2], vals[3]);
    let mut left_x = cell.x0;
    let mut right_x = cell.x1 - 1;
    let mut top_y = cell.y0;
    let mut bottom_y = cell.y1 - 1;
    for y in cell.y0..cell.y1 {
        for x in cell.x0..cell.x1 {
            let v = level(out, x, y);
            if v == left {
                left_x = left_x.max(x);
            } else if v == right {
                right_x = right_x.min(x);
            } else if v == top {
                top_y = top_y.max(y);
            } else if v == bottom {
                bottom_y = bottom_y.min(y);
            }
        }
    }
    ((left_x + right_x + 1) as f32 / 2.0, (top_y + bottom_y + 1) as f32 / 2.0)
}

#[test]
fn flat_grey_faces_match_measured_shades_independent_of_size() {
    let canvas = Rect::new(0, 0, 64, 64);
    let grey = 128.0 / 255.0;
    let s = rgb8(canvas, [grey; 3], None);
    for size in [16.0, 32.0] {
        let out = &apply_in(&s, &pyramids(size, 30.0, true), canvas, canvas, None, canvas);
        let cs = size as i32;
        let cell = Rect::new(0, 0, cs, cs);
        let mut levels: Vec<i32> = (cell.y0..cell.y1).flat_map(|y| (cell.x0..cell.x1).map(move |x| level(out, x, y))).collect();
        levels.sort_unstable();
        levels.dedup();
        // Bottom, right, left, top: 95, 102, 111, 149 (within 2 levels).
        let expected = [95, 102, 111, 149];
        assert_eq!(levels.len(), 4, "size {size}: {levels:?}");
        for (got, want) in levels.iter().zip(expected) {
            assert!((got - want).abs() <= 2, "size {size}: got {levels:?}, expected {expected:?}");
        }
        // Check face orientation: top is brightest, bottom darkest, left brighter than right.
        let mid = cs / 2;
        assert!((level(out, mid, 1) - 149).abs() <= 2, "top face");
        assert!((level(out, 1, mid) - 111).abs() <= 2, "left face");
        assert!((level(out, cs - 2, mid) - 102).abs() <= 2, "right face");
        assert!((level(out, mid, cs - 2) - 95).abs() <= 2, "bottom face");
    }
}

#[test]
fn pyramid_tips_lean_away_from_image_centre_proportional_to_depth() {
    let canvas = Rect::new(0, 0, 256, 256);
    let br_cell = Rect::new(192, 192, 224, 224);
    let s = rgb8(canvas, [0.0; 3], Some((br_cell, [1.0; 3])));

    let out10 = apply_in(&s, &pyramids(32.0, 10.0, true), canvas, canvas, None, canvas);
    let tip10 = measured_tip(&out10, br_cell);
    let shift10 = (tip10.0 - 208.0, tip10.1 - 208.0);
    assert!((shift10.0 - 5.0).abs() <= 2.0 && (shift10.1 - 5.0).abs() <= 2.0, "depth 10 shift {shift10:?}");

    let out20 = apply_in(&s, &pyramids(32.0, 20.0, true), canvas, canvas, None, canvas);
    let tip20 = measured_tip(&out20, br_cell);
    let shift20 = (tip20.0 - 208.0, tip20.1 - 208.0);
    assert!((shift20.0 - 10.0).abs() <= 2.0 && (shift20.1 - 10.0).abs() <= 2.0, "depth 20 shift {shift20:?}");
    assert!(shift20.0 > shift10.0 && shift20.1 > shift10.1, "larger depth moves tip further");

    // Cells left of and above the centre lean left and up.
    let tl_cell = Rect::new(0, 0, 32, 32);
    let s_tl = rgb8(canvas, [0.0; 3], Some((tl_cell, [1.0; 3])));
    let out_tl = apply_in(&s_tl, &pyramids(32.0, 20.0, true), canvas, canvas, None, canvas);
    let tip_tl = measured_tip(&out_tl, tl_cell);
    assert!(tip_tl.0 < 16.0 && tip_tl.1 < 16.0, "top-left tip {tip_tl:?} should lean left and up");

    // Far from the centre, more depth still moves the tip once it nears the edge of its cell.
    let tip_at = |depth: f32| measured_tip(&apply_in(&s_tl, &pyramids(32.0, depth, true), canvas, canvas, None, canvas), tl_cell);
    let (tip18, tip20) = (tip_at(18.0), tip_at(20.0));
    assert!(tip20.0 < tip18.0 && tip20.1 < tip18.1, "depth 18 {tip18:?}, depth 20 {tip20:?}");
}

#[test]
fn higher_cells_have_stronger_face_contrast_and_depth_255_stays_in_bounds() {
    let canvas = Rect::new(0, 0, 64, 32);
    let dark = Rect::new(0, 0, 32, 32);
    let bright = Rect::new(32, 0, 64, 32);
    let s = rgb8(canvas, [0.25; 3], Some((bright, [0.75; 3])));
    let out = apply_in(&s, &pyramids(32.0, 30.0, true), canvas, canvas, None, canvas);

    let ratio = |cell: Rect, y: i32, base: f32| out.pixel(cell.x0 + 16, y)[0] / base;
    // Higher cell has lighter top face and darker bottom face relative to its average colour.
    assert!(ratio(bright, 1, 0.75) > ratio(dark, 1, 0.25), "bright top ratio > dark top ratio");
    assert!(ratio(bright, 30, 0.75) < ratio(dark, 30, 0.25), "bright bottom ratio < dark bottom ratio");

    // Depth 255 keeps all channels in [0, 1] and never overflows into neighbouring cells. F32 keeps
    // the renderer's own values, which U8 encoding would clamp.
    let max_canvas = Rect::new(0, 0, 256, 256);
    let corner = Rect::new(224, 224, 256, 256);
    let s255_black = rgb(SampleType::F32, max_canvas, [0.0; 3], Some((corner, [1.0; 3])));
    let out255_black = apply_in(&s255_black, &pyramids(32.0, 255.0, true), max_canvas, max_canvas, None, max_canvas);
    for y in max_canvas.y0..max_canvas.y1 {
        for x in max_canvas.x0..max_canvas.x1 {
            let p = out255_black.pixel(x, y);
            assert!(p.iter().all(|v| v.is_finite() && (0.0..=1.0).contains(v)), "out of bounds at ({x},{y}): {p:?}");
            if !corner.contains(x, y) {
                assert_eq!(p[..3], [0.0, 0.0, 0.0], "corner cell leaked into ({x},{y}): {p:?}");
            }
        }
    }
    let s255_grey = rgb(SampleType::F32, max_canvas, [0.5; 3], None);
    let out255_grey = apply_in(&s255_grey, &pyramids(32.0, 255.0, true), max_canvas, max_canvas, None, max_canvas);
    assert!(out255_grey.read_region(max_canvas).iter().all(|v| v.is_finite() && (0.0..=1.0).contains(v)));
}

/// Sorted distinct red levels in `cell`.
fn face_levels(out: &Surface, cell: Rect) -> Vec<i32> {
    let mut levels: Vec<i32> = (cell.y0..cell.y1).flat_map(|y| (cell.x0..cell.x1).map(move |x| level(out, x, y))).collect();
    levels.sort_unstable();
    levels.dedup();
    levels
}

#[test]
fn depth_255_keeps_four_distinct_ordered_faces() {
    // A single centred cell: bottom < right < left < top, none black and none white.
    let canvas = Rect::new(0, 0, 32, 32);
    let s = rgb8(canvas, [128.0 / 255.0; 3], None);
    let out = apply_in(&s, &pyramids(32.0, 255.0, true), canvas, canvas, None, canvas);
    let levels = face_levels(&out, canvas);
    assert_eq!(levels.len(), 4, "{levels:?}");
    assert!(levels[0] > 0 && levels[3] < 255, "{levels:?}");
    let faces = [level(&out, 16, 1), level(&out, 1, 16), level(&out, 30, 16), level(&out, 16, 30)];
    assert!(faces[0] > faces[1] && faces[1] > faces[2] && faces[2] > faces[3], "top, left, right, bottom: {faces:?}");

    // Brighter cells rise higher, and their faces stay visibly apart too.
    for grey in [64.0, 191.0, 255.0] {
        let s = rgb8(canvas, [grey / 255.0; 3], None);
        let out = apply_in(&s, &pyramids(32.0, 255.0, true), canvas, canvas, None, canvas);
        let faces = [level(&out, 16, 1), level(&out, 1, 16), level(&out, 30, 16), level(&out, 16, 30)];
        assert!(faces.windows(2).all(|w| w[0] - w[1] > 4), "grey {grey}: top, left, right, bottom: {faces:?}");
    }

    // Off-centre cells of a larger grey image keep visible detail instead of turning black.
    let big = Rect::new(0, 0, 256, 256);
    let s = rgb8(big, [128.0 / 255.0; 3], None);
    let out = apply_in(&s, &pyramids(32.0, 255.0, true), big, big, None, big);
    for cell in [Rect::new(0, 0, 32, 32), Rect::new(224, 0, 256, 32), Rect::new(0, 224, 32, 256), Rect::new(224, 224, 256, 256)] {
        let levels = face_levels(&out, cell);
        assert!(levels.len() >= 4 && levels[0] > 0, "cell {cell:?}: {levels:?}");
    }
}

#[test]
fn small_cell_far_from_centre_of_large_image_keeps_all_faces() {
    // The top-middle cell is 800 px from the centre, so an unbounded tip would sit far outside it.
    let canvas = Rect::new(0, 0, 1608, 1608);
    let s = rgb8(canvas, [128.0 / 255.0; 3], None);
    let cell = Rect::new(800, 0, 808, 8);
    let out = apply_in(&s, &pyramids(8.0, 30.0, true), cell, canvas, None, canvas);
    let levels = face_levels(&out, cell);
    assert!(levels.len() >= 3, "cell must not be a flat rectangle: {levels:?}");
    let (tip_x, tip_y) = measured_tip(&out, cell);
    assert!(tip_y < 4.0, "tip still leans up, got {tip_y}");
    assert!((tip_x - 804.0).abs() <= 1.0, "tip x {tip_x}");
}

#[test]
fn tiled_output_matches_whole_image_and_blocks_stay_unchanged() {
    let canvas = Rect::new(0, 0, 64, 64);
    let s = rgb8(canvas, [128.0 / 255.0; 3], Some((Rect::new(32, 32, 64, 64), [200.0 / 255.0; 3])));
    let p = pyramids(16.0, 30.0, true);
    let whole = apply_in(&s, &p, canvas, canvas, None, canvas);
    for tile in [Rect::new(0, 0, 32, 32), Rect::new(32, 0, 64, 32), Rect::new(0, 32, 32, 64), Rect::new(32, 32, 64, 64), Rect::new(11, 7, 45, 53)] {
        let part = apply_in(&s, &p, tile, canvas, None, canvas);
        assert_eq!(part.read_region(tile), whole.read_region(tile), "tile {tile:?}");
    }

    // Blocks keep their pixels: two front faces of each colour, then a top and a left side.
    let p =
        FilterParams::Extrude { kind: ExtrudeType::Blocks, size: 16.0, depth: 30.0, level_based: true, solid_front: false, mask_incomplete: false, seed: 1 };
    let blocks = apply_in(&s, &p, canvas, canvas, None, canvas);
    let got = [(8, 8), (24, 24), (40, 40), (56, 56), (63, 48), (48, 63)].map(|(x, y)| level(&blocks, x, y));
    assert_eq!(got, [128, 128, 200, 200, 225, 187], "Blocks pixels");
}

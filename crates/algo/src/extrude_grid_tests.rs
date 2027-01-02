//! Extrude's grid is centred in the image (#29792): the first grid line is at half of what whole
//! cells leave over, rounded down, so cut-off cells are shared between both edges.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{ExtrudeType, FilterParams, apply_in};

const GREY: [f32; 3] = [0.5; 3];

fn rgb(area: Rect, px: impl Fn(i32, i32) -> [f32; 3]) -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, false));
    let data: Vec<f32> = (area.y0..area.y1).flat_map(|y| (area.x0..area.x1).map(move |x| (x, y))).flat_map(|(x, y)| px(x, y)).collect();
    s.write_region(area, &data);
    s
}

fn extrude(kind: ExtrudeType, size: f32, depth: f32, mask_incomplete: bool) -> FilterParams {
    FilterParams::Extrude { kind, size, depth, level_based: true, solid_front: true, mask_incomplete, seed: 3 }
}

fn run(s: &Surface, p: &FilterParams, image: Rect) -> Surface {
    apply_in(s, p, image, image, None, image)
}

/// Pyramids shade every whole cell of a flat grey image and leave cut-off cells alone. Returns
/// the columns and rows, from the image's corner, that hold a changed pixel.
fn changed_by_whole_cells(image: Rect, size: f32) -> (Vec<i32>, Vec<i32>) {
    let out = run(&rgb(image, |_, _| GREY), &extrude(ExtrudeType::Pyramids, size, 30.0, true), image);
    let changed = |x: i32, y: i32| out.pixel(x, y)[..] != GREY[..];
    let columns = (image.x0..image.x1).filter(|&x| (image.y0..image.y1).any(|y| changed(x, y))).map(|x| x - image.x0).collect();
    let rows = (image.y0..image.y1).filter(|&y| (image.x0..image.x1).any(|x| changed(x, y))).map(|y| y - image.y0).collect();
    (columns, rows)
}

#[test]
fn whole_cells_sit_in_the_middle_of_each_side() {
    // Side at Size 30, and the first and last changed column/row under Mask Incomplete Blocks
    // (cells ending exactly at the right/bottom edge are treated as incomplete, #29803).
    let sides = [(200, 10, 190), (250, 5, 245), (241, 0, 240), (120, 0, 90)];
    for (i, &(w, x0, x1)) in sides.iter().enumerate() {
        // Another side for the height, so neither axis can borrow the other's start.
        let (h, y0, y1) = sides[(i + 1) % sides.len()];
        for (left, top) in [(0, 0), (-37, -411)] {
            let (columns, rows) = changed_by_whole_cells(Rect::new(left, top, left + w, top + h), 30.0);
            assert_eq!(columns, (x0..x1).collect::<Vec<_>>(), "{w} x {h} at {left}, {top}");
            assert_eq!(rows, (y0..y1).collect::<Vec<_>>(), "{w} x {h} at {left}, {top}");
        }
    }
}

#[test]
fn a_cell_larger_than_the_image_gives_four_that_meet_in_the_middle() {
    let image = Rect::new(0, 0, 200, 120);
    // One colour per quarter. Without depth a solid block is its cell's average, so each quarter
    // keeps its colour only if it is a cell of its own.
    let source = rgb(image, |x, y| [if x < 100 { 0.25 } else { 0.75 }, if y < 60 { 0.25 } else { 0.75 }, 0.5]);
    let out = run(&source, &extrude(ExtrudeType::Blocks, 255.0, 0.0, false), image);
    assert_eq!(out.read_region(image), source.read_region(image));
}

#[test]
fn default_one_selection_uses_selected_coverage_as_mask_edge() {
    let image = Rect::new(0, 0, 64, 64);
    let inner = Rect::new(16, 16, 48, 48);
    let mut selection = Surface::with_default(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false), &[1.0]);
    for y in image.y0..image.y1 {
        for x in image.x0..image.x1 {
            if !inner.contains(x, y) {
                selection.write_pixel(x, y, &[0.0]);
            }
        }
    }
    let source = rgb(image, |_, _| GREY);
    let out = apply_in(&source, &extrude(ExtrudeType::Pyramids, 16.0, 30.0, true), image, image, Some(&selection), image);
    let changed = |r: Rect| (r.y0..r.y1).any(|y| (r.x0..r.x1).any(|x| out.pixel(x, y)[..] != GREY[..]));
    assert!(changed(Rect::new(16, 16, 32, 32)), "complete interior cell should be extruded");
    assert!(!changed(Rect::new(32, 16, 48, 32)), "cell ending at the right selection edge must stay unchanged");
    assert!(!changed(Rect::new(16, 32, 32, 48)), "cell ending at the bottom selection edge must stay unchanged");
    assert!(!changed(Rect::new(32, 32, 48, 48)), "corner cell ending at selection edges must stay unchanged");
}

//! #29794: the sides of Extrude blocks are the cell's average colour times one factor per side.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{ExtrudeType, FilterParams, apply_in};

const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 64, y1: 64 };

/// A flat image of `color` extruded into blocks: the levels of every pixel, 0 to 255.
fn blocks(color: [f32; 3]) -> impl Fn(i32, i32) -> [i32; 3] {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, false));
    s.fill_rect(CANVAS, &color.map(|v| v / 255.0));
    let params =
        FilterParams::Extrude { kind: ExtrudeType::Blocks, size: 16.0, depth: 30.0, level_based: true, solid_front: false, mask_incomplete: false, seed: 0 };
    let out = apply_in(&s, &params, CANVAS, CANVAS, None, CANVAS);
    move |x, y| {
        let p = out.pixel(x, y);
        [0, 1, 2].map(|c| (p[c] * 255.0).round() as i32)
    }
}

/// Every colour other than the front's in this part of the image, away from the cells in its middle rows
/// and columns.
fn sides(px: &impl Fn(i32, i32) -> [i32; 3], front: [i32; 3], part: Rect) -> Vec<[i32; 3]> {
    let mut found: Vec<_> = (part.y0..part.y1).flat_map(|y| (part.x0..part.x1).map(move |x| (x, y))).map(|(x, y)| px(x, y)).filter(|p| *p != front).collect();
    found.sort_unstable();
    found.dedup();
    found
}

#[track_caller]
fn assert_near(found: &[[i32; 3]], measured: &[[i32; 3]], what: &str) {
    assert_eq!(found.len(), measured.len(), "{what}: {found:?}");
    for (a, b) in found.iter().zip(measured) {
        assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() <= 1), "{what}: {found:?}, not {measured:?}");
    }
}

/// A block shows the two sides that face the image centre.
#[test]
fn each_side_has_its_measured_shade() {
    let (left_top, right_top) = (Rect::new(0, 0, 32, 32), Rect::new(32, 0, 64, 32));
    let (left_bottom, right_bottom) = (Rect::new(0, 32, 32, 64), Rect::new(32, 32, 64, 64));
    let grey = blocks([128.0; 3]);
    let front = [128; 3];
    // Right 112, bottom 104, left 120, top 144.
    assert_near(&sides(&grey, front, left_top), &[[104; 3], [112; 3]], "left of and above the centre");
    assert_near(&sides(&grey, front, right_top), &[[104; 3], [120; 3]], "right of and above the centre");
    assert_near(&sides(&grey, front, left_bottom), &[[112; 3], [144; 3]], "left of and below the centre");
    assert_near(&sides(&grey, front, right_bottom), &[[120; 3], [144; 3]], "right of and below the centre");

    let orange = blocks([255.0, 128.0, 0.0]);
    let front = [255, 128, 0];
    assert_near(&sides(&orange, front, left_top), &[[207, 104, 0], [223, 112, 0]], "orange, left of and above the centre");
    // The top side is lighter, and its red stays at the limit.
    assert_near(&sides(&orange, front, right_bottom), &[[239, 120, 0], [255, 144, 0]], "orange, right of and below the centre");
}

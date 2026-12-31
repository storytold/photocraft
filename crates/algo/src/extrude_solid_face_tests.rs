//! #29795: with Solid Front Faces on, the front face of an Extrude block is the whole cell scaled from the image centre, and
//! blocks of one height meet without gaps.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{ExtrudeType, FilterParams};

fn params(size: f32, depth: f32, solid_front: bool) -> FilterParams {
    FilterParams::Extrude { kind: ExtrudeType::Blocks, size, depth, level_based: true, solid_front, mask_incomplete: false, seed: 1 }
}

/// An opaque gray picture of `side` pixels a side.
fn picture(side: i32, level: impl Fn(i32, i32) -> f32) -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, false));
    let px: Vec<f32> = (0..side * side).flat_map(|i| [level(i % side, i / side) / 255.0; 3]).collect();
    s.write_region(Rect::new(0, 0, side, side), &px);
    s
}

fn extruded(s: &Surface, side: i32, params: &FilterParams) -> Vec<f32> {
    let area = Rect::new(0, 0, side, side);
    crate::apply_in(s, params, area, area, None, area).read_region(area)
}

/// A black picture of 256 pixels with one cell of `level` at (192, 192): the columns its front face covers in the middle row.
fn face(level: f32, solid_front: bool) -> [i32; 2] {
    let cell = Rect::new(192, 192, 224, 224);
    let s = picture(256, |x, y| if cell.contains(x, y) { level } else { 0.0 });
    let out = extruded(&s, 256, &params(32.0, 255.0, solid_front));
    let row = |y: i32| (0..256).filter(|x| (out[((y * 256 + x) * 3) as usize] * 255.0 - level).abs() < 0.5).collect::<Vec<_>>();
    let columns = row(212);
    [columns[0], columns[columns.len() - 1] + 1]
}

#[test]
fn a_flat_picture_stays_as_it_is() {
    let s = picture(64, |_, _| 128.0);
    let area = Rect::new(0, 0, 64, 64);
    assert_eq!(extruded(&s, 64, &params(16.0, 30.0, true)), s.read_region(area));
    assert_ne!(extruded(&s, 64, &params(16.0, 30.0, false)), s.read_region(area), "the sides show without solid faces");
}

/// Pixel centres that lie on the edge between two faces belong to one of them, whichever way the sums round.
#[test]
fn equally_high_blocks_leave_no_seam() {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, false));
    let (area, band) = (Rect::new(0, 0, 1200, 900), Rect::new(0, 440, 1200, 460));
    s.write_region(area, &vec![1.0; 1200 * 900 * 3]);
    let out = crate::apply_in(&s, &params(100.0, 155.0, true), band, area, None, area).read_region(band);
    let seams: Vec<usize> = out.iter().enumerate().filter(|(_, value)| **value != 1.0).map(|(i, _)| i / 3 % 1200).collect();
    assert!(seams.is_empty(), "columns {seams:?}");
}

#[test]
fn the_face_is_the_cell_scaled_from_the_centre() {
    let ([left, right], [low_left, low_right]) = (face(255.0, true), face(128.0, true));
    assert!(right - left > low_right - low_left && low_right - low_left > 32, "a higher block has a larger face");
    // Both edges move away from the centre by the same factor, within a pixel.
    let factor = f64::from(right - 128) / f64::from(224 - 128);
    assert!(factor > 1.0 && (f64::from(left - 128) - f64::from(192 - 128) * factor).abs() <= 1.0, "{left} {right}");
    // Without solid faces the face keeps the size of the cell, within a pixel at its moved edges.
    let [left, right] = face(255.0, false);
    assert!((right - left - 32).abs() <= 1, "{left} {right}");
}

#[test]
fn the_tiles_do_not_show() {
    let s = picture(300, |x, y| ((x * 7 + y * 13) % 256) as f32);
    let area = Rect::new(0, 0, 300, 300);
    for (size, depth) in [(16.0, 30.0), (255.0, 255.0), (2.0, 255.0)] {
        let params = params(size, depth, true);
        let whole = crate::apply_in(&s, &params, area, area, None, area);
        for part in [Rect::new(0, 0, 97, 300), Rect::new(97, 101, 230, 300)] {
            assert_eq!(crate::apply_in(&s, &params, part, area, None, area).read_region(part), whole.read_region(part), "size {size}, {part:?}");
        }
    }
}

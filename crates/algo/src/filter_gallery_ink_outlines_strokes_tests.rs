//! Outlines and diagonal strokes of Ink Outlines, independent of the tone stretch (#28566).
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const B: Rect = Rect::new(0, 0, 128, 128);

fn ink(s: &Surface, length: f32, dark: f32, tile: i32) -> Vec<f32> {
    let mut e = GalleryEffect::new(GalleryFilter::InkOutlines);
    e.set("strokeLength", length);
    e.set("darkIntensity", dark);
    apply_tiled(s, &FilterParams::FilterGallery { effects: vec![e] }, B, B, None, tile, Some(B)).read_region(B)
}

#[test]
fn the_coloured_rims_survive_zero_dark_intensity_and_leave_alpha_alone() {
    let mut s = Surface::new(PixelFormat::RGBA8);
    s.fill_rect(B, &[0.65, 0.35, 0.25, 0.5]);
    s.fill_rect(Rect::new(64, 0, 128, 128), &[0.35, 0.65, 0.25, 1.0]);
    let input = s.read_region(B);
    for dark in [0.0, 20.0, 50.0] {
        let out = ink(&s, 4.0, dark, 128);
        for (p, q) in out.as_chunks::<4>().0.iter().zip(input.as_chunks::<4>().0) {
            assert_eq!(p[3], q[3]);
        }
        let row = out.as_chunks::<4>().0;
        assert!(row[63][0] > row[58][0] + 0.1 && row[63][1] < row[58][1] - 0.1);
        assert!(row[64][0] < row[69][0] - 0.1 && row[64][1] > row[69][1] + 0.1);
        assert_eq!(row[60], row[20]);
        assert_eq!(row[67], row[100]);
    }
}

fn gray() -> Surface {
    Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false))
}

#[test]
fn long_strokes_cut_two_opposite_corners_with_a_sharp_diagonal() {
    let mut s = gray();
    s.fill_rect(Rect::new(32, 32, 96, 96), &[1.0]);
    let short = ink(&s, 1.0, 20.0, 128);
    let long = ink(&s, 50.0, 20.0, 128);
    assert!(long == ink(&s, 50.0, 20.0, 19));
    let at = |x: usize, y: usize| long[128 * y + x];
    assert!(short[40 * 128 + 40] > 0.95 && at(40, 40) < 0.05 && at(87, 87) < 0.05);
    assert!(at(40, 87) > 0.95 && at(87, 40) > 0.95);
    // Moving down moves the start of the white area to the left.
    let first = |y| (34..64).find(|&x| at(x, y) > 0.95).expect("white after cut");
    assert!(first(38) > first(48) + 6);
    assert!(at(first(38) - 1, 38) < 0.05);
}

#[test]
fn the_longest_strokes_keep_black_and_white_checks_in_both_extremes() {
    let mut s = gray();
    for y in 0..16 {
        for x in 0..16 {
            if (x + y) % 2 == 1 {
                s.fill_rect(Rect::new(8 * x, 8 * y, 8 * x + 8, 8 * y + 8), &[1.0]);
            }
        }
    }
    for length in [4.0, 50.0] {
        let out = ink(&s, length, 20.0, 128);
        let dark = out.iter().filter(|&&v| v < 0.08).count();
        let light = out.iter().filter(|&&v| v > 0.92).count();
        assert!(dark > out.len() / 3 && light > out.len() / 3);
        assert!(dark + light > out.len() * 4 / 5);
    }
}

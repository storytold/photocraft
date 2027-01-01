//! Direction of the relief, crack coverage and colour in Craquelure (#28834).
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const B: Rect = Rect::new(0, 0, 128, 128);

fn cracks(s: &Surface, spacing: f32, depth: f32, brightness: f32, tile: i32) -> Vec<f32> {
    let mut e = GalleryEffect::new(GalleryFilter::Craquelure);
    e.set("crackSpacing", spacing);
    e.set("crackDepth", depth);
    e.set("crackBrightness", brightness);
    let params = FilterParams::FilterGallery { effects: vec![e] };
    apply_tiled(s, &params, B, B, None, tile, Some(B)).read_region(B)
}

fn gray(level: f32) -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    s.fill_rect(B, &[level]);
    s
}

#[test]
fn rims_lie_below_the_grooves_and_wider_spacing_leaves_more_flat_area() {
    let s = gray(0.5);
    let out = cracks(&s, 15.0, 6.0, 9.0, 128);
    let mut below = 0;
    let mut above = 0;
    for (&a, &b) in out.iter().zip(&out[256..]) {
        below += usize::from(a < 0.25 && b > 0.75);
        above += usize::from(a > 0.75 && b < 0.25);
    }
    assert!(below > out.len() / 25 && below > above * 2, "below {below}, above {above}");
    let flat = |p: &[f32]| p.iter().filter(|&&v| (v - 0.5).abs() < 0.01).count();
    assert!(flat(&out) > out.len() / 3);
    assert!(flat(&cracks(&s, 100.0, 6.0, 9.0, 128)) > flat(&out));
}

#[test]
fn zero_depth_still_embosses_horizontal_edges_but_leaves_vertical_edges_alone() {
    let mut s = gray(0.5);
    s.fill_rect(Rect::new(0, 0, 64, 32), &[1.0]);
    s.fill_rect(Rect::new(64, 0, 128, 32), &[0.0]);
    let out = cracks(&s, 15.0, 0.0, 9.0, 128);
    assert!(out == cracks(&s, 15.0, 0.0, 9.0, 17));
    assert!(cracks(&s, 15.0, 6.0, 9.0, 128) == cracks(&s, 15.0, 6.0, 9.0, 17));
    let input = s.read_region(B);
    for (y, row) in out.as_chunks::<128>().0.iter().enumerate() {
        if (32..34).contains(&y) {
            assert!(row[..64].iter().all(|&v| v < 0.1));
            assert!(row[64..].iter().all(|&v| v > 0.9));
        } else {
            assert_eq!(row, &input[y * 128..(y + 1) * 128]);
        }
    }
}

#[test]
fn crack_brightness_changes_only_the_grooves_on_white_and_keeps_black_black() {
    let s = gray(1.0);
    let dark = cracks(&s, 15.0, 6.0, 0.0, 128);
    assert!(dark.contains(&0.0));
    assert!(dark.iter().filter(|&&v| v == 1.0).count() > dark.len() / 2);
    assert!(cracks(&s, 15.0, 6.0, 10.0, 128).iter().all(|&v| v == 1.0));
    assert!(cracks(&gray(0.0), 15.0, 10.0, 10.0, 128).iter().all(|&v| v == 0.0));
    let mut edge = gray(0.0);
    edge.fill_rect(Rect::new(0, 0, 128, 64), &[0.5]);
    let deep = cracks(&edge, 15.0, 10.0, 0.0, 128);
    assert!(deep[64 * 128..].iter().all(|&v| v == 0.0));
}

#[test]
fn colour_stored_under_transparency_casts_no_edge_onto_the_visible_rows_below() {
    let band = |stored: f32| {
        let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
        s.fill_rect(B, &[0.5, 0.5, 0.5, 1.0]);
        s.fill_rect(Rect::new(0, 0, 128, 32), &[stored, stored, stored, 0.0]);
        s
    };
    for depth in [0.0, 6.0] {
        let (black, white) = (band(0.0), band(1.0));
        let (a, b) = (cracks(&black, 15.0, depth, 9.0, 128), cracks(&white, 15.0, depth, 9.0, 128));
        assert!(a[32 * 128 * 4..] == b[32 * 128 * 4..], "depth {depth}");
        if depth == 0.0 {
            assert!(a[32 * 128 * 4..] == black.read_region(B)[32 * 128 * 4..]);
        }
    }
}

#[test]
fn at_minimum_spacing_the_floor_has_one_darker_shade_of_the_input_colour() {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    s.fill_rect(B, &[0.8, 0.2, 0.2, 0.5]);
    let out = cracks(&s, 2.0, 6.0, 9.0, 128);
    let [r, g, b, a] = out.as_chunks::<4>().0[0];
    assert!((0.55..0.75).contains(&r) && (g * 4.0 - r).abs() < 0.02 && g == b);
    assert_eq!(a, s.read_region(B)[3]);
    assert!(out.as_chunks::<4>().0.iter().all(|p| *p == [r, g, b, a]));
}

#[test]
fn values_above_white_keep_their_channels_at_zero_depth_and_cast_no_shadow_rim() {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, false));
    s.fill_rect(B, &[2.0, 0.5, 0.25]);
    let flat = cracks(&s, 15.0, 0.0, 9.0, 128);
    assert!(flat.as_chunks::<3>().0.iter().all(|p| *p == [1.0, 0.5, 0.25]));
    let darkest = |level: f32, depth: f32| {
        let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, false));
        s.fill_rect(B, &[level; 3]);
        cracks(&s, 15.0, depth, 9.0, 128).into_iter().fold(f32::INFINITY, f32::min)
    };
    // A highlight above white must not turn the lower rim into a shadow darker than the grooves.
    assert!(darkest(2.0, 6.0) >= darkest(1.0, 6.0));
    assert!(darkest(2.0, 10.0) >= darkest(1.0, 10.0));
}

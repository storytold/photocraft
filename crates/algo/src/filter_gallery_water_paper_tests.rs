//! Water Paper on flat patches, crossed edges and an 8 px checker (#28819).
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const B: Rect = Rect::new(0, 0, 128, 128);

fn paper(src: &Surface, length: f32, brightness: f32, contrast: f32, tile: i32) -> Vec<f32> {
    let mut e = GalleryEffect::new(GalleryFilter::WaterPaper);
    e.set("fiberLength", length);
    e.set("brightness", brightness);
    e.set("contrast", contrast);
    let params = FilterParams::FilterGallery { effects: vec![e] };
    apply_tiled(src, &params, B, B, None, tile, Some(B)).read_region(B)
}

fn gray() -> Surface {
    Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false))
}

#[test]
fn flat_colours_keep_their_ratios_and_blend_only_near_the_edge() {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    s.fill_rect(B, &[0.8, 0.2, 0.2, 0.5]);
    s.fill_rect(Rect::new(64, 0, 128, 128), &[0.2, 0.8, 0.2, 1.0]);
    let input = s.read_region(B);
    for (br, co) in [(60.0, 80.0), (100.0, 80.0), (60.0, 0.0), (60.0, 100.0)] {
        let out = paper(&s, 50.0, br, co, 128);
        let pixels = out.as_chunks::<4>().0;
        for (src, p) in input.as_chunks::<4>().0.iter().zip(pixels) {
            assert_eq!(p[3], src[3]);
        }
        let red = pixels[0];
        assert!(red[0] > 0.45 && (red[1] - 0.25 * red[0]).abs() < 0.01 && red[1] == red[2], "{red:?}");
        for row in pixels.chunks(128) {
            assert!(row[..40].iter().all(|p| *p == red));
            assert!(row[60][1] > red[1] && row[67][0] > red[1]);
        }
    }
}

#[test]
fn hidden_colour_does_not_darken_or_tint_visible_pixels() {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    s.fill_rect(B, &[1.0, 1.0, 1.0, 1.0]);
    s.fill_rect(Rect::new(0, 0, 64, 128), &[0.0, 0.0, 0.0, 0.0]);
    let opaque = paper(&s, 50.0, 60.0, 80.0, 128);
    let mut white = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    white.fill_rect(B, &[1.0, 1.0, 1.0, 1.0]);
    white.fill_rect(Rect::new(0, 0, 64, 128), &[1.0, 1.0, 1.0, 0.0]);
    let reference = paper(&white, 50.0, 60.0, 80.0, 128);
    for (a, b) in opaque.as_chunks::<4>().0.iter().zip(reference.as_chunks::<4>().0) {
        assert_eq!(a[3], b[3]);
        if a[3] > 0.0 {
            assert_eq!(a, b);
        }
    }
    let row = &opaque.as_chunks::<4>().0[..128];
    assert!(row[64..].iter().all(|p| p[..3].iter().all(|&v| v > 0.99)), "{:?}", &row[64..72]);
}

#[test]
fn dark_fibres_run_different_distances_along_both_axes() {
    let mut s = gray();
    s.fill_rect(B, &[1.0]);
    s.fill_rect(Rect::new(0, 0, 64, 64), &[0.0]);
    let short = paper(&s, 3.0, 60.0, 80.0, 128);
    let long = paper(&s, 50.0, 60.0, 80.0, 128);
    assert!(long == paper(&s, 50.0, 60.0, 80.0, 19));
    for vertical in [false, true] {
        let lengths =
            |v: &[f32]| (8..48).map(|p| (64..128).take_while(|&q| v[if vertical { q * 128 + p } else { p * 128 + q }] < 0.5).count()).collect::<Vec<_>>();
        let a = lengths(&short);
        let b = lengths(&long);
        assert!(a.iter().all(|&x| x <= 3), "{a:?}");
        assert!(b.iter().any(|&x| x >= 16) && b.iter().any(|&x| x < 12), "{b:?}");
    }
}

#[test]
fn the_checker_survives_short_fibres_but_darkens_at_the_default() {
    let mut s = gray();
    for y in 0..16 {
        for x in 0..16 {
            if (x + y) % 2 == 1 {
                s.fill_rect(Rect::new(8 * x, 8 * y, 8 * x + 8, 8 * y + 8), &[1.0]);
            }
        }
    }
    let mean = |length| {
        let v = paper(&s, length, 60.0, 80.0, 128);
        v.as_chunks::<128>().0[8..120].iter().map(|row| row[8..120].iter().sum::<f32>()).sum::<f32>() / (112.0 * 112.0)
    };
    assert!(mean(3.0) > 0.3 && mean(15.0) < 0.1);
}

#[test]
fn brightness_and_contrast_reach_both_ends_of_the_range() {
    let mut s = gray();
    for x in 0..128 {
        s.fill_rect(Rect::new(x, 0, x + 1, 128), &[x as f32 / 127.0]);
    }
    assert!(paper(&s, 15.0, 0.0, 80.0, 128).iter().all(|&v| v < 0.02));
    assert!(paper(&s, 15.0, 100.0, 80.0, 128)[0] > 0.45);
    assert!(paper(&s, 15.0, 60.0, 0.0, 128).iter().all(|&v| (0.45..0.55).contains(&v)));
    let hard = paper(&s, 15.0, 60.0, 100.0, 128);
    assert!(hard.iter().filter(|&&v| v == 0.0 || v == 1.0).count() * 100 > hard.len() * 95);
    assert!(hard[48] < 0.1 && hard[64] > 0.9);
}

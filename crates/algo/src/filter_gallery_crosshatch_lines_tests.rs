//! Crosshatch on flat areas, ramps, corners and an 8 px checker (#28542).
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const B: Rect = Rect::new(0, 0, 128, 128);

fn hatch(src: &Surface, length: f32, sharp: f32, strength: f32, tile: i32) -> Vec<f32> {
    let mut e = GalleryEffect::new(GalleryFilter::Crosshatch);
    e.set("strokeLength", length);
    e.set("sharpness", sharp);
    e.set("strength", strength);
    let params = FilterParams::FilterGallery { effects: vec![e] };
    apply_tiled(src, &params, B, B, None, tile, Some(B)).read_region(B)
}

#[test]
fn flat_colours_and_a_ramp_stay_free_of_grain_even_at_full_strength() {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    s.fill_rect(B, &[0.8, 0.2, 0.2, 0.5]);
    for x in 0..128 {
        let v = (x + 64) as f32 / 255.0;
        s.fill_rect(Rect::new(x, 64, x + 1, 128), &[v, v, v, 1.0]);
    }
    let input = s.read_region(B);
    for (length, sharp, strength) in [(9.0, 6.0, 1.0), (50.0, 20.0, 3.0)] {
        let out = hatch(&s, length, sharp, strength, 128);
        assert!(out == hatch(&s, length, sharp, strength, 23));
        for (i, (a, b)) in input.as_chunks::<4>().0.iter().zip(out.as_chunks::<4>().0).enumerate() {
            assert_eq!(a[3], b[3]);
            if i / 128 < 30 {
                assert_eq!(a, b);
            }
            if i / 128 > 96 && (32..96).contains(&(i % 128)) {
                let shift = (a[0] - b[0]) * 255.0;
                assert!((-0.1..7.0).contains(&shift), "{i}: {shift}");
                assert!((b[0] - out[4 * (i - 1)] - 1.0 / 255.0).abs() < 0.0001);
            }
        }
    }
}

#[test]
fn lines_extend_from_corners_in_both_diagonals_as_length_grows() {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    s.fill_rect(B, &[0.35]);
    s.fill_rect(Rect::new(40, 40, 88, 88), &[0.85]);
    let usual = hatch(&s, 9.0, 6.0, 1.0, 128);
    let long = hatch(&s, 50.0, 6.0, 1.0, 128);
    let strong = hatch(&s, 50.0, 6.0, 3.0, 128);
    for mirror in [false, true] {
        let line = |p: &[f32], y: usize| {
            let x = if mirror { 127 - y } else { y };
            let i = y * 128 + x;
            (p[i] - (p[i - 5] + p[i + 5]) * 0.5).abs()
        };
        assert!(line(&usual, 37) > 0.03);
        assert!(line(&usual, 20) < 0.01 && line(&long, 20) > 0.03);
        assert!(line(&strong, 20) > line(&long, 20));
    }
}

#[test]
fn longer_lines_keep_contrast_sharpness_raises_it_and_strength_darkens_the_checker() {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    for y in 0..16 {
        for x in 0..16 {
            if (x + y) % 2 == 1 {
                s.fill_rect(Rect::new(8 * x, 8 * y, 8 * x + 8, 8 * y + 8), &[1.0]);
            }
        }
    }
    let measure = |len, sharp, strength| {
        let p = hatch(&s, len, sharp, strength, 128);
        let middle = || p.as_chunks::<128>().0[32..96].iter().flat_map(|row| &row[32..96]);
        let mean = middle().sum::<f32>() / 4096.0;
        let sd = (middle().map(|&v| (mean - v).powi(2)).sum::<f32>() / 4096.0).sqrt();
        (mean, sd)
    };
    let (mean, contrast) = measure(9.0, 6.0, 1.0);
    assert!(contrast > 0.34, "contrast {contrast}");
    assert!(measure(50.0, 6.0, 1.0).1 > contrast * 0.95);
    assert!(measure(9.0, 0.0, 1.0).1 < contrast * 0.8);
    assert!(measure(9.0, 20.0, 1.0).1 > contrast);
    assert!(measure(9.0, 6.0, 3.0).0 < mean - 0.04);
}

//! Charcoal on flat paper, a step and an 8 px checker (#28781).
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const B: Rect = Rect::new(0, 0, 96, 96);

fn charcoal(s: &Surface, thickness: f32, detail: f32, balance: f32, invert: bool, tile: i32) -> Vec<f32> {
    let mut e = GalleryEffect::new(GalleryFilter::Charcoal);
    e.set("charcoalThickness", thickness);
    e.set("detail", detail);
    e.set("lightDarkBalance", balance);
    if invert {
        std::mem::swap(&mut e.foreground, &mut e.background);
    }
    let params = FilterParams::FilterGallery { effects: vec![e] };
    apply_tiled(s, &params, B, B, None, tile, Some(B)).read_region(B)
}

#[test]
fn flat_tones_and_an_even_ramp_are_clean_paper_at_any_balance() {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    for x in 0..96 {
        s.fill_rect(Rect::new(x, 0, x + 1, 96), &[((x - 16) as f32 / 64.0).clamp(0.0, 1.0)]);
    }
    for balance in [0.0, 50.0, 100.0] {
        assert!(charcoal(&s, 1.0, 5.0, balance, false, 96).iter().all(|&v| v == 1.0));
    }
}

#[test]
fn a_thick_outline_is_on_the_dark_side_and_ignores_hue_and_alpha() {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    s.fill_rect(B, &[0.0, 0.0, 0.0, 0.5]);
    s.fill_rect(Rect::new(48, 0, 96, 96), &[1.0; 4]);
    assert!(charcoal(&s, 1.0, 5.0, 50.0, false, 96).as_chunks::<4>().0.iter().all(|p| p[0] == 1.0));
    let out = charcoal(&s, 7.0, 5.0, 50.0, false, 96);
    assert!(out == charcoal(&s, 7.0, 5.0, 50.0, false, 17));
    let src = s.read_region(B);
    for (i, (a, b)) in src.as_chunks::<4>().0.iter().zip(out.as_chunks::<4>().0).enumerate() {
        assert_eq!(a[3], b[3]);
        let x = i % 96;
        if (40..48).contains(&x) {
            assert!(b[0] < 0.1, "outline missing at {x}");
        } else if !(32..48).contains(&x) {
            assert_eq!(b[0], 1.0, "ink outside outline at {x}");
        }
    }
    s.fill_rect(B, &[0.8, 0.2, 0.2, 1.0]);
    s.fill_rect(Rect::new(48, 0, 96, 96), &[0.2, 0.8, 0.2, 1.0]);
    assert!(charcoal(&s, 7.0, 5.0, 50.0, false, 96).iter().all(|&v| v == 1.0));
}

#[test]
fn fine_detail_draws_separate_rising_strokes_with_adjustable_coverage_and_weight() {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    for y in 0..12 {
        for x in 0..12 {
            if (x + y) % 2 == 1 {
                s.fill_rect(Rect::new(8 * x, 8 * y, 8 * x + 8, 8 * y + 8), &[1.0]);
            }
        }
    }
    let out = charcoal(&s, 1.0, 5.0, 50.0, false, 96);
    let inverse = charcoal(&s, 1.0, 5.0, 50.0, true, 17);
    assert!(out.iter().zip(inverse).all(|(a, b)| (a + b - 1.0).abs() < 0.0001));
    let count = |v: &[f32]| v.iter().filter(|&&c| c < 1.0).count();
    let ink = |v: &[f32]| v.iter().map(|x| 1.0 - x).sum::<f32>();
    assert!(count(&out) > out.len() / 12 && count(&out) < out.len() / 3);
    assert!(count(&charcoal(&s, 1.0, 0.0, 50.0, false, 96)) < count(&out));
    assert!(ink(&charcoal(&s, 1.0, 5.0, 0.0, false, 96)) < ink(&out));
    assert!(ink(&charcoal(&s, 1.0, 5.0, 100.0, false, 96)) > ink(&out));
    let mut along = 0.0;
    let mut across = 0.0;
    for y in 8..88 {
        for x in 8..88 {
            let i = y * 96 + x;
            along += (out[i] - out[i + 95]).abs();
            across += (out[i] - out[i + 97]).abs();
        }
    }
    assert!(along < across * 0.5, "along {along}, across {across}");
}

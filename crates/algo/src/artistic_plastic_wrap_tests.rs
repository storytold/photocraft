//! Highlight Strength, Detail and Smoothness in Plastic Wrap (#28484).
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

fn wrap(s: &Surface, area: Rect, strength: f32, detail: f32, smooth: f32, tile: i32) -> Vec<f32> {
    let mut e = GalleryEffect::new(GalleryFilter::PlasticWrap);
    e.set("highlightStrength", strength);
    e.set("detail", detail);
    e.set("smoothness", smooth);
    apply_tiled(s, &FilterParams::FilterGallery { effects: vec![e] }, area, area, None, tile, Some(area)).read_region(area)
}

#[test]
fn zero_strength_is_identity_and_a_ramp_keeps_its_brightness() {
    let area = Rect::new(0, 0, 256, 8);
    let mut s = Surface::new(PixelFormat::RGBA8);
    for x in 0..256 {
        let v = x as f32 / 255.0;
        s.fill_rect(Rect::new(x, 0, x + 1, 8), &[v, v, v, 0.6]);
    }
    let input = s.read_region(area);
    assert!(input == wrap(&s, area, 0.0, 9.0, 7.0, 256));
    let out = wrap(&s, area, 15.0, 9.0, 7.0, 256);
    let average = out.iter().step_by(4).sum::<f32>() / (out.len() / 4) as f32;
    assert!((average - 0.5).abs() < 0.02, "{average}");
}

#[test]
fn a_sheen_reaches_into_flat_colour_and_gets_stronger_with_strength() {
    let area = Rect::new(0, 0, 160, 32);
    let mut s = Surface::new(PixelFormat::RGBA8);
    s.fill_rect(area, &[0.2, 0.8, 0.2, 0.5]);
    s.fill_rect(Rect::new(80, 0, 160, 32), &[0.2, 0.2, 0.8, 1.0]);
    let input = s.read_region(area);
    let usual = wrap(&s, area, 15.0, 9.0, 7.0, 160);
    let strong = wrap(&s, area, 20.0, 9.0, 7.0, 160);
    let i = (16 * 160 + 56) * 4;
    assert!(usual[i] > input[i] + 0.08 && usual[i + 1] < input[i + 1]);
    assert!(strong[i] > usual[i] && strong[i + 1] < usual[i + 1]);
    assert!(strong.iter().skip(3).step_by(4).eq(input.iter().skip(3).step_by(4)));
    assert!(input == wrap(&s, area, 0.0, 9.0, 7.0, 160));
}

#[test]
fn smoothness_broadens_the_reflection_across_tiles_in_grayscale() {
    let area = Rect::new(-16, 0, 208, 48);
    let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    s.fill_rect(Rect::new(96, 0, 208, 48), &[1.0]);
    let narrow = wrap(&s, area, 15.0, 1.0, 1.0, 224);
    let broad = wrap(&s, area, 15.0, 1.0, 15.0, 224);
    let lit = |p: &[f32]| p[..112].iter().filter(|&&v| v > 0.03).count();
    assert!(lit(&broad) > lit(&narrow) + 8);
    assert!(broad == wrap(&s, area, 15.0, 1.0, 15.0, 37));
}

#[test]
fn smoothness_keeps_a_faint_edge_lit_in_grayscale() {
    let area = Rect::new(0, 0, 512, 16);
    let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    s.fill_rect(area, &[80.0 / 255.0]);
    s.fill_rect(Rect::new(256, 0, 512, 16), &[100.0 / 255.0]);
    let input = s.read_region(area);
    let row = |p: &[f32]| p[..512].iter().zip(&input).filter(|(o, i)| **o > **i + 0.004).count();
    let narrow = row(&wrap(&s, area, 15.0, 9.0, 1.0, 512));
    assert!(narrow > 0);
    for smooth in [7.0, 15.0] {
        assert!(row(&wrap(&s, area, 15.0, 9.0, smooth, 512)) >= narrow, "{smooth}");
    }
}

#[test]
fn smoothness_keeps_a_small_faint_patch_lit_in_grayscale() {
    let area = Rect::new(0, 0, 512, 512);
    let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    s.fill_rect(area, &[80.0 / 255.0]);
    s.fill_rect(Rect::new(253, 253, 260, 260), &[100.0 / 255.0]);
    let input = s.read_region(area);
    let lit = |p: &[f32]| p.iter().zip(&input).filter(|(o, i)| **o > **i + 0.003).count();
    let narrow = lit(&wrap(&s, area, 15.0, 9.0, 1.0, 512));
    assert!(narrow > 0);
    for smooth in [7.0, 15.0] {
        assert!(lit(&wrap(&s, area, 15.0, 9.0, smooth, 512)) > 0, "{smooth}");
    }
}

#[test]
fn separate_reflections_soften_fine_checks_most_at_intermediate_detail() {
    let area = Rect::new(0, 0, 96, 96);
    let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    for y in (0..96).step_by(8) {
        for x in (0..96).step_by(8) {
            if (x + y) % 16 == 0 {
                s.fill_rect(Rect::new(x, y, x + 8, y + 8), &[1.0]);
            }
        }
    }
    let contrast = |detail| {
        let p = wrap(&s, area, 15.0, detail, 7.0, 96);
        let mean = p.iter().sum::<f32>() / p.len() as f32;
        (p.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / p.len() as f32).sqrt()
    };
    let usual = contrast(9.0);
    assert!(usual > 0.2 && usual + 0.08 < contrast(1.0).min(contrast(15.0)));
}

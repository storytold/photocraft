//! Contrast of the Filter Gallery's Grain keeps each pixel's hue.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_in};

const R: Rect = Rect { x0: 0, y0: 0, x1: 32, y1: 32 };

/// Grain over a flat 8-bit colour; every output pixel as RGBA.
fn grain(rgb: [u8; 3], alpha: f32, intensity: f32, contrast: f32) -> Vec<[f32; 4]> {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    s.fill_rect(R, &[f32::from(rgb[0]) / 255.0, f32::from(rgb[1]) / 255.0, f32::from(rgb[2]) / 255.0, alpha]);
    let mut e = GalleryEffect::new(GalleryFilter::Grain);
    e.set("intensity", intensity);
    e.set("contrast", contrast);
    let out = apply_in(&s, &FilterParams::FilterGallery { effects: vec![e] }, R, R, None, R);
    out.read_region(R).chunks_exact(4).map(|p| [p[0], p[1], p[2], p[3]]).collect()
}

fn mean(px: &[[f32; 4]]) -> f32 {
    px.iter().map(|p| p[0]).sum::<f32>() / px.len() as f32
}

fn spread(px: &[[f32; 4]]) -> f32 {
    let m = mean(px);
    (px.iter().map(|p| (p[0] - m).powi(2)).sum::<f32>() / px.len() as f32).sqrt()
}

#[test]
fn contrast_keeps_the_ratio_between_channels() {
    for contrast in [0.0, 25.0, 75.0, 100.0] {
        let p = grain([200, 50, 50], 1.0, 0.0, contrast)[0];
        assert!((p[1] / p[0] - 0.25).abs() < 1e-3, "contrast {contrast}: {p:?}");
        assert!((p[2] / p[0] - 0.25).abs() < 1e-3, "contrast {contrast}: {p:?}");
    }
}

#[test]
fn contrast_moves_gradually_from_flat_to_split() {
    let at = |v: u8, contrast: f32| grain([v, v, v], 1.0, 0.0, contrast)[0][0];
    assert!((at(64, 50.0) - 64.0 / 255.0).abs() < 1e-3);
    // Lowest contrast: black is lifted and white drops, both to near middle gray.
    assert!(at(0, 0.0) > 0.4 && at(0, 0.0) < at(255, 0.0) && at(255, 0.0) < 0.6);
    assert!(at(64, 100.0) < 1e-3);
    assert!(at(160, 100.0) > 0.999);
    assert!(at(64, 25.0) > at(64, 50.0) && at(64, 75.0) < at(64, 50.0));
    assert!((at(64, 49.0) - at(64, 51.0)).abs() < 0.02);
}

#[test]
fn contrast_acts_on_the_noisy_pixel() {
    assert!(spread(&grain([0, 0, 0], 1.0, 40.0, 0.0)) > spread(&grain([255, 255, 255], 1.0, 40.0, 0.0)) * 2.0);
    assert!(mean(&grain([128, 128, 128], 1.0, 40.0, 100.0)) > 128.0 / 255.0 + 0.1);
    assert!(grain([128, 128, 128], 0.5, 40.0, 0.0).iter().all(|p| (p[3] - 0.5).abs() < 1e-6));
}

#[test]
fn contrast_works_on_grayscale() {
    let at = |v: f32, contrast: f32| {
        let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, true));
        s.fill_rect(R, &[v, 1.0]);
        let mut e = GalleryEffect::new(GalleryFilter::Grain);
        e.set("intensity", 0.0);
        e.set("contrast", contrast);
        apply_in(&s, &FilterParams::FilterGallery { effects: vec![e] }, R, R, None, R).read_region(R)[0]
    };
    assert!(at(0.0, 0.0) > 0.3 && at(1.0, 0.0) < 0.7);
    assert!(at(0.25, 100.0) < 1e-3 && at(0.75, 100.0) > 0.999);
}

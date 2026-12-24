use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const STEP: f32 = 32.0 / 255.0;
const ALPHA: f32 = 128.0 / 255.0;

/// Glowing Edges (other settings at their defaults) on a vertical step from black to `STEP`.
fn glow(brightness: f32) -> Vec<Vec<f32>> {
    let bounds = Rect::new(0, 0, 32, 16);
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    s.fill_rect(bounds, &[0.0, 0.0, 0.0, ALPHA]);
    s.fill_rect(Rect::new(16, 0, 32, 16), &[STEP, STEP, STEP, ALPHA]);
    let mut e = GalleryEffect::new(GalleryFilter::GlowingEdges);
    e.set("edgeBrightness", brightness);
    let fp = FilterParams::FilterGallery { effects: vec![e] };
    let out = apply_tiled(&s, &fp, bounds, bounds, None, 256, Some(bounds));
    (0..32).map(|x| out.pixel(x, 8)).collect()
}

fn peak(row: &[Vec<f32>]) -> f32 {
    row.iter().map(|p| p[0]).fold(0.0, f32::max)
}

#[test]
fn edge_brightness_zero_is_black_and_keeps_alpha() {
    for p in glow(0.0) {
        assert_eq!(&p[..3], &[0.0, 0.0, 0.0]);
        assert!((p[3] - ALPHA).abs() < 1e-3, "alpha {}", p[3]);
    }
}

#[test]
fn edge_brightness_is_proportional() {
    let (low, high) = (peak(&glow(3.0)), peak(&glow(6.0)));
    assert!(low > 0.0);
    // Within the rounding of 8-bit pixels.
    assert!((high - 2.0 * low).abs() <= 1.5 / 255.0, "{low} then {high}");
}

#[test]
fn default_brightness_makes_an_edge_about_three_times_the_step() {
    let edge = peak(&glow(6.0));
    assert!(edge > 2.6 * STEP && edge < 3.4 * STEP, "{edge} for a step of {STEP}");
}

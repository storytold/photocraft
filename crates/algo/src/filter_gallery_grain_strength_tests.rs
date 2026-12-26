//! Strength and shape of the Regular and Soft types of Filter Gallery > Texture > Grain.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const SIDE: i32 = 128;
const REGULAR: f32 = 0.0;
const SOFT: f32 = 1.0;

/// The change Grain makes to each colour channel of a flat mid gray.
fn noise(ty: f32, intensity: f32) -> [Vec<f32>; 3] {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    for y in 0..SIDE {
        for x in 0..SIDE {
            s.write_pixel(x, y, &[0.5, 0.5, 0.5, 1.0]);
        }
    }
    let mut e = GalleryEffect::new(GalleryFilter::Grain);
    e.set("grainType", ty);
    e.set("intensity", intensity);
    let b = Rect::new(0, 0, SIDE, SIDE);
    let out = apply_tiled(&s, &FilterParams::FilterGallery { effects: vec![e] }, b, b, None, 256, Some(b)).read_region(b);
    [0, 1, 2].map(|c| out.as_chunks::<4>().0.iter().map(|p| p[c] - 0.5).collect())
}

fn mean(v: &[f32]) -> f32 {
    v.iter().sum::<f32>() / v.len() as f32
}

fn spread(v: &[f32]) -> f32 {
    let m = mean(v);
    (v.iter().map(|x| (x - m) * (x - m)).sum::<f32>() / v.len() as f32).sqrt()
}

fn peak(v: &[f32]) -> f32 {
    v.iter().fold(0.0f32, |a, x| a.max(x.abs()))
}

#[test]
fn regular_noise_spans_the_intensity_share_of_the_range() {
    for intensity in [40.0, 100.0] {
        let half = intensity / 200.0;
        for c in noise(REGULAR, intensity) {
            assert!(peak(&c) > half * 0.98 && peak(&c) <= half + 1e-5, "intensity {intensity}: peak {}", peak(&c));
        }
    }
}

#[test]
fn soft_noise_is_bell_shaped_and_grows_with_intensity() {
    let (soft, regular, weak) = (noise(SOFT, 40.0), noise(REGULAR, 40.0), noise(SOFT, 20.0));
    for ((soft, regular), weak) in soft.iter().zip(&regular).zip(&weak) {
        let sd = spread(soft);
        // The reference application measures a spread of about 19 levels (of 255) at Intensity 40.
        assert!((sd * 255.0 - 19.0).abs() < 1.5, "soft spread is {} levels, not about 19", sd * 255.0);
        assert!(sd > spread(regular) * 0.55, "soft is too faint: {sd}");
        assert!(peak(soft) > peak(regular), "soft has no far outliers");
        // A bell curve keeps about two thirds of its samples within one deviation, an even spread under 60%.
        let near = soft.iter().filter(|x| x.abs() < sd).count() as f32 / soft.len() as f32;
        assert!(near > 0.64, "soft is not bell shaped: {near}");
        assert!((sd / spread(weak) - 2.0).abs() < 0.05, "soft does not follow intensity");
    }
}

#[test]
fn noise_keeps_the_mean_and_is_independent_per_channel() {
    for ty in [REGULAR, SOFT] {
        let n = noise(ty, 40.0);
        for (c, channel) in n.iter().enumerate() {
            assert!(mean(channel).abs() < 0.005, "type {ty}: channel {c} mean moved");
        }
        for (a, b) in [(0, 1), (0, 2), (1, 2)] {
            let product: Vec<f32> = n[a].iter().zip(&n[b]).map(|(x, y)| x * y).collect();
            let correlation = mean(&product) / (spread(&n[a]) * spread(&n[b]));
            assert!(correlation.abs() < 0.05, "type {ty}: channels {a} and {b} correlate by {correlation}");
        }
        assert!(noise(ty, 0.0).iter().all(|c| peak(c) < 1e-6), "type {ty}: intensity 0 changed pixels");
    }
}

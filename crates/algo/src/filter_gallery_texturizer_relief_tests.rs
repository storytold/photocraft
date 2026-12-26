//! Texturizer adds its relief to the colour instead of multiplying the colour by it.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const SIDE: i32 = 64;

/// The change Texturizer makes to each channel of a flat colour.
fn changes(color: [f32; 3], set: &[(&str, f32)]) -> Vec<[f32; 3]> {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    for y in 0..SIDE {
        for x in 0..SIDE {
            s.write_pixel(x, y, &[color[0], color[1], color[2], 1.0]);
        }
    }
    let b = Rect::new(0, 0, SIDE, SIDE);
    let mut e = GalleryEffect::new(GalleryFilter::Texturizer);
    for (key, v) in set {
        e.set(key, *v);
    }
    let fp = FilterParams::FilterGallery { effects: vec![e] };
    let out = apply_tiled(&s, &fp, b, b, None, 256, Some(b)).read_region(b);
    out.as_chunks::<4>().0.iter().map(|p| [p[0] - color[0], p[1] - color[1], p[2] - color[2]]).collect()
}

fn spread(d: &[[f32; 3]]) -> f32 {
    let n = d.len() as f32;
    let mean = d.iter().map(|p| p[0]).sum::<f32>() / n;
    (d.iter().map(|p| (p[0] - mean).powi(2)).sum::<f32>() / n).sqrt()
}

fn assert_same(a: &[[f32; 3]], b: &[[f32; 3]], sign: f32) {
    assert_eq!(a.len(), b.len());
    for (p, q) in a.iter().zip(b) {
        for c in 0..3 {
            assert!((p[c] - sign * q[c]).abs() < 1e-4, "{p:?} against {q:?}");
        }
    }
}

#[test]
fn every_colour_gets_the_same_added_relief() {
    let mid = changes([0.5; 3], &[]);
    let levels = spread(&mid) * 255.0;
    assert!((20.0..=35.0).contains(&levels), "relief strength is {levels} levels");
    for p in &mid {
        assert!((p[0] - p[1]).abs() < 1e-4 && (p[0] - p[2]).abs() < 1e-4, "{p:?}");
    }
    assert_same(&changes([0.3; 3], &[]), &mid, 1.0);
    assert_same(&changes([0.7; 3], &[]), &mid, 1.0);
    assert_same(&changes([0.7, 0.3, 0.5], &[]), &mid, 1.0);
}

#[test]
fn black_gets_lighter_spots_and_white_darker_ones() {
    let black = changes([0.0; 3], &[]);
    assert!(black.iter().any(|p| p[0] > 0.05));
    assert!(black.iter().all(|p| p[0] >= 0.0));
    let white = changes([1.0; 3], &[]);
    assert!(white.iter().any(|p| p[0] < -0.05));
    assert!(white.iter().all(|p| p[0] <= 0.0));
}

#[test]
fn relief_scales_and_reverses() {
    assert!(changes([0.5; 3], &[("relief", 0.0)]).iter().all(|p| p.iter().all(|v| v.abs() < 1e-6)));
    let two = changes([0.5; 3], &[("relief", 2.0)]);
    let four = changes([0.5; 3], &[("relief", 4.0)]);
    let doubled: Vec<[f32; 3]> = two.iter().map(|p| [p[0] * 2.0, p[1] * 2.0, p[2] * 2.0]).collect();
    assert_same(&four, &doubled, 1.0);
    let eight = spread(&changes([0.5; 3], &[("relief", 8.0)]));
    let ratio = eight / spread(&four);
    assert!((1.8..=2.2).contains(&ratio), "Relief 8 is {ratio} times Relief 4");
    // Light choice 4 is "bottom", the opposite of the default "top".
    let bottom = changes([0.5; 3], &[("light", 4.0)]);
    assert_same(&bottom, &four, -1.0);
    assert_same(&changes([0.5; 3], &[("invert", 1.0)]), &bottom, 1.0);
}

//! Changes in texture for the two Fibers sliders (#29837).
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, apply_tiled};

#[derive(Debug)]
struct Texture {
    spread: f64,
    along: f64,
    across: f64,
}

// Measure grey levels on the same size patch as the issue over several seeds.
fn texture(variance: f32, strength: f32) -> Texture {
    let b = Rect::new(0, 0, 200, 200);
    let s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, false));
    let seeds = [1, 1234, 3210];
    let (mut spread, mut along, mut across) = (0.0, 0.0, 0.0);
    for seed in seeds {
        let p = FilterParams::Fibers { variance, strength, seed, foreground: [0.0; 4], background: [1.0; 4] };
        let v = apply_tiled(&s, &p, b, b, None, 200, Some(b)).read_region(b);
        let pixels = v.as_chunks::<3>().0;
        let mean = pixels.iter().map(|p| f64::from(p[0])).sum::<f64>() / pixels.len() as f64;
        spread += (pixels.iter().map(|p| (f64::from(p[0]) - mean).powi(2)).sum::<f64>() / pixels.len() as f64).sqrt();
        for (i, p) in pixels.iter().enumerate() {
            if i >= 200 {
                along += f64::from((p[0] - pixels[i - 200][0]).abs());
            }
            if !i.is_multiple_of(200) {
                across += f64::from((p[0] - pixels[i - 1][0]).abs());
            }
        }
    }
    let scale = 255.0 / seeds.len() as f64;
    Texture { spread: spread * scale, along: along * scale / (200.0 * 199.0), across: across * scale / (200.0 * 199.0) }
}

#[test]
fn variance_increases_contrast_and_both_neighbour_steps() {
    let levels = [1.0, 4.0, 16.0, 32.0, 64.0].map(|v| texture(v, 4.0));
    for pair in levels.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        assert!(b.spread > a.spread && b.along > a.along && b.across > a.across, "{pair:?}");
    }
    assert!(levels[0].spread * 3.0 < levels[2].spread, "{levels:?}");
}

#[test]
fn strength_separates_strands_without_stretching_them() {
    let levels = [1.0, 4.0, 16.0, 64.0].map(|s| texture(16.0, s));
    let low = &levels[0];
    for pair in levels.windows(2) {
        assert!(pair[0].across < pair[1].across, "{pair:?}");
    }
    assert!(levels[3].across > 2.5 * low.across, "{levels:?}");
    for t in &levels {
        assert!((t.along - low.along).abs() < 0.25 * low.along, "{t:?} vs {low:?}");
    }
}

#[test]
fn strength_keeps_separating_strands_at_high_variance() {
    for variance in [32.0, 64.0] {
        let levels = [1.0, 4.0, 16.0, 64.0].map(|s| texture(variance, s));
        for pair in levels.windows(2) {
            assert!(pair[0].across * 1.01 < pair[1].across, "variance {variance}: {pair:?}");
        }
    }
}

#[test]
fn the_opaque_pattern_follows_the_bounds_even_when_tiles_change() {
    let make = |b: Rect, tile| {
        let s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
        let p = FilterParams::Fibers { variance: 64.0, strength: 64.0, seed: u32::MAX, foreground: [1.0, 0.0, 0.25, 0.0], background: [0.0, 1.0, 0.75, 0.5] };
        apply_tiled(&s, &p, b, b, None, tile, Some(b)).read_region(b)
    };
    let a = make(Rect::new(0, 0, 65, 57), 128);
    assert!(a == make(Rect::new(-27, 13, 38, 70), 17));
    for &[r, g, b, alpha] in a.as_chunks::<4>().0 {
        assert_eq!(alpha, 1.0);
        assert!((r + g - 1.0).abs() < 1e-6 && (b - 0.25 - 0.5 * g).abs() < 1e-6);
    }
}

//! Spatter carries colour into the middle of solid patches at high radii (#28575).
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

fn render(s: &Surface, b: Rect, radius: f32, smoothness: f32, tile: i32) -> Vec<f32> {
    let mut e = GalleryEffect::new(GalleryFilter::Spatter);
    e.set("sprayRadius", radius);
    e.set("smoothness", smoothness);
    apply_tiled(s, &FilterParams::FilterGallery { effects: vec![e] }, b, b, None, tile, Some(b)).read_region(b)
}

#[test]
fn the_largest_spray_reaches_far_beyond_the_patch_borders() {
    let b = Rect::new(0, 0, 256, 192);
    let mut s = Surface::new(PixelFormat::RGBA8);
    s.fill_rect(b, &[0.0, 0.0, 0.0, 1.0]);
    for (x, p) in [[0.8, 0.2, 0.2, 1.0], [0.2, 0.8, 0.2, 0.5], [0.2, 0.2, 0.8, 1.0], [1.0, 0.5, 0.0, 0.5]].iter().enumerate() {
        let left = x as i32 * 64;
        s.fill_rect(Rect::new(left, 64, left + 64, 128), p);
    }
    let input = s.read_region(b);
    let out = render(&s, b, 25.0, 5.0, 256);
    let mut foreign = [0; 4];
    let mut far = 0;
    let mut furthest = 0;
    for (i, p) in out.as_chunks::<4>().0.iter().enumerate() {
        let (x, y) = (i % 256, i / 256);
        let src = &input[4 * i..4 * i + 4];
        assert_eq!(p[3], src[3]);
        if p[..3] != src[..3] {
            let distance = y.abs_diff(y.clamp(64, 127));
            far += usize::from(distance > 10);
            furthest = furthest.max(distance);
            if (72..120).contains(&y) && (8..56).contains(&(x % 64)) {
                foreign[x / 64] += 1;
            }
        }
    }
    assert!(far > 100 && furthest > 20, "{far} {furthest}");
    assert!(foreign.iter().all(|n| *n > 48 * 48 / 25), "{foreign:?}");
    assert!(out == render(&s, b, 25.0, 5.0, 43));
}

#[test]
fn radius_ten_and_below_keep_the_previous_reach() {
    for radius in [0.0_f32, 1.0, 5.0, 10.0] {
        for smoothness in [1.0_f32, 5.0, 10.0, 15.0] {
            let feature = 1.0 + smoothness * 0.35;
            let old = (radius * 1.2 / feature).min(radius);
            assert_eq!(crate::artistic_fx::spatter_reach(radius, feature), old, "{radius} {smoothness}");
        }
    }
}

#[test]
fn distance_increases_with_radius_and_stays_short_for_smooth_default_sprays() {
    let b = Rect::new(0, 0, 192, 48);
    let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    for x in 0..192 {
        s.fill_rect(Rect::new(x, 0, x + 1, 48), &[x as f32 / 255.0]);
    }
    let travel = |radius, smooth| {
        let out = render(&s, b, radius, smooth, 192);
        out.iter().enumerate().map(|(i, v)| (v * 255.0 - (i % 192) as f32).abs()).sum::<f32>() / out.len() as f32
    };
    let means = [5.0, 10.0, 15.0, 20.0, 25.0].map(|r| travel(r, 5.0));
    assert!(means.windows(2).all(|m| m[1] > m[0]), "{means:?}");
    assert!(travel(10.0, 15.0) < means[1] && means[1] < 2.5);
    assert!(means[4] > 4.0 * means[1], "{means:?}");
}

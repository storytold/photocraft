//! Paint Daubs spreads light detail in rounded marks, one channel at a time (#28478).
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const B: Rect = Rect::new(-8, 0, 88, 64);

fn draw(s: &Surface, e: &GalleryEffect, tile: i32) -> Vec<f32> {
    apply_tiled(s, &FilterParams::FilterGallery { effects: vec![e.clone()] }, B, B, None, tile, Some(B)).read_region(B)
}

#[test]
fn brush_size_controls_how_much_fine_dark_detail_survives() {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    for y in 0..8 {
        for x in 0..12 {
            if (x + y) % 2 == 1 {
                s.fill_rect(Rect::new(8 * x - 8, 8 * y, 8 * x, 8 * y + 8), &[1.0]);
            }
        }
    }
    let mean = |ty, size| {
        let mut e = GalleryEffect::new(GalleryFilter::PaintDaubs);
        e.set_choice("brushType", ty);
        e.set("brushSize", size);
        let out = draw(&s, &e, 96);
        if size == 1.0 {
            assert!(out == s.read_region(B));
        }
        if size == 50.0 {
            assert!(out.iter().all(|v| *v == 1.0));
            assert!(out == draw(&s, &e, 31));
        }
        out.iter().sum::<f32>() / out.len() as f32
    };
    let simple = mean("simple", 8.0);
    let dark = mean("darkRough", 8.0);
    let light = mean("lightRough", 8.0);
    assert!(simple > 0.8 && simple < light && simple > dark, "{dark} {simple} {light}");
    assert!(mean("simple", 1.0) < dark && mean("simple", 50.0) > simple);
}

#[test]
fn a_light_square_grows_with_rounded_corners() {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    s.fill_rect(Rect::new(32, 24, 48, 40), &[1.0]);
    let e = GalleryEffect::new(GalleryFilter::PaintDaubs);
    let out = draw(&s, &e, 96);
    let first = out[24 * 96..25 * 96].iter().position(|v| *v > 0.5).unwrap();
    let spread = 40 - first;
    assert!(spread > 0 && out[(24 - spread) * 96 + first] < 0.5);
    assert!(out == draw(&s, &e, 21));
}

#[test]
fn brushes_differ_at_the_join_but_preserve_solid_colours_and_alpha() {
    let mut s = Surface::new(PixelFormat::RGBA8);
    s.fill_rect(B, &[0.8, 0.2, 0.2, 0.5]);
    s.fill_rect(Rect::new(40, 0, 88, 64), &[0.2, 0.8, 0.2, 1.0]);
    let src = s.read_region(B);
    let mut seen = Vec::new();
    for ty in ["simple", "lightRough", "darkRough", "wideSharp", "wideBlurry", "sparkle"] {
        let mut e = GalleryEffect::new(GalleryFilter::PaintDaubs);
        e.set_choice("brushType", ty);
        let out = draw(&s, &e, 96);
        for (i, p) in out.as_chunks::<4>().0.iter().enumerate() {
            assert_eq!(p[3], src[4 * i + 3]);
            if !(32..64).contains(&(i % 96)) {
                assert_eq!(p, &src[i * 4..i * 4 + 4], "{ty}");
            }
        }
        if ty == "simple" {
            assert!(out.as_chunks::<4>().0.iter().any(|p| p[0] > 0.75 && p[1] > 0.75 && p[2] < 0.25));
        }
        assert!(!seen.contains(&out), "{ty}");
        seen.push(out);
    }
}

#[test]
fn colour_stored_under_transparent_pixels_stays_out_of_the_visible_edge() {
    let mut s = Surface::new(PixelFormat::RGBA8);
    s.fill_rect(B, &[1.0, 1.0, 1.0, 0.0]);
    s.fill_rect(Rect::new(32, 24, 48, 40), &[0.1, 0.1, 0.1, 1.0]);
    let src = s.read_region(B);
    for ty in ["simple", "lightRough", "darkRough", "wideSharp", "wideBlurry", "sparkle"] {
        for size in [8.0, 50.0] {
            let mut e = GalleryEffect::new(GalleryFilter::PaintDaubs);
            e.set_choice("brushType", ty);
            e.set("brushSize", size);
            let out = draw(&s, &e, 96);
            for (i, p) in out.as_chunks::<4>().0.iter().enumerate() {
                assert_eq!(p[3], src[4 * i + 3]);
                if p[3] > 0.5 {
                    assert!(p[..3].iter().all(|v| *v < 0.11), "{ty} {size} {i} {p:?}");
                }
            }
            assert!(out == draw(&s, &e, 31), "{ty} {size}");
        }
    }
}

#[test]
fn the_largest_brush_lifts_a_ramp_without_banding() {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    for x in B.x0..B.x1 {
        s.fill_rect(Rect::new(x, 0, x + 1, 64), &[(x + 32) as f32 / 255.0]);
    }
    let mut e = GalleryEffect::new(GalleryFilter::PaintDaubs);
    e.set("brushSize", 50.0);
    let out = draw(&s, &e, 96);
    assert!(out[32] > s.read_region(B)[32]);
    assert!(out[4..72].windows(2).all(|p| p[0] < p[1]));
}

#[test]
fn colour_stored_under_transparent_pixels_is_left_for_the_next_effect() {
    let mut s = Surface::new(PixelFormat::RGBA8);
    s.fill_rect(B, &[1.0, 1.0, 1.0, 0.0]);
    s.fill_rect(Rect::new(32, 24, 40, 32), &[1.0, 1.0, 1.0, 1.0]);
    let mut daubs = GalleryEffect::new(GalleryFilter::PaintDaubs);
    daubs.set_choice("brushType", "simple");
    daubs.set("brushSize", 1.0);
    daubs.set("sharpness", 0.0);
    let mut stamp = GalleryEffect::new(GalleryFilter::Stamp);
    stamp.set("smoothness", 50.0);
    stamp.set("lightDarkBalance", 25.0);
    let run = |effects: Vec<GalleryEffect>| apply_tiled(&s, &FilterParams::FilterGallery { effects }, B, B, None, 96, Some(B)).read_region(B);
    let alone = run(vec![stamp.clone()]);
    let stacked = run(vec![daubs, stamp]);
    assert!(stacked == alone);
}

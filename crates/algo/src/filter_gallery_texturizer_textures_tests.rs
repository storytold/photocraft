//! Texturizer material, repeat and scale on a flat sheet (#28880).
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const B: Rect = Rect::new(-16, -16, 272, 264);
const W: usize = 288;

/// The sheet counted from the document origin: its pattern starts at the corner of the bounds.
fn sheet(kind: &str, scale: f32, light: &str, tile: i32) -> Vec<f32> {
    sheet_in(B, Rect::new(0, 0, B.x1, B.y1), kind, scale, light, tile)
}

fn sheet_at(area: Rect, kind: &str, scale: f32, light: &str, tile: i32) -> Vec<f32> {
    sheet_in(area, area, kind, scale, light, tile)
}

fn sheet_in(area: Rect, bounds: Rect, kind: &str, scale: f32, light: &str, tile: i32) -> Vec<f32> {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, true));
    s.fill_rect(area, &[0.5, 0.6]);
    let mut e = GalleryEffect::new(GalleryFilter::Texturizer);
    e.set("scaling", scale);
    assert!(e.set_choice("texture", kind));
    assert!(e.set_choice("light", light));
    let out = apply_tiled(&s, &FilterParams::FilterGallery { effects: vec![e] }, area, bounds, None, tile, Some(area)).read_region(area);
    out.as_chunks::<2>()
        .0
        .iter()
        .map(|&[v, a]| {
            assert!((a - 0.6).abs() < 0.003);
            v
        })
        .collect()
}

fn variation(p: &[f32], step: usize) -> f32 {
    p.iter().zip(&p[step..]).map(|(a, b)| (a - b).abs()).sum::<f32>() / (p.len() - step) as f32
}

#[test]
fn the_weave_follows_the_light_and_burlap_has_coarser_threads() {
    let canvas = sheet("canvas", 100.0, "top", 288);
    let side = sheet("canvas", 100.0, "left", 288);
    let burlap = sheet("burlap", 100.0, "top", 288);
    assert!(variation(&canvas, W) > 2.0 * variation(&canvas, 1));
    assert!(variation(&side, 1) > 2.0 * variation(&side, W));
    assert!(variation(&burlap, W) < variation(&canvas, W));
    for p in [&canvas, &burlap] {
        for d in 1..60 {
            assert!(variation(p, d * W) > 0.02, "repeat at {d} rows");
        }
    }
}

#[test]
fn all_materials_scale_the_pattern_and_repeat_across_render_tiles() {
    for kind in ["canvas", "burlap", "brick", "sandstone"] {
        for (scale, dx, dy) in [(50.0, 64, 60), (100.0, 128, 120), (200.0, 256, 240)] {
            let p = sheet(kind, scale, "top", 288);
            for y in 0..32 {
                let band = |offset| &p[y * W + offset..y * W + offset + 32];
                assert_eq!(band(0), band(dx), "{kind} at {scale}%");
                assert_eq!(band(0), band(dy * W), "{kind} at {scale}%");
            }
            assert!(variation(&p, dy * W / 2) > 0.01, "{kind} repeated too soon");
            if scale == 100.0 {
                assert!(p == sheet(kind, scale, "top", 71));
            }
        }
    }
}

#[test]
fn sandstone_grain_is_visible_at_the_same_relief_as_canvas() {
    let strength = |kind| {
        let p = sheet(kind, 100.0, "top", 288);
        (p.iter().map(|v| (v - 0.5).powi(2)).sum::<f32>() / p.len() as f32).sqrt()
    };
    assert!(strength("sandstone") >= 0.5 * strength("canvas"));
}

#[test]
fn vertical_joints_shift_half_a_brick_on_the_next_course() {
    let p = sheet("brick", 100.0, "left", 288);
    let row = |y: usize| &p[(y + 16) * W + 16..(y + 16) * W + 144];
    let difference = |dx: usize| row(5).iter().zip(&row(15)[dx..]).map(|(a, b)| (a - b).abs()).sum::<f32>() / (128 - dx) as f32;
    assert!(difference(16) < 0.6 * difference(0));
}

#[test]
fn distant_whole_repeats_keep_their_fine_detail() {
    let (x, y) = (128 * 524288, -120 * 524288);
    let sample = |x, y| sheet_at(Rect::new(x, y, x + 64, y + 40), "canvas", 100.0, "topLeft", 64);
    assert!(sample(0, 0) == sample(x, y));
}

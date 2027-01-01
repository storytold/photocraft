//! Sponge blotches change the tone of a patch without shifting its hue (#28509).
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const B: Rect = Rect::new(0, 0, 128, 96);

fn gray() -> Surface {
    Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false))
}

fn draw(s: &Surface, brush: f32, definition: f32, smooth: f32, tile: i32) -> Vec<f32> {
    let mut e = GalleryEffect::new(GalleryFilter::Sponge);
    e.set("brushSize", brush);
    e.set("definition", definition);
    e.set("smoothness", smooth);
    apply_tiled(s, &FilterParams::FilterGallery { effects: vec![e] }, B, B, None, tile, Some(B)).read_region(B)
}

fn stats(v: &[f32]) -> (f32, f32) {
    let mean = v.iter().sum::<f32>() / v.len() as f32;
    (mean, (v.iter().map(|p| (p - mean).powi(2)).sum::<f32>() / v.len() as f32).sqrt())
}

#[test]
fn the_sponge_lifts_black_and_dulls_white_but_retains_colour_ratios() {
    let mut s = Surface::new(PixelFormat::RGBA8);
    s.fill_rect(B, &[0., 0., 0., 1.]);
    s.fill_rect(Rect::new(40, 0, 88, 96), &[0.8, 0.2, 0.2, 0.5]);
    s.fill_rect(Rect::new(88, 0, 128, 96), &[1.; 4]);
    let input = s.read_region(B);
    let out = draw(&s, 2., 12., 5., 128);
    let mut patches: [Vec<f32>; 3] = Default::default();
    for (i, p) in out.as_chunks::<4>().0.iter().enumerate() {
        assert_eq!(p[3], input[i * 4 + 3]);
        match i % 128 {
            0..32 => patches[0].push(p[0]),
            48..80 => {
                assert!((p[1] * 4. - p[0]).abs() < 0.015 && p[1] == p[2]);
                patches[1].push(p[0]);
            }
            96..128 => patches[2].push(p[0]),
            _ => {}
        }
    }
    let tones = patches.map(|p| stats(&p));
    assert!(tones.iter().all(|(_, sd)| *sd > 0.01), "{tones:?}");
    let [(black, _), (red, _), (white, _)] = tones;
    assert!(black > 0.03 && white < 0.97 && black < red && red < 0.8 && red < white, "{tones:?}");
}

#[test]
fn definition_strengthens_blotches_while_smoothness_and_brush_size_widen_them() {
    let mut s = gray();
    s.fill_rect(B, &[0.5]);
    let strength = |d| stats(&draw(&s, 2., d, 5., 128)).1;
    let (weak, normal, strong) = (strength(0.), strength(12.), strength(25.));
    assert!(weak > 0.003 && normal > weak * 1.5 && strong > normal * 1.4, "{weak} {normal} {strong}");
    let changes = |brush, smooth| {
        let out = draw(&s, brush, 12., smooth, 128);
        out.as_chunks::<128>().0.iter().flat_map(|row| row.windows(2)).map(|p| (p[1] - p[0]).abs()).sum::<f32>()
    };
    assert!(changes(0., 5.) > changes(10., 5.) * 1.5);
    assert!(changes(2., 1.) > changes(2., 15.) * 2.);
    for value in [0.0, 1.0] {
        s.fill_rect(B, &[value]);
        let contrast = |d| stats(&draw(&s, 2., d, 5., 128)).1;
        assert!(contrast(25.) > contrast(12.), "flat {value}");
    }
}

#[test]
fn corners_round_but_a_fine_checker_still_reaches_both_extremes() {
    let mut s = gray();
    s.fill_rect(Rect::new(32, 16, 96, 48), &[1.]);
    for y in 8..12 {
        for x in 0..16 {
            if (x + y) % 2 == 1 {
                s.fill_rect(Rect::new(x * 8, y * 8, x * 8 + 8, y * 8 + 8), &[1.]);
            }
        }
    }
    let out = draw(&s, 2., 12., 5., 128);
    assert!(out[16 * 128 + 32] < out[20 * 128 + 36] - 0.3);
    let cells = &out[68 * 128..92 * 128];
    assert!(cells.contains(&0.) && cells.contains(&1.));
    assert!(draw(&s, 10., 12., 15., 128) == draw(&s, 10., 12., 15., 27));
}

#[test]
fn a_white_patch_has_no_dark_fringe_at_transparency() {
    let mut s = Surface::new(PixelFormat::RGBA8);
    s.fill_rect(Rect::new(21, 21, 104, 77), &[1.; 4]);
    let input = s.read_region(B);
    let mut white = Surface::new(PixelFormat::RGBA8);
    white.fill_rect(B, &[1.; 4]);

    for (brush, smooth) in [(2., 5.), (10., 15.)] {
        let out = draw(&s, brush, 12., smooth, 128);
        let reference = draw(&white, brush, 12., smooth, 128);
        assert_eq!(out, draw(&s, brush, 12., smooth, 27));
        for (i, pixel) in out.as_chunks::<4>().0.iter().enumerate() {
            assert_eq!(pixel[3], input[i * 4 + 3]);
            if pixel[3] > 0.0 {
                // The opaque control gives the interior tone at the same blotch coordinates.
                assert_eq!(pixel, &reference[i * 4..i * 4 + 4], "patch pixel {i}");
            }
        }
    }
}

#[test]
fn sponge_keeps_float_output_finite_for_large_and_mixed_sign_samples() {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, false));
    for (color, definition) in [([1e20; 3], 12.), ([f32::MAX; 3], 25.), ([1e-38, -10., -10.], 25.)] {
        s.fill_rect(B, &color);
        let out = draw(&s, 2., definition, 5., 128);
        assert!(out.iter().all(|v| v.is_finite() && (0.0..=1.0).contains(v)), "{color:?} at Definition {definition}");
    }
}

#[test]
fn large_finite_highlights_leave_no_residual_across_tiles() {
    let f32_rgb = || Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, false));
    let mut black = f32_rgb();
    black.fill_rect(B, &[0.; 3]);
    let mut columns = f32_rgb();
    columns.fill_rect(B, &[0.; 3]);
    columns.fill_rect(Rect::new(10, 0, 11, 96), &[(1u32 << 30) as f32; 3]);
    columns.fill_rect(Rect::new(11, 0, 12, 96), &[(1u32 << 29) as f32; 3]);
    let mut patch = f32_rgb();
    patch.fill_rect(B, &[0.5; 3]);
    patch.fill_rect(Rect::new(0, 0, 10, 30), &[3e7; 3]);
    let control = draw(&black, 2., 12., 5., 128);
    let mut flat = f32_rgb();
    flat.fill_rect(B, &[0.5; 3]);
    let flat_control = draw(&flat, 2., 12., 5., 128);

    for (s, reference) in [(&columns, &control), (&patch, &flat_control)] {
        let wide = draw(s, 2., 12., 5., 128);
        assert_eq!(wide, draw(s, 2., 12., 5., 27));
        // Far from the highlights the result is the control's, whatever the tile.
        for y in 0..96 {
            for x in 40..128 {
                let i = (y * 128 + x) * 3;
                assert_eq!(wide[i..i + 3], reference[i..i + 3], "pixel ({x}, {y})");
            }
        }
    }
}

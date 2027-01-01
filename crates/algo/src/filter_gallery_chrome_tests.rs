//! Reflections in Chrome depend on the shape of the tone changes (#28807).
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const B: Rect = Rect::new(0, 0, 128, 64);

fn chrome(s: &Surface, detail: f32, smooth: f32, tile: i32) -> Vec<f32> {
    let mut effect = GalleryEffect::new(GalleryFilter::Chrome);
    effect.set("detail", detail);
    effect.set("smoothness", smooth);
    if tile < B.x1 {
        effect.foreground = [0.8, 0.2, 0.1, 1.0];
        effect.background = [0.3, 0.1, 0.9, 1.0];
    }
    let params = FilterParams::FilterGallery { effects: vec![effect] };
    apply_tiled(s, &params, B, B, None, tile, Some(B)).read_region(B)
}

#[test]
fn equal_average_colours_make_one_even_grey_across_the_border() {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    s.fill_rect(B, &[0.8, 0.2, 0.2, 0.5]);
    s.fill_rect(Rect::new(64, 0, 128, 64), &[0.2, 0.8, 0.2, 1.0]);
    let out = chrome(&s, 4.0, 7.0, 128);
    for (p, src) in out.as_chunks::<4>().0.iter().zip(s.read_region(B).as_chunks::<4>().0) {
        assert!(p[..3].iter().all(|v| (v - 0.4).abs() < 0.005), "{p:?}");
        assert_eq!(p[3], src[3]);
    }
}

fn gray() -> Surface {
    Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false))
}

#[test]
fn uniform_slope_reflects_one_light_grey_at_all_slider_extremes() {
    let mut s = gray();
    for x in 0..128 {
        s.fill_rect(Rect::new(x, 0, x + 1, 64), &[(x + 64) as f32 / 255.0]);
    }
    for detail in [0.0, 4.0, 10.0] {
        for smooth in [0.0, 7.0, 10.0] {
            let out = chrome(&s, detail, smooth, 128);
            let ramp = &out[20..108];
            assert!((0.7..0.8).contains(&ramp[0]) && ramp.iter().all(|&v| v == ramp[0]), "{detail} {smooth}: {ramp:?}");
        }
    }
}

#[test]
fn a_shallow_ramp_reflects_evenly_while_a_flat_patch_keeps_its_tone() {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false));
    for x in 0..128 {
        s.fill_rect(Rect::new(x, 0, x + 1, 64), &[0.25 + x as f32 / 1024.0]);
    }
    let mut flat = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false));
    flat.fill_rect(B, &[0.3]);
    for detail in [0.0, 4.0, 10.0] {
        for smooth in [0.0, 7.0, 10.0] {
            let ramp = chrome(&s, detail, smooth, 128)[20..108].to_vec();
            assert!(ramp.iter().all(|v| (v - 0.75).abs() < 1e-4), "{detail} {smooth}: {ramp:?}");
            let kept = chrome(&flat, detail, smooth, 128);
            assert!(kept.iter().all(|v| (v - 0.3).abs() < 1e-4), "{detail} {smooth}: {kept:?}");
        }
    }
}

#[test]
fn wide_eight_bit_steps_of_a_gentle_ramp_keep_their_tone_instead_of_striping() {
    let mut s = gray();
    for x in 0..128 {
        s.fill_rect(Rect::new(x, 0, x + 1, 64), &[(64 + x / 32) as f32 / 255.0]);
    }
    let src = s.read_region(B);
    for detail in [0.0, 4.0, 10.0] {
        for smooth in [0.0, 7.0, 10.0] {
            let out = chrome(&s, detail, smooth, 128);
            assert!(out.iter().zip(&src).all(|(a, b)| (a - b).abs() <= 1.0 / 255.0), "{detail} {smooth}: {out:?}");
        }
    }
}

#[test]
fn eight_bit_steps_in_a_deeper_document_keep_their_tone_too() {
    for sample in [SampleType::U16, SampleType::F32] {
        let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, sample, false));
        for x in 0..128 {
            s.fill_rect(Rect::new(x, 0, x + 1, 64), &[(64 + x / 32) as f32 / 255.0]);
        }
        let src = s.read_region(B);
        for detail in [0.0, 4.0, 10.0] {
            for smooth in [0.0, 7.0, 10.0] {
                let out = chrome(&s, detail, smooth, 128);
                assert!(out.iter().zip(&src).all(|(a, b)| (a - b).abs() <= 1.0 / 255.0), "{sample:?} {detail} {smooth}: {out:?}");
                // One decision for the layer: the tiles do not differ from the whole.
                assert!(out == chrome(&s, detail, smooth, 19), "{sample:?} {detail} {smooth}");
            }
        }
        // A value between two levels is not 8-bit data: the steps reflect beside each level change.
        s.fill_rect(Rect::new(0, 0, 1, 1), &[64.5 / 255.0]);
        let out = chrome(&s, 4.0, 7.0, 128);
        assert!(out[62..66].iter().zip(&src[62..66]).all(|(a, b)| (a - b).abs() > 0.2), "{sample:?}: {out:?}");
    }
}

#[test]
fn eight_bit_levels_converted_to_linear_light_keep_their_tone_too() {
    // A 32-bit document holds linear light: its 8-bit levels are decoded on conversion.
    for mode in [ColorMode::Rgb, ColorMode::Grayscale] {
        let decode = |v: f32| if mode == ColorMode::Rgb { photocraft_color::convert::srgb_to_linear(v) } else { v.powf(1.732) };
        let mut s = Surface::new(PixelFormat::new(mode, SampleType::F32, false));
        let level = |x: i32| decode((64 + x / 32) as f32 / 255.0);
        for x in 0..128 {
            let v = level(x);
            s.fill_rect(Rect::new(x, 0, x + 1, 64), &vec![v; mode.color_channels()]);
        }
        let src = s.read_region(B);
        let n = mode.color_channels();
        for detail in [0.0, 4.0, 10.0] {
            for smooth in [0.0, 7.0, 10.0] {
                let out = chrome(&s, detail, smooth, 128);
                assert!(out.iter().zip(&src).all(|(a, b)| (a - b).abs() <= 0.005), "{mode:?} {detail} {smooth}: {out:?}");
                assert!(out == chrome(&s, detail, smooth, 19), "{mode:?} {detail} {smooth}");
            }
        }
        // One value that no 8-bit level decodes to: the steps reflect beside each level change.
        s.fill_rect(Rect::new(0, 0, 1, 1), &vec![decode(64.5 / 255.0); n]);
        let out = chrome(&s, 4.0, 7.0, 128);
        assert!((62 * n..66 * n).all(|i| (out[i] - src[i]).abs() > 0.2), "{mode:?}: {out:?}");
    }
}

#[test]
fn a_step_has_a_broad_highlight_and_shadow_and_more_ripples_at_high_detail() {
    let mut s = gray();
    s.fill_rect(Rect::new(64, 0, 128, 64), &[1.0]);
    let row = chrome(&s, 4.0, 7.0, 128);
    assert!(row[30] < 0.01 && row[98] > 0.99);
    assert!(row[58..62].iter().all(|&v| v > 0.8));
    assert!(row[65..69].iter().all(|&v| v < 0.5));
    let variation = |row: &[f32]| row[45..83].windows(2).map(|p| (p[0] - p[1]).abs()).sum::<f32>();
    let high = chrome(&s, 10.0, 7.0, 128);
    assert!(variation(&high) > 1.5 * variation(&chrome(&s, 0.0, 7.0, 128)));

    let low_smooth = chrome(&s, 10.0, 0.0, 128);
    assert!(variation(&low_smooth) > variation(&chrome(&s, 4.0, 0.0, 128)));
    // The finer rim peaks just inside the bright side of the step.
    for (smooth, row) in [(0.0, &low_smooth), (7.0, &high)] {
        let edge = &row[63..67];
        assert!(edge.windows(3).any(|p| p[0] < p[1] && p[1] > p[2]), "Smoothness {smooth}: {edge:?}");
    }
}

#[test]
fn detail_and_smoothness_control_checker_contrast_across_tiles_and_swatches() {
    let mut s = gray();
    for y in 0..8 {
        for x in 0..16 {
            if (x + y) % 2 == 1 {
                s.fill_rect(Rect::new(8 * x, 8 * y, 8 * x + 8, 8 * y + 8), &[1.0]);
            }
        }
    }
    let contrast = |detail, smooth| {
        let out = chrome(&s, detail, smooth, 128);
        assert!(out == chrome(&s, detail, smooth, 19));
        let p = || out.as_chunks::<128>().0[16..48].iter().flat_map(|row| &row[32..96]);
        let mean = p().sum::<f32>() / 2048.0;
        (p().map(|v| (v - mean).powi(2)).sum::<f32>() / 2048.0).sqrt()
    };
    let usual = contrast(4.0, 7.0);
    assert!(usual > 0.3 && contrast(0.0, 7.0) < usual * 0.6);
    assert!(contrast(10.0, 7.0) > 0.3);
    assert!(contrast(4.0, 0.0) > 2.0 * contrast(4.0, 10.0));
}

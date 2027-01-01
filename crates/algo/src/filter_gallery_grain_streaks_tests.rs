//! Directional grain on flat patches and sharp edges, from the measurements in #28849.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const B: Rect = Rect::new(0, 0, 256, 256);

fn grain(source: &Surface, kind: &str, intensity: f32, tile: i32) -> Vec<f32> {
    let mut effect = GalleryEffect::new(GalleryFilter::Grain);
    assert!(effect.set_choice("grainType", kind));
    effect.set("intensity", intensity);
    let params = FilterParams::FilterGallery { effects: vec![effect] };
    apply_tiled(source, &params, B, B, None, tile, Some(B)).read_region(B)
}

#[test]
fn the_streak_spans_the_picture_with_fine_grain_along_it() {
    let mut source = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    source.fill_rect(B, &[0.5]);
    for kind in ["horizontal", "vertical"] {
        let out = grain(&source, kind, 40.0, 256);
        let at = |x: usize, y: usize| out[if kind == "horizontal" { y * 256 + x } else { x * 256 + y }];
        // Average differences along a streak, across it and between its two ends.
        let difference = |dx: usize, dy: usize| {
            let mut sum = 0.0;
            for y in 0..256 - dy {
                for x in 0..256 - dx {
                    sum += (at(x, y) - at(x + dx, y + dy)).abs();
                }
            }
            sum / ((256 - dx) * (256 - dy)) as f32
        };
        let along = difference(1, 0);
        let across = difference(0, 1);
        let ends = difference(240, 0);
        let separate = difference(0, 4);
        assert!(along > 0.03 && along < across, "{kind}: along {along}, across {across}");
        assert!(ends < separate * 0.85, "{kind}: ends {ends}, separate lines {separate}");
    }
}

#[test]
fn primary_colours_darken_without_tinting_and_only_the_boundary_blends() {
    let mut source = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    for (i, (start, end)) in [(0, 80), (80, 160), (160, 256)].into_iter().enumerate() {
        let mut pixel = [50.0 / 255.0; 4];
        pixel[i] = 200.0 / 255.0;
        pixel[3] = i as f32 * 0.25 + 0.5;
        source.fill_rect(Rect::new(start, 0, end, 256), &pixel);
    }
    let input = source.read_region(B);
    for kind in ["horizontal", "vertical"] {
        assert!(grain(&source, kind, 0.0, 256) == input);
        let out = grain(&source, kind, 40.0, 256);
        assert!(out == grain(&source, kind, 40.0, 63), "{kind}: tile seam");
        let mut sums = [0.0; 3];
        for (src, dst) in input.as_chunks::<4>().0.iter().zip(out.as_chunks::<4>().0) {
            assert_eq!(dst[3], src[3]);
        }
        let mut blended = 0;
        for row in out.as_chunks::<4>().0.chunks(256) {
            for (i, start) in [0, 80, 160].into_iter().enumerate() {
                for pixel in &row[start + 10..start + 70] {
                    sums[i] += pixel[i];
                    for j in [(i + 1) % 3, (i + 2) % 3] {
                        assert!((pixel[j] - 0.25 * pixel[i]).abs() < 1.0 / 255.0, "{kind}: {pixel:?}");
                    }
                }
            }
            if row[77][1] > row[77][0] * 0.3 {
                blended += 1;
            }
        }
        assert!(blended > 128, "{kind}: missing green on the red side of the border");
        for sum in sums {
            let mean = sum * 255.0 / (60.0 * 256.0);
            assert!((50.0..125.0).contains(&mean), "{kind}: {mean}");
        }
    }
}

#[test]
fn gray_quarters_gain_contrast_while_a_black_white_edge_stays_sharp() {
    let mut source = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    for (x, level) in [(0, 0.25), (64, 0.0), (128, 1.0), (192, 0.75)] {
        source.fill_rect(Rect::new(x, 0, x + 64, 256), &[level]);
    }
    for kind in ["horizontal", "vertical"] {
        let out = grain(&source, kind, 40.0, 256);
        let mut dark = 0.0;
        let mut light = 0.0;
        for row in out.as_chunks::<256>().0 {
            assert!(row[64..128].iter().all(|&v| v == 0.0) && row[128..192].iter().all(|&v| v == 1.0), "{kind}");
            dark += row[..64].iter().sum::<f32>();
            light += row[192..].iter().sum::<f32>();
        }
        assert!(dark < 0.15 * 64.0 * 256.0 && light > 0.85 * 64.0 * 256.0, "{kind}");
    }
}

#[test]
fn the_colour_stored_under_transparency_does_not_tint_the_visible_edge() {
    let build = |hidden: [f32; 3]| {
        let mut source = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
        source.fill_rect(Rect::new(0, 0, 128, 256), &[200.0 / 255.0, 50.0 / 255.0, 50.0 / 255.0, 1.0]);
        source.fill_rect(Rect::new(128, 0, 256, 256), &[hidden[0], hidden[1], hidden[2], 0.0]);
        source
    };
    let (black, blue) = (build([0.0; 3]), build([0.0, 0.0, 1.0]));
    for kind in ["horizontal", "vertical"] {
        let (a, b) = (grain(&black, kind, 40.0, 256), grain(&blue, kind, 40.0, 256));
        let near_edge =
            |out: &[f32]| (0..256).flat_map(|y| (110..128).flat_map(move |x| (0..3).map(move |c| (y * 256 + x) * 4 + c))).map(|i| out[i]).collect::<Vec<_>>();
        assert!(near_edge(&a) == near_edge(&b), "{kind}: the hidden colour changed the visible pixels");
        assert!(a == grain(&black, kind, 40.0, 63), "{kind}: tile seam");
    }
}

#[test]
fn near_maximum_colours_with_mixed_visibility_stay_finite() {
    let area = Rect::new(0, 0, 32, 32);
    let mut source = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    for y in 0..32 {
        for x in 0..32 {
            // Rows of three visible pixels out of every five, plus one column on the fourth row.
            let visible = y % 5 < 3 || (y % 5 == 3 && x == 13);
            let pixel = if visible { [f32::MAX, 1.0, 1.0, 1.0] } else { [0.0; 4] };
            source.fill_rect(Rect::new(x, y, x + 1, y + 1), &pixel);
        }
    }
    for kind in ["horizontal", "vertical"] {
        let mut effect = GalleryEffect::new(GalleryFilter::Grain);
        assert!(effect.set_choice("grainType", kind));
        effect.set("intensity", 20.0);
        let params = FilterParams::FilterGallery { effects: vec![effect] };
        let out = apply_tiled(&source, &params, area, area, None, 32, Some(area)).read_region(area);
        assert!(out.iter().all(|v| v.is_finite()), "{kind}: a channel is not finite");
    }
}

#[test]
fn signed_and_non_finite_colours_stay_finite() {
    let area = Rect::new(0, 0, 32, 32);
    let pixels = [[-1e30, 1e-10, 0.0], [f32::INFINITY, 0.5, 0.5], [f32::NEG_INFINITY, 0.5, 0.5], [f32::NAN, 0.5, 0.5]];
    for pixel in pixels {
        let mut source = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, false));
        source.fill_rect(area, &pixel);
        for kind in ["horizontal", "vertical"] {
            // Below the default the effect blends with the source; from it on, it replaces it.
            for intensity in [20.0, 40.0] {
                let mut effect = GalleryEffect::new(GalleryFilter::Grain);
                assert!(effect.set_choice("grainType", kind));
                effect.set("intensity", intensity);
                let params = FilterParams::FilterGallery { effects: vec![effect] };
                let out = apply_tiled(&source, &params, area, area, None, 32, Some(area)).read_region(area);
                assert!(out.iter().all(|v| v.is_finite()), "{kind} {intensity} {pixel:?}: a channel is not finite");
            }
        }
    }
}

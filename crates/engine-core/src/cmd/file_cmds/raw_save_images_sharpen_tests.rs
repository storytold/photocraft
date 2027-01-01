//! Output sharpening of RAW Develop's Save Images (#28746): runs after resize and in addition to the photo's own
//! Detail sharpening, matches the measured strength and reach across all nine medium/amount settings, scales the paper
//! settings with resolution while keeping Screen resolution-independent, and leaves flat areas unchanged.

use std::sync::Arc;

use craft::imaging::save_images::{SaveDepth, SaveFit, SaveFormat, SaveImagesOptions, SaveSpace, SharpenAmount, SharpenFor};
use photocraft_algo::camera_raw::CameraRaw;
use photocraft_geom::Rect;
use photocraft_raw::testgen::{DngSpec, mosaic};
use serde_json::json;

use super::{RawSaveInput, develop, finish};
use crate::Session;
use crate::jobs::JobCtx;
use crate::prefs::Preferences;

/// A developed 16-bit ProPhoto photo with hard grey steps, colour patches, fine lines, and flat areas
/// modeled on the reference chart in #28615 (18% grey field, dark grid lines, colour patches, and twelve grey steps)
/// at 960×640 so it runs quickly in unit tests while matching the reference chart's edge density.
fn test_photo() -> Session {
    let (w, h) = (960_i32, 640_i32);
    let mut s = crate::session();
    s.execute("file.new", json!({"width": w, "height": h, "depth": 16, "background": "white"})).unwrap();
    let state = s.active_mut().unwrap();
    let doc = Arc::make_mut(state.doc_mut());
    doc.icc_profile = Some(Arc::new(craft_cms::Builtin::ProPhotoCompat.profile().to_bytes().to_vec()));
    let surface = doc.layers[0].surface_mut().unwrap();
    let ch = surface.format().channels();
    let alpha = surface.format().alpha;
    let fill_rgb = |surface: &mut photocraft_raster::Surface, rect: Rect, rgb: [f32; 3]| {
        let mut px = vec![0.0_f32; ch];
        let n = 3.min(ch);
        px[..n].copy_from_slice(&rgb[..n]);
        if alpha {
            *px.last_mut().unwrap() = 1.0;
        }
        surface.fill_rect(rect, &px);
    };

    // Base 18% grey field.
    fill_rgb(surface, Rect::new(0, 0, w, h), [118.0 / 255.0; 3]);

    // Dark fine grid lines across the background.
    for x in (80..w).step_by(160) {
        fill_rgb(surface, Rect::new(x, 0, x + 1, h), [20.0 / 255.0; 3]);
    }
    for y in (80..h).step_by(160) {
        fill_rgb(surface, Rect::new(0, y, w, y + 1), [20.0 / 255.0; 3]);
    }

    // Six flat colour patches.
    let patches = [
        [200.0 / 255.0, 40.0 / 255.0, 40.0 / 255.0],
        [40.0 / 255.0, 180.0 / 255.0, 60.0 / 255.0],
        [40.0 / 255.0, 80.0 / 255.0, 200.0 / 255.0],
        [210.0 / 255.0, 190.0 / 255.0, 40.0 / 255.0],
        [180.0 / 255.0, 50.0 / 255.0, 180.0 / 255.0],
        [40.0 / 255.0, 180.0 / 255.0, 190.0 / 255.0],
    ];
    for (i, rgb) in patches.iter().enumerate() {
        let x0 = 48 + (i as i32) * 144;
        fill_rgb(surface, Rect::new(x0, 48, x0 + 112, 192), *rgb);
    }

    // Twelve grey steps (sRGB 0, 23, 46, 70, 93, 116, 139, 162, 185, 209, 232, 255).
    let steps = [0.0, 23.0, 46.0, 70.0, 93.0, 116.0, 139.0, 162.0, 185.0, 209.0, 232.0, 255.0];
    for (i, &g) in steps.iter().enumerate() {
        let x0 = 48 + (i as i32) * 72;
        fill_rgb(surface, Rect::new(x0, 260, x0 + 72, 420), [g / 255.0; 3]);
    }

    // Four bright patches.
    for (i, &g) in [0.75, 0.85, 0.95, 1.0].iter().enumerate() {
        let x0 = 48 + (i as i32) * 216;
        fill_rgb(surface, Rect::new(x0, 470, x0 + 176, 590), [g; 3]);
    }

    s
}

fn save_options(sharpen: bool, medium: SharpenFor, amount: SharpenAmount, resolution: u32) -> SaveImagesOptions {
    let mut options = SaveImagesOptions::default();
    options.format = SaveFormat::Tiff;
    options.space = SaveSpace::Srgb;
    options.depth = SaveDepth::Bits16;
    options.resolution = resolution;
    options.sharpen = sharpen;
    options.sharpen_for = medium;
    options.amount = amount;
    options
}

fn flattened_rgb(s: &Session) -> Vec<[f32; 4]> {
    photocraft_compose::flatten(&s.active().unwrap().doc).px.clone()
}

/// Root-mean-square change across RGB channels on a 0..255 scale.
fn rms_change_255(a: &[[f32; 4]], b: &[[f32; 4]]) -> f64 {
    assert_eq!(a.len(), b.len());
    let mut sum_sq = 0.0_f64;
    let mut count = 0_usize;
    for (pa, pb) in a.iter().zip(b.iter()) {
        for c in 0..3 {
            let d = f64::from((pa[c] - pb[c]) * 255.0);
            sum_sq += d * d;
            count += 1;
        }
    }
    (sum_sq / count.max(1) as f64).sqrt()
}

#[test]
fn nine_settings_match_measured_strength_and_ordering() {
    let mut base_session = test_photo();
    finish(&mut base_session, &save_options(false, SharpenFor::Screen, SharpenAmount::Standard, 300)).unwrap();
    let base = flattened_rgb(&base_session);

    let targets = [
        (SharpenFor::Screen, SharpenAmount::Low, 1.50_f64),
        (SharpenFor::Screen, SharpenAmount::Standard, 2.52),
        (SharpenFor::Screen, SharpenAmount::High, 4.08),
        (SharpenFor::GlossyPaper, SharpenAmount::Low, 3.07),
        (SharpenFor::GlossyPaper, SharpenAmount::Standard, 5.20),
        (SharpenFor::GlossyPaper, SharpenAmount::High, 9.16),
        (SharpenFor::MattePaper, SharpenAmount::Low, 3.43),
        (SharpenFor::MattePaper, SharpenAmount::Standard, 5.82),
        (SharpenFor::MattePaper, SharpenAmount::High, 10.34),
    ];

    let mut measured = Vec::new();
    for (medium, amount, target) in targets {
        let mut s = test_photo();
        finish(&mut s, &save_options(true, medium, amount, 300)).unwrap();
        let px = flattened_rgb(&s);
        let rms = rms_change_255(&px, &base);
        measured.push((medium, amount, target, rms));
    }

    // Glossy Standard at 150 ppi.
    let mut glossy_150 = test_photo();
    finish(&mut glossy_150, &save_options(true, SharpenFor::GlossyPaper, SharpenAmount::Standard, 150)).unwrap();
    let rms_150 = rms_change_255(&flattened_rgb(&glossy_150), &base);

    // Check every setting is within 25% of the measured target.
    for (medium, amount, target, rms) in &measured {
        let rel_err = (rms - target).abs() / target;
        assert!(rel_err <= 0.25, "{medium:?} {amount:?}: rms={rms:.3} differs from target {target:.2} by {:.1}%", rel_err * 100.0);
    }
    let rel_150 = (rms_150 - 4.47).abs() / 4.47;
    assert!(rel_150 <= 0.25, "Glossy Standard @150ppi: rms={rms_150:.3} differs from target 4.47 by {:.1}%", rel_150 * 100.0);

    // Check ordering: Low < Standard < High for each medium, and Screen < Glossy < Matte for each amount.
    for group in measured.as_chunks::<3>().0 {
        assert!(group[0].3 < group[1].3 && group[1].3 < group[2].3, "ordering failed in {group:?}");
    }
    for i in 0..3 {
        assert!(measured[i].3 < measured[3 + i].3 && measured[3 + i].3 < measured[6 + i].3, "medium ordering failed at level {i}");
    }
}

#[test]
fn paper_settings_follow_resolution_and_screen_does_not() {
    let run = |medium, ppi| {
        let mut s = test_photo();
        finish(&mut s, &save_options(true, medium, SharpenAmount::Standard, ppi)).unwrap();
        flattened_rgb(&s)
    };
    let mut base_s = test_photo();
    finish(&mut base_s, &save_options(false, SharpenFor::Screen, SharpenAmount::Standard, 300)).unwrap();
    let base = flattened_rgb(&base_s);

    // Screen is independent of resolution.
    assert_eq!(run(SharpenFor::Screen, 72), run(SharpenFor::Screen, 300));
    assert_eq!(run(SharpenFor::Screen, 150), run(SharpenFor::Screen, 300));

    // Glossy and Matte follow resolution across low and high ppi (including below 45 ppi and above 1200 ppi).
    for medium in [SharpenFor::GlossyPaper, SharpenFor::MattePaper] {
        let r30 = rms_change_255(&run(medium, 30), &base);
        let r150 = rms_change_255(&run(medium, 150), &base);
        let r300 = rms_change_255(&run(medium, 300), &base);
        assert!(r150 > r30 * 1.05, "{medium:?}: 150 ppi ({r150:.3}) should be stronger than 30 ppi ({r30:.3})");
        assert!(r300 > r150 * 1.05, "{medium:?}: 300 ppi ({r300:.3}) should be stronger than 150 ppi ({r150:.3})");
    }
    for medium in [crate::prefs::RawSharpen::Glossy, crate::prefs::RawSharpen::Matte] {
        let radii: Vec<f32> = [15.0, 30.0, 45.0, 150.0, 300.0, 1200.0, 2400.0]
            .into_iter()
            .map(|ppi| medium.output_sharpening(crate::prefs::RawSharpenAmount::Standard, ppi).unwrap().1)
            .collect();
        for pair in radii.windows(2) {
            assert!(pair[1] > pair[0], "{medium:?}: paper radius should grow with ppi ({radii:?})");
        }
    }
}

#[test]
fn flat_areas_stay_unchanged() {
    let flat_doc = || {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 48, "height": 48, "depth": 16, "background": "white"})).unwrap();
        let state = s.active_mut().unwrap();
        let doc = Arc::make_mut(state.doc_mut());
        doc.icc_profile = Some(Arc::new(craft_cms::Builtin::ProPhotoCompat.profile().to_bytes().to_vec()));
        let surface = doc.layers[0].surface_mut().unwrap();
        let ch = surface.format().channels();
        let mut px = vec![0.45_f32; ch];
        if surface.format().alpha {
            *px.last_mut().unwrap() = 1.0;
        }
        surface.fill_rect(Rect::new(0, 0, 48, 48), &px);
        s
    };

    let mut base_s = flat_doc();
    finish(&mut base_s, &save_options(false, SharpenFor::Screen, SharpenAmount::Standard, 300)).unwrap();
    let base = flattened_rgb(&base_s);

    for medium in [SharpenFor::Screen, SharpenFor::GlossyPaper, SharpenFor::MattePaper] {
        for amount in [SharpenAmount::Low, SharpenAmount::Standard, SharpenAmount::High] {
            let mut s = flat_doc();
            finish(&mut s, &save_options(true, medium, amount, 300)).unwrap();
            let got = flattened_rgb(&s);
            let max_diff = got.iter().zip(base.iter()).flat_map(|(a, b)| (0..3).map(move |c| (a[c] - b[c]).abs() * 255.0)).fold(0.0_f32, f32::max);
            assert!(max_diff < 1e-3, "{medium:?} {amount:?} changed a flat area by {max_diff}");
        }
    }
}

#[test]
fn output_sharpening_runs_after_resize_and_in_addition_to_detail_sharpening() {
    crate::install().unwrap();
    let (w, h) = (64_usize, 64_usize);
    let scene: Vec<[f32; 3]> = (0..w * h).map(|i| if i % w < w / 2 { [0.20; 3] } else { [0.35; 3] }).collect();
    let raw_bytes = DngSpec::cfa(w, h, mosaic(&scene, w, [0, 1, 1, 2], 0, 65535)).build();

    let mut settings = CameraRaw::default();
    settings.sharpen_amount = 40.0;
    settings.sharpen_radius = 1.0;
    let input = RawSaveInput::new("step.dng", None, settings, Default::default());

    let mut no_output_sharpen = save_options(false, SharpenFor::GlossyPaper, SharpenAmount::High, 300);
    no_output_sharpen.resize = true;
    no_output_sharpen.fit = SaveFit::Percentage;
    no_output_sharpen.percent = 50.0;

    let mut with_output_sharpen = no_output_sharpen.clone();
    with_output_sharpen.sharpen = true;

    let ctx = JobCtx::new();
    let without = develop(&Preferences::default(), &input, &raw_bytes, &no_output_sharpen, &ctx).unwrap().0;
    let with = develop(&Preferences::default(), &input, &raw_bytes, &with_output_sharpen, &ctx).unwrap().0;

    let px_without = flattened_rgb(&without);
    let px_with = flattened_rgb(&with);
    assert_eq!(without.active().unwrap().doc.size.width, 32);
    assert_eq!(with.active().unwrap().doc.size.width, 32);

    // Output sharpening must still run even though the photo already had sharpen_amount = 40.
    let rms = rms_change_255(&px_with, &px_without);
    assert!(rms > 1.0, "output sharpening must apply on top of Detail sharpening (rms={rms:.3})");

    // Because output sharpening runs AFTER resize, the halo around the vertical edge at x = 16
    // reaches ~5 pixels into the 32-px resized image (pixel x = 12, 4 px left of edge, changes).
    let row = 16_usize * 32;
    let far_left_diff = (px_with[row + 2][1] - px_without[row + 2][1]).abs() * 255.0;
    let near_edge_diff = (px_with[row + 15][1] - px_without[row + 15][1]).abs() * 255.0;
    let reach_4px_diff = (px_with[row + 12][1] - px_without[row + 12][1]).abs() * 255.0;
    assert!(far_left_diff < 1e-2, "flat interior stayed unchanged ({far_left_diff})");
    assert!(near_edge_diff > 5.0, "edge pixel got strong halo ({near_edge_diff})");
    assert!(reach_4px_diff > 0.2, "Glossy halo reaches ~5 px in the resized picture (diff at 4 px = {reach_4px_diff})");
}

#[test]
fn screen_reaches_about_two_pixels_and_paper_about_five_at_300_ppi() {
    let step_doc = || {
        let (w, h) = (64_i32, 32_i32);
        let mut s = crate::session();
        s.execute("file.new", json!({"width": w, "height": h, "depth": 16, "background": "white"})).unwrap();
        let state = s.active_mut().unwrap();
        let doc = Arc::make_mut(state.doc_mut());
        doc.icc_profile = Some(Arc::new(craft_cms::Builtin::ProPhotoCompat.profile().to_bytes().to_vec()));
        let surface = doc.layers[0].surface_mut().unwrap();
        let ch = surface.format().channels();
        let alpha = surface.format().alpha;
        let fill = |surface: &mut photocraft_raster::Surface, rect: Rect, v: f32| {
            let mut px = vec![v; ch];
            if alpha {
                *px.last_mut().unwrap() = 1.0;
            }
            surface.fill_rect(rect, &px);
        };
        fill(surface, Rect::new(0, 0, w / 2, h), 0.30);
        fill(surface, Rect::new(w / 2, 0, w, h), 0.70);
        s
    };

    let mut base_s = step_doc();
    finish(&mut base_s, &save_options(false, SharpenFor::Screen, SharpenAmount::Standard, 300)).unwrap();
    let base = flattened_rgb(&base_s);

    let reach = |medium| {
        let mut s = step_doc();
        finish(&mut s, &save_options(true, medium, SharpenAmount::Standard, 300)).unwrap();
        let got = flattened_rgb(&s);
        let row = 16_usize * 64;
        // Count how many pixels to the right of the edge at x = 32 change by at least 0.2 levels (0..255).
        (0..20_usize).filter(|&dx| (got[row + 32 + dx][1] - base[row + 32 + dx][1]).abs() * 255.0 >= 0.2).count()
    };

    let screen_reach = reach(SharpenFor::Screen);
    let glossy_reach = reach(SharpenFor::GlossyPaper);
    let matte_reach = reach(SharpenFor::MattePaper);
    assert!((2..=3).contains(&screen_reach), "Screen reach should be ~2 px, got {screen_reach}");
    assert!((4..=6).contains(&glossy_reach), "Glossy reach at 300 ppi should be ~5 px, got {glossy_reach}");
    assert!((4..=6).contains(&matte_reach), "Matte reach at 300 ppi should be ~5 px, got {matte_reach}");
    assert!(glossy_reach > screen_reach && matte_reach > screen_reach);
}

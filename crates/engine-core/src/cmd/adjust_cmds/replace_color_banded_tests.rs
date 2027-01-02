//! Part of #35277: banded `image.adjustments.replaceColor` processing so Replace Color works on
//! large panoramas (such as 72,710 × 11,313) without hitting the fixed 8 GiB `check_dense` limit,
//! stays bit-for-bit identical to whole-image processing, respects cancellation, and leaves the
//! document untouched on OOM or budget refusal.

use photocraft_algo::tone;
use photocraft_color::PixelFormat;
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::{Value, json};

use super::{ReplaceColorMatch, adjust_as_filter, process_replace_color_surface_in, process_surface_in};
use crate::{EngineError, Session};

const REPLACE_COLOR: &str = "image.adjustments.replaceColor";
const PANORAMA_W: u32 = 72_710;
const PANORAMA_H: u32 = 11_313;

/// Builds a multi-colour 32 × 28 test surface with gradients, neutral greys, and transparent holes
/// so every chunk boundary sees varied match weights.
fn varied_surface(fmt: PixelFormat, default: &[f32]) -> Surface {
    let mut surf = Surface::with_default(fmt, default);
    let w = 32;
    let h = 28;
    let n = fmt.channels();
    let mut raw = Vec::with_capacity((w * h) as usize * n);
    for y in 0..h {
        for x in 0..w {
            let rgba = if (x + y) % 11 == 0 && fmt.alpha {
                [0.9, 0.1, 0.1, 0.0]
            } else if x < 10 {
                [0.9, (y as f32) / (h as f32) * 0.4, 0.1, 1.0]
            } else if x < 20 {
                [0.15, 0.75, (y as f32) / (h as f32) * 0.5, 0.6]
            } else {
                [(x as f32) / (w as f32), (y as f32) / (h as f32), 0.85, 1.0]
            };
            let mut enc = [0.0f32; 8];
            let m = photocraft_raster::from_rgba_into(&fmt, rgba, &mut enc);
            raw.extend_from_slice(&enc[..m]);
        }
    }
    surf.write_region(Rect::from_xywh(0, 0, w, h), &raw);
    surf
}

fn assert_surfaces_identical(a: &Surface, b: &Surface, area: Rect, label: &str) {
    let raw_a = a.read_region(area);
    let raw_b = b.read_region(area);
    assert_eq!(raw_a.len(), raw_b.len(), "{label}: buffer lengths differ");
    for (i, (va, vb)) in raw_a.iter().zip(&raw_b).enumerate() {
        assert_eq!(va.to_bits(), vb.to_bits(), "{label}: sample {i} differs ({va} vs {vb})");
    }
}

/// Forced small-chunk (7×7) Replace Color matches whole-image `process_surface_in` bit-for-bit
/// across Single, Localized, and multi-sample Add/Subtract matchers, with and without selections
/// (both zero-default sparse and nonzero-default inverted selections).
#[test]
fn small_chunks_match_whole_image_bit_for_bit() {
    let area = Rect::from_xywh(0, 0, 32, 28);
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 28, "mode": "rgb", "depth": 8, "background": "transparent"})).unwrap();
    let base = varied_surface(PixelFormat::RGBA8, &[0.0, 0.0, 0.0, 0.0]);
    s.edit("seed", |doc, _| {
        *doc.layers[0].surface_mut().unwrap() = base.clone();
        Ok(())
    })
    .unwrap();

    let sparse_sel = {
        let mut m = Surface::new(PixelFormat::GRAY8);
        m.fill_rect(Rect::new(4, 3, 25, 22), &[0.5]);
        m.fill_rect(Rect::new(8, 6, 18, 16), &[1.0]);
        m
    };
    let inverted_sel = {
        let mut m = Surface::with_default(PixelFormat::GRAY8, &[1.0]);
        m.fill_rect(Rect::new(10, 8, 20, 18), &[0.0]);
        m
    };

    let cases: [(&str, Value); 3] = [
        ("single", json!({"color": "#e61919", "fuzziness": 60, "hue": 120, "saturation": 25, "lightness": -15})),
        ("localized", json!({"localized": true, "color": "#e61919", "fuzziness": 65, "hue": -90, "saturation": 20, "lightness": 10})),
        (
            "multi-sample",
            json!({
                "points": [[3, 4], [14, 10]],
                "subtractPoints": [[26, 20]],
                "order": ["+", "+", "-"],
                "fuzziness": 55,
                "hue": 140,
                "saturation": 30,
                "lightness": -10,
            }),
        ),
    ];

    let selections: [(&str, Option<&Surface>); 3] = [("none", None), ("sparse", Some(&sparse_sel)), ("inverted", Some(&inverted_sel))];

    for (case_name, params) in &cases {
        let matcher = ReplaceColorMatch::new(&s, params).unwrap();
        let (h, sat, l) = (
            params["hue"].as_f64().unwrap_or(0.0) as f32,
            params["saturation"].as_f64().unwrap_or(0.0) as f32,
            params["lightness"].as_f64().unwrap_or(0.0) as f32,
        );
        for (sel_name, sel) in selections {
            let mut whole = base.clone();
            process_surface_in(&mut whole, area, sel, &mut |px, r| {
                let mask = matcher.coverage(px, r.width() as usize, 1.0, [r.x0 as f32, r.y0 as f32]);
                tone::replace_color_masked(px, &mask, h, sat, l);
            })
            .unwrap();

            let mut chunked = base.clone();
            process_replace_color_surface_in(&mut chunked, area, sel, &crate::jobs::JobCtx::new(), 7, &mut |px, r| {
                let mask = matcher.coverage(px, r.width() as usize, 1.0, [r.x0 as f32, r.y0 as f32]);
                tone::replace_color_masked(px, &mask, h, sat, l);
            })
            .unwrap();

            assert_surfaces_identical(&whole, &chunked, area, &format!("{case_name} / sel={sel_name}"));
        }
    }
}

/// Forced small-chunk processing matches whole-image processing across 16-bit RGB, Grayscale,
/// and opaque-default surfaces where the default colour itself changes.
#[test]
fn small_chunks_match_whole_image_across_depths_and_opaque_default() {
    let area = Rect::from_xywh(0, 0, 32, 28);
    let cases: [(&str, PixelFormat, &[f32]); 3] = [
        ("rgba16-opaque-default", PixelFormat::RGBA16, &[0.9, 0.1, 0.1, 1.0]),
        ("gray8-opaque", PixelFormat::GRAY8, &[0.5]),
        ("rgb8-no-alpha", PixelFormat { alpha: false, ..PixelFormat::RGBA8 }, &[0.9, 0.1, 0.1]),
    ];
    for (label, fmt, default) in cases {
        let base = varied_surface(fmt, default);
        let mut whole = base.clone();
        process_surface_in(&mut whole, area, None, &mut |px, _| {
            tone::replace_color(px, [0.9, 0.1, 0.1], 60.0, 110.0, 20.0, -10.0);
        })
        .unwrap();

        let mut chunked = base.clone();
        process_replace_color_surface_in(&mut chunked, area, None, &crate::jobs::JobCtx::new(), 7, &mut |px, _| {
            tone::replace_color(px, [0.9, 0.1, 0.1], 60.0, 110.0, 20.0, -10.0);
        })
        .unwrap();

        assert_surfaces_identical(&whole, &chunked, area, label);
    }
}

/// Creates a sparse 72,710 × 11,313 panorama with two distant patches (far apart enough that dense
/// `content_bounds` exceeds the 8 GiB `check_dense` limit: ~800 MP × 64 B ≈ 51 GiB).
fn sparse_panorama(background: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": PANORAMA_W, "height": PANORAMA_H, "mode": "rgb", "depth": 8, "background": background})).unwrap();
    s.edit("paint distant patches", |doc, _| {
        let surf = doc.layers[0].surface_mut().unwrap();
        surf.fill_rect(Rect::from_xywh(100, 100, 32, 32), &[0.9, 0.1, 0.1, 1.0]);
        surf.fill_rect(Rect::from_xywh(72_000, 11_000, 32, 32), &[0.9, 0.1, 0.1, 1.0]);
        surf.fill_rect(Rect::from_xywh(72_040, 11_000, 32, 32), &[0.1, 0.2, 0.9, 1.0]);
        Ok(())
    })
    .unwrap();
    s
}

/// A small control document with the exact same patch colour so panorama results can be verified
/// against the expected pixel value.
fn control_pixel(params: Value) -> [f32; 4] {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 64, "mode": "rgb", "depth": 8, "background": "transparent"})).unwrap();
    s.edit("paint control", |doc, _| {
        let surf = doc.layers[0].surface_mut().unwrap();
        surf.fill_rect(Rect::from_xywh(0, 0, 32, 32), &[0.9, 0.1, 0.1, 1.0]);
        surf.fill_rect(Rect::from_xywh(32, 0, 32, 32), &[0.1, 0.2, 0.9, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute(REPLACE_COLOR, params).unwrap();
    s.active().unwrap().doc.layers[0].surface().unwrap().rgba(10, 10)
}

#[test]
fn large_panorama_standard_replace_color_succeeds_and_matches_control() {
    let params = json!({"color": "#e61919", "fuzziness": 50, "hue": 120, "saturation": 0, "lightness": 0});
    let expected = control_pixel(params.clone());
    assert!(expected[1] > expected[0], "control shifted red toward green: {expected:?}");

    for bg in ["transparent", "#ffffff"] {
        let mut s = sparse_panorama(bg);
        let surf_before = s.active().unwrap().doc.layers[0].surface().unwrap();
        let blue_before = surf_before.rgba(72_050, 11_010);
        let tiles_before = surf_before.tile_count();
        s.execute(REPLACE_COLOR, params.clone()).unwrap();
        let surf = s.active().unwrap().doc.layers[0].surface().unwrap();
        assert_eq!(surf.rgba(110, 110), expected, "near patch on {bg} panorama");
        assert_eq!(surf.rgba(72_010, 11_010), expected, "far patch on {bg} panorama");
        assert_eq!(surf.rgba(72_050, 11_010), blue_before, "blue patch untouched on {bg}");
        assert_eq!(surf.tile_count(), tiles_before, "must not materialize extra tiles on {bg}");
        if bg == "#ffffff" {
            assert_eq!(surf.rgba(36_000, 5_000), [1.0, 1.0, 1.0, 1.0], "white default untouched");
        }
    }
}

#[test]
fn large_panorama_localized_and_multisample_replace_color_succeed() {
    // Localized Color Clusters on 72,710 × 11,313
    let loc_params = json!({"localized": true, "color": "#e61919", "fuzziness": 50, "hue": 120});
    let expected_loc = control_pixel(loc_params.clone());
    let mut s = sparse_panorama("transparent");
    let blue_before = s.active().unwrap().doc.layers[0].surface().unwrap().rgba(72_050, 11_010);
    s.execute(REPLACE_COLOR, loc_params).unwrap();
    let surf = s.active().unwrap().doc.layers[0].surface().unwrap();
    assert_eq!(surf.rgba(110, 110), expected_loc);
    assert_eq!(surf.rgba(72_010, 11_010), expected_loc);
    assert_eq!(surf.rgba(72_050, 11_010), blue_before);

    // Multi-sample Add/Subtract on 72,710 × 11,313
    let mut s = sparse_panorama("transparent");
    let blue_before = s.active().unwrap().doc.layers[0].surface().unwrap().rgba(72_050, 11_010);
    s.execute(
        REPLACE_COLOR,
        json!({
            "points": [[110, 110], [72_010, 11_010]],
            "subtractPoints": [[72_050, 11_010]],
            "order": ["+", "+", "-"],
            "fuzziness": 45,
            "hue": 120,
        }),
    )
    .unwrap();
    let surf = s.active().unwrap().doc.layers[0].surface().unwrap();
    let shifted = surf.rgba(110, 110);
    assert!(shifted[1] > shifted[0], "red shifted toward green: {shifted:?}");
    assert_eq!(surf.rgba(72_010, 11_010), shifted, "far red patch shifted identically");
    assert_eq!(surf.rgba(72_050, 11_010), blue_before, "subtracted blue patch stayed blue");
}

#[test]
fn large_panorama_lab_range_replace_color_succeeds() {
    let mut s = sparse_panorama("transparent");
    let blue_before = s.active().unwrap().doc.layers[0].surface().unwrap().rgba(72_050, 11_010);
    // Red (#e61919) in D50 Lab is around L≈50, a≈72, b≈56.
    s.execute(REPLACE_COLOR, json!({"labMinimum": [40, 50, 35], "labMaximum": [60, 90, 75], "fuzziness": 30, "hue": 120})).unwrap();
    let surf = s.active().unwrap().doc.layers[0].surface().unwrap();
    let shifted = surf.rgba(110, 110);
    assert!(shifted[1] > shifted[0], "Lab range shifted near red patch: {shifted:?}");
    assert_eq!(surf.rgba(72_010, 11_010), shifted, "Lab range shifted far red patch identically");
    assert_eq!(surf.rgba(72_050, 11_010), blue_before, "blue patch stayed blue");
}

#[test]
fn large_panorama_smart_filter_replace_color_succeeds() {
    let mut surf = Surface::new(PixelFormat::RGBA8);
    surf.fill_rect(Rect::from_xywh(100, 100, 32, 32), &[0.9, 0.1, 0.1, 1.0]);
    surf.fill_rect(Rect::from_xywh(72_000, 11_000, 32, 32), &[0.9, 0.1, 0.1, 1.0]);
    surf.fill_rect(Rect::from_xywh(72_040, 11_000, 32, 32), &[0.1, 0.2, 0.9, 1.0]);
    let blue_before = surf.rgba(72_050, 11_010);

    let params = json!({"color": "#e61919", "fuzziness": 50, "hue": 120, "saturation": 0, "lightness": 0});
    let expected = control_pixel(params.clone());
    let filtered = adjust_as_filter("replaceColor", &params, &surf, None, false, None).unwrap().unwrap();
    assert_eq!(filtered.rgba(110, 110), expected);
    assert_eq!(filtered.rgba(72_010, 11_010), expected);
    assert_eq!(filtered.rgba(72_050, 11_010), blue_before);
}

#[test]
fn cancellation_stops_mid_chunk_and_leaves_document_unchanged() {
    let area = Rect::from_xywh(0, 0, 32, 28);
    let mut surf = varied_surface(PixelFormat::RGBA8, &[0.0, 0.0, 0.0, 0.0]);
    let ctx = crate::jobs::JobCtx::new();
    // Cancel on the 4th check (1st at entry, 2nd on tile, 3rd on chunk 1, 4th on chunk 2).
    ctx.cancel_at_check(4);
    let mut chunks_run = 0usize;
    let err = process_replace_color_surface_in(&mut surf, area, None, &ctx, 7, &mut |px, r| {
        if r.width() > 1 || r.height() > 1 {
            chunks_run += 1;
        }
        tone::replace_color(px, [0.9, 0.1, 0.1], 50.0, 120.0, 0.0, 0.0);
    })
    .unwrap_err();
    assert!(matches!(err, EngineError::Cancelled), "expected Cancelled, got {err:?}");
    assert_eq!(chunks_run, 1, "should stop immediately after the first chunk once cancelled");
}

#[test]
fn oom_during_replace_color_leaves_document_and_history_unchanged() {
    let mut s = sparse_panorama("transparent");
    let before = s.active().unwrap().doc.clone();
    let history = s.active().unwrap().history.past_len();
    crate::allocation::fail_after_for_test(1);
    let err = s.execute(REPLACE_COLOR, json!({"color": "#e61919", "fuzziness": 50, "hue": 120})).unwrap_err();
    assert!(err.to_string().contains("not enough memory"), "unexpected error: {err}");
    assert_eq!(s.active().unwrap().doc, before);
    assert_eq!(s.active().unwrap().history.past_len(), history);
}

#[test]
fn oversized_dense_opaque_default_refuses_before_pixel_allocation() {
    let mut surf = Surface::with_default(PixelFormat::RGBA8, &[0.9, 0.1, 0.1, 1.0]);
    let huge = Rect::from_xywh(0, 0, 300_000, 300_000);
    crate::allocation::fail_next_for_test();
    let err = process_replace_color_surface_in(&mut surf, huge, None, &crate::jobs::JobCtx::new(), 1024, &mut |px, _| {
        tone::replace_color(px, [0.9, 0.1, 0.1], 50.0, 120.0, 0.0, 0.0);
    })
    .unwrap_err();
    // Drain the probe so no later test inherits it; an unused probe proves check_layer_tiles
    // refused before any fallible buffer allocation ran.
    let probe_unused = crate::allocation::capacity::<u8>(0, "allocation probe").is_err();
    assert!(err.to_string().contains("MB of tiles"), "unexpected error: {err}");
    assert!(probe_unused, "budget check must run before allocating pixel buffers");
}

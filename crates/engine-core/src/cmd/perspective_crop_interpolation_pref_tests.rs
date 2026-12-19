//! #18091: authored synthetic scenes; Image Size is a repository oracle, not a proprietary capture.
use super::*;
use photocraft_algo::resample::{Resample, resize_surface_in_canvas};
use photocraft_color::SampleType;
use photocraft_doc::Color;

fn scene(depth: SampleType, impulse: bool) -> Session {
    let mut doc = Document::with_background("synthetic crop", Size::new(64, 64), ColorMode::Rgb, depth, Color::WHITE);
    let fmt = doc.pixel_format();
    let mut pixels = Vec::new();
    for y in 0..64 {
        for x in 0..64 {
            let level = if x == 17 && (!impulse || y == 16) { 0.85 } else { 0.2 };
            pixels.extend(photocraft_raster::from_rgba(&fmt, [level, level, level, 1.0]));
        }
    }
    doc.layers[0].surface_mut().unwrap().write_region(Rect::new(0, 0, 64, 64), &pixels);
    let mut session = crate::session();
    session.add_document(doc, None);
    session
}

fn pixels(s: &Session) -> Vec<f32> {
    let doc = &s.active().unwrap().doc;
    doc.layers[0].surface().unwrap().read_region(Rect::from_xywh(0, 0, doc.size.width, doc.size.height))
}

fn params(size: u32) -> Value {
    json!({"corners":[[12,12],[20,12],[20,20],[12,20]],"width":size,"height":size})
}

#[test]
fn new_crop_methods_follow_the_existing_image_size_kernels_on_an_authored_line() {
    for (name, method) in [("bicubicSmoother", Resample::BicubicSmoother), ("bicubicSharper", Resample::BicubicSharper)] {
        for size in [4, 64] {
            let mut s = scene(SampleType::U8, false);
            let source = s.active().unwrap().doc.layers[0].surface().unwrap();
            let scale = f64::from(size) / 8.0;
            let oracle = resize_surface_in_canvas(source, scale, scale, method, Rect::new(0, 0, 64, 64));
            let mut p = params(size);
            p["interpolation"] = json!(name);
            s.execute(CMD, p).unwrap();
            let actual = s.active().unwrap().doc.layers[0].surface().unwrap();
            let origin = (12.0 * scale) as i32;
            for x in 0..size as i32 {
                let a = actual.rgba(x, size as i32 / 2)[0];
                let e = oracle.rgba(origin + x, origin + size as i32 / 2)[0];
                assert!((a - e).abs() <= 1.0 / 255.0 + 1e-6, "{name} {size} column{x}: {a} vs Image Size{e}");
            }
        }
    }
}

#[test]
fn automatic_uses_area_and_keeps_sharper_for_a_same_size_subcrop() {
    for size in [4, 8, 64] {
        let mut auto = scene(SampleType::U8, true);
        let mut explicit = scene(SampleType::U8, true);
        let mut p = params(size);
        p["interpolation"] = json!("bicubicAutomatic");
        auto.execute(CMD, p.clone()).unwrap();
        p["interpolation"] = json!(if size > 8 { "bicubicSmoother" } else { "bicubicSharper" });
        explicit.execute(CMD, p).unwrap();
        assert_eq!(pixels(&auto), pixels(&explicit), "output size{size}");
        if size == 8 {
            let surf = auto.active().unwrap().doc.layers[0].surface().unwrap();
            assert!(surf.rgba(5, 4)[0] < 0.85);
            for (x, y) in [(4, 4), (6, 4), (5, 3), (5, 5)] {
                assert!(surf.rgba(x, y)[0] > 0.2, "neighbor{x},{y}");
            }
        }
    }
    // Area, rather than the larger side, chooses Sharper for this anisotropic equal-area crop.
    let mut auto = scene(SampleType::U8, true);
    let mut explicit = scene(SampleType::U8, true);
    let mut p = params(8);
    p["width"] = json!(16);
    p["height"] = json!(4);
    p["interpolation"] = json!("bicubicAutomatic");
    auto.execute(CMD, p.clone()).unwrap();
    p["interpolation"] = json!("bicubicSharper");
    explicit.execute(CMD, p).unwrap();
    assert_eq!(pixels(&auto), pixels(&explicit));
}

#[test]
fn omitted_interpolation_and_null_use_the_preference_while_an_override_wins() {
    use crate::prefs::Interpolation;
    for pref in [
        Interpolation::Nearest,
        Interpolation::Bilinear,
        Interpolation::Bicubic,
        Interpolation::BicubicSmoother,
        Interpolation::BicubicSharper,
        Interpolation::BicubicAutomatic,
    ] {
        for null in [false, true] {
            let mut s = scene(SampleType::U8, true);
            let mut explicit = scene(SampleType::U8, true);
            s.edit_prefs(|p| p.general.image_interpolation = pref);
            let mut p = params(64);
            if null {
                p["interpolation"] = Value::Null;
            }
            s.execute(CMD, p.clone()).unwrap();
            p["interpolation"] = json!(pref.name());
            explicit.execute(CMD, p).unwrap();
            assert_eq!(pixels(&s), pixels(&explicit), "{} null{null}", pref.name());
        }
    }
    let mut a = scene(SampleType::U8, true);
    a.edit_prefs(|p| p.general.image_interpolation = Interpolation::Nearest);
    let mut b = scene(SampleType::U8, true);
    let mut p = params(64);
    p["interpolation"] = json!("bicubicSmoother");
    a.execute(CMD, p.clone()).unwrap();
    b.execute(CMD, p).unwrap();
    assert_eq!(pixels(&a), pixels(&b));
}

#[test]
fn empty_size_fields_keep_the_whole_canvas_identical_for_every_method() {
    for name in ["nearestNeighbor", "bilinear", "bicubic", "bicubicSmoother", "bicubicSharper", "bicubicAutomatic"] {
        let mut s = scene(SampleType::U8, true);
        let before = pixels(&s);
        s.execute(CMD, json!({"corners":[[0,0],[64,0],[64,64],[0,64]],"interpolation":name})).unwrap();
        assert_eq!(pixels(&s), before, "{name}");
    }
}

#[test]
fn higher_depth_skew_and_preserve_details_keep_the_existing_bicubic_result() {
    for (depth, skew) in [(SampleType::U16, false), (SampleType::F32, false), (SampleType::U8, true)] {
        for method in ["bicubicSmoother", "bicubicSharper", "bicubicAutomatic"] {
            let mut actual = scene(depth, true);
            let mut old = scene(depth, true);
            let mut p = params(64);
            if skew {
                p["corners"] = json!([[12, 12], [20, 13], [20, 20], [12, 20]]);
            }
            p["interpolation"] = json!(method);
            actual.execute(CMD, p.clone()).unwrap();
            p["interpolation"] = json!("bicubic");
            old.execute(CMD, p).unwrap();
            assert_eq!(pixels(&actual), pixels(&old), "{depth:?} skew{skew} {method}");
        }
    }
    let mut a = scene(SampleType::U8, true);
    let mut b = scene(SampleType::U8, true);
    a.edit_prefs(|p| p.general.image_interpolation = crate::prefs::Interpolation::PreserveDetails);
    a.execute(CMD, params(64)).unwrap();
    let mut p = params(64);
    p["interpolation"] = json!("bicubic");
    b.execute(CMD, p).unwrap();
    assert_eq!(pixels(&a), pixels(&b));
}

#[test]
fn invalid_interpolation_is_rejected_before_document_or_history_mutation() {
    for value in [json!(17), json!("preserveDetails"), json!("unrecognized")] {
        let mut s = scene(SampleType::U8, true);
        let before = s.active().unwrap().doc.clone();
        let history = s.active().unwrap().history.past_len();
        let mut p = params(8);
        p["interpolation"] = value;
        assert!(s.execute(CMD, p).is_err());
        assert_eq!(s.active().unwrap().doc, before);
        assert_eq!(s.active().unwrap().history.past_len(), history);
    }
}

#[test]
fn an_excessive_new_filter_footprint_is_refused_without_committing_the_crop() {
    let mut s = scene(SampleType::U8, true);
    let before = s.active().unwrap().doc.clone();
    let history = s.active().unwrap().history.past_len();
    let result =
        s.execute(CMD, json!({"corners":[[-65536,-65536],[65536,-65536],[65536,65536],[-65536,65536]],"width":1,"height":1,"interpolation":"bicubicSharper"}));
    assert!(result.is_err());
    assert_eq!(s.active().unwrap().doc, before);
    assert_eq!(s.active().unwrap().history.past_len(), history);
}

#[test]
fn a_deep_whole_image_reduction_folds_duplicate_boxes_and_matches_image_size() {
    let mut doc = Document::with_background("authored deep crop", Size::new(2048, 2048), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let rect = Rect::new(1000, 0, 1048, 2048);
    let format = doc.layers[0].surface().unwrap().format();
    let black = photocraft_raster::from_rgba(&format, [0.0, 0.0, 0.0, 1.0]);
    let stripe = black.repeat(rect.width() as usize * rect.height() as usize);
    doc.layers[0].surface_mut().unwrap().write_region(rect, &stripe);
    let oracle = resize_surface_in_canvas(doc.layers[0].surface().unwrap(), 1.0 / 2048.0, 1.0 / 2048.0, Resample::BicubicSharper, Rect::new(0, 0, 2048, 2048));
    let mut s = crate::session();
    s.add_document(doc, None);
    s.execute(CMD, json!({"corners":[[0,0],[2048,0],[2048,2048],[0,2048]],"width":1,"height":1,"interpolation":"bicubicSharper"})).unwrap();
    let actual = s.active().unwrap().doc.layers[0].surface().unwrap().rgba(0, 0);
    let expected = oracle.rgba(0, 0);
    assert!((actual[0] - expected[0]).abs() <= 1.0 / 255.0 + 1e-6, "{actual:?} vs Image Size{expected:?}");
    assert!(actual[0] < 1.0 && actual[0] > 0.5);
}

#[test]
fn high_depth_documents_keep_gray8_masks_and_channels_on_the_legacy_filter() {
    let masked_scene = |depth| {
        let mut s = scene(depth, true);
        s.edit("authored gray8 auxiliaries", |doc, _| {
            let mut mask = photocraft_doc::LayerMask::hide_all();
            let mut values = vec![0.2; 64 * 64];
            values[16 * 64 + 17] = 0.85;
            mask.surface.write_region(Rect::new(0, 0, 64, 64), &values);
            doc.channels.push(photocraft_doc::AlphaChannel::new("authored gray8 alpha", mask.surface.clone()));
            doc.quick_mask = Some(photocraft_doc::AlphaChannel::new("authored gray8 quick mask", mask.surface.clone()));
            doc.layers[0].mask = Some(mask);
            Ok(())
        })
        .unwrap();
        s
    };
    for depth in [SampleType::U16, SampleType::F32] {
        for method in ["bicubicSmoother", "bicubicSharper", "bicubicAutomatic"] {
            let mut actual = masked_scene(depth);
            let mut legacy = masked_scene(depth);
            let mut p = params(64);
            p["interpolation"] = json!(method);
            actual.execute(CMD, p.clone()).unwrap();
            p["interpolation"] = json!("bicubic");
            legacy.execute(CMD, p).unwrap();
            assert_eq!(pixels(&actual), pixels(&legacy), "{depth:?} {method} raster");
            let a = &actual.active().unwrap().doc;
            let b = &legacy.active().unwrap().doc;
            let rect = Rect::new(0, 0, 64, 64);
            assert_eq!(
                a.layers[0].mask.as_ref().unwrap().surface.read_region(rect),
                b.layers[0].mask.as_ref().unwrap().surface.read_region(rect),
                "{depth:?} {method} mask"
            );
            assert_eq!(a.channels[0].surface.read_region(rect), b.channels[0].surface.read_region(rect), "{depth:?} {method} alpha");
            assert_eq!(
                a.quick_mask.as_ref().unwrap().surface.read_region(rect),
                b.quick_mask.as_ref().unwrap().surface.read_region(rect),
                "{depth:?} {method} quick mask"
            );
        }
    }
}

#[test]
fn deep_multi_pixel_reductions_complete_for_smoother_sharper_and_automatic() {
    let canvas = Rect::new(0, 0, 3072, 3072);
    let mut doc = Document::with_background("authored deep box reuse", Size::new(3072, 3072), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let stripe = Rect::new(1344, 480, 1728, 2592);
    let format = doc.layers[0].surface().unwrap().format();
    let gray = photocraft_raster::from_rgba(&format, [0.2, 0.2, 0.2, 1.0]);
    doc.layers[0].surface_mut().unwrap().write_region(stripe, &gray.repeat(stripe.width() as usize * stripe.height() as usize));
    for (name, method) in
        [("bicubicSmoother", Resample::BicubicSmoother), ("bicubicSharper", Resample::BicubicSharper), ("bicubicAutomatic", Resample::BicubicSharper)]
    {
        let oracle = resize_surface_in_canvas(doc.layers[0].surface().unwrap(), 1.0 / 48.0, 1.0 / 48.0, method, canvas);
        let mut s = crate::session();
        s.add_document(doc.clone(), None);
        s.execute(CMD, json!({"corners":[[0,0],[3072,0],[3072,3072],[0,3072]],"width":64,"height":64,"interpolation":name})).unwrap();
        let actual = s.active().unwrap().doc.layers[0].surface().unwrap();
        for y in 0..64 {
            for x in 0..64 {
                for (a, e) in actual.rgba(x, y).into_iter().zip(oracle.rgba(x, y)) {
                    assert!((a - e).abs() <= 1.0 / 255.0 + 1e-6, "{name} ({x},{y}): {a} vs Image Size {e}");
                }
            }
        }
        assert!(actual.rgba(32, 32)[0] < 0.3);
        assert!(actual.rgba(8, 32)[0] > 0.9);
    }
}

#[test]
fn a_deep_projective_crop_keeps_the_existing_bicubic_fallback() {
    let mut doc = Document::with_background("authored skewed deep crop", Size::new(3072, 3072), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let stripe = Rect::new(1344, 480, 1728, 2592);
    let format = doc.layers[0].surface().unwrap().format();
    let gray = photocraft_raster::from_rgba(&format, [0.2, 0.2, 0.2, 1.0]);
    doc.layers[0].surface_mut().unwrap().write_region(stripe, &gray.repeat(stripe.width() as usize * stripe.height() as usize));
    let mut actual = crate::session();
    let mut legacy = crate::session();
    actual.add_document(doc.clone(), None);
    legacy.add_document(doc, None);
    let mut p = json!({"corners":[[0,0],[3072,48],[3000,3072],[0,3072]],"width":64,"height":64,"interpolation":"bicubicSharper"});
    actual.execute(CMD, p.clone()).unwrap();
    p["interpolation"] = json!("bicubic");
    legacy.execute(CMD, p).unwrap();
    assert_eq!(pixels(&actual), pixels(&legacy));
    let surface = actual.active().unwrap().doc.layers[0].surface().unwrap();
    assert!(surface.rgba(32, 32)[0] < 0.3);
    assert!(surface.rgba(8, 32)[0] > 0.9);
}

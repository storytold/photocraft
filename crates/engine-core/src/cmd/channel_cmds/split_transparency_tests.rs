//! #32104: Split Channels on a single non-Background layer writes white (1.0) for fully
//! transparent pixels in the color documents and preserves unmasked, unpremultiplied color pixels
//! without layer effects. The active `<document>_<layer name> Transparency` grayscale document
//! holds final coverage, including effects.

use std::sync::Arc;

use photocraft_color::{ColorMode, SampleType};
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

fn new_doc(name: &str, width: u32, height: u32, mode: &str, depth: u32, background: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({ "name": name, "width": width, "height": height, "mode": mode, "depth": depth, "background": background })).unwrap();
    s
}

fn doc_names(s: &Session) -> Vec<String> {
    s.documents().iter().map(|d| d.doc.name.clone()).collect()
}

/// Sample the gray value (0..=255) at `(x, y)` of split document `i`.
fn gray_u8(s: &Session, i: usize, x: i32, y: i32) -> u8 {
    let v = s.documents()[i].doc.layers[0].surface().unwrap().pixel(x, y)[0];
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Sample the float gray value at `(x, y)` of split document `i`.
fn gray_f32(s: &Session, i: usize, x: i32, y: i32) -> f32 {
    s.documents()[i].doc.layers[0].surface().unwrap().pixel(x, y)[0]
}

/// Create an 8x4 RGB document with a single `Layer 0` whose left half (x < 4) is
/// `(200, 100, 50)` at `alpha_u8` and whose right half (x >= 4) is empty (alpha 0).
fn half_painted_layer0(alpha_u8: u8) -> Session {
    let mut s = new_doc("doc", 8, 4, "rgb", 8, "transparent");
    let doc = Arc::make_mut(s.active_mut().unwrap().doc_mut());
    doc.layers[0].name = "Layer 0".into();
    let sf = doc.layers[0].surface_mut().unwrap();
    let r = 200.0 / 255.0;
    let g = 100.0 / 255.0;
    let b = 50.0 / 255.0;
    let a = f32::from(alpha_u8) / 255.0;
    let left = [r, g, b, a].repeat(4 * 4);
    sf.write_region(Rect::from_xywh(0, 0, 4, 4), &left);
    s
}

#[test]
fn single_layer_partial_alpha_splits_unpremultiplied_color_white_empty_and_active_transparency() {
    let mut s = half_painted_layer0(128);
    let reply = s.execute("channel.split", json!({})).unwrap();
    assert_eq!(reply["documents"], json!([0, 1, 2, 3]));
    assert_eq!(doc_names(&s), ["doc_Red", "doc_Green", "doc_Blue", "doc_Layer 0 Transparency"]);
    assert_eq!(s.active_index(), Some(3), "Transparency document becomes active");

    // Left half keeps unpremultiplied (200, 100, 50); right half (alpha 0) is white (255).
    assert_eq!((gray_u8(&s, 0, 1, 1), gray_u8(&s, 1, 1, 1), gray_u8(&s, 2, 1, 1)), (200, 100, 50));
    assert_eq!((gray_u8(&s, 0, 6, 1), gray_u8(&s, 1, 6, 1), gray_u8(&s, 2, 6, 1)), (255, 255, 255));
    // Transparency document holds 128 on left, 0 on right.
    assert_eq!(gray_u8(&s, 3, 1, 1), 128);
    assert_eq!(gray_u8(&s, 3, 6, 1), 0);

    for d in s.documents() {
        assert_eq!(d.doc.mode, ColorMode::Grayscale);
        assert_eq!(d.history.entries(), ["Split Channels"]);
    }
}

#[test]
fn drop_shadow_affects_transparency_without_coloring_empty_pixels() {
    let mut s = half_painted_layer0(255);
    s.execute("layer.layerStyle.dropShadow", json!({"useGlobalLight": false, "angle": 180, "distance": 4, "size": 0, "opacity": 75, "color": "#000000"}))
        .unwrap();
    s.execute("channel.split", json!({})).unwrap();

    // The shadow lands on the empty right half. Only Transparency should include it.
    for c in 0..3 {
        assert_eq!(gray_u8(&s, c, 6, 1), 255, "color channel {c} at the shadow");
    }
    assert!(gray_u8(&s, 3, 6, 1) > 0, "expected shadow coverage in Transparency");
}

#[test]
fn layer_opacity_scales_transparency_doc_without_changing_color_docs() {
    let mut s = half_painted_layer0(128);
    Arc::make_mut(s.active_mut().unwrap().doc_mut()).layers[0].opacity = 0.4;
    s.execute("channel.split", json!({})).unwrap();

    assert_eq!(doc_names(&s), ["doc_Red", "doc_Green", "doc_Blue", "doc_Layer 0 Transparency"]);
    assert_eq!(s.active_index(), Some(3));
    assert_eq!((gray_u8(&s, 0, 1, 1), gray_u8(&s, 1, 1, 1), gray_u8(&s, 2, 1, 1)), (200, 100, 50));
    assert_eq!((gray_u8(&s, 0, 6, 1), gray_u8(&s, 1, 6, 1), gray_u8(&s, 2, 6, 1)), (255, 255, 255));
    assert_eq!(gray_u8(&s, 3, 1, 1), 51);
    assert_eq!(gray_u8(&s, 3, 6, 1), 0);
}

#[test]
fn hidden_single_layer_splits_to_white_color_docs_and_black_transparency() {
    let mut s = half_painted_layer0(128);
    Arc::make_mut(s.active_mut().unwrap().doc_mut()).layers[0].visible = false;
    s.execute("channel.split", json!({})).unwrap();

    assert_eq!(doc_names(&s), ["doc_Red", "doc_Green", "doc_Blue", "doc_Layer 0 Transparency"]);
    assert_eq!(s.active_index(), Some(3));
    for x in [1, 6] {
        assert_eq!((gray_u8(&s, 0, x, 1), gray_u8(&s, 1, x, 1), gray_u8(&s, 2, x, 1)), (255, 255, 255));
        assert_eq!(gray_u8(&s, 3, x, 1), 0);
    }
}

#[test]
fn layer_mask_affects_transparency_doc_but_color_docs_keep_masked_out_pixels() {
    let mut s = new_doc("doc", 8, 4, "rgb", 8, "transparent");
    {
        let doc = Arc::make_mut(s.active_mut().unwrap().doc_mut());
        doc.layers[0].name = "Layer 0".into();
        let sf = doc.layers[0].surface_mut().unwrap();
        let px = [200.0 / 255.0, 100.0 / 255.0, 50.0 / 255.0, 1.0].repeat(8 * 4);
        sf.write_region(Rect::from_xywh(0, 0, 8, 4), &px);
    }
    // Select left half and add a Reveal Selection layer mask (white left, black right).
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 4})).unwrap();
    s.execute("layer.layerMask.revealSelection", json!({})).unwrap();

    s.execute("channel.split", json!({})).unwrap();
    assert_eq!(doc_names(&s), ["doc_Red", "doc_Green", "doc_Blue", "doc_Layer 0 Transparency"]);
    assert_eq!(s.active_index(), Some(3));

    // Color documents keep (200, 100, 50) on BOTH halves.
    for x in [1, 6] {
        assert_eq!((gray_u8(&s, 0, x, 1), gray_u8(&s, 1, x, 1), gray_u8(&s, 2, x, 1)), (200, 100, 50), "x={x}");
    }
    // Transparency document reflects the layer mask: 255 on left, 0 on right.
    assert_eq!(gray_u8(&s, 3, 1, 1), 255);
    assert_eq!(gray_u8(&s, 3, 6, 1), 0);
}

#[test]
fn transparency_doc_follows_alpha_and_spot_channels_and_is_active() {
    let mut s = half_painted_layer0(255);
    s.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
    s.execute("channel.newSpot", json!({"name": "Spot 1"})).unwrap();
    s.execute("channel.split", json!({})).unwrap();

    assert_eq!(doc_names(&s), ["doc_Red", "doc_Green", "doc_Blue", "doc_Spot 1", "doc_Alpha 1", "doc_Layer 0 Transparency"]);
    assert_eq!(s.active_index(), Some(5));
}

#[test]
fn fully_opaque_smart_object_still_produces_white_transparency_doc() {
    let mut s = new_doc("doc", 8, 4, "rgb", 8, "transparent");
    {
        let doc = Arc::make_mut(s.active_mut().unwrap().doc_mut());
        doc.layers[0].name = "Layer 0".into();
        let sf = doc.layers[0].surface_mut().unwrap();
        let px = [200.0 / 255.0, 100.0 / 255.0, 50.0 / 255.0, 1.0].repeat(8 * 4);
        sf.write_region(Rect::from_xywh(0, 0, 8, 4), &px);
    }
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.layers.len(), 1);
    let layer_name = s.active().unwrap().doc.layers[0].name.clone();

    s.execute("channel.split", json!({})).unwrap();
    assert_eq!(doc_names(&s), ["doc_Red", "doc_Green", "doc_Blue", &format!("doc_{layer_name} Transparency")]);
    assert_eq!(s.active_index(), Some(3));
    assert_eq!((gray_u8(&s, 0, 1, 1), gray_u8(&s, 1, 1, 1), gray_u8(&s, 2, 1, 1)), (200, 100, 50));
    assert_eq!(gray_u8(&s, 3, 1, 1), 255);
    assert_eq!(gray_u8(&s, 3, 6, 1), 255);
}

#[test]
fn single_type_layer_produces_named_transparency_doc_with_letter_coverage() {
    let mut s = new_doc("doc", 40, 40, "rgb", 8, "transparent");
    let bg_id = s.active().unwrap().doc.layers[0].id.0;
    s.execute("type.create", json!({"text": "A", "name": "A", "size": 24, "x": 8, "y": 30, "color": "#c86432"})).unwrap();
    s.execute("layer.delete", json!({"layer": bg_id})).unwrap();
    assert_eq!(s.active().unwrap().doc.layers.len(), 1);
    assert_eq!(s.active().unwrap().doc.layers[0].name, "A");

    s.execute("channel.split", json!({})).unwrap();
    assert_eq!(doc_names(&s), ["doc_Red", "doc_Green", "doc_Blue", "doc_A Transparency"]);
    assert_eq!(s.active_index(), Some(3));

    // Empty corner has 0 coverage in Transparency and 255 (white) in all color docs.
    assert_eq!(gray_u8(&s, 3, 0, 0), 0);
    assert_eq!((gray_u8(&s, 0, 0, 0), gray_u8(&s, 1, 0, 0), gray_u8(&s, 2, 0, 0)), (255, 255, 255));

    // The Transparency document has non-zero coverage where the letter "A" is drawn.
    let transp = s.documents()[3].doc.layers[0].surface().unwrap().read_region(Rect::from_xywh(0, 0, 40, 40));
    let max_alpha = transp.as_chunks::<2>().0.iter().map(|p| p[0]).fold(0.0f32, f32::max);
    assert!(max_alpha > 0.5, "expected letter coverage in Transparency doc, got max={max_alpha}");
}

#[test]
fn background_only_document_produces_no_transparency_doc() {
    let mut s = new_doc("doc", 8, 4, "rgb", 8, "white");
    s.execute("channel.split", json!({})).unwrap();
    assert_eq!(doc_names(&s), ["doc_Red", "doc_Green", "doc_Blue"]);
    assert_eq!(s.active_index(), Some(2));
}

#[test]
fn cmyk_single_layer_respects_ink_tone_white_transparent_and_mask() {
    let mut s = new_doc("doc", 8, 4, "cmyk", 8, "transparent");
    {
        let doc = Arc::make_mut(s.active_mut().unwrap().doc_mut());
        doc.layers[0].name = "Layer 0".into();
        let sf = doc.layers[0].surface_mut().unwrap();
        // Left half: C=0.8, M=0.4, Y=0.2, K=0.0, A=0.5. Right half: empty (A=0).
        let left = [0.8, 0.4, 0.2, 0.0, 0.5].repeat(4 * 4);
        sf.write_region(Rect::from_xywh(0, 0, 4, 4), &left);
    }
    s.execute("channel.split", json!({})).unwrap();
    assert_eq!(doc_names(&s), ["doc_Cyan", "doc_Magenta", "doc_Yellow", "doc_Black", "doc_Layer 0 Transparency"]);
    assert_eq!(s.active_index(), Some(4));

    // Left half keeps ink tone (1 - ink); right half (alpha 0) is white paper (1.0 = 255).
    assert!((gray_f32(&s, 0, 1, 1) - 0.2).abs() < 0.01);
    assert!((gray_f32(&s, 1, 1, 1) - 0.6).abs() < 0.01);
    assert!((gray_f32(&s, 2, 1, 1) - 0.8).abs() < 0.01);
    assert!((gray_f32(&s, 3, 1, 1) - 1.0).abs() < 0.01);
    for c in 0..4 {
        assert_eq!(gray_u8(&s, c, 6, 1), 255, "CMYK channel {c} empty pixel should be white");
    }
    assert!((gray_f32(&s, 4, 1, 1) - 0.5).abs() < 0.01);
    assert_eq!(gray_u8(&s, 4, 6, 1), 0);

    // CMYK with a layer mask: color docs keep ink on both halves, Transparency reflects the mask.
    let mut masked = new_doc("doc", 8, 4, "cmyk", 8, "transparent");
    {
        let doc = Arc::make_mut(masked.active_mut().unwrap().doc_mut());
        doc.layers[0].name = "Layer 0".into();
        let sf = doc.layers[0].surface_mut().unwrap();
        let px = [0.8, 0.4, 0.2, 0.0, 1.0].repeat(8 * 4);
        sf.write_region(Rect::from_xywh(0, 0, 8, 4), &px);
    }
    masked.execute("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 4})).unwrap();
    masked.execute("layer.layerMask.revealSelection", json!({})).unwrap();
    masked.execute("channel.split", json!({})).unwrap();
    for x in [1, 6] {
        assert!((gray_f32(&masked, 0, x, 1) - 0.2).abs() < 0.01, "x={x}");
        assert!((gray_f32(&masked, 1, x, 1) - 0.6).abs() < 0.01, "x={x}");
    }
    assert_eq!(gray_u8(&masked, 4, 1, 1), 255);
    assert_eq!(gray_u8(&masked, 4, 6, 1), 0);
}

#[test]
fn lab_grayscale_and_deep_bit_depths_preserve_depth_and_transparency_doc() {
    // Lab 8-bit: empty pixel becomes white (L=255, a=128, b=128).
    let mut lab = new_doc("doc", 8, 4, "lab", 8, "transparent");
    Arc::make_mut(lab.active_mut().unwrap().doc_mut()).layers[0].name = "Layer 0".into();
    lab.execute("channel.split", json!({})).unwrap();
    assert_eq!(doc_names(&lab), ["doc_Lightness", "doc_a", "doc_b", "doc_Layer 0 Transparency"]);
    assert_eq!(lab.active_index(), Some(3));
    assert_eq!(gray_u8(&lab, 0, 1, 1), 255);
    assert_eq!(gray_u8(&lab, 1, 1, 1), 128);
    assert_eq!(gray_u8(&lab, 2, 1, 1), 128);
    assert_eq!(gray_u8(&lab, 3, 1, 1), 0);

    // Grayscale with an alpha channel and a single Layer 0.
    let mut gray = new_doc("doc", 8, 4, "gray", 8, "transparent");
    Arc::make_mut(gray.active_mut().unwrap().doc_mut()).layers[0].name = "Layer 0".into();
    gray.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
    gray.execute("channel.split", json!({})).unwrap();
    assert_eq!(doc_names(&gray), ["doc_Gray", "doc_Alpha 1", "doc_Layer 0 Transparency"]);
    assert_eq!(gray.active_index(), Some(2));
    assert_eq!(gray_u8(&gray, 0, 1, 1), 255);
    assert_eq!(gray_u8(&gray, 2, 1, 1), 0);

    // 16-bit and 32-bit RGB preserve bit depth on color and Transparency documents.
    for (bits, expected_depth) in [(16, SampleType::U16), (32, SampleType::F32)] {
        let mut s = new_doc("doc", 8, 4, "rgb", bits, "transparent");
        {
            let doc = Arc::make_mut(s.active_mut().unwrap().doc_mut());
            doc.layers[0].name = "Layer 0".into();
            let sf = doc.layers[0].surface_mut().unwrap();
            let left = [0.75, 0.5, 0.25, 0.5].repeat(4 * 4);
            sf.write_region(Rect::from_xywh(0, 0, 4, 4), &left);
        }
        s.execute("channel.split", json!({})).unwrap();
        assert_eq!(doc_names(&s), ["doc_Red", "doc_Green", "doc_Blue", "doc_Layer 0 Transparency"]);
        assert_eq!(s.active_index(), Some(3));
        for d in s.documents() {
            assert_eq!(d.doc.depth, expected_depth, "{bits}-bit depth preserved");
        }
        assert!((gray_f32(&s, 0, 1, 1) - 0.75).abs() < 0.002);
        assert!((gray_f32(&s, 0, 6, 1) - 1.0).abs() < 0.002);
        assert!((gray_f32(&s, 3, 1, 1) - 0.5).abs() < 0.002);
        assert!((gray_f32(&s, 3, 6, 1) - 0.0).abs() < 0.002);
    }
}

#[test]
fn single_non_background_grayscale_splits_without_saved_channel_while_background_only_is_refused() {
    // Single non-Background Grayscale layer without saved channels splits into Gray + Transparency.
    let mut s = new_doc("doc", 8, 4, "gray", 8, "transparent");
    {
        let doc = Arc::make_mut(s.active_mut().unwrap().doc_mut());
        doc.layers[0].name = "Layer 0".into();
        let sf = doc.layers[0].surface_mut().unwrap();
        let left = [0.25, 0.5].repeat(4 * 4);
        sf.write_region(Rect::from_xywh(0, 0, 4, 4), &left);
    }
    s.execute("channel.split", json!({})).unwrap();
    assert_eq!(doc_names(&s), ["doc_Gray", "doc_Layer 0 Transparency"]);
    assert_eq!(s.active_index(), Some(1));
    assert!((gray_f32(&s, 0, 1, 1) - 0.25).abs() < 0.01);
    assert_eq!(gray_u8(&s, 0, 6, 1), 255);
    assert!((gray_f32(&s, 1, 1, 1) - 0.5).abs() < 0.01);
    assert_eq!(gray_u8(&s, 1, 6, 1), 0);

    // Background-only Grayscale without saved channels is still refused.
    let mut bg = new_doc("doc", 8, 4, "gray", 8, "white");
    let err = bg.execute("channel.split", json!({})).unwrap_err();
    assert!(err.to_string().contains("only one channel to split"), "unexpected error: {err}");
}

#[test]
fn coverage_render_budget_includes_retained_color_samples() {
    // 16384 x 16384 RGB at 36 bytes/px exceeds the 8 GiB MAX_DENSE_BYTES budget, while 32 bytes/px
    // fits. Both full-opacity and reduced-opacity single-layer documents must be refused before
    // allocating dense buffers.
    let mut s = new_doc("huge", 16_384, 16_384, "rgb", 8, "transparent");
    Arc::make_mut(s.active_mut().unwrap().doc_mut()).layers[0].opacity = 0.5;
    let err = s.execute("channel.split", json!({})).unwrap_err();
    assert!(err.to_string().contains("working memory"), "unexpected error: {err}");

    // Directly verify `render_alpha_plane` enforces the combined budget for RGB (36 B/px) and CMYK (60 B/px).
    let rgb_doc = s.active().unwrap().doc.clone();
    let rgb_err = super::render_alpha_plane(&rgb_doc, ColorMode::Rgb, 16).unwrap_err();
    assert!(rgb_err.to_string().contains("working memory"), "unexpected RGB error: {rgb_err}");

    // 12800 x 12800 CMYK at 60 B/px (20 retained + 40 in `render_cmyk`) exceeds 8 GiB, while 44 B/px fits.
    let mut cmyk_s = new_doc("huge_cmyk", 12_800, 12_800, "cmyk", 8, "transparent");
    Arc::make_mut(cmyk_s.active_mut().unwrap().doc_mut()).layers[0].opacity = 0.5;
    let cmyk_split_err = cmyk_s.execute("channel.split", json!({})).unwrap_err();
    assert!(cmyk_split_err.to_string().contains("working memory"), "unexpected CMYK split error: {cmyk_split_err}");
    let cmyk_doc = cmyk_s.active().unwrap().doc.clone();
    let cmyk_err = super::render_alpha_plane(&cmyk_doc, ColorMode::Cmyk, 20).unwrap_err();
    assert!(cmyk_err.to_string().contains("working memory"), "unexpected CMYK error: {cmyk_err}");

    // A CMYK effect the ink renderers leave to RGB (Pattern Overlay) is charged the RGB rate
    // (20 B/px + 20 retained, plus 4 for its live shape map = 44), not the 60 B/px of
    // `render_cmyk`, so the 12800 x 12800 split passes both budgets that the supported-stack
    // case above fails.
    let mut fx_s = new_doc("huge_cmyk_fx", 12_800, 12_800, "cmyk", 8, "transparent");
    {
        let overlay = crate::layer_style::effect_from_params("patternOverlay", &json!({})).unwrap();
        let layer = &mut Arc::make_mut(fx_s.active_mut().unwrap().doc_mut()).layers[0];
        layer.effects.enabled = true;
        layer.effects.items.push(overlay);
    }
    let fx_doc = fx_s.active().unwrap().doc.clone();
    assert!(photocraft_compose::effects::has_effects(&fx_doc.layers[0]));
    assert!(!photocraft_compose::cmyk::renders_inks(&fx_doc));
    assert_eq!(super::alpha_plane_bytes_per_px(&fx_doc, ColorMode::Cmyk, 20), 44);
    crate::allocation::check_dense(fx_doc.bounds(), super::alpha_plane_bytes_per_px(&fx_doc, ColorMode::Cmyk, 20), "test").unwrap();
    // The same size with a stack `render_cmyk` takes is still charged 60 B/px and refused.
    assert_eq!(super::alpha_plane_bytes_per_px(&cmyk_doc, ColorMode::Cmyk, 20), 60);
    crate::allocation::check_dense(cmyk_doc.bounds(), 60, "test").unwrap_err();

    // The live effect maps count towards the peak: Pattern Overlay (RGB fallback) with an Inner
    // Shadow keeps two maps (8 B/px) beside the 16 B/px retained colours and 20 B/px render. At
    // 14080 x 14080 that is 44 B/px, over 8 GiB, where the 36 B/px without the maps would fit.
    let mut big_fx_s = new_doc("huge_cmyk_two_fx", 14_080, 14_080, "cmyk", 8, "transparent");
    {
        let overlay = crate::layer_style::effect_from_params("patternOverlay", &json!({})).unwrap();
        let shadow = crate::layer_style::effect_from_params("innerShadow", &json!({})).unwrap();
        let layer = &mut Arc::make_mut(big_fx_s.active_mut().unwrap().doc_mut()).layers[0];
        layer.effects.enabled = true;
        layer.effects.items.push(overlay);
        layer.effects.items.push(shadow);
    }
    let big_fx_doc = big_fx_s.active().unwrap().doc.clone();
    assert_eq!(super::alpha_plane_bytes_per_px(&big_fx_doc, ColorMode::Cmyk, 16), 44);
    let big_fx_err = big_fx_s.execute("channel.split", json!({})).unwrap_err();
    assert!(big_fx_err.to_string().contains("working memory"), "unexpected effect-map error: {big_fx_err}");

    // 18000 x 18000 hidden RGB layer at 32 B/px (px + transparency + plane + gray_document staging) exceeds 8 GiB.
    let mut hidden_s = new_doc("huge_hidden", 18_000, 18_000, "rgb", 8, "transparent");
    Arc::make_mut(hidden_s.active_mut().unwrap().doc_mut()).layers[0].visible = false;
    let hidden_err = hidden_s.execute("channel.split", json!({})).unwrap_err();
    assert!(hidden_err.to_string().contains("working memory"), "unexpected hidden-layer error: {hidden_err}");
}

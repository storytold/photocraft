//! #25633: Lab Curves has no composite channel — refuse a non-identity `points` curve on both
//! `layer.newAdjustmentLayer.curves` and `image.adjustments.curves` (unless `lightness` carries
//! the same mirrored curve, or a gray/channel target is addressed), while keeping per-mode keys
//! and Lab Lightness rendering accurate.

use photocraft_doc::{Adjustment, LayerContent, adjust::ToneSpace};
use photocraft_geom::Rect;
use serde_json::json;

const NEW_CURVES: &str = "layer.newAdjustmentLayer.curves";
const IMAGE_CURVES: &str = "image.adjustments.curves";

fn new_doc(mode: &str, background: &str) -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "mode": mode, "depth": 8, "background": background})).unwrap();
    s
}

fn render_u8(s: &crate::Session) -> [u8; 3] {
    let st = s.active().unwrap();
    let px = photocraft_compose::render(&st.doc, Rect::new(0, 0, 1, 1)).into_px()[0];
    [(px[0] * 255.0).round() as u8, (px[1] * 255.0).round() as u8, (px[2] * 255.0).round() as u8]
}

fn history_len(s: &crate::Session) -> usize {
    s.active().unwrap().history.entries().len()
}

#[test]
fn lab_curves_refuses_non_identity_composite_points_and_leaves_document_untouched() {
    let inverted_map: Vec<u32> = (0..256).map(|k| 255 - k).collect();
    let fractional_map: Vec<f64> = (0..256).map(|k| (k as f64 + 0.25).min(255.0)).collect();
    let cases = [
        json!({"points": [[0, 0], [128, 200], [255, 255]]}),
        json!({"points": [[0, 0], [128, 200], [255, 255]], "a": [[0, 0], [255, 200]]}),
        json!({"points": [[0, 0], [128, 200], [255, 255]], "lightness": [[0, 0], [128, 100], [255, 255]]}),
        json!({"points": [[0, 0], [128, 200], [255, 255]], "pencil": true}),
        json!({"points": inverted_map, "pencil": true}),
        json!({"points": fractional_map, "pencil": true}),
        json!({"gray": [[0, 0], [128, 200], [255, 255]]}),
        json!({"points": null, "gray": [[0, 0], [128, 200], [255, 255]]}),
        json!({"gray": [[0, 0], [128, 200], [255, 255]], "lightness": [[0, 0], [128, 100], [255, 255]]}),
        json!({"gray": inverted_map, "pencil": true}),
    ];

    for cmd in [NEW_CURVES, IMAGE_CURVES] {
        for params in &cases {
            let mut s = new_doc("lab", "#828080");
            let layers_before = s.active().unwrap().doc.layers.len();
            let history_before = history_len(&s);
            let pixels_before = render_u8(&s);

            let err = s.execute(cmd, params.clone()).expect_err(&format!("{cmd} with {params} must be refused in Lab"));
            assert!(matches!(err, crate::EngineError::BadParams { .. }), "{cmd} expected BadParams, got {err:?}");
            let msg = err.to_string();
            assert!(msg.contains("Lab") || msg.contains("composite"), "{cmd} error should explain why: {msg}");

            assert_eq!(s.active().unwrap().doc.layers.len(), layers_before, "{cmd}: no layer added");
            assert_eq!(history_len(&s), history_before, "{cmd}: no history state added");
            assert_eq!(render_u8(&s), pixels_before, "{cmd}: pixels unchanged");
        }
    }
}

#[test]
fn lab_curves_refusal_preserves_floating_selection_pixels_selection_and_history() {
    for cmd in [NEW_CURVES, IMAGE_CURVES] {
        for params in [json!({"points": [[0, 255], [255, 0]]}), json!({"gray": [[0, 255], [255, 0]]})] {
            let mut s = new_doc("lab", "#828080");
            s.execute("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 4})).unwrap();
            s.execute("select.float", json!({"dx": 2, "dy": 1})).unwrap();

            let doc_before = s.active().unwrap().doc.clone();
            let selection_before = doc_before.selection.clone();
            let history_before = history_len(&s);
            let float_before = crate::float_cmds::floating(s.active().unwrap()).map(|f| (f.layer, f.offset, f.moved));
            assert!(float_before.is_some(), "{cmd}: floating selection must be active before command");

            let err = s.execute(cmd, params).expect_err(&format!("{cmd} must refuse non-identity Lab composite curve"));
            assert!(matches!(err, crate::EngineError::BadParams { .. }), "{cmd} expected BadParams, got {err:?}");

            let st = s.active().unwrap();
            assert!(std::sync::Arc::ptr_eq(&st.doc, &doc_before), "{cmd}: document pixels and state must remain untouched");
            assert_eq!(st.doc.selection, selection_before, "{cmd}: selection must remain unchanged");
            assert_eq!(history_len(&s), history_before, "{cmd}: no Move or adjustment history step added");
            assert_eq!(crate::float_cmds::floating(st).map(|f| (f.layer, f.offset, f.moved)), float_before, "{cmd}: floating selection must remain floating");
        }
    }

    // A Curves eyedropper is refused in Lab too, so it must not drop the floating piece first.
    for cmd in [NEW_CURVES, IMAGE_CURVES] {
        let mut s = new_doc("lab", "#828080");
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 4})).unwrap();
        s.execute("select.float", json!({"dx": 2, "dy": 1})).unwrap();
        let doc_before = s.active().unwrap().doc.clone();
        let history_before = history_len(&s);

        let params = json!({"eyedropper": {"point": "black", "color": [0.2, 0.2, 0.2]}});
        let err = s.execute(cmd, params).expect_err(&format!("{cmd} must refuse a Lab eyedropper"));
        assert!(matches!(err, crate::EngineError::BadParams { .. }), "{cmd} expected BadParams, got {err:?}");
        let st = s.active().unwrap();
        assert!(std::sync::Arc::ptr_eq(&st.doc, &doc_before), "{cmd}: document must remain untouched");
        assert_eq!(history_len(&s), history_before, "{cmd}: no history step added");
        assert!(crate::float_cmds::floating(st).is_some(), "{cmd}: floating selection must remain floating");
    }

    // Target-aware: an explicit Lab color-channel target is still allowed and drops the floating selection.
    let mut s = new_doc("lab", "#828080");
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 4})).unwrap();
    s.execute("select.float", json!({"dx": 2, "dy": 1})).unwrap();
    s.execute(IMAGE_CURVES, json!({"points": [[0, 0], [128, 200], [255, 255]], "target": {"color": 0}})).unwrap();
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_none(), "allowed channel-targeted Curves drops the floating selection");
}

#[test]
fn lab_curves_accepts_identity_points_mirrored_lightness_and_channel_keys() {
    let identity_map: Vec<u32> = (0..256).collect();
    let curve = json!([[0, 0], [128, 200], [255, 255]]);
    let allowed = [
        json!({"lightness": curve}),
        json!({"points": [[0, 0], [255, 255]]}),
        json!({"points": [[0, 0], [128, 128], [255, 255]]}),
        json!({"points": [[0, 0], [255, 255]], "lightness": curve}),
        json!({"points": [[0, 0], [255, 255]], "a": [[0, 0], [255, 200]], "b": [[0, 55], [255, 255]]}),
        json!({"points": identity_map, "pencil": true}),
        json!({"points": curve, "lightness": curve}),
        json!({"gray": [[0, 0], [255, 255]]}),
        json!({"gray": curve, "lightness": curve}),
    ];

    for cmd in [NEW_CURVES, IMAGE_CURVES] {
        for params in &allowed {
            let mut s = new_doc("lab", "#828080");
            s.execute(cmd, params.clone()).unwrap_or_else(|e| panic!("{cmd} with {params} failed: {e}"));
        }
    }
}

#[test]
fn lab_image_curves_allows_points_on_channel_subset_mask_and_alpha_targets() {
    let mut s = new_doc("lab", "#828080");
    // Single Lab channel target.
    s.execute(IMAGE_CURVES, json!({"points": [[0, 0], [128, 200], [255, 255]], "target": {"color": 0}})).unwrap();
    // Multi-channel Lab subset target.
    s.execute(IMAGE_CURVES, json!({"points": [[0, 0], [128, 160], [255, 255]], "target": {"colors": [0, 1]}})).unwrap();
    // Alpha channel target.
    s.execute("channel.new", json!({"name": "Alpha 1", "fill": "white"})).unwrap();
    s.execute(IMAGE_CURVES, json!({"points": [[0, 255], [255, 0]], "target": {"channel": 0}})).unwrap();
    // Layer mask target.
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute(IMAGE_CURVES, json!({"points": [[0, 255], [255, 0]], "target": "mask"})).unwrap();
}

#[test]
fn lab_lightness_curves_layer_matches_reference_value() {
    let mut s = new_doc("lab", "#828080");
    let before = render_u8(&s);
    assert!(before.iter().zip([130u8, 128, 128]).all(|(a, b)| a.abs_diff(b) <= 1), "expected starting fill near (130, 128, 128), got {before:?}");

    s.execute(NEW_CURVES, json!({"lightness": [[0, 0], [128, 200], [255, 255]]})).unwrap();
    let after = render_u8(&s);
    for (ch, (got, want)) in after.into_iter().zip([204u8, 202, 202]).enumerate() {
        assert!(got.abs_diff(want) <= 2, "channel {ch}: got {got}, want {want} (±2), full={after:?}");
    }
}

#[test]
fn non_lab_modes_keep_composite_points_and_per_mode_keys() {
    // RGB, CMYK, and Grayscale still accept non-identity composite `points`.
    for mode in ["rgb", "cmyk", "gray"] {
        for cmd in [NEW_CURVES, IMAGE_CURVES] {
            let mut s = new_doc(mode, "#808080");
            s.execute(cmd, json!({"points": [[0, 0], [128, 200], [255, 255]]})).unwrap_or_else(|e| panic!("{mode} {cmd} composite points failed: {e}"));
        }
    }

    // Per-mode keys on `layer.newAdjustmentLayer.curves`.
    let mut gray = new_doc("gray", "#808080");
    gray.execute(NEW_CURVES, json!({"gray": [[0, 0], [128, 200], [255, 255]]})).unwrap();
    assert!(matches!(
        gray.active().unwrap().doc.layers.last().map(|l| &l.content),
        Some(LayerContent::Adjustment(Adjustment::Curves { master, .. })) if master.len() == 3
    ));

    let mut cmyk = new_doc("cmyk", "#808080");
    cmyk.execute(
        NEW_CURVES,
        json!({"cyan": [[0, 0], [255, 200]], "magenta": [[0, 20], [255, 255]], "yellow": [[0, 0], [255, 240]], "black": [[0, 0], [255, 180]]}),
    )
    .unwrap();
    assert!(matches!(
        cmyk.active().unwrap().doc.layers.last().map(|l| &l.content),
        Some(LayerContent::Adjustment(Adjustment::Curves { space: ToneSpace::Cmyk, black, .. })) if black.len() == 2
    ));
}

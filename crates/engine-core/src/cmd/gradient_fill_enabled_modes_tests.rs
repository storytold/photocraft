//! Gradient fill layer availability by document mode (#27115).

use std::sync::Arc;

use photocraft_doc::{Fill, LayerContent};
use serde_json::json;

use crate::EngineError;

const GRADIENT: &str = "layer.newFillLayer.gradient";

#[test]
fn indexed_and_bitmap_refuse_a_gradient_fill_without_editing() {
    for (mode, label) in [("bitmap", "Bitmap"), ("rgb", "Indexed Color")] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8, "mode": mode, "background": "white"})).unwrap();
        if mode == "rgb" {
            s.execute("image.mode.indexedColor", json!({})).unwrap();
        }
        let before = s.active().unwrap();
        let (doc, active, history) = (before.doc.clone(), before.active_layer, before.history.entries());
        assert!(!s.is_enabled(GRADIENT), "{label}");
        let reason = s.disabled_reason(GRADIENT).unwrap();
        assert!(reason.contains(label), "{reason}");

        let run = crate::commands::find(GRADIENT).unwrap().run;
        for result in [s.execute(GRADIENT, json!({})), run(&mut s, &json!({}))] {
            assert!(matches!(result, Err(EngineError::Disabled(id, why)) if id == GRADIENT && why == reason), "{label}");
        }
        let after = s.active().unwrap();
        assert!(Arc::ptr_eq(&doc, &after.doc), "{label}");
        assert_eq!(after.active_layer, active, "{label}");
        assert_eq!(after.history.entries(), history, "{label}");
    }
}

#[test]
fn gradient_fill_adds_a_layer_in_supported_modes() {
    for (mode, depth) in [("rgb", 8), ("rgb", 16), ("rgb", 32), ("gray", 8), ("cmyk", 8), ("lab", 8)] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8, "mode": mode, "depth": depth})).unwrap();
        assert!(s.is_enabled(GRADIENT), "{mode} {depth}");
        s.execute(GRADIENT, json!({})).unwrap();
        let st = s.active().unwrap();
        let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
        assert!(matches!(layer.content, LayerContent::Fill(Fill::Gradient { .. })), "{mode} {depth}");
    }
}

#[test]
fn gradient_fill_stays_available_in_multichannel() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "mode": "cmyk", "background": "white"})).unwrap();
    s.execute("image.mode.multichannel", json!({})).unwrap();
    assert!(s.is_enabled(GRADIENT));
}

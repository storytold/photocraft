//! Solid Color fill layer availability and command refusal (#26631).

use std::sync::Arc;

use photocraft_doc::{Fill, LayerContent};
use serde_json::json;

use crate::EngineError;

const SOLID: &str = "layer.newFillLayer.solidColor";

#[test]
fn indexed_and_bitmap_refuse_solid_color_without_editing() {
    for (mode, label) in [("bitmap", "Bitmap"), ("rgb", "Indexed Color")] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8, "mode": mode, "background": "white"})).unwrap();
        if mode == "rgb" {
            s.execute("image.mode.indexedColor", json!({})).unwrap();
        }
        let before = s.active().unwrap();
        let (doc, active, history) = (before.doc.clone(), before.active_layer, before.history.entries());
        assert!(!s.is_enabled(SOLID), "{label}");
        let reason = s.disabled_reason(SOLID).unwrap();
        assert!(reason.contains(label), "{reason}");

        let params = json!({"color": "#336699"});
        let run = crate::commands::find(SOLID).unwrap().run;
        for result in [s.execute(SOLID, params.clone()), run(&mut s, &params)] {
            assert!(matches!(result, Err(EngineError::Disabled(id, why)) if id == SOLID && why == reason), "{label}");
        }
        let after = s.active().unwrap();
        assert!(Arc::ptr_eq(&doc, &after.doc), "{label}");
        assert_eq!(after.active_layer, active, "{label}");
        assert_eq!(after.history.entries(), history, "{label}");
    }
}

#[test]
fn solid_color_adds_a_fill_layer_in_supported_modes() {
    for (mode, depth) in [("rgb", 8), ("rgb", 16), ("rgb", 32), ("gray", 8), ("cmyk", 8), ("lab", 8)] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8, "mode": mode, "depth": depth})).unwrap();
        assert!(s.is_enabled(SOLID), "{mode} {depth}");
        s.execute(SOLID, json!({})).unwrap();
        let st = s.active().unwrap();
        let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
        assert!(matches!(layer.content, LayerContent::Fill(Fill::Solid(_))), "{mode} {depth}");
    }
}

#[test]
fn solid_color_does_not_inherit_the_new_group_multichannel_restriction() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "mode": "cmyk", "background": "white"})).unwrap();
    s.execute("image.mode.multichannel", json!({})).unwrap();
    assert!(s.is_enabled(SOLID));
}

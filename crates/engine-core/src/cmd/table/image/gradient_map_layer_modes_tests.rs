//! Gradient Map adjustment layer availability by colour mode and depth (#25658).

use photocraft_doc::{Adjustment, LayerContent};
use serde_json::json;

const COMMAND: &str = "layer.newAdjustmentLayer.gradientMap";

fn document(mode: &str, depth: u32) -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    s
}

#[test]
fn refused_modes_and_depths_add_no_layer_and_no_history_state() {
    let mut bitmap = document("grayscale", 8);
    bitmap.execute("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
    let mut indexed = document("rgb", 8);
    indexed.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none"})).unwrap();
    let mut multichannel = document("rgb", 8);
    multichannel.execute("image.mode.multichannel", json!({})).unwrap();
    let rgb32 = document("rgb", 32);

    for mut s in [bitmap, indexed, multichannel, rgb32] {
        let before = s.active().unwrap();
        let doc = before.doc.clone();
        let steps = before.history.past_len();
        assert!(!s.is_enabled(COMMAND), "{:?} {:?}", doc.mode, doc.depth);
        let result = s.execute(COMMAND, json!({}));
        assert!(matches!(&result, Err(crate::EngineError::Disabled(_, reason)) if !reason.is_empty()), "{result:?}");
        let after = s.active().unwrap();
        assert_eq!(after.doc, doc);
        assert_eq!(after.history.past_len(), steps);
    }
}

#[test]
fn gradient_map_layer_is_still_made_in_the_supported_modes() {
    for (mode, depth) in [("rgb", 8), ("rgb", 16), ("grayscale", 8), ("grayscale", 16), ("cmyk", 8), ("lab", 8)] {
        let mut s = document(mode, depth);
        assert!(s.is_enabled(COMMAND), "{mode} {depth}");
        s.execute(COMMAND, json!({})).unwrap();
        let state = s.active().unwrap();
        let layer = state.doc.layer(state.active_layer.unwrap()).unwrap();
        assert!(matches!(layer.content, LayerContent::Adjustment(Adjustment::GradientMap { .. })), "{mode} {depth}");
    }
}

#[test]
fn other_adjustment_layers_stay_enabled_in_32_bit_rgb() {
    let s = document("rgb", 32);
    assert!(s.is_enabled("layer.newAdjustmentLayer.posterize"));
}

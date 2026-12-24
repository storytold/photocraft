//! Brightness/Contrast adjustment layer availability in Bitmap and Indexed Color (#25580).

use photocraft_doc::{Adjustment, LayerContent};
use serde_json::json;

const COMMAND: &str = "layer.newAdjustmentLayer.brightnessContrast";

fn document(mode: &str, depth: u32) -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    s
}

#[test]
fn bitmap_and_indexed_refuse_the_layer_without_changing_the_document_or_history() {
    let mut bitmap = document("grayscale", 8);
    bitmap.execute("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
    let mut indexed = document("rgb", 8);
    indexed.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none"})).unwrap();

    for mut s in [bitmap, indexed] {
        let before = s.active().unwrap();
        let doc = before.doc.clone();
        let steps = before.history.past_len();
        assert!(!s.is_enabled(COMMAND), "{:?}", doc.mode);
        let result = s.execute(COMMAND, json!({"brightness": 20}));
        assert!(matches!(&result, Err(crate::EngineError::Disabled(_, reason)) if !reason.is_empty()), "{result:?}");
        let after = s.active().unwrap();
        assert_eq!(after.doc, doc);
        assert_eq!(after.history.past_len(), steps);
    }
}

#[test]
fn brightness_contrast_layer_creation_stays_available_at_each_supported_depth() {
    for mode in ["rgb", "grayscale", "cmyk", "lab"] {
        for depth in [8, 16, 32] {
            let mut s = document(mode, depth);
            assert_eq!(s.active().unwrap().doc.depth.bits(), depth);
            assert!(s.is_enabled(COMMAND), "{mode} {depth}");
            s.execute(COMMAND, json!({})).unwrap();
            let state = s.active().unwrap();
            let layer = state.doc.layer(state.active_layer.unwrap()).unwrap();
            assert!(matches!(layer.content, LayerContent::Adjustment(Adjustment::BrightnessContrast { .. })), "{mode} {depth}");
        }
    }
}

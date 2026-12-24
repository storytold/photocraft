//! Posterize adjustment layer availability by color mode and depth (#25886).

use serde_json::json;

const COMMAND: &str = "layer.newAdjustmentLayer.posterize";

fn document(mode: &str, depth: u32) -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    s
}

#[test]
fn unsupported_modes_refuse_the_layer_without_changing_the_document_or_history() {
    let mut bitmap = document("grayscale", 8);
    bitmap.execute("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
    let mut indexed = document("rgb", 8);
    indexed.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none"})).unwrap();
    let mut multichannel = document("rgb", 8);
    multichannel.execute("image.mode.multichannel", json!({})).unwrap();
    let float = document("rgb", 32);
    let gray_float = document("grayscale", 32);

    for mut s in [bitmap, indexed, multichannel, float, gray_float] {
        let before = s.active().unwrap();
        let doc = before.doc.clone();
        let steps = before.history.past_len();
        assert!(!s.is_enabled(COMMAND), "{:?} {:?}", doc.mode, doc.depth);
        let result = s.execute(COMMAND, json!({"levels": 4}));
        assert!(matches!(&result, Err(crate::EngineError::Disabled(_, reason)) if !reason.is_empty()), "{result:?}");
        let after = s.active().unwrap();
        assert_eq!(after.doc, doc);
        assert_eq!(after.history.past_len(), steps);
    }
}

#[test]
fn supported_modes_keep_making_the_layer() {
    for mode in ["rgb", "grayscale", "cmyk", "lab"] {
        for depth in [8, 16] {
            let mut s = document(mode, depth);
            assert!(s.is_enabled(COMMAND), "{mode} {depth}");
            let layers = s.active().unwrap().doc.layers.len();
            s.execute(COMMAND, json!({"levels": 4})).unwrap();
            assert_eq!(s.active().unwrap().doc.layers.len(), layers + 1, "{mode} {depth}");
        }
    }
}

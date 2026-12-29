//! Color Balance adjustment layer availability by colour mode (#25598): greyed and refused in Grayscale,
//! Indexed Color, Bitmap and Multichannel documents; made as before in RGB, CMYK and Lab.

use photocraft_doc::{Adjustment, LayerContent};
use serde_json::json;

const COMMAND: &str = "layer.newAdjustmentLayer.colorBalance";

fn document(mode: &str, depth: u32) -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    s
}

#[test]
fn grayscale_indexed_bitmap_and_multichannel_refuse_the_layer_without_changing_anything() {
    let grayscale = document("grayscale", 8);
    let mut bitmap = document("grayscale", 8);
    bitmap.execute("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
    let mut indexed = document("rgb", 8);
    indexed.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none"})).unwrap();
    let mut multichannel = document("rgb", 8);
    multichannel.execute("image.mode.multichannel", json!({})).unwrap();

    let refused = [
        (grayscale, "not available in Grayscale mode"),
        (bitmap, "not available in Bitmap mode"),
        (indexed, "not available in Indexed Color mode"),
        (multichannel, "not available in Multichannel mode"),
    ];
    for (mut s, reason) in refused {
        let before = s.active().unwrap();
        let doc = before.doc.clone();
        let steps = before.history.past_len();
        assert!(!s.is_enabled(COMMAND), "{:?}", doc.mode);
        let result = s.execute(COMMAND, json!({"midtones": [12, 0, -7]}));
        assert!(matches!(&result, Err(crate::EngineError::Disabled(_, why)) if why == reason), "{:?}: {result:?}", doc.mode);
        let after = s.active().unwrap();
        assert_eq!(after.doc, doc, "{:?}", doc.mode);
        assert_eq!(after.history.past_len(), steps, "{:?}", doc.mode);
    }
}

#[test]
fn rgb_cmyk_and_lab_still_make_the_layer() {
    for (mode, depth) in [("rgb", 8), ("rgb", 16), ("rgb", 32), ("cmyk", 8), ("lab", 8)] {
        let mut s = document(mode, depth);
        assert!(s.is_enabled(COMMAND), "{mode} {depth}");
        s.execute(COMMAND, json!({})).unwrap();
        let state = s.active().unwrap();
        let layer = state.doc.layer(state.active_layer.unwrap()).unwrap();
        assert!(matches!(layer.content, LayerContent::Adjustment(Adjustment::ColorBalance { .. })), "{mode} {depth}");
    }
}

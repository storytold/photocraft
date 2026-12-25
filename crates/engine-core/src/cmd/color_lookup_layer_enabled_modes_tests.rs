//! Color Lookup is greyed and refused in Grayscale, Indexed, Multichannel and Bitmap (#25615): refused, with a reason that names the mode and no change, in Grayscale, Indexed Color, Multichannel, Bitmap documents; made as
//! before in the modes that keep it.

use photocraft_doc::{Adjustment, LayerContent};
use serde_json::json;

const COMMAND: &str = "layer.newAdjustmentLayer.colorLookup";

fn document(mode: &str, depth: u32) -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    s
}

#[test]
fn refused_modes_disable_the_layer_and_change_nothing() {
    let grayscale = document("grayscale", 8);
    let mut indexed = document("rgb", 8);
    indexed.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none"})).unwrap();
    let mut multichannel = document("rgb", 8);
    multichannel.execute("image.mode.multichannel", json!({})).unwrap();
    let mut bitmap = document("grayscale", 8);
    bitmap.execute("image.mode.bitmap", json!({"method": "threshold"})).unwrap();

    let refused = [
        (grayscale, "not available in Grayscale mode"),
        (indexed, "not available in Indexed Color mode"),
        (multichannel, "not available in Multichannel mode"),
        (bitmap, "not available in Bitmap mode"),
    ];
    for (mut s, reason) in refused {
        let before = s.active().unwrap();
        let doc = before.doc.clone();
        let steps = before.history.past_len();
        assert!(!s.is_enabled(COMMAND), "{:?}", doc.mode);
        let result = s.execute(COMMAND, json!({}));
        assert!(matches!(&result, Err(crate::EngineError::Disabled(_, why)) if why == reason), "{:?}: {result:?}", doc.mode);
        let after = s.active().unwrap();
        assert_eq!(after.doc, doc, "{:?}", doc.mode);
        assert_eq!(after.history.past_len(), steps, "{:?}", doc.mode);
    }
}

#[test]
fn the_other_modes_still_make_the_layer() {
    for (mode, depth) in [("rgb", 8), ("rgb", 16), ("rgb", 32), ("cmyk", 8), ("lab", 8)] {
        let mut s = document(mode, depth);
        assert!(s.is_enabled(COMMAND), "{mode} {depth}");
        s.execute(COMMAND, json!({})).unwrap();
        let state = s.active().unwrap();
        let layer = state.doc.layer(state.active_layer.unwrap()).unwrap();
        assert!(matches!(layer.content, LayerContent::Adjustment(Adjustment::ColorLookup { .. })), "{mode} {depth}");
    }
}

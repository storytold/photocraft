//! Exposure is greyed and refused in CMYK, Lab, Bitmap and Indexed Color (#25639): refused, with a reason that names the mode and no change, in CMYK, Lab, Bitmap, Indexed Color documents; made as
//! before in the modes that keep it.

use photocraft_doc::{Adjustment, LayerContent};
use serde_json::json;

const COMMAND: &str = "layer.newAdjustmentLayer.exposure";

fn document(mode: &str, depth: u32) -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    s
}

#[test]
fn refused_modes_disable_the_layer_and_change_nothing() {
    let cmyk = document("cmyk", 8);
    let lab = document("lab", 8);
    let mut bitmap = document("grayscale", 8);
    bitmap.execute("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
    let mut indexed = document("rgb", 8);
    indexed.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none"})).unwrap();

    let refused = [
        (cmyk, "not available in CMYK mode"),
        (lab, "not available in Lab mode"),
        (bitmap, "not available in Bitmap mode"),
        (indexed, "not available in Indexed Color mode"),
    ];
    for (mut s, reason) in refused {
        let before = s.active().unwrap();
        let doc = before.doc.clone();
        let steps = before.history.past_len();
        assert!(!s.is_enabled(COMMAND), "{:?}", doc.mode);
        let result = s.execute(COMMAND, json!({"exposure": 1.5}));
        assert!(matches!(&result, Err(crate::EngineError::Disabled(_, why)) if why == reason), "{:?}: {result:?}", doc.mode);
        let after = s.active().unwrap();
        assert_eq!(after.doc, doc, "{:?}", doc.mode);
        assert_eq!(after.history.past_len(), steps, "{:?}", doc.mode);
    }
}

#[test]
fn the_other_modes_still_make_the_layer() {
    for (mode, depth) in [("rgb", 8), ("rgb", 16), ("rgb", 32), ("grayscale", 8), ("grayscale", 16), ("grayscale", 32)] {
        let mut s = document(mode, depth);
        assert!(s.is_enabled(COMMAND), "{mode} {depth}");
        s.execute(COMMAND, json!({})).unwrap();
        let state = s.active().unwrap();
        let layer = state.doc.layer(state.active_layer.unwrap()).unwrap();
        assert!(matches!(layer.content, LayerContent::Adjustment(Adjustment::Exposure { .. })), "{mode} {depth}");
    }
}

//! Layer › New Adjustment Layer › Vibrance is made in 8- and 16-bit RGB only (#26728): greyed and refused, with a
//! reason and no change, in 32-bit RGB, Grayscale, CMYK, Lab, Indexed Color, Bitmap and Multichannel documents.

use photocraft_doc::{Adjustment, LayerContent};
use serde_json::json;

const COMMAND: &str = "layer.newAdjustmentLayer.vibrance";

fn document(mode: &str, depth: u32) -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    s
}

#[test]
fn refused_documents_disable_the_layer_and_change_nothing() {
    let mut indexed = document("rgb", 8);
    indexed.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none"})).unwrap();
    let mut bitmap = document("grayscale", 8);
    bitmap.execute("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
    let mut multichannel = document("rgb", 8);
    multichannel.execute("image.mode.multichannel", json!({})).unwrap();
    let refused =
        [document("rgb", 32), document("grayscale", 8), document("grayscale", 16), document("cmyk", 8), document("lab", 8), indexed, bitmap, multichannel];

    for mut s in refused {
        let before = s.active().unwrap();
        let (doc, steps) = (before.doc.clone(), before.history.past_len());
        let what = format!("{:?} {:?}", doc.mode, doc.depth);
        assert!(!s.is_enabled(COMMAND), "{what}");
        let result = s.execute(COMMAND, json!({"vibrance": 50}));
        assert!(matches!(&result, Err(crate::EngineError::Disabled(_, reason)) if !reason.is_empty()), "{what}: {result:?}");
        let after = s.active().unwrap();
        assert_eq!(after.doc, doc, "{what}");
        assert_eq!(after.history.past_len(), steps, "{what}");
    }
}

#[test]
fn rgb_at_8_and_16_bit_still_makes_the_layer() {
    for depth in [8, 16] {
        let mut s = document("rgb", depth);
        assert!(s.is_enabled(COMMAND), "{depth}");
        s.execute(COMMAND, json!({})).unwrap();
        let state = s.active().unwrap();
        let layer = state.doc.layer(state.active_layer.unwrap()).unwrap();
        assert!(matches!(layer.content, LayerContent::Adjustment(Adjustment::Vibrance { .. })), "{depth}");
    }
}

//! Channel Mixer is greyed and refused in Grayscale and Lab (#25590): refused, with a reason that names the mode and no change, in Grayscale and Lab documents; made as
//! before in the modes that keep it.

use photocraft_doc::{Adjustment, LayerContent};
use serde_json::json;

const COMMAND: &str = "layer.newAdjustmentLayer.channelMixer";

fn document(mode: &str, depth: u32) -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    s
}

#[test]
fn refused_modes_disable_the_layer_and_change_nothing() {
    for (mut s, reason) in [(document("grayscale", 8), "not available in Grayscale mode"), (document("lab", 8), "not available in Lab mode")] {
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
    for (mode, depth) in [("rgb", 8), ("rgb", 16), ("rgb", 32), ("cmyk", 8)] {
        let mut s = document(mode, depth);
        assert!(s.is_enabled(COMMAND), "{mode} {depth}");
        s.execute(COMMAND, json!({})).unwrap();
        let state = s.active().unwrap();
        let layer = state.doc.layer(state.active_layer.unwrap()).unwrap();
        assert!(matches!(layer.content, LayerContent::Adjustment(Adjustment::ChannelMixer { .. })), "{mode} {depth}");
    }
}

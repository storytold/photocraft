//! Pattern Fill layer availability by document mode (#25811).

use std::sync::Arc;

use photocraft_doc::{Fill, LayerContent};
use serde_json::json;

use crate::EngineError;
use crate::pattern_fill_cmds::CREATE;

#[test]
fn pattern_fill_refuses_bitmap_and_indexed_without_copying_patterns_or_recording_history() {
    for (mode, label) in [("bitmap", "Bitmap"), ("rgb", "Indexed Color")] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 16, "height": 16, "mode": mode, "background": "white"})).unwrap();
        if mode == "rgb" {
            s.execute("image.mode.indexedColor", json!({})).unwrap();
        }
        let before = s.active().unwrap();
        let (doc, active, history) = (before.doc.clone(), before.active_layer, before.history.entries());
        let reason = s.disabled_reason(CREATE).unwrap();
        assert!(reason.contains(label), "{reason}");

        let params = json!({"pattern": "Checkerboard"});
        let run = crate::commands::find(CREATE).unwrap().run;
        for result in [s.execute(CREATE, params.clone()), run(&mut s, &params)] {
            assert!(matches!(result, Err(EngineError::Disabled(id, why)) if id == CREATE && why == reason), "{label}");
        }
        // The Patterns panel's way in refuses at its own gate, before a floating selection would drop.
        let preset = s.execute("pattern.presets.apply", params);
        assert!(matches!(preset, Err(EngineError::Disabled(id, why)) if id == "pattern.presets.apply" && why == reason), "{label}");
        let after = s.active().unwrap();
        assert!(Arc::ptr_eq(&doc, &after.doc), "{label}");
        assert_eq!(after.active_layer, active, "{label}");
        assert_eq!(after.history.entries(), history, "{label}");
    }
}

#[test]
fn pattern_fill_adds_a_layer_in_the_other_modes() {
    for mode in ["rgb", "grayscale", "cmyk", "lab"] {
        for depth in [8, 16, 32] {
            let mut s = crate::session();
            s.execute("file.new", json!({"width": 16, "height": 16, "mode": mode, "depth": depth})).unwrap();
            s.execute(CREATE, json!({"pattern": "Checkerboard"})).unwrap_or_else(|e| panic!("{mode}/{depth}: {e}"));
            let st = s.active().unwrap();
            let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
            assert!(matches!(layer.content, LayerContent::Fill(Fill::Pattern { .. })), "{mode}/{depth}");
        }
    }
}

#[test]
fn pattern_fill_stays_available_in_the_unmeasured_multichannel_mode() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "mode": "cmyk", "background": "white"})).unwrap();
    s.execute("image.mode.multichannel", json!({})).unwrap();
    assert!(s.is_enabled(CREATE));
}

//! #32230: Indexed Color and Bitmap documents hold no layers, so they take no video timeline.

use photocraft_doc::Timeline;
use serde_json::json;

use crate::{EngineError, Session};

const CREATE: &str = "timeline.create";

fn document(mode: &str, depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "mode": mode, "depth": depth})).unwrap();
    s
}

#[test]
fn indexed_and_bitmap_refuse_a_timeline_and_give_an_old_one_back() {
    let mut indexed = document("rgb", 8);
    indexed.execute("image.mode.indexedColor", json!({"palette": "exact"})).unwrap();
    let mut bitmap = document("grayscale", 8);
    bitmap.execute("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
    for (mut s, mode) in [(indexed, "Indexed Color"), (bitmap, "Bitmap")] {
        let (doc, steps) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
        let why = s.disabled_reason(CREATE).unwrap();
        assert!(why.contains(mode), "{why}");
        assert!(matches!(s.execute(CREATE, json!({})), Err(EngineError::Disabled(_, reason)) if reason == why));
        assert!(s.active().unwrap().doc == doc && s.active().unwrap().history.past_len() == steps, "{mode}: nothing changes");
        // From a file that was saved with one.
        s.edit("file", |doc, _| {
            doc.timeline = Some(Timeline::new(30, 30.0));
            Ok(())
        })
        .unwrap();
        assert!(s.execute("timeline.info", json!({})).unwrap()["timeline"].is_object());
        assert!(s.execute("timeline.delete", json!({})).unwrap()["timeline"].is_null(), "{mode}: an old timeline can go");
    }
}

#[test]
fn the_other_modes_take_one() {
    for (mode, depth) in [("rgb", 8), ("rgb", 16), ("rgb", 32), ("cmyk", 8), ("grayscale", 8), ("lab", 8)] {
        assert!(document(mode, depth).execute(CREATE, json!({})).is_ok(), "{mode} {depth}");
    }
}

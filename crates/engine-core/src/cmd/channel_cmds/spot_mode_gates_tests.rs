//! #32128: New Spot Channel is not available in Bitmap and 32-bit documents, nor Merge Spot Channel in Grayscale.

use serde_json::{Value, json};

use crate::Session;

const NEW: &str = "channel.new";
const NEW_SPOT: &str = "channel.newSpot";
const MERGE_SPOT: &str = "channel.mergeSpot";

fn session(mode: &str, depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "mode": mode, "depth": depth})).unwrap();
    s
}

/// Greyed with a reason that names `why`, and a call is refused with it and changes nothing.
fn refused(s: &mut Session, id: &str, params: Value, why: &str) {
    let state = |s: &Session| (s.active().unwrap().history.entries(), s.active().unwrap().doc.channels.len());
    let before = state(s);
    let reason = s.disabled_reason(id).unwrap_or_else(|| panic!("{id} is greyed"));
    assert!(reason.contains(why), "{id}: {reason}");
    let error = s.execute(id, params).unwrap_err().to_string();
    assert!(error.contains(why), "{id}: {error}");
    assert_eq!(state(s), before, "{id}");
}

#[test]
fn new_spot_channel_is_refused_in_bitmap_and_at_32_bits() {
    refused(&mut session("bitmap", 1), NEW_SPOT, json!({"name": "Ink"}), "Bitmap");
    for mode in ["rgb", "grayscale"] {
        let mut s = session(mode, 32);
        refused(&mut s, NEW_SPOT, json!({"name": "Ink"}), "32-bit");
        s.execute(NEW, json!({})).unwrap();
    }
}

#[test]
fn merge_spot_channel_is_refused_in_grayscale() {
    for depth in [8, 16] {
        let mut s = session("grayscale", depth);
        s.execute(NEW_SPOT, json!({"name": "Ink"})).unwrap();
        refused(&mut s, MERGE_SPOT, json!({}), "Grayscale");
        refused(&mut s, MERGE_SPOT, json!({"channel": "Ink"}), "Grayscale");
    }
}

#[test]
fn the_other_documents_keep_both_commands() {
    for (mode, depth) in [("rgb", 8), ("rgb", 16), ("cmyk", 8), ("lab", 8)] {
        let mut s = session(mode, depth);
        s.execute(NEW_SPOT, json!({"name": "Ink"})).unwrap();
        s.execute(MERGE_SPOT, json!({"channel": "Ink"})).unwrap_or_else(|e| panic!("{mode} {depth}: {e}"));
    }
}

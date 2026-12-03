//! #18505: In a layered 16-bit document, Lock All, a hidden target and a group take the 16-bit
//! alert; Lock transparent pixels stays not-directly-editable; 8-bit keeps the layer alerts.

use serde_json::{Value, json};

use super::{BITS16, GROUP, LOCKED};
use crate::Session;
use crate::hidden_target::ART_HISTORY_HIDDEN;

const NOT_EDITABLE: &str = "Could not use the art history brush because the pixel data for this layer is not directly editable.";

/// Layer 1 over a white Background at `depth`, with Layer 1 filled red and active.
fn layered(depth: u64) -> (Session, u64) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 48, "height": 32, "depth": depth, "background": "white"})).unwrap();
    let id = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
    (s, id)
}

fn stroke(extra: Value) -> Value {
    let mut p = json!({"points": [[8, 16], [40, 16]], "size": 12, "hardness": 100, "style": "tightMedium", "tolerance": 0});
    if let Some(map) = extra.as_object() {
        for (k, v) in map {
            p[k] = v.clone();
        }
    }
    p
}

fn refused(s: &mut Session, extra: Value, case: &str) -> String {
    let (doc, steps) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.entries().len());
    let e = s.execute("paint.artHistoryBrush", stroke(extra)).expect_err(case).to_string();
    let st = s.active().unwrap();
    assert_eq!(st.history.entries().len(), steps, "{case}: no history state");
    for l in &doc.layers {
        assert_eq!(st.doc.layer(l.id).and_then(|n| n.surface()), l.surface(), "{case}: no pixel changes");
    }
    e
}

#[test]
fn layered_sixteen_bit_lock_all_hidden_and_group_use_the_16_bit_text() {
    let (mut s, id) = layered(16);
    s.execute("layer.setProps", json!({"layer": id, "locks": {"all": true}})).unwrap();
    assert_eq!(refused(&mut s, json!({}), "Lock All"), BITS16);

    let (mut s, id) = layered(16);
    s.execute("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    assert_eq!(refused(&mut s, json!({}), "hidden"), BITS16);

    let (mut s, _) = layered(16);
    s.execute("layer.groupLayers", json!({})).unwrap();
    let e = refused(&mut s, json!({}), "group");
    assert!(e.contains(BITS16), "{e}");
    assert!(!s.is_enabled("paint.artHistoryBrush"));
    assert_eq!(s.disabled_reason("paint.artHistoryBrush").as_deref(), Some(BITS16));

    // A group with a mask stays admitted by `enabled` for its mask, while its pixels still refuse with BITS16.
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    assert!(s.is_enabled("paint.artHistoryBrush"));
    assert_eq!(refused(&mut s, json!({}), "masked group pixels"), BITS16);
}

#[test]
fn layered_sixteen_bit_lock_transparent_stays_not_directly_editable() {
    let (mut s, id) = layered(16);
    s.execute("layer.setProps", json!({"layer": id, "locks": {"transparency": true}})).unwrap();
    assert_eq!(refused(&mut s, json!({}), "Lock transparent"), NOT_EDITABLE);
}

#[test]
fn eight_bit_keeps_locked_hidden_and_group_alerts() {
    let (mut s, id) = layered(8);
    s.execute("layer.setProps", json!({"layer": id, "locks": {"all": true}})).unwrap();
    assert_eq!(refused(&mut s, json!({}), "Lock All"), LOCKED);

    let (mut s, id) = layered(8);
    s.execute("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    assert_eq!(refused(&mut s, json!({}), "hidden"), ART_HISTORY_HIDDEN);

    let (mut s, _) = layered(8);
    s.execute("layer.groupLayers", json!({})).unwrap();
    let e = refused(&mut s, json!({}), "group");
    assert!(e.contains(GROUP), "{e}");
    assert_eq!(s.disabled_reason("paint.artHistoryBrush").as_deref(), Some(GROUP));
}

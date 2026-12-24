//! #18337: with a layer mask targeted, the Art History Brush's refusals use the measured alert
//! texts (lacks channel, hidden, Lock All). A pixels target keeps "lacks a corresponding layer."

use serde_json::{Value, json};

use super::{LACKS_CHANNEL, LACKS_LAYER, LOCKED};
use crate::Session;
use crate::hidden_target::ART_HISTORY_HIDDEN;

/// RGB document with a red "Layer 1" above the white Background, the layer active, History
/// rows: 0 Open, 1 New Layer, 2 Fill. Source is set to the Open state (Background only).
fn session() -> (Session, u64) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 48, "height": 32, "background": "white"})).unwrap();
    let id = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
    s.execute("history.setSource", json!({"state": 0})).unwrap();
    (s, id)
}

fn stroke(extra: Value) -> Value {
    let mut p = json!({"points": [[8, 16], [40, 16]], "size": 12, "hardness": 100, "style": "tightMedium", "target": "mask"});
    if let Some(map) = extra.as_object() {
        for (k, v) in map {
            p[k] = v.clone();
        }
    }
    p
}

fn refused(s: &mut Session, extra: Value) -> String {
    let p = stroke(extra);
    let (doc, steps) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.entries().len());
    let e = s.execute("paint.artHistoryBrush", p).unwrap_err().to_string();
    let st = s.active().unwrap();
    assert_eq!(st.history.entries().len(), steps, "no history state for {e}");
    for l in &doc.layers {
        assert_eq!(st.doc.layer(l.id).and_then(|n| n.surface()), l.surface(), "layer pixels unchanged for {e}");
        assert_eq!(st.doc.layer(l.id).and_then(|n| n.mask.as_ref().map(|m| &m.surface)), l.mask.as_ref().map(|m| &m.surface), "mask unchanged for {e}");
    }
    e
}

#[test]
fn a_mask_missing_from_the_source_lacks_a_channel() {
    let (mut s, _) = session();
    // Source is Open (Background only): the layer itself is missing, so the mask is too.
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    assert_eq!(refused(&mut s, json!({})), LACKS_CHANNEL);
}

#[test]
fn a_layer_without_a_mask_in_the_source_lacks_a_channel() {
    let (mut s, _) = session();
    // Add the mask after the source state's layer exists, so the layer is present but has no mask.
    s.execute("history.setSource", json!({"state": 1})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    assert_eq!(refused(&mut s, json!({})), LACKS_CHANNEL);
}

#[test]
fn a_hidden_layer_with_its_mask_targeted() {
    let (mut s, id) = session();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("history.setSource", json!({"state": 2})).unwrap();
    s.execute("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    assert_eq!(refused(&mut s, json!({})), ART_HISTORY_HIDDEN);
}

#[test]
fn lock_all_with_the_mask_targeted() {
    let (mut s, id) = session();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("history.setSource", json!({"state": 2})).unwrap();
    s.execute("layer.setProps", json!({"layer": id, "locks": {"all": true}})).unwrap();
    assert_eq!(refused(&mut s, json!({})), LOCKED);
}

#[test]
fn a_pixels_target_still_lacks_a_layer() {
    let (mut s, _) = session();
    // Row 1 holds Layer 1; a second layer added after it is missing from that source (#12638).
    s.execute("layer.new.layer", json!({})).unwrap();
    let e = refused(&mut s, json!({"target": "pixels", "state": 1}));
    assert_eq!(e, LACKS_LAYER);
}

/// The measured texts are for an enabled mask on a layer: a disabled mask keeps the shared refusals, hidden, locked or
/// missing from the source (#18337 left it as it was).
#[test]
fn a_disabled_mask_keeps_the_shared_refusals() {
    let (mut s, id) = session();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("layer.layerMask.enabled", json!({"layer": id, "enabled": false})).unwrap();
    let lacking = refused(&mut s, json!({}));
    assert_ne!(lacking, LACKS_CHANNEL);
    s.execute("history.setSource", json!({"state": s.active().unwrap().history.entries().len() - 1})).unwrap();
    s.execute("layer.setProps", json!({"layer": id, "locks": {"all": true}})).unwrap();
    assert_ne!(refused(&mut s, json!({})), LOCKED);
    s.execute("layer.setProps", json!({"layer": id, "locks": {"all": false}, "visible": false})).unwrap();
    assert_ne!(refused(&mut s, json!({})), ART_HISTORY_HIDDEN);
}

/// A group's mask keeps the shared refusals too: hidden, locked or missing from the source.
#[test]
fn a_group_mask_keeps_the_shared_refusals() {
    let (mut s, _) = session();
    let group = s.execute("layer.new.group", json!({})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.layerMask.revealAll", json!({"layer": group})).unwrap();
    let p = json!({"layer": group});
    assert_ne!(refused(&mut s, p.clone()), LACKS_CHANNEL);
    s.execute("history.setSource", json!({"state": s.active().unwrap().history.entries().len() - 1})).unwrap();
    s.execute("layer.setProps", json!({"layer": group, "locks": {"all": true}})).unwrap();
    assert_ne!(refused(&mut s, p.clone()), LOCKED);
    s.execute("layer.setProps", json!({"layer": group, "locks": {"all": false}, "visible": false})).unwrap();
    assert_ne!(refused(&mut s, p), ART_HISTORY_HIDDEN);
}

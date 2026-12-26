//! #31122: the Layers panel's lock buttons name the History state "Lock Layer" when they turn a
//! lock on and "Unlock Layer" when Lock All is turned off on one layer. A single partial lock
//! turned off, several layers, or locks mixed with other properties keep "Layer Properties", as
//! the issue's "not measured" cases do.

use serde_json::json;

use crate::Session;

fn layer(s: &Session, id: u64) -> photocraft_doc::Layer {
    s.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap().clone()
}

fn last_label(s: &Session) -> String {
    s.active().unwrap().history.entries().last().cloned().unwrap_or_default()
}

fn setup() -> (Session, u64) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Paint"})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap().0;
    (s, id)
}

#[test]
fn turning_a_lock_on_for_one_layer_records_lock_layer() {
    // The panel's Lock All button, which sends `locks: {all: true}` through layer.setProps.
    let (mut s, id) = setup();
    let before = s.active().unwrap().history.entries().len();
    s.execute("layer.setProps", json!({"layer": id, "locks": {"all": true}})).unwrap();
    assert!(layer(&s, id).locks.all, "the lock is set");
    let entries = s.active().unwrap().history.entries();
    assert_eq!(entries.len(), before + 1, "one state");
    assert_eq!(last_label(&s), "Lock Layer");

    // The single lock buttons (transparency, pixels, position, artboard) name it the same way.
    for key in ["transparency", "pixels", "position", "artboard"] {
        let (mut s, id) = setup();
        s.execute("layer.setProps", json!({"layer": id, "locks": {key: true}})).unwrap();
        assert_eq!(last_label(&s), "Lock Layer", "locking {key} on");
    }
}

#[test]
fn turning_lock_all_off_for_one_layer_records_unlock_layer() {
    // The Lock All button's toggle-off sends `{"all": false}` (one key, false).
    let (mut s, id) = setup();
    s.execute("layer.setProps", json!({"layer": id, "locks": {"all": true}})).unwrap();
    s.execute("layer.setProps", json!({"layer": id, "locks": {"all": false}})).unwrap();
    assert!(!layer(&s, id).locks.all, "the lock is off");
    assert_eq!(last_label(&s), "Unlock Layer", "the Lock All button turned off");

    // The row's lock indicator clears every lock in one call: the issue leaves a click on the
    // lock at the right of a layer row not measured, so it keeps today's name.
    let (mut s, id) = setup();
    s.execute("layer.setProps", json!({"layer": id, "locks": {"all": true}})).unwrap();
    s.execute("layer.setProps", json!({"layer": id, "locks": {"transparency": false, "pixels": false, "position": false, "artboard": false, "all": false}}))
        .unwrap();
    assert!(!layer(&s, id).locks.any(), "the locks are off");
    assert_eq!(last_label(&s), "Layer Properties", "the row's lock indicator click keeps Layer Properties");
}

#[test]
fn locks_mixed_with_other_properties_keep_layer_properties() {
    let (mut s, id) = setup();
    s.execute("layer.setProps", json!({"layer": id, "opacity": 0.5, "locks": {"all": true}})).unwrap();
    assert_eq!(last_label(&s), "Layer Properties", "a mix keeps the general name");
    let (mut s, id) = setup();
    s.execute("layer.setProps", json!({"layer": id, "name": "Renamed", "locks": {"position": true}})).unwrap();
    assert_eq!(last_label(&s), "Layer Properties", "renaming and locking keeps the general name");
}

#[test]
fn not_measured_cases_keep_layer_properties() {
    // Turning a single partial lock off keeps today's name (the issue lists it as not measured).
    for key in ["transparency", "pixels", "position", "artboard"] {
        let (mut s, id) = setup();
        s.execute("layer.setProps", json!({"layer": id, "locks": {key: true}})).unwrap();
        s.execute("layer.setProps", json!({"layer": id, "locks": {key: false}})).unwrap();
        assert_eq!(last_label(&s), "Layer Properties", "turning {key} off keeps Layer Properties");
    }
    // Several selected layers keep today's name.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    let a = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    let b = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.setProps", json!({"layers": [a, b], "locks": {"all": true}})).unwrap();
    assert_eq!(last_label(&s), "Layer Properties", "several layers keep Layer Properties");
    s.execute("layer.setProps", json!({"layers": [a, b], "locks": {"all": false}})).unwrap();
    assert_eq!(last_label(&s), "Layer Properties", "unlocking several layers keeps Layer Properties");
}

#[test]
fn a_lock_call_that_sets_more_than_one_lock_keeps_layer_properties() {
    let (mut s, id) = setup();
    s.execute("layer.setProps", json!({"layer": id, "locks": {"position": true, "artboard": true}})).unwrap();
    assert_eq!(last_label(&s), "Layer Properties");
}

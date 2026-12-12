//! #14184: with Check All Layers off, Check Spelling checks every selected type layer, starting at
//! the active one, going up the stack and wrapping, and nothing else; a `layer` param still checks
//! only that layer.

use serde_json::{Value, json};

use photocraft_doc::LayerId;

use super::enabled_tests::{CMD, blank};
use crate::Session;

/// Type layers bottom to top: Low, Mid, High, each with one typo of its own, and an empty pixel
/// layer Pixels on top.
fn document() -> Session {
    let mut s = blank();
    for (i, (name, text)) in [("Low", "lowtypo one"), ("Mid", "midtypo two"), ("High", "hightypo three")].into_iter().enumerate() {
        s.execute("type.create", json!({"x": 10, "y": 40 + 60 * i, "text": text, "size": 12, "name": name})).unwrap();
    }
    s.execute("layer.new.layer", json!({"name": "Pixels"})).unwrap();
    s
}

fn id_of(s: &Session, name: &str) -> u64 {
    s.active().unwrap().doc.walk().into_iter().find(|(_, _, l)| l.name == name).map(|(_, _, l)| l.id.0).unwrap()
}

/// The layer names of the listed misspellings, in order.
fn checked(s: &mut Session, params: Value) -> Vec<String> {
    let r = s.execute(CMD, params).unwrap();
    let doc = &s.active().unwrap().doc;
    r["misspellings"].as_array().unwrap().iter().map(|m| doc.layer(LayerId(m["layer"].as_u64().unwrap())).unwrap().name.clone()).collect()
}

/// High active with Low added: High, then (up, wrapping) Low; Mid, not selected, is passed over.
#[test]
fn check_all_layers_off_checks_each_selected_type_layer_from_the_active_one() {
    let mut s = document();
    s.execute("layer.select", json!({"layer": "High"})).unwrap();
    s.execute("layer.select", json!({"layer": "Low", "mode": "add"})).unwrap();
    s.execute("layer.select", json!({"layer": "High", "mode": "add"})).unwrap();
    assert_eq!(s.active().unwrap().active_layer.map(|l| l.0), Some(id_of(&s, "High")));
    assert_eq!(checked(&mut s, json!({"allLayers": false})), ["High", "Low"]);
}

#[test]
fn a_selected_pixel_layer_is_passed_silently() {
    let mut s = document();
    s.execute("layer.select", json!({"layer": "Mid"})).unwrap();
    s.execute("layer.select", json!({"layer": "Pixels", "mode": "add"})).unwrap();
    s.execute("layer.select", json!({"layer": "Mid", "mode": "add"})).unwrap();
    assert_eq!(checked(&mut s, json!({"allLayers": false})), ["Mid"]);
}

/// Pixels (top) active with Low and Mid selected: up from Pixels there is nothing, so the run wraps
/// to the bottom and goes up, Low then Mid, not top to bottom.
#[test]
fn an_active_pixel_layer_still_starts_the_upward_order() {
    let mut s = document();
    s.execute("layer.select", json!({"layer": "Low"})).unwrap();
    s.execute("layer.select", json!({"layer": "Mid", "mode": "add"})).unwrap();
    s.execute("layer.select", json!({"layer": "Pixels", "mode": "add"})).unwrap();
    assert_eq!(s.active().unwrap().active_layer.map(|l| l.0), Some(id_of(&s, "Pixels")));
    assert_eq!(checked(&mut s, json!({"allLayers": false})), ["Low", "Mid"]);
}

#[test]
fn one_selected_layer_checks_only_it() {
    let mut s = document();
    s.execute("layer.select", json!({"layer": "Mid"})).unwrap();
    assert_eq!(checked(&mut s, json!({"allLayers": false})), ["Mid"]);
}

/// Scripts and the dialog's single-layer actions keep naming one layer.
#[test]
fn a_layer_param_still_checks_only_that_layer() {
    let mut s = document();
    s.execute("layer.select", json!({"layer": "High"})).unwrap();
    s.execute("layer.select", json!({"layer": "Low", "mode": "add"})).unwrap();
    let mid = id_of(&s, "Mid");
    assert_eq!(checked(&mut s, json!({"allLayers": false, "layer": mid})), ["Mid"]);
}

/// The dialog passes the selection it opened with, which stays the scope when the selection changes.
#[test]
fn given_layers_replace_the_current_selection() {
    let mut s = document();
    let (low, mid) = (id_of(&s, "Low"), id_of(&s, "Mid"));
    s.execute("layer.select", json!({"layer": "High"})).unwrap();
    assert_eq!(checked(&mut s, json!({"allLayers": false, "from": mid, "layers": [low, mid]})), ["Mid", "Low"]);
    assert!(s.execute(CMD, json!({"allLayers": false, "layers": "Low"})).is_err());
}

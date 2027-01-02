//! Edit › Fill with several layers selected is refused with the reason and changes nothing; one
//! selected layer, a layer the call names and a targeted mask or channel are filled as before.

use photocraft_engine::Session;
use serde_json::{Value, json};

/// Two empty pixel layers, `Paint` and `B`, both selected with `Paint` active.
fn both_selected() -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 20, "height": 10})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Paint"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "B"})).unwrap();
    s.execute("layer.select", json!({"name": "Paint", "mode": "add"})).unwrap();
    assert_eq!(s.active().unwrap().selected_layers().len(), 2);
    s
}

fn alpha(s: &Session, name: &str) -> f32 {
    let doc = &s.active().unwrap().doc;
    let layers = doc.walk();
    layers.iter().find(|(_, _, l)| l.name == name).unwrap().2.surface().unwrap().rgba(5, 5)[3]
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.entries().len()
}

#[test]
fn several_selected_layers_refuse_fill_and_change_nothing() {
    let mut s = both_selected();
    let before = steps(&s);
    assert!(!s.is_enabled("edit.fill"));
    for params in [Value::Null, json!({"contents": "black"}), json!({"contents": "black", "target": "pixels"})] {
        let why = s.execute("edit.fill", params).unwrap_err().to_string();
        assert!(why.contains("several layers"), "{why}");
    }
    assert_eq!(steps(&s), before, "no history state");
    assert_eq!((alpha(&s, "Paint"), alpha(&s, "B")), (0.0, 0.0), "no layer changed");
}

#[test]
fn one_selected_layer_is_filled() {
    let mut s = both_selected();
    s.execute("layer.select", json!({"name": "B"})).unwrap();
    assert!(s.is_enabled("edit.fill"));
    s.execute("edit.fill", json!({"contents": "black"})).unwrap();
    assert_eq!((alpha(&s, "Paint"), alpha(&s, "B")), (0.0, 1.0));
}

#[test]
fn a_named_layer_is_filled_whatever_is_selected() {
    let mut s = both_selected();
    s.execute("edit.fill", json!({"contents": "black", "layer": "B"})).unwrap();
    assert_eq!((alpha(&s, "Paint"), alpha(&s, "B")), (0.0, 1.0));
}

#[test]
fn a_mask_or_channel_target_stays_available() {
    let mut s = both_selected();
    s.execute("layer.select", json!({"name": "Paint"})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("layer.select", json!({"name": "B", "mode": "add"})).unwrap();
    s.execute("layer.select", json!({"name": "Paint", "mode": "add"})).unwrap();
    s.execute("edit.fill", json!({"contents": "black", "target": "mask"})).unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 5, "height": 5})).unwrap();
    s.execute("select.saveSelection", json!({"name": "Saved"})).unwrap();
    s.execute("edit.fill", json!({"contents": "black", "target": {"channel": 0}})).unwrap();
    assert_eq!((alpha(&s, "Paint"), alpha(&s, "B")), (0.0, 0.0), "the layers' pixels stay");
}

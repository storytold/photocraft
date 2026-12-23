//! Fill Path with several layers selected is refused with the reason and changes nothing; one
//! selected layer and a layer the call names are filled.

use serde_json::{Value, json};

use crate::Session;

/// Two empty pixel layers, `Paint` and `B`, both selected, and a saved path `P` over the canvas.
fn both_selected() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 20, "height": 10})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Paint"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "B"})).unwrap();
    s.execute("path.set", json!({"name": "P", "path": {"subpaths": [{"knots": [[0, 0], [20, 0], [20, 10], [0, 10]], "closed": true}]}})).unwrap();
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
fn several_selected_layers_refuse_fill_path_and_change_nothing() {
    let mut s = both_selected();
    let before = steps(&s);
    assert!(!s.is_enabled("path.fill"));
    let why = s.execute("path.fill", json!({"name": "P"})).unwrap_err().to_string();
    assert!(why.contains("several layers"), "{why}");
    assert_eq!(steps(&s), before, "no history state");
    assert_eq!((alpha(&s, "Paint"), alpha(&s, "B")), (0.0, 0.0), "no layer changed");
}

#[test]
fn one_selected_or_a_named_layer_is_filled() {
    let mut s = both_selected();
    let id: Value = json!(s.active().unwrap().active_layer.unwrap().0);
    s.execute("path.fill", json!({"name": "P", "layer": id})).unwrap();
    assert_eq!((alpha(&s, "Paint"), alpha(&s, "B")), (1.0, 0.0), "the named layer only");
    s.execute("layer.select", json!({"name": "B"})).unwrap();
    assert!(s.is_enabled("path.fill"));
    s.execute("path.fill", json!({"name": "P"})).unwrap();
    assert_eq!(alpha(&s, "B"), 1.0);
}

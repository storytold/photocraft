//! #30591: Layer › Rasterize › Type and Layer leave a type layer under Lock All as it is.

use photocraft_doc::{LayerContent, LayerId};
use serde_json::{Value, json};

use crate::Session;

const TYPE: &str = "layer.rasterize.type";
const LAYER: &str = "layer.rasterize.layer";

fn add_type(s: &mut Session, text: &str) -> LayerId {
    LayerId(s.execute("type.create", json!({"x": 20, "y": 60, "text": text, "size": 24})).unwrap()["layer"].as_u64().unwrap())
}

/// A free type layer "Free" below a fully locked one, "Lock", which is active.
fn session() -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 200})).unwrap();
    let (free, locked) = (add_type(&mut s, "Free"), add_type(&mut s, "Lock"));
    set_locks(&mut s, locked, json!({"all": true}));
    (s, free, locked)
}

fn set_locks(s: &mut Session, id: LayerId, locks: Value) {
    s.execute("layer.setProps", json!({"layer": id.0, "locks": locks})).unwrap();
}

fn is_type(s: &Session, id: LayerId) -> bool {
    matches!(s.active().unwrap().doc.layer(id).unwrap().content, LayerContent::Text(_))
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.entries().len()
}

#[test]
fn type_refuses_a_locked_type_layer() {
    let (mut s, free, locked) = session();
    s.execute("layer.select", json!({"layer": free.0})).unwrap();
    let (before, revision) = (steps(&s), s.active().unwrap().revision);
    let error = s.execute(TYPE, json!({"layer": locked.0})).unwrap_err().to_string();
    assert!(error.contains("\"Lock\" is locked"), "{error}");
    assert_eq!((steps(&s), s.active().unwrap().revision), (before, revision));
    s.execute("layer.select", json!({"layer": locked.0})).unwrap();
    assert!(!s.is_enabled(TYPE));
    let revision = s.active().unwrap().revision;
    s.execute(TYPE, json!({})).unwrap_err();
    assert!(is_type(&s, locked));
    assert!(s.active().unwrap().doc.layer(locked).unwrap().locks.all);
    assert_eq!((steps(&s), s.active().unwrap().revision), (before, revision));
}

#[test]
fn layer_records_one_step_and_keeps_the_locked_type_layer() {
    let (mut s, _, locked) = session();
    let (before, layer) = (steps(&s), s.active().unwrap().doc.layer(locked).unwrap().clone());
    assert_eq!(s.execute(LAYER, json!({})).unwrap()["layers"], json!([]));
    assert_eq!(steps(&s), before + 1);
    assert_eq!(s.active().unwrap().history.entries().last().unwrap(), "Rasterize");
    assert_eq!(s.active().unwrap().doc.layer(locked), Some(&layer));
}

/// The locked one stays among several selected layers, and the others are converted in one step.
#[test]
fn the_other_selected_layers_are_still_converted() {
    for command in [TYPE, LAYER] {
        let (mut s, free, locked) = session();
        s.execute("layer.select", json!({"layers": [free.0, locked.0]})).unwrap();
        let before = steps(&s);
        assert_eq!(s.execute(command, json!({})).unwrap()["layers"], json!([free.0]), "{command}");
        assert!(!is_type(&s, free) && is_type(&s, locked), "{command}");
        assert_eq!(steps(&s), before + 1, "{command}");
    }
}

/// A single lock and a locked group were not measured, and Layer Style and All Layers work on a locked type layer.
#[test]
fn the_other_cases_convert_the_layer_as_before() {
    for command in [TYPE, LAYER] {
        let (mut s, _, locked) = session();
        set_locks(&mut s, locked, json!({"all": false, "position": true, "pixels": true}));
        s.execute(command, json!({})).unwrap();
        assert!(!is_type(&s, locked), "{command} under single locks");

        let (mut s, _, locked) = session();
        set_locks(&mut s, locked, json!({"all": false}));
        let group = LayerId(s.execute("layer.groupLayers", json!({})).unwrap()["layer"].as_u64().unwrap());
        set_locks(&mut s, group, json!({"all": true}));
        s.execute(command, json!({"layer": locked.0})).unwrap();
        assert!(!is_type(&s, locked), "{command} in a locked group");
    }
    let (mut s, _, locked) = session();
    s.execute("layer.rasterize.allLayers", json!({})).unwrap();
    assert!(!is_type(&s, locked));
}

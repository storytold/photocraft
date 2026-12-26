//! Layer > Layer Style > Create Layer names an outside stroke's layer "<layer>'s Outer Stroke"
//! (#30530). Inside and centre strokes keep "<layer>'s Stroke"; other effects keep their labels.

use serde_json::json;

use crate::Session;

fn names_after_create_layer(position: &str) -> Vec<String> {
    let mut s: Session = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 40})).unwrap();
    s.execute("layer.new.layer", json!({"name": "E2"})).unwrap();
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    s.execute("layer.layerStyle.stroke", json!({"size": 3, "position": position})).unwrap();
    s.execute("layer.layerStyle.createLayer", json!({})).unwrap();
    let d = s.active().unwrap().doc.clone();
    d.layers.iter().map(|l| l.name.clone()).collect()
}

#[test]
fn an_outside_stroke_is_named_outer_stroke() {
    let names = names_after_create_layer("outside");
    assert!(names.iter().any(|n| n == "E2's Outer Stroke"), "{names:?}");
    assert!(!names.iter().any(|n| n == "E2's Stroke"), "{names:?}");
}

#[test]
fn inside_and_centre_strokes_keep_the_stroke_name() {
    for position in ["inside", "center"] {
        let names = names_after_create_layer(position);
        assert!(names.iter().any(|n| n == "E2's Stroke"), "{position}: {names:?}");
        assert!(!names.iter().any(|n| n == "E2's Outer Stroke"), "{position}: {names:?}");
    }
}

#[test]
fn other_effects_keep_their_labels() {
    let mut s: Session = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 40})).unwrap();
    s.execute("layer.new.layer", json!({"name": "E2"})).unwrap();
    s.execute("layer.layerStyle.dropShadow", json!({"distance": 4, "size": 2})).unwrap();
    s.execute("layer.layerStyle.createLayer", json!({})).unwrap();
    let names: Vec<String> = s.active().unwrap().doc.layers.iter().map(|l| l.name.clone()).collect();
    assert!(names.iter().any(|n| n == "E2's Drop Shadow"), "{names:?}");
}

use serde_json::{Value, json};

use crate::Session;

fn setup() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "transparent"})).unwrap();
    s.execute("layer.vectorMask.revealAll", json!({})).unwrap();
    s
}

/// Runs `layer.vectorMask.edit` with `params` and returns the label of the one step it adds.
fn edit_label(s: &mut Session, params: Value) -> String {
    let past = s.active().unwrap().history.past_len();
    s.execute("layer.vectorMask.edit", params).unwrap();
    let history = &s.active().unwrap().history;
    assert_eq!(history.past_len(), past + 1);
    history.undo_label().unwrap().to_string()
}

#[test]
fn density_alone_is_a_density_change() {
    let mut s = setup();
    assert_eq!(edit_label(&mut s, json!({"density": 50})), "Vector Mask Density Change");
    // Typing the same value again still adds a step.
    assert_eq!(edit_label(&mut s, json!({"density": 50})), "Vector Mask Density Change");
}

/// The Properties panel adds `coalesce` to every slider edit; one drag is one step with the property's name.
#[test]
fn a_slider_drag_is_one_named_step() {
    let mut s = setup();
    let past = s.active().unwrap().history.past_len();
    for value in [10, 20, 30] {
        s.execute("layer.vectorMask.edit", json!({"density": value, "coalesce": "vector-mask:1:1:density:7"})).unwrap();
    }
    let history = &s.active().unwrap().history;
    assert_eq!(history.past_len(), past + 1);
    assert_eq!(history.undo_label(), Some("Vector Mask Density Change"));
}

#[test]
fn feather_alone_is_a_feather_change() {
    let mut s = setup();
    assert_eq!(edit_label(&mut s, json!({"feather": 3})), "Vector Mask Feather Change");
}

#[test]
fn other_edits_and_both_together_keep_the_command_name() {
    let mut s = setup();
    assert_eq!(edit_label(&mut s, json!({"density": 50, "feather": 3})), "Edit Vector Mask");
    assert_eq!(edit_label(&mut s, json!({"invert": true})), "Edit Vector Mask");
    assert_eq!(edit_label(&mut s, json!({"enabled": false, "density": 20})), "Edit Vector Mask");
}

fn shape_session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    s.execute("shape.create", json!({"kind": "rect", "rect": [2, 2, 20, 20], "fill": "#000000"})).unwrap();
    s
}

#[test]
fn a_shape_layers_density_and_feather_are_named_after_the_property() {
    let mut s = shape_session();
    assert_eq!(edit_label(&mut s, json!({"density": 50})), "Vector Mask Density Change");
    assert_eq!(edit_label(&mut s, json!({"feather": 2})), "Vector Mask Feather Change");
    assert_eq!(edit_label(&mut s, json!({"density": 30, "feather": 4})), "Edit Vector Mask");
}

/// The Properties panel adds `coalesce` to every slider edit of a shape layer's path too.
#[test]
fn a_shape_layers_slider_drag_is_one_named_step() {
    let mut s = shape_session();
    let past = s.active().unwrap().history.past_len();
    for value in [10, 20, 30] {
        s.execute("layer.vectorMask.edit", json!({"feather": value, "coalesce": "shape-mask:1:1:feather:3"})).unwrap();
    }
    let history = &s.active().unwrap().history;
    assert_eq!(history.past_len(), past + 1);
    assert_eq!(history.undo_label(), Some("Vector Mask Feather Change"));
}

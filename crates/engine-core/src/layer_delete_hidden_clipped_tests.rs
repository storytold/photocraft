//! #30499: Delete Hidden Layers takes the layers clipped to a hidden base with it.

use serde_json::json;

use crate::Session;

/// Runs the command on B, C1 and C2 above the Background, C1 and C2 clipped to B, with `hidden` hidden. Returns the
/// layers left above the Background, `*` = clipped.
fn left_after_hiding(hidden: &str) -> (Session, Vec<String>) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    for name in ["B", "C1", "C2"] {
        let layer = s.execute("layer.new.layer", json!({"name": name})).unwrap()["layer"].clone();
        s.execute("layer.setProps", json!({"layer": layer, "clipped": name != "B", "visible": name != hidden})).unwrap();
    }
    s.execute("layer.delete.hiddenLayers", json!({})).unwrap();
    let left = names(&s);
    (s, left)
}

fn names(s: &Session) -> Vec<String> {
    let layers = &s.active().unwrap().doc.layers;
    layers.iter().skip(1).map(|l| format!("{}{}", l.name, if l.clipped { "*" } else { "" })).collect()
}

#[test]
fn layers_clipped_to_a_hidden_base_go_with_it() {
    let (mut s, left) = left_after_hiding("B");
    assert!(left.is_empty(), "{left:?}");
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(names(&s), ["B", "C1*", "C2*"], "one step");

    let (_, left) = left_after_hiding("C1");
    assert_eq!(left, ["B", "C2*"], "a hidden clipped layer goes alone");
}

#[test]
fn the_count_includes_selected_layers_inside_a_removed_group() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    let base = s.execute("layer.new.layer", json!({"name": "B"})).unwrap()["layer"].clone();
    s.execute("layer.setProps", json!({"layer": base, "visible": false})).unwrap();
    let child = s.execute("layer.new.layer", json!({"name": "H"})).unwrap()["layer"].clone();
    s.execute("layer.setProps", json!({"layer": child, "visible": false})).unwrap();
    s.execute("layer.groupLayers", json!({})).unwrap();
    let group = s.active().unwrap().active_layer.unwrap().0;
    s.execute("layer.setProps", json!({"layer": group, "clipped": true})).unwrap();

    let deleted = s.execute("layer.delete.hiddenLayers", json!({})).unwrap()["deleted"].clone();
    assert_eq!(deleted, 3, "the base, the clipped group and its hidden child");
    assert!(names(&s).is_empty(), "{:?}", names(&s));
}

#[test]
fn the_count_does_not_depend_on_the_visibility_inside_a_removed_group() {
    for child_visible in [true, false] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        let child = s.execute("layer.new.layer", json!({"name": "H"})).unwrap()["layer"].clone();
        s.execute("layer.setProps", json!({"layer": child, "visible": child_visible})).unwrap();
        s.execute("layer.groupLayers", json!({})).unwrap();
        let group = s.active().unwrap().active_layer.unwrap().0;
        s.execute("layer.setProps", json!({"layer": group, "visible": false})).unwrap();

        let deleted = s.execute("layer.delete.hiddenLayers", json!({})).unwrap()["deleted"].clone();
        assert_eq!(deleted, 2, "the hidden group and its child, child visible: {child_visible}");
        assert!(names(&s).is_empty(), "{:?}", names(&s));
    }
}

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

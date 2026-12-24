//! #29650: one whole layer copied without a selection lands as one History step named "Duplicate Layer", with Paste
//! and Paste in Place, in the same document and in another one, as in the reference. Pixels copied with a selection
//! stay "Paste", and so do a group and the layer kinds not measured (a shape layer here).

use serde_json::json;

use crate::Session;

/// A 100 × 80 document with a type layer "Hi", active, nothing selected.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 80, "background": "white"})).unwrap();
    s.execute("type.create", json!({"text": "Hi", "size": 30, "x": 20, "y": 60})).unwrap();
    s
}

fn layers(s: &Session) -> usize {
    s.active().unwrap().doc.walk().len()
}

/// `command` adds exactly one step named `label` and one layer, and one undo takes it back.
fn one_step_named(s: &mut Session, command: &str, label: &str) {
    let (before, past) = (layers(s), s.active().unwrap().history.past_len());
    s.execute(command, json!({})).unwrap_or_else(|e| panic!("{command}: {e}"));
    let history = &s.active().unwrap().history;
    assert_eq!(history.past_len(), past + 1, "{command}: one step");
    assert_eq!(history.entries().last().map(|e| e.as_str()), Some(label), "{command}");
    assert!(layers(s) > before, "{command}: a pasted layer");
    assert!(s.undo(), "{command}: undo");
    assert_eq!(layers(s), before, "{command}: one undo takes the paste back");
}

#[test]
fn a_whole_type_layer_pastes_as_duplicate_layer() {
    let mut s = session();
    s.execute("edit.copy", json!({})).unwrap();
    one_step_named(&mut s, "edit.paste", "Duplicate Layer");
    one_step_named(&mut s, "edit.pasteSpecial.pasteInPlace", "Duplicate Layer");
}

#[test]
fn into_another_document_too() {
    let mut s = session();
    s.execute("edit.copy", json!({})).unwrap();
    s.execute("file.new", json!({"width": 60, "height": 40})).unwrap();
    one_step_named(&mut s, "edit.paste", "Duplicate Layer");
}

#[test]
fn pixels_copied_with_a_selection_stay_paste() {
    let mut s = session();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 50, "height": 50})).unwrap();
    s.execute("edit.copy", json!({})).unwrap();
    one_step_named(&mut s, "edit.paste", "Paste");
}

#[test]
fn a_group_and_a_shape_layer_stay_paste() {
    let mut s = session();
    s.execute("shape.create", json!({"kind": "rect", "rect": [10, 10, 40, 20], "fill": "#ff0000"})).unwrap();
    s.execute("edit.copy", json!({})).unwrap();
    one_step_named(&mut s, "edit.paste", "Paste");
    s.execute("layer.groupLayers", json!({})).unwrap();
    s.execute("edit.copy", json!({})).unwrap();
    one_step_named(&mut s, "edit.paste", "Paste");
}

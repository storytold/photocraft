//! #29685: with pixels copied from a selection, Paste in Place, Paste Into and Paste Outside each add one History step
//! named after the command, as in the reference; plain Paste stays "Paste". One Undo removes the new layer and brings
//! back the selection and the layer that was active.

use serde_json::json;

use crate::Session;
use photocraft_doc::LayerId;

/// A white 40 × 30 document with pixels of its Background copied from a selection, a second layer "Top" active, and a
/// selection to paste into.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 10, "height": 8})).unwrap();
    s.execute("edit.copy", json!({})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Top"})).unwrap();
    s.execute("select.rect", json!({"x": 20, "y": 10, "width": 8, "height": 8})).unwrap();
    s
}

/// The layer count, the active layer and the selection's bounds.
fn state(s: &Session) -> (usize, Option<LayerId>, Option<photocraft_geom::Rect>) {
    let st = s.active().unwrap();
    (st.doc.walk().len(), st.active_layer, st.doc.selection.as_ref().map(|m| m.content_bounds()))
}

/// `command` adds exactly one step named `label`, and one undo restores the layers, the selection and the active layer.
fn one_step_named(command: &str, label: &str) {
    let mut s = session();
    let (before, past) = (state(&s), s.active().unwrap().history.past_len());
    s.execute(command, json!({})).unwrap_or_else(|e| panic!("{command}: {e}"));
    let history = &s.active().unwrap().history;
    assert_eq!(history.past_len(), past + 1, "{command}: one step");
    assert_eq!(history.entries().last().map(|e| e.as_str()), Some(label), "{command}");
    assert_eq!(state(&s).0, before.0 + 1, "{command}: a new layer");
    assert!(s.undo(), "{command}: undo");
    assert_eq!(state(&s), before, "{command}: one undo restores the layer, the selection and the active layer");
}

#[test]
fn paste_in_place_is_named_paste_in_place() {
    one_step_named("edit.pasteSpecial.pasteInPlace", "Paste in Place");
}

#[test]
fn paste_into_is_named_paste_into() {
    one_step_named("edit.pasteSpecial.pasteInto", "Paste Into");
}

#[test]
fn paste_outside_is_named_paste_outside() {
    one_step_named("edit.pasteSpecial.pasteOutside", "Paste Outside");
}

/// Whole layers copied without a selection stay "Paste" with Paste Into and Paste Outside, also one type layer, which
/// plain Paste names "Duplicate Layer" (#29650).
#[test]
fn whole_layers_pasted_into_a_selection_stay_paste() {
    let (group, text) = (("layer.new.group", json!({"name": "Group"})), ("type.create", json!({"text": "Hi", "size": 12, "x": 5, "y": 20})));
    let commands = ["edit.pasteSpecial.pasteInto", "edit.pasteSpecial.pasteOutside"];
    for (command, (create, params)) in commands.into_iter().flat_map(|c| [(c, group.clone()), (c, text.clone())]) {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
        s.execute(create, params).unwrap();
        s.execute("edit.copy", json!({})).unwrap();
        assert!(s.clipboard.as_ref().is_some_and(|c| c.layers.is_some()), "{command}: whole layers copied");
        s.execute("select.rect", json!({"x": 20, "y": 10, "width": 8, "height": 8})).unwrap();
        let past = s.active().unwrap().history.past_len();
        s.execute(command, json!({})).unwrap_or_else(|e| panic!("{command}: {e}"));
        let history = &s.active().unwrap().history;
        assert_eq!(history.past_len(), past + 1, "{command}: one step");
        assert_eq!(history.entries().last().map(|e| e.as_str()), Some("Paste"), "{command} after {create}");
    }
}

#[test]
fn plain_paste_stays_paste() {
    one_step_named("edit.paste", "Paste");
}

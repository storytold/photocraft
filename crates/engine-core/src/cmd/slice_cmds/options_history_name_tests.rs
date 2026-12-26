//! #29410: OK in Slice Options is one history step named "Edit Slice Options", as in the reference, for a user slice
//! and for an auto slice it turns into a user slice. A `slice.set` call with at least one option field gets that name,
//! also with a rectangle; Slice Select's moves and resizes keep "Drag Slice" and "Resize Slices", and a call with only a
//! rectangle keeps today's name. One undo restores the slices.

use serde_json::{Value, json};

use crate::Session;
use photocraft_doc::SliceOrigin;

/// A 60 × 40 document with one user slice on its left half; the right half is auto slice 2.
fn session() -> (Session, Value) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 60, "height": 40})).unwrap();
    let a = s.execute("slice.new", json!({"name": "A", "rect": [0, 0, 30, 40]})).unwrap();
    (s, a["slice"].clone())
}

/// `params` adds exactly one history step named `label`, and one undo restores the slices.
fn one_step_named(s: &mut Session, params: Value, label: &str) {
    let before = s.active().unwrap().doc.slices.clone();
    let past = s.active().unwrap().history.past_len();
    s.execute("slice.set", params.clone()).unwrap_or_else(|e| panic!("{params}: {e}"));
    let history = &s.active().unwrap().history;
    assert_eq!(history.past_len(), past + 1, "{params}: one step");
    assert_eq!(history.entries().last().map(|e| e.as_str()), Some(label), "{params}");
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.slices, before, "{params}: one undo restores the slices");
}

#[test]
fn ok_on_a_user_slice_is_edit_slice_options() {
    let (mut s, a) = session();
    // What the dialog's OK sends: the type, the text fields and the background.
    let ok = json!({"slice": a, "kind": "image", "name": "Header", "url": "index.html", "target": "_blank", "alt": "Logo", "background": "none"});
    one_step_named(&mut s, ok, "Edit Slice Options");
    for field in [json!({"name": "B"}), json!({"url": "u.html"}), json!({"kind": "noImage"})] {
        let mut params = json!({"slice": a});
        params.as_object_mut().unwrap().extend(field.as_object().unwrap().clone());
        one_step_named(&mut s, params, "Edit Slice Options");
    }
}

#[test]
fn ok_on_an_auto_slice_promotes_it_in_one_edit_slice_options_step() {
    let (mut s, _) = session();
    let users = |s: &Session| s.active().unwrap().doc.slices.list.iter().filter(|sl| sl.origin == SliceOrigin::User).count();
    assert_eq!(users(&s), 1);
    one_step_named(&mut s, json!({"number": 2, "url": "u.html"}), "Edit Slice Options");
    s.execute("slice.set", json!({"number": 2, "url": "u.html"})).unwrap();
    assert_eq!(users(&s), 2, "the auto slice became a user slice");
}

#[test]
fn option_fields_with_a_rectangle_are_edit_slice_options() {
    let (mut s, a) = session();
    one_step_named(&mut s, json!({"slice": a, "rect": [5, 0, 25, 40], "name": "Moved"}), "Edit Slice Options");
}

#[test]
fn moves_resizes_and_bare_rectangles_keep_their_names() {
    let (mut s, a) = session();
    one_step_named(&mut s, json!({"slice": a, "rect": [10, 0, 30, 40]}), "Drag Slice");
    one_step_named(&mut s, json!({"slice": a, "rect": [0, 0, 20, 40]}), "Resize Slices");
    one_step_named(&mut s, json!({"slice": a, "rect": [0, 0, 30, 40]}), "Slice Options");
    one_step_named(&mut s, json!({"number": 2, "rect": [30, 0, 20, 40]}), "Slice Options");
}

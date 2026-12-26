//! Slice Select records the gesture as a single undoable edit (#26572).

use crate::Session;
use photocraft_geom::Rect;
use serde_json::json;

fn assert_one_step(s: &Session, past: usize, label: &str) {
    let history = &s.active().unwrap().history;
    assert_eq!(history.past_len(), past + 1);
    assert_eq!(history.entries().last().map(|e| e.as_str()), Some(label));
}

#[test]
fn slice_select_names_the_edit_and_one_undo_restores_all_slices() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 600, "height": 400})).unwrap();
    let a = s.execute("slice.new", json!({"name": "A", "rect": [100, 100, 150, 100]})).unwrap();
    s.execute("slice.new", json!({"name": "B", "rect": [300, 50, 150, 100]})).unwrap();
    s.execute("slice.new", json!({"name": "C", "rect": [350, 250, 150, 100]})).unwrap();
    let st = s.active().unwrap();
    let before = st.doc.slices.clone();
    let past = st.history.past_len();
    let id = a["slice"].as_u64().unwrap() as u32;
    for (rect, label, expected) in [
        ([130, 120, 150, 100], "Drag Slice", Rect::new(130, 120, 280, 220)),
        ([100, 100, 183, 100], "Resize Slices", Rect::new(100, 100, 283, 200)),
        // Moving the top handle changes both position and height.
        ([100, 120, 150, 80], "Resize Slices", Rect::new(100, 120, 250, 200)),
    ] {
        s.execute("slice.set", json!({"slice": id, "rect": rect})).unwrap();
        assert_one_step(&s, past, label);
        assert_eq!(s.active().unwrap().doc.slices.get(id).unwrap().rect, expected);
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(s.active().unwrap().doc.slices, before);
    }
    let parts = s.execute("slice.divide", json!({"slice": id, "horizontal": 2})).unwrap();
    assert_one_step(&s, past, "Divide Slices");
    assert_eq!(parts["count"], 2);
    assert_eq!(s.active().unwrap().doc.slices.get(id).unwrap().rect, Rect::new(100, 100, 250, 150));
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.slices, before);
}

#[test]
fn options_promotion_and_unchanged_geometry_keep_the_options_name() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 60, "height": 40})).unwrap();
    let a = s.execute("slice.new", json!({"rect": [0, 0, 30, 40]})).unwrap();
    let before = s.active().unwrap().doc.slices.clone();
    let past = s.active().unwrap().history.past_len();
    for (params, label) in [
        (json!({"slice": a["slice"], "kind": "image", "name": "A"}), "Edit Slice Options"),
        (json!({"slice": a["slice"], "rect": [5, 0, 30, 40], "url": "page.html"}), "Edit Slice Options"),
        (json!({"slice": a["slice"], "rect": [0, 0, 30, 40]}), "Slice Options"),
        (json!({"number": 2, "rect": [30, 0, 20, 40]}), "Slice Options"),
    ] {
        s.execute("slice.set", params).unwrap();
        assert_one_step(&s, past, label);
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(s.active().unwrap().doc.slices, before);
    }
}

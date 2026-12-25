//! #28144: Create Work Path removes the selection in its own history state; the other commands
//! that convert a type layer keep it.

use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

/// A document with an active type layer and a rectangular selection.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 200})).unwrap();
    s.execute("type.create", json!({"text": "Ab", "x": 40, "y": 120})).unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 50, "height": 50})).unwrap();
    assert!(selection(&s).is_some());
    s
}

fn selection(s: &Session) -> Option<Rect> {
    s.active().unwrap().doc.selection.as_ref().map(|m| m.content_bounds())
}

fn has_work_path(s: &Session) -> bool {
    s.active().unwrap().doc.work_path.is_some()
}

#[test]
fn create_work_path_removes_the_selection_in_one_step() {
    let mut s = session();
    let (selected, steps) = (selection(&s), s.active().unwrap().history.past_len());
    s.execute("type.createWorkPath", json!({})).unwrap();
    assert_eq!((selection(&s), has_work_path(&s)), (None, true));
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1);
    assert!(s.undo());
    assert_eq!((selection(&s), has_work_path(&s)), (selected, false), "one Undo takes both back");
    assert!(s.redo());
    assert_eq!((selection(&s), has_work_path(&s)), (None, true));
}

#[test]
fn a_refused_create_work_path_keeps_the_selection() {
    let mut s = session();
    let selected = selection(&s);
    let pixels = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    assert!(s.execute("type.createWorkPath", json!({"layer": pixels})).is_err());
    assert_eq!((selection(&s), has_work_path(&s)), (selected, false));
}

#[test]
fn convert_to_shape_and_rasterize_keep_the_selection() {
    for command in ["type.convertToShape", "type.rasterizeTypeLayer"] {
        let mut s = session();
        let selected = selection(&s);
        s.execute(command, json!({})).unwrap();
        assert_eq!(selection(&s), selected, "{command}");
    }
}

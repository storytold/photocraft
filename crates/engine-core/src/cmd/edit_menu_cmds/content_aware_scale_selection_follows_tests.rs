//! #30949: after Content-Aware Scale a rectangular selection outlines the scaled box, and one Undo
//! restores the pixels and the selection together. Without a selection there is none afterwards.

use serde_json::json;

use crate::Session;
use photocraft_geom::Rect;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
    // The Background itself scales only with a selection (#30946).
    s.execute("layer.new.layerFromBackground", json!({})).unwrap();
    s
}

fn sel_bounds(s: &Session) -> Option<Rect> {
    s.active().unwrap().doc.selection.as_ref().map(|m| m.content_bounds())
}

#[test]
fn a_rectangular_selection_follows_the_scaled_box() {
    let mut s = session();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap();
    let past = s.active().unwrap().history.past_len();
    s.execute("edit.contentAwareScale", json!({"scaleX": 50, "x": 25})).unwrap();
    assert_eq!(sel_bounds(&s), Some(Rect::new(25, 0, 75, 100)));
    assert_eq!(s.active().unwrap().history.past_len(), past + 1, "one step");
    assert!(s.undo());
    assert_eq!(sel_bounds(&s), Some(Rect::new(0, 0, 100, 100)), "Undo restores the selection with the pixels");
    assert!(s.redo());
    assert_eq!(sel_bounds(&s), Some(Rect::new(25, 0, 75, 100)));
}

#[test]
fn a_box_moved_off_the_canvas_leaves_no_selection() {
    let mut s = session();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap();
    s.execute("edit.contentAwareScale", json!({"scaleX": 50, "x": 500})).unwrap();
    assert_eq!(sel_bounds(&s), None, "no selection, not an empty one");
    assert!(s.undo());
    assert_eq!(sel_bounds(&s), Some(Rect::new(0, 0, 100, 100)));
    assert!(s.redo());
    assert_eq!(sel_bounds(&s), None);
    // The next scale takes the layer's content.
    s.execute("edit.contentAwareScale", json!({"scaleX": 50})).unwrap();
}

#[test]
fn without_a_selection_there_is_none_afterwards() {
    let mut s = session();
    s.execute("edit.contentAwareScale", json!({"scaleX": 50})).unwrap();
    assert_eq!(sel_bounds(&s), None);
}

//! #7321: `path.copyComponents` and `path.pasteComponents`.

use photocraft_doc::{LayerContent, LayerId, PathOp};
use serde_json::json;

use crate::Session;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 120, "height": 100, "background": "white"})).unwrap();
    s
}

fn square(x: i32, op: &str) -> serde_json::Value {
    json!({"closed": true, "op": op, "knots": [[x, 10], [x + 20, 10], [x + 20, 30], [x, 30]]})
}

#[test]
fn pasted_components_join_a_shape_layer_path() {
    let mut s = session();
    let id = s.execute("shape.create", json!({"kind": "rect", "rect": [10, 10, 30, 30], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap();
    let layers = s.active().unwrap().doc.layers.len();
    s.execute("path.copyComponents", json!({"name": "layer", "layer": id, "subpaths": [0]})).unwrap();
    let r = s.execute("path.pasteComponents", json!({"name": "layer", "layer": id})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.doc.layers.len(), layers, "no new layer");
    let LayerContent::Shape(sh) = &st.doc.layer(LayerId(id)).unwrap().content else { panic!("shape") };
    assert_eq!(sh.path.components().len(), 2);
    assert_eq!(sh.path.subpaths[1].knots, sh.path.subpaths[0].knots, "in place");
    assert_eq!(r["subpaths"], json!([1]));
    assert_eq!(st.history.undo_label(), Some("Paste Path"));
}

#[test]
fn a_work_path_made_by_paste_takes_no_flags_from_the_source() {
    let mut s = session();
    let path = json!({"subpaths": [square(0, "combine")], "fill_rule": "EvenOdd", "inverted": true});
    s.execute("path.set", json!({"name": "Saved", "path": path})).unwrap();
    s.execute("path.copyComponents", json!({"name": "Saved", "subpaths": [0]})).unwrap();
    s.execute("path.pasteComponents", json!({})).unwrap();
    let work = s.active().unwrap().doc.work_path.clone().expect("a Work Path is made");
    assert_eq!((work.inverted, work.fill_rule), (false, photocraft_doc::FillRule::NonZero));
}

#[test]
fn components_stay_the_copy_while_the_pixel_clipboard_is_empty() {
    let mut s = session();
    s.execute("select.all", json!({})).unwrap();
    s.execute("edit.copy", json!({})).unwrap();
    s.execute("path.set", json!({"name": "Saved", "path": {"subpaths": [square(0, "combine")]}})).unwrap();
    s.execute("path.copyComponents", json!({"name": "Saved", "subpaths": [0]})).unwrap();
    *s.clipboard = None;
    assert!(crate::path_edit_cmds::components_copied_last(&s), "no pixels are newer than them");
}

#[test]
fn pixels_copied_after_the_components_keep_them_older_once_dropped() {
    let mut s = session();
    s.execute("path.set", json!({"name": "Saved", "path": {"subpaths": [square(0, "combine")]}})).unwrap();
    s.execute("path.copyComponents", json!({"name": "Saved", "subpaths": [0]})).unwrap();
    s.execute("select.all", json!({})).unwrap();
    s.execute("edit.copy", json!({})).unwrap();
    crate::path_edit_cmds::pixels_clipboard_clearing(&mut s);
    *s.clipboard = None;
    assert!(!crate::path_edit_cmds::components_copied_last(&s), "the dropped pixels were copied after them");
    s.execute("path.copyComponents", json!({"name": "Saved", "subpaths": [0]})).unwrap();
    assert!(crate::path_edit_cmds::components_copied_last(&s), "a new component copy is the newest again");
}

#[test]
fn a_copied_component_keeps_its_operation_and_its_joined_subpaths() {
    let mut s = session();
    let path = json!({"subpaths": [square(0, "combine"), square(40, "subtract"), square(45, "join"), square(80, "combine")]});
    s.execute("path.set", json!({"name": "Saved", "path": path})).unwrap();
    s.execute("path.copyComponents", json!({"name": "Saved", "subpaths": [1]})).unwrap();
    s.execute("path.set", json!({"name": "Other", "path": {"subpaths": [square(0, "combine")]}})).unwrap();
    s.execute("path.pasteComponents", json!({"name": "Other"})).unwrap();
    let other = &s.active().unwrap().doc.paths.iter().find(|p| p.name == "Other").unwrap().path;
    assert_eq!(other.components().len(), 2, "the joined pair stays one component");
    assert_eq!((other.subpaths[1].op, other.subpaths[2].op), (PathOp::Subtract, PathOp::Join));
}

#[test]
fn the_first_component_pastes_as_combine_and_makes_a_work_path() {
    let mut s = session();
    let path = json!({"subpaths": [square(0, "join"), square(40, "subtract")]});
    s.execute("path.set", json!({"name": "Saved", "path": path})).unwrap();
    s.execute("path.copyComponents", json!({"name": "Saved", "subpaths": [0]})).unwrap();
    assert!(s.active().unwrap().doc.work_path.is_none());
    s.execute("path.pasteComponents", json!({})).unwrap();
    s.execute("path.pasteComponents", json!({})).unwrap();
    let work = s.active().unwrap().doc.work_path.clone().expect("a Work Path is made");
    assert_eq!(work.components().len(), 2, "a stored Join does not fold into the component before");
}

#[test]
fn bad_requests_change_nothing() {
    let mut s = session();
    assert!(s.execute("path.pasteComponents", json!({})).is_err(), "nothing copied");
    s.execute("path.set", json!({"name": "Saved", "path": {"subpaths": [square(0, "combine"), square(40, "combine")]}})).unwrap();
    for p in [
        json!({"name": "Saved"}),
        json!({"name": "Saved", "subpaths": []}),
        json!({"name": "Saved", "subpaths": [5]}),
        json!({"name": "Nope", "subpaths": [0]}),
    ] {
        assert!(s.execute("path.copyComponents", p.clone()).is_err(), "{p}");
        assert!(s.path_clipboard.is_none(), "{p}");
    }
    s.execute("path.copyComponents", json!({"name": "Saved", "subpaths": [1]})).unwrap();
    let steps = s.active().unwrap().history.past_len();
    assert!(s.execute("path.pasteComponents", json!({"name": "Nope"})).is_err());
    assert!(s.execute("path.pasteComponents", json!({"name": "layer", "layer": 1, "typePath": true})).is_err());
    assert_eq!(s.active().unwrap().history.past_len(), steps);
}

#[test]
fn a_pixel_copy_after_the_components_is_newer() {
    let mut s = session();
    s.execute("path.set", json!({"name": "Saved", "path": {"subpaths": [square(0, "combine")]}})).unwrap();
    s.execute("path.copyComponents", json!({"name": "Saved", "subpaths": [0]})).unwrap();
    assert!(crate::path_edit_cmds::components_copied_last(&s));
    s.execute("select.all", json!({})).unwrap();
    s.execute("edit.copy", json!({})).unwrap();
    assert!(!crate::path_edit_cmds::components_copied_last(&s));
}

#[test]
fn purge_clipboard_drops_copied_components() {
    let mut s = session();
    s.execute("path.set", json!({"name": "Saved", "path": {"subpaths": [square(0, "combine")]}})).unwrap();
    s.execute("path.copyComponents", json!({"name": "Saved", "subpaths": [0]})).unwrap();
    assert!(s.is_enabled("edit.purge.clipboard"), "copied components alone enable Purge Clipboard");
    let purged = s.execute("edit.purge.clipboard", json!({})).unwrap();
    assert!(purged["bytes"].as_u64().unwrap() > 0, "the copied components count as freed");
    assert!(s.execute("path.pasteComponents", json!({"name": "Saved"})).is_err(), "nothing left to paste");
}

/// #33233: a cut of everything takes the Work Path away, as Delete does, but never leaves a shape without a path,
/// and a refused cut keeps the older copy.
#[test]
fn cutting_every_anchor_removes_the_work_path_and_is_refused_on_a_shape() {
    let mut s = session();
    let all = json!([[0, 0], [0, 1], [0, 2], [0, 3]]);
    s.execute("path.set", json!({"path": {"subpaths": [square(5, "combine")]}})).unwrap();
    let work = s.active().unwrap().doc.work_path.clone();
    s.execute("path.cutAnchors", json!({"anchors": all})).unwrap();
    let st = s.active().unwrap();
    assert_eq!((&st.doc.work_path, st.history.undo_label()), (&None, Some("Cut Path")));
    let id = s.execute("shape.create", json!({"kind": "rect", "rect": [50, 50, 30, 30], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap();
    let steps = s.active().unwrap().history.past_len();
    assert!(s.execute("path.cutAnchors", json!({"name": "layer", "layer": id, "anchors": all})).is_err());
    assert_eq!(s.active().unwrap().history.past_len(), steps);
    s.execute("path.pasteComponents", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.work_path, work, "Paste brings back the Work Path that was cut");
}

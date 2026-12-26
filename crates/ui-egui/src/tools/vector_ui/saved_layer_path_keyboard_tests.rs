//! #23869: with a saved path called "layer" selected, Path Selection's whole-path drag, the Make Selection shortcut and
//! its Enter deselect work on that saved path, not on the active layer's own path.

use craft::draw::ui::paths::PathsEvent;

use super::path_ops::whole_path_move;
use super::paths_panel::apply;
use super::*;
use crate::direct_select::PathRef;

/// A shape layer with its own path at the left and a saved path called "layer" at the right, the saved row selected.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 100, "height": 100})).unwrap();
    app.session
        .execute("shape.create", json!({"kind": "path", "path": {"subpaths": [{"closed": true, "knots": [[5, 5], [30, 5], [30, 30]]}]}, "fill": "#ff0000"}))
        .unwrap();
    app.session
        .execute("path.set", json!({"name": "layer", "saved": true, "path": {"subpaths": [{"closed": true, "knots": [[60, 60], [90, 60], [90, 90]]}]}}))
        .unwrap();
    app.sync_views();
    apply(&mut app, PathsEvent::Select(Some(PathRef::Saved(0))));
    app
}

#[test]
fn a_whole_path_move_targets_the_saved_path() {
    let app = app();
    let (target, ..) = whole_path_move(&app, [3.0, 0.0], true).expect("a path to move");
    assert_eq!(target, PathRef::Saved(0), "the saved path moves, not the shape layer's own path");
}

#[test]
fn the_make_selection_shortcut_uses_the_saved_path() {
    let mut app = app();
    path_to_selection(&mut app, json!({})).unwrap();
    let b = app.session.active().unwrap().doc.selection.as_ref().expect("a selection").content_bounds();
    assert!(b.x0 >= 55 && b.y0 >= 55, "the saved path's area was selected");
    assert!(app.ui.selected_path.is_none(), "the loaded saved path is no longer the target, as for any saved path");
    assert!(!active_path_is_saved(&app));
}

#[test]
fn a_saved_path_called_layer_transforms_through_its_target_params() {
    let mut app = app();
    let mut params = PathRef::Saved(0).params(&app);
    params["matrix"] = json!([1, 0, 0, 1, 4, 0]);
    let st = app.session.active().unwrap();
    let (saved_before, layer) = (st.doc.paths[0].path.clone(), st.active_layer.unwrap());
    let shape_before = format!("{:?}", st.doc.layer(layer).map(|l| &l.content));
    app.session.execute("path.transform", params).expect("the transform found the saved path");
    let st = app.session.active().unwrap();
    assert_ne!(st.doc.paths[0].path, saved_before, "the saved path moved");
    assert_eq!(format!("{:?}", st.doc.layer(layer).map(|l| &l.content)), shape_before, "the shape layer's own path did not");
}

#[test]
fn a_new_pen_draft_joins_the_saved_path_called_layer() {
    let mut app = app();
    let owner = crate::vector_ui::capture_pen_owner(&app).expect("an owner");
    assert_eq!(owner.target, super::PenTarget::Path { name: "layer".into(), append: true }, "the saved path is the Pen's target, not a new Work Path");
    let layer = app.session.active().unwrap().active_layer.unwrap().0;
    apply(&mut app, PathsEvent::Select(Some(PathRef::Layer(layer))));
    let owner = crate::vector_ui::capture_pen_owner(&app).expect("an owner");
    assert_eq!(owner.target, super::PenTarget::Path { name: "work".into(), append: false }, "the layer's own path row leaves the Pen to a new Work Path");
}

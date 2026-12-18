//! #23869: with a saved path called "layer" selected in the Paths panel, the Pen canvas menu's path rows act on that
//! path and not on the active layer's own path (the name "layer" stands for both).

use craft::draw::ui::paths::PathsEvent;

use super::tests::{any_dialog, choose_open, confirm_hosted};
use super::*;
use crate::direct_select::PathRef;

/// A shape layer whose own path is at the left, and a saved path called "layer" at the right.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 100, "height": 100})).unwrap();
    app.run("shape.create", json!({"kind": "path", "path": {"subpaths": [{"closed": true, "knots": [[5, 5], [30, 5], [30, 30]]}]}, "fill": "#ff0000"})).unwrap();
    app.run("path.set", json!({"name": "layer", "saved": true, "path": {"subpaths": [{"closed": true, "knots": [[60, 60], [90, 60], [90, 90]]}]}}))
        .unwrap();
    app.ui.tool = Tool::Pen;
    app
}

fn selected_bounds(app: &PhotocraftApp) -> [i32; 4] {
    let r = app.session.active().unwrap().doc.selection.as_ref().expect("a selection was made").content_bounds();
    [r.x0, r.y0, r.x1, r.y1].map(|v| v as i32)
}

fn make_selection_from_menu(app: &mut PhotocraftApp) {
    choose_open(app, "path.toSelection");
    let ctx = app.ctx().clone();
    confirm_hosted(app, &ctx);
    assert!(!any_dialog(app));
}

#[test]
fn make_selection_uses_the_selected_saved_path_called_layer() {
    let mut app = app();
    crate::vector_ui::apply_paths_event(&mut app, PathsEvent::Select(Some(PathRef::Saved(0))));
    make_selection_from_menu(&mut app);
    let [x0, y0, ..] = selected_bounds(&app);
    assert!(x0 >= 55 && y0 >= 55, "the saved path's area was selected, not the shape layer's");
}

#[test]
fn make_selection_uses_the_layers_own_path_once_its_row_is_selected_again() {
    let mut app = app();
    crate::vector_ui::apply_paths_event(&mut app, PathsEvent::Select(Some(PathRef::Saved(0))));
    let layer = app.session.active().unwrap().active_layer.unwrap().0;
    crate::vector_ui::apply_paths_event(&mut app, PathsEvent::Select(Some(PathRef::Layer(layer))));
    make_selection_from_menu(&mut app);
    let [_, _, x1, y1] = selected_bounds(&app);
    assert!(x1 <= 35 && y1 <= 35, "the shape layer's own path was selected");
}

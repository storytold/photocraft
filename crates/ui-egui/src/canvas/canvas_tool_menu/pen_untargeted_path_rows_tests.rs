//! #27723: the Pen's canvas menu with a saved path that isn't selected. New Guides From Shape and Clipping Path… are
//! enabled, and the transform row reads Free Transform, greyed.

use serde_json::json;

use super::pen_free_transform_label_tests::transform_row;
use super::tests::{app, open_here};
use super::*;

/// A pixel layer (active) and a saved path "Path 1" that isn't selected.
fn saved_path() -> Box<PhotocraftApp> {
    let mut app = app();
    app.run("layer.new.layer", json!({"name": "Pixels"})).unwrap();
    app.run("path.set", json!({"name": "Path 1", "path": {"subpaths": [{"closed": false, "knots": [[4, 4], [20, 20]]}]}})).unwrap();
    app.ui.selected_path = None;
    app.ui.tool = Tool::Pen;
    app
}

/// Whether the Pen's menu enables New Guides From Shape and Clipping Path….
fn states(app: &mut PhotocraftApp) -> (bool, bool) {
    assert!(open_here(app, Tool::Pen, [10.0, 10.0]));
    let menu = app.ui.canvas_tool_menu.clone().unwrap();
    (entry_enabled(app, &menu, "view.newGuidesFromShape"), entry_enabled(app, &menu, "path.clippingPath.set"))
}

#[test]
fn an_unselected_saved_path_enables_guides_and_clipping_path() {
    assert_eq!(states(&mut saved_path()), (true, true));
    assert_eq!(transform_row(saved_path(), Tool::Pen), ("Free Transform", false));
}

#[test]
fn a_selected_saved_path_or_an_active_shape_layer_enables_both() {
    let mut selected = saved_path();
    selected.ui.selected_path = Some("Path 1".into());
    assert_eq!(states(&mut selected), (true, true));

    let mut shape = saved_path();
    shape.run("shape.create", json!({"kind": "rect", "rect": [2, 2, 8, 8], "fill": "#2050c0"})).unwrap();
    shape.ui.selected_path = None;
    assert_eq!(states(&mut shape), (true, true));
}

#[test]
fn without_a_saved_path_clipping_path_stays_greyed() {
    assert_eq!(states(&mut app()), (true, false));
}

#[test]
fn choosing_either_row_with_no_path_selected_says_why() {
    for command in ["path.clippingPath.set", "view.newGuidesFromShape"] {
        let mut app = saved_path();
        assert!(open_here(&mut app, Tool::Pen, [10.0, 10.0]));
        let ctx = app.ctx().clone();
        choose(&mut app, &ctx, command);
        assert!(app.ui.status_error, "{command}: {}", app.ui.status);
    }
}

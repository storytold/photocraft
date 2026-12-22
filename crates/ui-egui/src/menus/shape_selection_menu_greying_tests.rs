//! #27744: with a selection, the marquee and lasso selection menus grey Free Transform for a shape
//! layer and keep Transform Selection.

use serde_json::json;

use crate::canvas::canvas_tool_menu::count_tests::right_click;
use crate::canvas::canvas_tool_menu::entry_enabled;
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

/// Whether `command` is live in `tool`'s right-click menu at (650, 120).
fn live(app: &mut PhotocraftApp, tool: Tool, command: &str) -> bool {
    app.ui.tool = tool;
    app.sync_views();
    app.ui.canvas_tool_menu = None;
    right_click(app, 650.0, 120.0);
    let menu = app.ui.canvas_tool_menu.as_ref().expect("the secondary click opened a tool menu");
    entry_enabled(app, menu, command)
}

#[test]
fn the_selection_menu_greys_free_transform_for_a_shape_layer() {
    for tool in [Tool::RectMarquee, Tool::Lasso] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
        app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
        app.run("shape.create", json!({"kind": "rect", "rect": [550, 50, 200, 150], "fill": "#ff0000"})).unwrap();
        assert!(live(&mut app, tool, "edit.freeTransform"), "no selection");

        app.run("select.rect", json!({"x": 600, "y": 80, "width": 100, "height": 90})).unwrap();
        assert!(!live(&mut app, tool, "edit.freeTransform"), "selection");
        assert!(live(&mut app, tool, "select.transformSelection"), "selection");
    }
}

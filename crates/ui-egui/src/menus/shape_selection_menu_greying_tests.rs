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

/// A new RGB document of `depth` bits with a shape layer and a selection inside it, the Rectangular
/// Marquee active.
fn app_with_selection(depth: u32) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "depth": depth})).unwrap();
    app.run("shape.create", json!({"kind": "rect", "rect": [550, 50, 200, 150], "fill": "#ff0000"})).unwrap();
    app.run("select.rect", json!({"x": 600, "y": 80, "width": 100, "height": 90})).unwrap();
    app
}

/// Not measured, so unchanged: a shape layer inside a hidden or locked group, and a shape layer in
/// a document of another bit depth.
#[test]
fn a_shape_layer_in_a_hidden_or_locked_group_or_a_16_bit_document_keeps_free_transform() {
    let mut app = app_with_selection(8);
    let shape = app.session.active().and_then(|st| st.active_layer).expect("the shape layer is active");
    app.run("layer.new.groupFromLayers", json!({"name": "G"})).unwrap();
    let group = app.session.active().and_then(|st| st.active_layer).expect("the group is active");
    app.run("layer.select", json!({"layer": shape.0})).unwrap();
    assert!(!live(&mut app, Tool::RectMarquee, "edit.freeTransform"), "a shape in a shown, unlocked group");

    app.run("layer.hideLayers", json!({"layer": group.0})).unwrap();
    assert!(live(&mut app, Tool::RectMarquee, "edit.freeTransform"), "a shape in a hidden group");
    app.run("layer.showLayers", json!({"layer": group.0})).unwrap();
    assert!(!live(&mut app, Tool::RectMarquee, "edit.freeTransform"), "shown again");

    app.run("layer.select", json!({"layer": group.0})).unwrap();
    app.run("layer.lockLayers", json!({"all": true})).unwrap();
    app.run("layer.select", json!({"layer": shape.0})).unwrap();
    assert!(live(&mut app, Tool::RectMarquee, "edit.freeTransform"), "a shape in a locked group");

    let mut app = app_with_selection(16);
    assert!(live(&mut app, Tool::RectMarquee, "edit.freeTransform"), "a 16 bit document");
}

/// Not measured, so unchanged: the other marquee and lasso tools keep Free Transform for a shape layer.
#[test]
fn the_other_marquee_and_lasso_tools_keep_free_transform_for_a_shape_layer() {
    for tool in [Tool::EllipseMarquee, Tool::SingleRowMarquee, Tool::SingleColumnMarquee, Tool::PolygonLasso, Tool::MagneticLasso] {
        let mut app = app_with_selection(8);
        assert!(live(&mut app, tool, "edit.freeTransform"), "{tool:?}");
    }
}

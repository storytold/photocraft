//! #12837: with the Freeform Pen a right-click on the canvas opens the Pen's path menu, headed on an
//! anchor or a segment by the same point entry the anchor tools get.

use craft::draw::ui::VectorMode;
use serde_json::json;

use super::delete_anchor_menu_tests::{add_on_the_edge, delete_the_corner, right_clicked};
use super::pen_free_transform_label_tests::transform_row;
use super::tests::{app, harness, open_here, pen_clicks, right_click, screen_of};
use super::{PEN_MENU, available, point_label, row_label, rows};
use crate::PhotocraftApp;
use crate::state::Tool;

#[test]
fn empty_canvas_opens_the_pens_path_menu() {
    let h = right_clicked(Tool::FreeformPen, [600.0, 100.0]);
    let menu = h.state().ui.canvas_tool_menu.as_ref().expect("a menu");
    assert_eq!((menu.tool, rows(menu)), (Tool::FreeformPen, PEN_MENU));
    assert!(menu.point.is_none(), "no point entry on empty canvas");
}

#[test]
fn an_anchor_heads_it_with_delete_anchor_point() {
    delete_the_corner(Tool::FreeformPen);
}

#[test]
fn a_segment_heads_it_with_add_anchor_point() {
    add_on_the_edge(Tool::FreeformPen);
}

/// #33952: in Shape mode the menu opens as well, on empty canvas and on the shape's outline, with the Pen's rows for
/// a shape layer. Path mode keeps its own.
#[test]
fn shape_mode_opens_the_menu_of_the_shape_layer() {
    const LIVE: [&str; 7] =
        ["Define Custom Shape…", "Make Selection…", "New Guides From Shape", "Free Transform Path", "Copy Fill", "Copy Complete Stroke", "Isolate Layers"];
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.run("shape.create", json!({"kind": "rect", "rect": [450, 100, 200, 150], "fill": "#3070c0"})).unwrap();
    app.ui.tool = Tool::FreeformPen;
    app.ui.tool_options.vector_mode = VectorMode::Shape;
    let mut h = harness(app);
    for (at, point) in [([300.0, 500.0], None), ([550.0, 100.0], Some("Add Anchor Point"))] {
        let p = screen_of(h.state(), at);
        right_click(&mut h, p, egui::Modifiers::NONE);
        let menu = h.state().ui.canvas_tool_menu.clone().expect("a menu");
        assert_eq!(menu.point.as_ref().map(|(command, ..)| point_label(command)).as_deref(), point, "{at:?}");
        let live: Vec<&str> = rows(&menu).iter().flatten().filter(|(_, id)| available(h.state(), &menu, id)).map(|(label, _)| *label).collect();
        assert_eq!(live, LIVE, "{at:?}");
        assert_eq!(row_label(h.state(), &menu, "Delete Path", "path.delete"), "Delete Vector Mask");
        h.state_mut().ui.canvas_tool_menu = None;
        h.run_steps(2);
    }
    let app = h.state_mut();
    app.ui.tool_options.vector_mode = VectorMode::Path;
    assert!(open_here(app, Tool::FreeformPen, [300.0, 500.0]));
    let menu = app.ui.canvas_tool_menu.clone().expect("a menu");
    assert_eq!(row_label(app, &menu, "Delete Path", "path.delete"), "Delete Path", "Path mode is unchanged");
}

#[test]
fn the_transform_row_is_named_after_what_it_acts_on() {
    assert_eq!(transform_row(app(), Tool::FreeformPen), ("Free Transform", false));
    let mut drawing = app();
    pen_clicks(&mut drawing, &[(2.0, 2.0), (20.0, 2.0), (20.0, 20.0)]);
    assert_eq!(transform_row(drawing, Tool::FreeformPen), ("Free Transform Points", true));
}

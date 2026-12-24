//! #28544: the Move tool's layer selection box reaches one pixel past the pointer on each side.

use serde_json::json;

use super::LayerBox;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

/// A layer with a square at 100,100 to 130,130, not selected, and the Move tool with Auto-Select.
fn app() -> (Box<PhotocraftApp>, photocraft_doc::LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 200, "height": 200, "background": "transparent"})).unwrap();
    app.sync_views();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 30, "height": 30})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    let layer = app.session.active().unwrap().active_layer.unwrap();
    app.run("select.deselectLayers", json!({})).unwrap();
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_auto_select = true;
    (app, layer)
}

/// Drags a box and returns whether it selected the layer.
fn selects(from: [f64; 2], to: [f64; 2]) -> bool {
    let (mut app, layer) = app();
    let none = egui::Modifiers::NONE;
    tool_event(&mut app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, none);
    tool_event(&mut app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, none);
    tool_event(&mut app, ToolEvent::Up { x: to[0], y: to[1] }, none);
    app.session.active().unwrap().selected_layers() == [layer]
}

#[test]
fn a_box_takes_the_layer_one_pixel_past_the_pointer() {
    assert!(selects([60.0, 60.0], [100.0, 100.0]));
    assert!(!selects([60.0, 60.0], [99.0, 99.0]));
    // The same from the other side, dragged up and left.
    assert!(selects([170.0, 170.0], [130.0, 130.0]));
    assert!(!selects([170.0, 170.0], [131.0, 131.0]));
    // A direct call takes just its own rectangle.
    let (mut app, _) = app();
    let hits = app.run("layer.selectInRect", json!({"x": 60, "y": 60, "width": 40, "height": 40})).unwrap();
    assert_eq!(hits["layers"], json!([]));
}

#[test]
fn the_size_shown_is_the_travel_and_two_pixels() {
    let size = |start: [f64; 2], end: [f64; 2]| {
        let r = LayerBox { start, end, add: false, move_auto_select: true, clear_on_empty: false }.reach();
        (r.width(), r.height())
    };
    assert_eq!(size([10.0, 10.0], [100.0, 100.0]), (92.0, 92.0));
    assert_eq!(size([700.0, 200.0], [120.0, 70.0]), (582.0, 132.0), "in any direction");
    assert_eq!(size([10.0, 10.0], [100.0, 10.0]), (90.0, 0.0), "one axis was not measured");
}

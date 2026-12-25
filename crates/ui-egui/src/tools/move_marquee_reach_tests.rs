//! #28544: the Move tool's layer selection box reaches one pixel past the pointer on each side.

use serde_json::json;

use crate::canvas::{ToolEvent, tool_event, tool_event_response};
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

/// Drags a box at `zoom` and returns whether it selected the layer.
fn selects_at(zoom: f32, from: [f64; 2], to: [f64; 2]) -> bool {
    let (mut app, layer) = app();
    app.ui.views[0].zoom = zoom;
    app.ui.views[0].clear_pending();
    let none = egui::Modifiers::NONE;
    tool_event(&mut app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, none);
    tool_event(&mut app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, none);
    tool_event(&mut app, ToolEvent::Up { x: to[0], y: to[1] }, none);
    app.session.active().unwrap().selected_layers() == [layer]
}

fn selects(from: [f64; 2], to: [f64; 2]) -> bool {
    selects_at(1.0, from, to)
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

/// Only 100 % and 200 % were measured.
#[test]
fn other_zooms_keep_their_box() {
    for (zoom, reaches) in [(1.0, true), (2.0, true), (0.5, false), (3.0, false)] {
        assert_eq!(selects_at(zoom, [60.0, 60.0], [100.0, 100.0]), reaches, "at {zoom}");
        assert!(selects_at(zoom, [60.0, 60.0], [101.0, 101.0]), "at {zoom}");
    }
}

/// The W and H beside the pointer of a box dragged at `zoom`.
fn size_at(zoom: f32, from: [f64; 2], to: [f64; 2]) -> [f64; 2] {
    let (mut app, _) = app();
    app.ui.views[0].zoom = zoom;
    app.ui.views[0].clear_pending();
    let none = egui::Modifiers::NONE;
    tool_event(&mut app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, none);
    let shown = tool_event_response(&mut app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, none).readout.expect("the box shows its size");
    [0, 1].map(|i| shown.rows[i].1.trim_end_matches("px").trim().parse().expect("a pixel value"))
}

#[test]
fn the_size_shown_is_the_travel_and_two_pixels() {
    assert_eq!(size_at(1.0, [10.0, 10.0], [100.0, 100.0]), [92.0, 92.0]);
    assert_eq!(size_at(2.0, [10.0, 10.0], [55.0, 55.0]), [47.0, 47.0]);
    assert_eq!(size_at(1.0, [190.0, 90.0], [50.0, 20.0]), [142.0, 72.0], "in any direction");
    assert_eq!(size_at(0.5, [10.0, 10.0], [100.0, 100.0]), [90.0, 90.0], "not measured");
    assert_eq!(size_at(1.0, [10.0, 10.0], [100.0, 10.0]), [90.0, 0.0], "one axis was not measured");
}

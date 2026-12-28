//! #28968: a layer the Move tool drags to the end of a row of equally spaced layers marks every equal gap of the row,
//! not only the two nearest.

use serde_json::json;

use crate::canvas::{ToolEvent, tool_event, tool_event_response};
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

#[test]
fn every_gap_of_a_row_of_four_is_marked() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 1000, "height": 800})).unwrap();
    app.sync_views();
    for (name, x, y) in [("A", 50, 100), ("C", 200, 120), ("E", 350, 100), ("B", 600, 400)] {
        app.run("layer.new.layer", json!({"name": name})).unwrap();
        app.run("select.rect", json!({"x": x, "y": y, "width": 100, "height": 100})).unwrap();
        app.run("edit.fill", json!({"color": "#3366ff"})).unwrap();
    }
    app.run("select.deselect", json!({})).unwrap();
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_auto_select = false;
    app.ui.extras.snap = true;
    app.ui.view.show.smart_guides = true;

    // B from (600, 400) to (500, 120): 50 px after E, level with C.
    let none = egui::Modifiers::NONE;
    tool_event(&mut app, ToolEvent::Down { x: 650.0, y: 450.0, pressure: 1.0 }, none);
    tool_event(&mut app, ToolEvent::Move { x: 600.0, y: 310.0, pressure: 1.0 }, none);
    let measures = tool_event_response(&mut app, ToolEvent::Move { x: 550.0, y: 170.0, pressure: 1.0 }, none).measures;
    tool_event(&mut app, ToolEvent::Up { x: 550.0, y: 170.0 }, none);

    let spans: Vec<_> = measures.iter().map(|m| (m.a.x, m.b.x)).collect();
    assert_eq!(spans, [(150.0, 200.0), (300.0, 350.0), (450.0, 500.0)], "A to C, C to E, E to B: {measures:?}");
    assert!(measures.iter().all(|m| m.gap && m.label.as_deref() == Some("50 px")), "{measures:?}");
}

//! #28548: while the Move tool drags a layer selection box, the Info panel's W and H are the box's.

use serde_json::json;

use super::readings;
use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event, tool_event_response};
use crate::panels::region_versions;
use crate::state::Tool;

/// The panel's W and H as text.
fn panel(app: &mut PhotocraftApp) -> Option<[String; 2]> {
    readings(app, &[]).extent.map(|wh| wh.map(|label| label.as_str().to_owned()))
}

/// Drags to `to` and returns the W and H beside the pointer, without their unit.
fn at_pointer(app: &mut PhotocraftApp, to: [f64; 2]) -> [String; 2] {
    let rows = tool_event_response(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, egui::Modifiers::NONE).readout.expect("a readout").rows;
    let [w, h] = rows.as_slice() else { panic!("two rows, W and H") };
    [w, h].map(|(_, value)| value.split_whitespace().next().unwrap_or_default().to_owned())
}

#[test]
fn a_layer_box_drag_shows_the_size_at_the_pointer_until_the_release() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300, "background": "transparent"})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_auto_select = true;
    app.run("prefs.set", json!({"path": "unitsAndRulers.rulers", "value": "pixels"})).unwrap();
    assert_eq!(panel(&mut app), None, "no size before the drag");
    tool_event(&mut app, ToolEvent::Down { x: 200.0, y: 200.0, pressure: 1.0 }, egui::Modifiers::NONE);
    // Up and to the left: the size is not negative.
    let shown = at_pointer(&mut app, [56.0, 92.0]);
    assert_eq!(panel(&mut app), Some(shown));
    let drag = (app.hover_doc, region_versions::panel(&app, "info"));
    tool_event(&mut app, ToolEvent::Up { x: 56.0, y: 92.0 }, egui::Modifiers::NONE);
    assert_eq!(panel(&mut app), None, "no size after the release");
    assert_eq!(app.hover_doc, drag.0);
    assert_ne!(region_versions::panel(&app, "info"), drag.1, "the memoized panel runs again with the pointer at rest");
}

//! The Move tool's drag readout is in the ruler unit (#28921): percent is of the canvas along each axis.

use serde_json::json;

use crate::canvas::{ToolEvent, tool_event_response};
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

/// The readout values of a drag 375 px left and 140 px down on a 1000 x 800 px, 72 ppi canvas with the rulers in `unit`.
fn drag_readout(unit: &str, pixels: bool) -> Vec<String> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 1000, "height": 800, "resolution": 72})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 600, "y": 400, "width": 150, "height": 120})).unwrap();
    app.run("edit.fill", json!({"color": "#aaaaaa"})).unwrap();
    if !pixels {
        app.run("select.deselect", json!({})).unwrap();
    }
    app.run("prefs.set", json!({"path": "unitsAndRulers.rulers", "value": unit})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Move;
    app.ui.extras.snap = false;
    let none = egui::Modifiers::NONE;
    let _ = tool_event_response(&mut app, ToolEvent::Down { x: 675.0, y: 460.0, pressure: 1.0 }, none);
    let moved = tool_event_response(&mut app, ToolEvent::Move { x: 300.0, y: 600.0, pressure: 1.0 }, none);
    moved.readout.expect("a drag has a readout").rows.into_iter().map(|(_, value)| value).collect()
}

#[test]
fn a_move_drag_reads_in_the_ruler_unit() {
    for pixels in [false, true] {
        assert_eq!(drag_readout("cm", pixels), ["13.23 cm", "4.94 cm"], "selected pixels: {pixels}");
        assert_eq!(drag_readout("percent", pixels), ["37.5%", "17.5%"], "selected pixels: {pixels}");
        assert_eq!(drag_readout("pixels", pixels), ["375 px", "140 px"], "selected pixels: {pixels}");
    }
}

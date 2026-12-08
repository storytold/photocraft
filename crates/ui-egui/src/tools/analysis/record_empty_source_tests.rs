//! #16543: Image › Analysis › Record Measurements is greyed while the active Ruler tool has no line or the active
//! Count tool has no stored marker, and works again once there is something to record.

use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

const RECORD: &str = "image.analysis.recordMeasurements";

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 160, "height": 120})).unwrap();
    app
}

#[test]
fn the_count_tool_without_markers_greys_record_measurements_until_one_is_placed() {
    let mut app = app();
    app.ui.tool = Tool::Count;
    assert!(!crate::menus::is_enabled(&app, RECORD));
    app.run("count.add", json!({"x": 39, "y": 35})).unwrap();
    assert!(crate::menus::is_enabled(&app, RECORD));
}

#[test]
fn the_ruler_tool_without_a_line_greys_record_measurements_and_a_selection_tool_still_records_a_selection() {
    let mut app = app();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 16, "height": 16})).unwrap();
    app.ui.tool = Tool::Ruler;
    assert!(!crate::menus::is_enabled(&app, RECORD));
    app.run("image.analysis.rulerTool", json!({"start": [10, 50], "end": [60, 50]})).unwrap();
    assert!(crate::menus::is_enabled(&app, RECORD));
    app.run("image.analysis.rulerTool", json!({"clear": true})).unwrap();
    app.ui.tool = Tool::RectMarquee;
    assert!(crate::menus::is_enabled(&app, RECORD), "the surviving selection can be measured");
}

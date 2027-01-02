//! #30790: Record Measurements has one enabled rule for the menu and the panel button. The Ruler and Count tools need
//! their own data; every other tool needs a selection, whatever ruler line or Count markers the document retains.

use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

const RECORD: &str = "image.analysis.recordMeasurements";

fn app_with_retained_data() -> (Box<PhotocraftApp>, egui::Context) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 160, "height": 120})).unwrap();
    app.run("image.analysis.rulerTool", json!({"start": [10, 50], "end": [60, 50]})).unwrap();
    for x in [20, 40, 60] {
        app.run("count.add", json!({"x": x, "y": 30})).unwrap();
    }
    let ctx = app.ctx().clone();
    (app, ctx)
}

fn rows(app: &mut PhotocraftApp) -> usize {
    app.run("measurementLog.list", json!({})).unwrap()["rows"].as_array().map_or(0, Vec::len)
}

#[test]
fn tools_without_a_selection_are_greyed_and_ignore_retained_data() {
    for tool in [Tool::Move, Tool::Brush, Tool::Lasso] {
        let (mut app, ctx) = app_with_retained_data();
        app.ui.tool = tool;
        assert!(!crate::menus::is_enabled(&app, RECORD), "{tool:?}");
        assert!(crate::menus::invoke(&mut app, &ctx, RECORD, json!({})).is_err(), "{tool:?}");
        assert_eq!(rows(&mut app), 0, "{tool:?} recorded retained data");
    }
}

#[test]
fn a_tool_with_a_selection_records_the_selection() {
    let (mut app, ctx) = app_with_retained_data();
    app.ui.tool = Tool::Move;
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 16, "height": 16})).unwrap();
    assert!(crate::menus::is_enabled(&app, RECORD));
    crate::menus::invoke(&mut app, &ctx, RECORD, json!({})).unwrap();
    let log = app.run("measurementLog.list", json!({})).unwrap();
    assert_eq!(log["rows"].as_array().map(Vec::len), Some(1));
    assert_eq!(log["rows"][0]["values"]["source"], json!("Selection"), "{log}");
}

#[test]
fn ruler_and_count_tools_follow_their_own_data_not_the_selection() {
    let (mut app, _) = app_with_retained_data();
    app.ui.tool = Tool::Ruler;
    assert!(crate::menus::is_enabled(&app, RECORD));
    app.ui.tool = Tool::Count;
    assert!(crate::menus::is_enabled(&app, RECORD));

    let mut empty = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    empty.run("file.new", json!({"width": 160, "height": 120})).unwrap();
    empty.run("select.rect", json!({"x": 10, "y": 10, "width": 16, "height": 16})).unwrap();
    for tool in [Tool::Ruler, Tool::Count] {
        empty.ui.tool = tool;
        assert!(!crate::menus::is_enabled(&empty, RECORD), "{tool:?} with a selection but no data");
    }
}

#[test]
fn the_engine_command_keeps_the_auto_source() {
    let (mut app, _) = app_with_retained_data();
    app.run(RECORD, json!({"source": "auto"})).unwrap();
    assert_eq!(rows(&mut app), 1);
}

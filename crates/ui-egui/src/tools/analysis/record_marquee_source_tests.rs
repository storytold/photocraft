//! #16542: with the Rectangular Marquee active, Record Measurements measures the selection only. Without a selection it
//! is greyed and refuses, whatever ruler line or Count markers the document retains from earlier tools.

use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

const RECORD: &str = "image.analysis.recordMeasurements";

fn app_with_retained_ruler_and_markers() -> (Box<PhotocraftApp>, egui::Context) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 160, "height": 120})).unwrap();
    app.run("image.analysis.rulerTool", json!({"start": [10, 50], "end": [60, 50]})).unwrap();
    for x in [20, 40, 60] {
        app.run("count.add", json!({"x": x, "y": 30})).unwrap();
    }
    app.ui.tool = Tool::RectMarquee;
    let ctx = app.ctx().clone();
    (app, ctx)
}

fn rows(app: &mut PhotocraftApp) -> usize {
    app.run("measurementLog.list", json!({})).unwrap()["rows"].as_array().map_or(0, Vec::len)
}

#[test]
fn the_marquee_without_a_selection_greys_record_measurements_and_ignores_retained_data() {
    let (mut app, ctx) = app_with_retained_ruler_and_markers();
    assert!(!crate::menus::is_enabled(&app, RECORD));
    assert!(crate::menus::invoke(&mut app, &ctx, RECORD, json!({})).is_err());
    assert_eq!(rows(&mut app), 0, "the retained ruler line and markers were not recorded");
}

#[test]
fn the_marquee_with_a_selection_records_the_selection() {
    let (mut app, ctx) = app_with_retained_ruler_and_markers();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 16, "height": 16})).unwrap();
    assert!(crate::menus::is_enabled(&app, RECORD));
    crate::menus::invoke(&mut app, &ctx, RECORD, json!({})).unwrap();
    let log = app.run("measurementLog.list", json!({})).unwrap();
    assert_eq!(log["rows"].as_array().map(Vec::len), Some(1));
    assert_eq!(log["rows"][0]["values"]["source"], json!("Selection"), "{log}");
}

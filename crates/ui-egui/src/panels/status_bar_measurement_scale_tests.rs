//! #27858: the status bar's Measurement Scale item shows the active document's scale, not a dash.

use craft::ui::runtime::env::Env;
use serde_json::json;

use super::status_values;
use crate::{PhotocraftApp, Services};

/// `text` with `.` replaced by the locale's decimal mark.
fn localized(app: &PhotocraftApp, text: &str) -> String {
    text.replace('.', &Env::of_root(app.ctx()).format().separators().0.to_string())
}

fn shown(app: &PhotocraftApp) -> Option<String> {
    status_values(app).measurement_scale
}

#[test]
fn the_measurement_scale_item_follows_the_document_s_scale() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    assert_eq!(shown(&app), None, "no document, no value");

    app.run("file.new", json!({"width": 32, "height": 24})).unwrap();
    let default = Some(localized(&app, "1 pixel(s) = 1.0000 pixels"));
    assert_eq!(shown(&app), default);

    app.run("image.analysis.setMeasurementScale", json!({"pixelLength": 100, "logicalLength": 2.5, "units": "cm"})).unwrap();
    let custom = Some(localized(&app, "Custom (100 pixel(s) = 2.5000 cm)"));
    assert_eq!(shown(&app), custom);

    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(shown(&app), default, "undo");
    app.run("edit.redo", json!({})).unwrap();
    assert_eq!(shown(&app), custom, "redo");

    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    assert_eq!(shown(&app), default, "the other document");
}

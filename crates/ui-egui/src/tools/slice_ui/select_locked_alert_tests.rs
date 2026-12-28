//! Slice Select with View › Lock Slices on (#26589): a click opens the locked alert (OK only), keeps the selected
//! slice and every slice as they were, opens the alert again on the next click, and shows the alert to the control
//! channel, which can close it.
//!
//! The document is our own: 200 x 160 with one user slice at (20, 20)-(80, 70); the auto slices fill the rest.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::control::{ControlRequest, Reply, handle};
use crate::state::Tool;

/// The document with its user slice selected under Slice Select, slices locked.
fn app() -> (Box<PhotocraftApp>, usize) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 160})).unwrap();
    let made = app.run("slice.new", json!({"rect": [20, 20, 60, 50]})).unwrap();
    let number = made.get("number").and_then(Value::as_u64).map(|n| n as usize).expect("slice.new names the new slice");
    app.ui.slices.selected = Some(number);
    app.run("view.lockSlices", json!({"on": true})).unwrap();
    app.ui.tool = Tool::SliceSelect;
    app.sync_views();
    (app, number)
}

/// The messages of the open alerts.
fn alerts(app: &PhotocraftApp) -> Vec<String> {
    app.framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_string)).collect()
}

/// A click at the document point `(x, y)`.
fn click(app: &mut PhotocraftApp, x: f64, y: f64) {
    tool_event(app, ToolEvent::Down { x, y, pressure: 1.0 }, egui::Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x, y }, egui::Modifiers::NONE);
}

fn call(app: &mut PhotocraftApp, method: &str, params: Value) -> Value {
    let ctx = app.ctx().clone();
    let (request, _rx) = ControlRequest::new(method, params);
    match handle(app, &ctx, &request) {
        Reply::Done(value) => value,
        _ => panic!("{method}: expected an immediate reply"),
    }
}

#[test]
fn a_locked_click_opens_the_alert_and_keeps_the_selection_and_the_slices() {
    // On the selected user slice and on an auto slice.
    for (x, y) in [(50.0, 45.0), (150.0, 120.0)] {
        let (mut app, number) = app();
        let doc = Arc::clone(&app.session.active().unwrap().doc);
        click(&mut app, x, y);
        let shown = alerts(&app);
        assert_eq!(shown.len(), 1, "a locked click at ({x}, {y}) opens one alert: {shown:?}");
        let message = shown[0].to_lowercase();
        assert!(message.contains("locked") && message.contains("lock slices"), "the alert says the slices are locked and how to unlock them: {shown:?}");
        assert_eq!(app.ui.slices.selected, Some(number), "the click at ({x}, {y}) keeps the selected slice");
        assert!(Arc::ptr_eq(&app.session.active().unwrap().doc, &doc), "the click at ({x}, {y}) changes no slice");
    }
}

#[test]
fn ok_changes_nothing_and_the_next_click_opens_the_alert_again() {
    let (mut app, number) = app();
    let doc = Arc::clone(&app.session.active().unwrap().doc);
    click(&mut app, 50.0, 45.0);
    let inspect = call(&mut app, "ui.inspect", json!({}));
    let dialog = inspect["result"]["dialogs"].as_array().and_then(|dialogs| dialogs.last()).cloned().unwrap_or(Value::Null);
    assert_eq!(dialog["fields"]["message"].as_str(), alerts(&app).first().map(String::as_str), "the control channel lists the alert: {inspect}");
    assert_eq!(call(&mut app, "ui.dialog.confirm", json!({"dialog": dialog["id"]}))["ok"], true, "OK through the control channel");
    assert!(alerts(&app).is_empty(), "OK closes the alert");
    assert_eq!(app.ui.slices.selected, Some(number), "after OK the slice is still selected");
    assert!(Arc::ptr_eq(&app.session.active().unwrap().doc, &doc), "after OK no slice changed");
    click(&mut app, 150.0, 120.0);
    assert_eq!(alerts(&app).len(), 1, "the next locked click opens the alert again");
    assert_eq!(app.ui.slices.selected, Some(number), "and keeps the selection again");
}

#[test]
fn an_unlocked_click_opens_no_alert() {
    let (mut app, _) = app();
    app.run("view.lockSlices", json!({"on": false})).unwrap();
    click(&mut app, 150.0, 120.0);
    assert!(alerts(&app).is_empty(), "no alert without the lock: {:?}", alerts(&app));
}

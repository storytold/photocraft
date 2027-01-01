//! New Layer Based Slice explains the lock without changing the document (#30831).

use std::sync::Arc;

use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::control::{ControlRequest, Reply};

const NEW: &str = "layer.newLayerBasedSlice";

fn call(app: &mut PhotocraftApp, method: &str, params: Value) -> Value {
    let ctx = app.ctx().clone();
    let (request, _rx) = ControlRequest::new(method, params);
    match crate::control::handle(app, &ctx, &request) {
        Reply::Done(reply) => reply,
        _ => panic!("expected an immediate reply to {method}"),
    }
}

#[test]
fn locked_slice_creation_stays_available_and_refuses_before_dropping_a_selection() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
    app.sync_views();
    app.run("slice.new", json!({"rect": [0, 0, 10, 10]})).unwrap();
    assert!(crate::menus::is_enabled(&app, "view.clearSlices"));
    app.run("view.lockSlices", json!({"on": true})).unwrap();
    assert!(!crate::menus::is_enabled(&app, NEW), "Background stays ineligible");
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"contents": "black"})).unwrap();
    app.run("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    app.run("select.float", json!({"dx": 2})).unwrap();
    let state = app.session.active().unwrap();
    let doc = Arc::clone(&state.doc);
    let steps = state.history.entries().len();
    assert!(crate::menus::is_enabled(&app, NEW));
    assert!(!crate::menus::is_enabled(&app, "view.clearSlices"));
    for method in ["engine.execute", "ui.menu.invoke"] {
        let reply = call(&mut app, method, json!({"id": NEW, "params": {}}));
        assert_eq!(reply["ok"], false, "{reply}");
        assert!(reply["error"].as_str().unwrap().contains("locked"), "{reply}");
        let state = app.session.active().unwrap();
        assert!(Arc::ptr_eq(&state.doc, &doc));
        assert_eq!(state.history.entries().len(), steps);
        assert!(photocraft_engine::float_cmds::floating(state).is_some());
    }
    let inspect = call(&mut app, "ui.inspect", json!({}));
    let dialogs = inspect["result"]["dialogs"].as_array().unwrap();
    assert_eq!(dialogs.len(), 1);
    let message = dialogs[0]["fields"]["message"].as_str().unwrap();
    assert!(message.contains("locked") && message.contains("Lock Slices"), "{message}");
    assert_eq!(call(&mut app, "ui.dialog.confirm", json!({"dialog": dialogs[0]["id"]}))["ok"], true);
    app.run("view.lockSlices", json!({"on": false})).unwrap();
    assert_eq!(call(&mut app, "ui.menu.invoke", json!({"id": NEW}))["ok"], true);
}

#[test]
fn desktop_command_list_reports_the_slice_lock() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
    let listed_slice = |app: &mut PhotocraftApp| {
        let reply = call(app, "engine.commands", json!({"filter": NEW}));
        reply["result"].as_array().unwrap().iter().find(|row| row["id"] == NEW).unwrap().clone()
    };
    app.run("view.lockSlices", json!({"on": true})).unwrap();
    let row = listed_slice(&mut app);
    assert_eq!(row["enabled"], false, "{row}");
    assert!(row["disabledReason"].as_str().unwrap().contains("Background"), "{row}");

    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"contents": "black"})).unwrap();
    assert!(crate::menus::is_enabled(&app, NEW));
    let row = listed_slice(&mut app);
    assert_eq!(row["enabled"], false, "{row}");
    assert_eq!(row["disabledReason"], photocraft_engine::slice_cmds::SLICES_LOCKED, "{row}");

    app.run("view.lockSlices", json!({"on": false})).unwrap();
    let row = listed_slice(&mut app);
    assert_eq!(row["enabled"], true, "{row}");
    assert_eq!(row["disabledReason"], Value::Null, "{row}");
}

//! #29391: Plugins › Development's recording of every event: menu commands, history changes, alerts and the replayable
//! commands, in the order they happen.

use std::path::Path;
use std::sync::Arc;

use craft::host::{Picked, ScriptedFiles};
use photocraft_engine::development_record_cmds::{RECORD_EVENTS, STOP};
use serde_json::{Value, json};

use super::{PhotocraftApp, development, menu_rows};
use crate::shortcut_dispatch::dispatch;

fn app(files: ScriptedFiles) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services { files: Some(Arc::new(files)), ..Default::default() });
    app.background_jobs = false;
    app.session.edit_prefs(|p| p.plug_ins.enable_developer_mode = true);
    app
}

/// Picks the menu entry `id`, which asks for the file `path`.
fn record(app: &mut PhotocraftApp, id: &str) {
    let ctx = app.ctx().clone();
    dispatch(app, &ctx, id);
    app.poll_file_dialog();
}

fn events(path: &Path) -> Vec<Value> {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).expect("a JSON array")
}

/// Layer Via Copy, Undo, a command that fails with an alert, an automation client's command, and the stop.
#[test]
fn a_recording_of_the_events_has_commands_history_and_alerts_in_order() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Action.json");
    let mut app = app(ScriptedFiles::answering([Picked::Paths(vec![path.clone()])]));
    let ctx = app.ctx().clone();
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    record(&mut app, RECORD_EVENTS);

    dispatch(&mut app, &ctx, "layer.new.layerViaCopy");
    dispatch(&mut app, &ctx, "edit.undo");
    // The new layer is empty: an alert says there is nothing to define.
    dispatch(&mut app, &ctx, "edit.defineBrushPreset");
    let alert = crate::dialogs::alerts::alerts(&app)[0];
    assert!(app.framework.dialogs.cancel_by_id(&ctx, alert));
    development::frame_ends(&mut app);
    let (client, _reply) = crate::control::ControlRequest::new("ui.menu.invoke", json!({"id": "layer.new.layerViaCopy"}));
    crate::control::handle(&mut app, &ctx, &client);
    dispatch(&mut app, &ctx, STOP);

    let events = events(&path);
    let kinds: Vec<_> = events.iter().map(|e| (e["event"].as_str().unwrap_or("replayable"), e["state"].as_str().or(e["command"].as_str()).unwrap())).collect();
    assert_eq!(
        kinds,
        [
            ("command", "layer.new.layerViaCopy"),
            ("history", "layer.new.layerViaCopy"),
            ("replayable", "layer.new.layerViaCopy"),
            ("command", "edit.undo"),
            ("history", "edit.undo"),
            ("command", "edit.defineBrushPreset"),
            ("alert", "open"),
            ("alert", "close"),
            ("command", STOP),
        ],
        "{events:?}"
    );
    let document = app.session.active().unwrap().doc.id.0;
    let (copied, undone) = (&events[1], &events[4]);
    assert_eq!((&copied["name"], &copied["document"]), (&json!("Layer Via Copy"), &json!(document)));
    // Undo names the state it goes back to, one before the copy's.
    assert_eq!(undone["name"], "New Layer");
    assert_eq!(undone["index"].as_u64().unwrap() + 1, copied["index"].as_u64().unwrap());
    assert_ne!(undone["id"], copied["id"]);
    assert_eq!(events[6]["message"], photocraft_engine::brush_cmds::EMPTY_BRUSH_AREA);
    assert!(events[6]["title"].is_string());
    assert_eq!((&events[7]["message"], &events[7]["title"]), (&events[6]["message"], &events[6]["title"]));
}

/// Without a document: the running recording's entry stops it, the other one is greyed, and a cancelled dialog starts none.
#[test]
fn the_entry_of_the_running_recording_stops_it_and_the_other_is_greyed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Action.json");
    let mut app = app(ScriptedFiles::answering([Picked::Cancelled, Picked::Paths(vec![path.clone()])]));
    let entries = |app: &PhotocraftApp| -> Vec<(String, bool)> {
        menu_rows(app)
            .into_iter()
            .filter(|row| row.path == ["Plugins", "Development"] && row.label != "---")
            .map(|row| (row.label, row.enabled))
            .skip(1)
            .collect()
    };
    let idle = [("Record Events to File…".to_owned(), true), ("Record Commands to File…".to_owned(), true)];
    assert_eq!(entries(&app), idle);
    record(&mut app, RECORD_EVENTS);
    assert_eq!(entries(&app), idle, "the dialog was cancelled");
    record(&mut app, RECORD_EVENTS);
    assert_eq!(entries(&app), [("Stop Recording".to_owned(), true), ("Record Commands to File…".to_owned(), false)]);
    // The same entry again.
    let ctx = app.ctx().clone();
    dispatch(&mut app, &ctx, RECORD_EVENTS);
    assert_eq!(entries(&app), idle);
    assert_eq!(events(&path), [json!({"event": "command", "command": STOP})]);
}

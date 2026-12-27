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

/// A client may start a recording with developer mode off: the menu then shows to stop it, and goes again.
#[test]
fn a_running_recording_can_be_stopped_without_developer_mode() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Action.json");
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let shows = |app: &PhotocraftApp| super::fresh_bar(app).menus.iter().any(|menu| menu.title == "Plugins");
    development::frame_starts(&mut app);
    assert!(!shows(&app));
    app.run(RECORD_EVENTS, json!({"path": path.to_str().unwrap()})).unwrap();
    assert!(shows(&app));
    let ctx = app.ctx().clone();
    dispatch(&mut app, &ctx, RECORD_EVENTS);
    assert!(!shows(&app));
    assert_eq!(events(&path), [json!({"event": "command", "command": STOP})]);
}

/// Quitting ends the file; on macOS the process ends there, without dropping the app.
#[test]
fn quitting_ends_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Action.json");
    let mut app = app(ScriptedFiles::answering([]));
    app.run(RECORD_EVENTS, json!({"path": path.to_str().unwrap()})).unwrap();
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    eframe::App::on_exit(&mut *app);
    assert!(events(&path).iter().any(|event| event["command"] == "file.new"));
}

/// A set of two actions, the first of which waits at a step's dialog: two Plays, each after what it did to the history.
/// The step the dialog confirms is the action's own, and a Play cancelled in its first dialog did nothing.
#[test]
fn a_paused_action_is_recorded_as_its_play() {
    use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Action.json");
    let mut app = app(ScriptedFiles::answering([]));
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    app.run("filter.noise.addNoise", json!({"amount": 50})).unwrap();
    let mut asks = Action::new("Asks", vec![ActionStep::new("filter.pixelate.crystallize", json!({"cellSize": 5}))]);
    asks.dialogs.insert(0);
    let plain = Action::new("Plain", vec![ActionStep::new("image.adjustments.invert", json!({}))]);
    let first = app.session.actions().list.actions().len();
    for action in [asks, plain] {
        app.session.actions_mut().list.push(action).unwrap();
    }
    app.run(RECORD_EVENTS, json!({"path": path.to_str().unwrap()})).unwrap();
    let ctx = app.ctx().clone();
    for confirmed in [false, true] {
        crate::panels::actions::runner::play_targets(&mut app, &[first, first + 1], 0, 0).unwrap();
        crate::dialogs::testing::show(&mut app);
        let dialog = crate::new_layer_ui::testing::top(&app);
        if confirmed {
            crate::dialogs::testing::confirm(&mut app, dialog).unwrap();
        } else {
            crate::dialogs::cancel(&mut app, &ctx, dialog).unwrap();
        }
    }
    app.run(STOP, json!({})).unwrap();

    let events = events(&path);
    let played: Vec<_> = events.iter().filter(|event| event["command"] != STOP).collect();
    assert!(played.iter().all(|event| event["command"] == "actions.play"), "{events:?}");
    let mut kinds: Vec<_> = played.iter().map(|event| event["event"].as_str().unwrap_or("replayable")).collect();
    kinds.dedup();
    assert_eq!(kinds, ["history", "replayable", "history", "replayable"], "{events:?}");
}

/// A client's key stays the client's when its frame lays out a second time, without the key in that pass's input.
#[test]
fn a_clients_key_is_left_out_when_its_frame_ran_two_passes() {
    let mut app = app(ScriptedFiles::answering([]));
    for client in [true, false] {
        app.development.input_arrives();
        for injected in [client, false] {
            app.automation_input = injected;
            development::frame_starts(&mut app);
            development::pass_ends(&mut app);
        }
        app.development.input_arrives();
        assert_eq!(app.development.of_person(&mut app.session).is_none(), client);
        development::for_last_frame(&mut app, |app| assert_eq!(app.session.development.client, client));
    }
}

/// Keys that a tool or the options bar takes are reported by PhotoCraft's command, before what it does.
#[test]
fn keys_of_a_tool_and_a_bar_are_recorded() {
    use craft::ui::bars::AlignAction;
    use craft::ui::runtime::commands::{CommandRef, CommandSet as _, FirePhase, FireSource, Fired};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Action.json");
    let mut app = app(ScriptedFiles::answering([]));
    let ctx = app.ctx().clone();
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.run("shape.create", json!({"kind": "rect", "rect": [20, 20, 30, 30], "fill": "#ff8000"})).unwrap();
    app.run("select.all", json!({})).unwrap();
    app.run(RECORD_EVENTS, json!({"path": path.to_str().unwrap()})).unwrap();
    app.ui.tool = crate::state::Tool::MagneticLasso;
    for id in ["tools.increaseBrushSize", AlignAction::AlignLeftEdges.id()] {
        let fired = Fired::new(CommandRef::new(id), FireSource::Key, FirePhase::Press, 0.0);
        crate::shortcut_dispatch::run_fired(&mut app, &ctx, &[fired]);
    }
    app.run(STOP, json!({})).unwrap();

    let events = events(&path);
    let lines: Vec<_> = events.iter().map(|event| (event["event"].as_str().unwrap_or("replayable"), event["command"].as_str().unwrap())).collect();
    let align = "layer.align.leftEdges";
    assert_eq!(lines, [("command", "tools.increaseBrushSize"), ("command", align), ("history", align), ("replayable", align), ("command", STOP)]);
}

//! #33029: while Remove strokes wait, the menus and shortcuts that would change the image under them or drop them do
//! nothing; Undo, zoom and the brush size keep working, and Apply gives everything back.

use egui::{Key, Modifiers};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::canvas::{ToolEvent, tool_event};
use crate::menus::is_enabled;
use crate::state::Tool;

/// The document's history length and how many strokes wait.
fn state(app: &PhotocraftApp) -> (usize, usize) {
    (app.session.active().unwrap().history.past_len(), app.remove_pending.len())
}

#[test]
fn waiting_strokes_hold_the_menus_and_shortcuts_that_would_touch_them() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.ui.tool = Tool::Remove;
    app.ui.tool_options.remove_after_each_stroke = false;
    testing::shown(&mut app);
    let held = ["image.adjustments.invert", "layer.new.layer", "select.all", "filter.blur.gaussianBlur", "edit.fill", "file.new", "view.newGuide"];
    assert!(held.iter().all(|id| is_enabled(&app, id)), "all run before a stroke waits");
    for y in [20.0, 40.0] {
        tool_event(&mut app, ToolEvent::Down { x: 12.0, y, pressure: 1.0 }, Modifiers::NONE);
        tool_event(&mut app, ToolEvent::Up { x: 40.0, y }, Modifiers::NONE);
    }
    let waiting = state(&app);
    assert_eq!(waiting.1, 2, "two strokes wait");

    for id in held {
        assert!(!is_enabled(&app, id), "{id} is grey");
    }
    for id in ["edit.undo", "file.close", "view.zoomIn", "window.panel.layers"] {
        assert!(is_enabled(&app, id), "{id} still runs");
    }
    // V picks Move, Shift+J steps to the next tool of Remove's own group, Q is Quick Mask.
    for (key, mods) in
        [(Key::I, Modifiers::COMMAND), (Key::A, Modifiers::COMMAND), (Key::V, Modifiers::NONE), (Key::J, Modifiers::SHIFT), (Key::Q, Modifiers::NONE)]
    {
        testing::key(&mut app, key, mods);
        assert_eq!((app.ui.tool, state(&app)), (Tool::Remove, waiting), "{mods:?} {key:?} changes nothing");
    }
    let size = app.session.tools.brush.size;
    testing::key(&mut app, Key::CloseBracket, Modifiers::NONE);
    assert!(app.session.tools.brush.size > size, "the size key still steps");
    testing::key(&mut app, Key::Z, Modifiers::COMMAND);
    assert_eq!(state(&app), (waiting.0, 1), "Undo takes back the last stroke");

    let journal = app.session.journal.len();
    testing::key(&mut app, Key::Enter, Modifiers::NONE);
    assert_eq!(state(&app), (waiting.0 + 1, 0), "Enter applies the remaining stroke as one history step");
    assert_eq!(app.session.journal.len(), journal + 1, "one command ran");
    let (id, p) = app.session.journal.last().cloned().expect("a journaled removal");
    assert_eq!(id.as_str(), "paint.remove", "Enter applies and does not cancel");
    assert_eq!(p["strokes"].as_array().map(Vec::len), Some(1), "carrying the stroke left");
    assert!(held.iter().all(|id| is_enabled(&app, id)), "all run again");
    testing::key(&mut app, Key::V, Modifiers::NONE);
    assert_eq!(app.ui.tool, Tool::Move);
}

/// Two Remove strokes wait on the active document (a new 64 × 64 one when none is open).
fn wait_two_strokes(app: &mut PhotocraftApp) {
    if app.session.active().is_none() {
        app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    }
    app.ui.tool = Tool::Remove;
    app.ui.tool_options.remove_after_each_stroke = false;
    testing::shown(app);
    for y in [20.0, 40.0] {
        tool_event(app, ToolEvent::Down { x: 12.0, y, pressure: 1.0 }, Modifiers::NONE);
        tool_event(app, ToolEvent::Up { x: 40.0, y }, Modifiers::NONE);
    }
    assert_eq!(app.remove_pending.len(), 2, "two strokes wait");
}

/// The control channel holds the same commands: `engine.commands` reports them greyed, `engine.execute` refuses them, and
/// its Undo takes back the last stroke instead of the history.
#[test]
fn the_control_channel_reports_and_holds_what_the_waiting_strokes_hold() {
    use crate::control::{ControlRequest, Reply, handle};
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    let ctx = app.ctx().clone();
    let call = |app: &mut PhotocraftApp, method: &str, params: serde_json::Value| match handle(app, &ctx, &ControlRequest::new(method, params).0) {
        Reply::Done(v) => v,
        _ => panic!("{method}: expected an immediate reply"),
    };
    wait_two_strokes(&mut app);
    let steps = state(&app).0;
    let rows = call(&mut app, "engine.commands", json!({}))["result"].as_array().cloned().expect("a list");
    let enabled = |id: &str| rows.iter().find(|row| row["id"] == id).map(|row| row["enabled"].as_bool());
    assert_eq!(enabled("image.adjustments.invert"), Some(Some(false)), "Invert is reported greyed");
    // The document has no history step, yet Undo can take back a stroke: both ids report it enabled, as the menu does.
    assert!(!app.session.active().unwrap().history.can_undo(), "the document has nothing to undo");
    for id in ["edit.undo", "history.undo"] {
        let undo = rows.iter().find(|row| row["id"] == id).unwrap_or_else(|| panic!("{id} is listed"));
        assert_eq!((undo["enabled"].clone(), undo["disabledReason"].clone()), (json!(true), serde_json::Value::Null), "{id} is enabled: {undo}");
    }
    let refused = call(&mut app, "engine.execute", json!({"command": "image.adjustments.invert"}));
    assert_eq!((refused["ok"].clone(), refused["errorCode"].clone()), (json!(false), json!("command_disabled")), "{refused}");
    assert_eq!(state(&app), (steps, 2), "nothing changed");
    let undone = call(&mut app, "engine.execute", json!({"command": "edit.undo"}));
    assert_eq!(undone["ok"], true, "{undone}");
    assert_eq!(state(&app), (steps, 1), "Undo takes back the last stroke and leaves the history");
    // Its alias in the engine does the same, not the document's last step.
    let undone = call(&mut app, "engine.execute", json!({"command": "history.undo"}));
    assert_eq!(undone["ok"], true, "{undone}");
    assert_eq!(state(&app), (steps, 0), "history.undo takes back the last stroke too");
}

/// A tool preset switches the tool, which drops the strokes, so waiting strokes hold it; the other tool presets commands
/// and the Manage Plugins window run.
#[test]
fn waiting_strokes_hold_the_tool_preset_choice() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    wait_two_strokes(&mut app);
    assert!(crate::retouch_ui::wait::blocks(&app, "tool.presets.select"));
    assert!(!crate::retouch_ui::wait::blocks(&app, "tool.presets.list"));
    assert!(!crate::retouch_ui::wait::blocks(&app, "plugin.manage"));
}

/// The Actions panel's Play and the steps of a playback are held too: Invert in an action does not run under the strokes.
#[test]
fn playing_an_action_is_held_while_strokes_wait() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.run("actions.record", json!({"name": "Flip"})).unwrap();
    app.run("image.adjustments.invert", json!({})).unwrap();
    app.run("actions.stop", json!({})).unwrap();
    wait_two_strokes(&mut app);
    let steps = state(&app).0;
    let result = crate::panels::actions::runner::play_targets(&mut app, &[0], 0, 0);
    assert!(result.is_err(), "Play is refused: {result:?}");
    assert_eq!(state(&app), (steps, 2), "the image and the strokes stay as they are");
}

/// Moving through the history would change the image under the strokes, by any route: the History commands' own ids, the
/// History panel's menu and its rows.
#[test]
fn waiting_strokes_hold_the_history() {
    use craft::ui::patterns::panels::{HistoryEvent, HistoryKey};
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.undo", json!({})).unwrap();
    wait_two_strokes(&mut app);
    let held = state(&app);
    let first = app.session.active().unwrap().history.row_id(0).expect("the oldest state");
    for id in ["history.redo", "history.stepForward", "history.stepBackward", "history.selectState", "history.deleteState"] {
        assert!(!is_enabled(&app, id), "{id} is grey");
    }
    assert!(
        crate::panels::history_menu_ui::command_states(&app)
            .iter()
            .all(|(command, state)| { !command.id.starts_with("history.step") || *state == craft::ui::runtime::commands::CommandState::new().enabled(false) })
    );
    crate::panels::history::apply(&mut app, HistoryEvent::Select(HistoryKey::State(first)));
    assert_eq!(state(&app), held, "a row click leaves the history and the strokes");
    assert!(app.session.active().unwrap().history.can_redo(), "Redo was there to run");
}

/// Deleting the selected snapshot returns the document to the snapshot above it (#30344), so waiting strokes hold it as
/// they hold a click on that snapshot: the panel's trash, a drag onto the trash, the panel menu's Delete and the control
/// channel's `engine.execute`. Deleting a snapshot that isn't selected moves nothing and still runs.
#[test]
fn waiting_strokes_hold_deleting_the_selected_snapshot() {
    use craft::ui::patterns::panels::{HistoryEvent, HistoryKey};
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.run("history.newSnapshot", json!({})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("history.newSnapshot", json!({})).unwrap();
    let snapshots = |app: &PhotocraftApp| app.session.active().unwrap().snapshots().iter().map(|snap| snap.id).collect::<Vec<_>>();
    let ids = snapshots(&app);
    let (above, selected) = (ids[ids.len() - 2], ids[ids.len() - 1]);
    crate::panels::history::apply(&mut app, HistoryEvent::Select(HistoryKey::Snapshot(selected)));
    assert_eq!(crate::panels::selected_snapshot(&app), Some(selected));
    wait_two_strokes(&mut app);
    assert_eq!(crate::panels::selected_snapshot(&app), Some(selected), "still selected");
    let held = state(&app);
    let current = app.session.active().unwrap().history.current_id();
    let delete_on = |app: &PhotocraftApp| {
        crate::panels::history_menu_ui::command_states(app)
            .iter()
            .find(|(command, _)| command.id == "history.deleteState")
            .is_some_and(|(_, state)| *state == craft::ui::runtime::commands::CommandState::new().enabled(true))
    };
    assert!(!delete_on(&app), "the panel menu's Delete is grey");
    crate::panels::history::apply(&mut app, HistoryEvent::Delete(None));
    crate::panels::history::apply(&mut app, HistoryEvent::Delete(Some(HistoryKey::Snapshot(selected))));
    // The control channel's `engine.execute` holds it too.
    let ctx = app.ctx().clone();
    let request =
        crate::control::ControlRequest::new("engine.execute", json!({"command": "history.deleteSnapshot", "params": {"snapshot": selected, "selected": true}}));
    let crate::control::Reply::Done(refused) = crate::control::handle(&mut app, &ctx, &request.0) else { panic!("expected an immediate reply") };
    assert_eq!((refused["ok"].clone(), refused["errorCode"].clone()), (json!(false), json!("command_disabled")), "{refused}");
    assert_eq!(snapshots(&app), ids, "the selected snapshot stays");
    assert_eq!(state(&app), held, "the history and the strokes stay");
    assert_eq!(app.session.active().unwrap().history.current_id(), current, "the document stays at its state");
    // The snapshot above isn't selected: deleting it moves nothing, so it runs while the strokes wait.
    crate::panels::history::apply(&mut app, HistoryEvent::Delete(Some(HistoryKey::Snapshot(above))));
    assert!(!snapshots(&app).contains(&above), "the other snapshot is deleted");
    assert_eq!(state(&app), held);
}

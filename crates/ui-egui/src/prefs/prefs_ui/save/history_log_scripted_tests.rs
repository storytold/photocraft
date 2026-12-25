//! #25938: the History Log writes the user's own steps only. Steps a control client runs (the control channel, the
//! MCP bridge, a script driving it) stay out, a background job such as Gaussian Blur included; the same steps from
//! the app are logged as before.

use super::*;
use crate::Services;
use crate::control::{ControlRequest, Reply, handle};
use photocraft_engine::Session;
use photocraft_engine::jobs::JobId;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::rc::Rc;

fn allow(_: &str, _: &Value) -> photocraft_engine::Result<()> {
    Ok(())
}

/// A document with the History Log on (Concise, to a text file whose appends are captured), the automation gate the
/// desktop sets for control clients and background jobs on.
fn app() -> (Box<PhotocraftApp>, Rc<RefCell<String>>) {
    let log = Rc::new(RefCell::new(String::new()));
    let sink = log.clone();
    let services = Services {
        append_text: Some(Box::new(move |_, text| {
            sink.borrow_mut().push_str(text);
            Ok(())
        })),
        automation_authorize: Some(allow),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(Session::new(), services);
    // As in the desktop app: long commands run as background jobs.
    app.background_jobs = true;
    app.run("file.new", json!({"width": 16, "height": 12, "background": "white"})).unwrap();
    history_log(&mut app);
    app.session.edit_prefs(|p| {
        p.history_log.enabled = true;
        p.history_log.destination = prefs::LogDestination::TextFile;
        p.history_log.detail = prefs::LogDetail::Concise;
        p.history_log.file_path = "history.txt".into();
    });
    (app, log)
}

/// Runs `command` as a control client does (`engine.execute`), waiting for its job when it starts one; `true` when it
/// did.
fn execute(app: &mut PhotocraftApp, command: &str, params: Value) -> bool {
    let ctx = app.ctx().clone();
    let (req, _reply) = ControlRequest::new("engine.execute", json!({"command": command, "params": params}));
    match handle(app, &ctx, &req) {
        Reply::Done(v) => {
            assert_eq!(v["ok"], true, "{command}: {v}");
            false
        }
        Reply::AfterJob(job) => {
            app.session.wait_job(JobId(job)).unwrap_or_else(|e| panic!("{command}: {e}"));
            true
        }
        _ => panic!("{command}: unexpected reply"),
    }
}

#[test]
fn control_steps_are_not_logged_and_the_same_steps_from_the_app_are() {
    let (mut app, log) = app();
    let journaled = app.session.journal.len();
    execute(&mut app, "layer.new.layerViaCopy", json!({}));
    execute(&mut app, "image.adjustments.invert", json!({}));
    execute(&mut app, "image.adjustments.desaturate", json!({}));
    assert!(execute(&mut app, "filter.blur.gaussianBlur", json!({"radius": 1})), "the blur runs as a background job");
    assert!(app.session.journal.len() >= journaled + 4, "the steps are journaled, for recording: {:?}", app.session.journal);
    history_log(&mut app);
    assert_eq!(*log.borrow(), "", "no control step is logged");

    for (command, params) in [("layer.new.layerViaCopy", json!({})), ("image.adjustments.invert", json!({})), ("image.adjustments.desaturate", json!({}))] {
        app.run(command, params).unwrap();
    }
    history_log(&mut app);
    assert_eq!(*log.borrow(), "Layer Via Copy\nInvert\nDesaturate\n", "the app's own steps are logged as today");
}

#[test]
fn a_step_after_a_control_step_is_logged_alone() {
    let (mut app, log) = app();
    execute(&mut app, "image.adjustments.invert", json!({}));
    app.run("image.adjustments.desaturate", json!({})).unwrap();
    execute(&mut app, "image.adjustments.invert", json!({}));
    history_log(&mut app);
    assert_eq!(*log.borrow(), "Desaturate\n", "only the step between the control ones");
}

/// Records action "Flip" through the control channel, so automation wrote it and it plays under automation's gate.
fn record_over_control(app: &mut PhotocraftApp) {
    for (command, params) in [("actions.record", json!({"name": "Flip"})), ("image.adjustments.invert", json!({})), ("actions.stop", json!({}))] {
        execute(app, command, params);
    }
    history_log(app);
}

#[test]
fn an_action_played_from_the_app_keeps_todays_log_even_when_automation_wrote_it() {
    let (mut app, log) = app();
    record_over_control(&mut app);
    assert_eq!(*log.borrow(), "", "the recording itself ran over the control channel");
    app.run("actions.play", json!({"action": "Flip"})).unwrap();
    history_log(&mut app);
    assert!(log.borrow().contains("Invert\n"), "the played step is the user's: {:?}", log.borrow());
}

#[test]
fn an_action_a_control_client_plays_is_not_logged() {
    let (mut app, log) = app();
    record_over_control(&mut app);
    execute(&mut app, "actions.play", json!({"action": "Flip"}));
    history_log(&mut app);
    assert_eq!(*log.borrow(), "", "neither the play nor its steps");
}

#[test]
fn a_view_step_a_control_client_runs_is_not_logged() {
    let (mut app, log) = app();
    execute(&mut app, "view.zoomIn", json!({}));
    history_log(&mut app);
    assert_eq!(*log.borrow(), "", "the view step the app journals itself is the client's too");
    app.run("view.zoomIn", json!({})).unwrap();
    history_log(&mut app);
    assert!(!log.borrow().is_empty(), "the same step from the app is logged");
}

/// The whole app with the History Log on, as [`app`], and its control channel.
fn window() -> (egui_kittest::Harness<'static, Box<PhotocraftApp>>, std::sync::mpsc::Sender<ControlRequest>, Rc<RefCell<String>>) {
    let log = Rc::new(RefCell::new(String::new()));
    let sink = log.clone();
    let services = Services {
        append_text: Some(Box::new(move |_, text| {
            sink.borrow_mut().push_str(text);
            Ok(())
        })),
        automation_authorize: Some(allow),
        ..Default::default()
    };
    let (mut h, transport) = crate::lifecycle_tests::app_harness(services, 1);
    history_log(h.state_mut());
    h.state_mut().session.edit_prefs(|p| {
        p.history_log.enabled = true;
        p.history_log.destination = prefs::LogDestination::TextFile;
        p.history_log.detail = prefs::LogDetail::Concise;
        p.history_log.file_path = "history.txt".into();
    });
    (h, transport, log)
}

#[test]
fn a_shortcut_a_control_client_presses_is_not_logged_and_the_users_is() {
    let (mut h, transport, log) = window();
    let journaled = h.state().session.journal.len();
    let reply = crate::lifecycle_tests::answered(&mut h, &transport, "ui.key", json!({"key": "I", "command": true}));
    assert_eq!(reply["ok"], true, "{reply}");
    h.run_steps(4);
    assert!(h.state().session.journal.len() > journaled, "the shortcut ran Invert: {:?}", h.state().session.journal);
    history_log(h.state_mut());
    assert_eq!(*log.borrow(), "", "the injected shortcut is the client's");

    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::I);
    h.run_steps(4);
    history_log(h.state_mut());
    assert_eq!(*log.borrow(), "Invert\n", "the user's own shortcut is logged");
}

#[test]
fn a_brush_change_after_a_control_clients_starts_from_the_brush_the_client_left() {
    let (mut app, _log) = app();
    app.run("tools.setBrush", json!({"brush": {"hardness": 1.0}})).unwrap();
    execute(&mut app, "tools.setBrush", json!({"brush": {"hardness": 0.2}, "coalesce": "drag"}));
    app.run("tools.setBrush", json!({"brush": {"size": 30}, "coalesce": "drag"})).unwrap();
    app.run("tools.setBrush", json!({"brush": {"size": 40}, "coalesce": "drag"})).unwrap();
    let last = app.session.journal.len() - 1;
    let (id, params) = &app.session.journal[last];
    assert_eq!(id, "tools.setBrush");
    assert!(!app.session.journal_automated(last), "the size drag is the user's");
    assert!(params.pointer("/brush/hardness").is_none(), "the user's entry holds the user's change alone: {params}");
}

#[test]
fn a_hardness_key_a_control_client_presses_with_a_sampled_tip_is_not_logged_and_the_users_is() {
    let (mut h, transport, log) = window();
    let app = h.state_mut();
    app.ui.tool = crate::state::Tool::SelectionBrush;
    crate::paint_mouse::sync_tool_brush(app);
    app.run(
        "tools.setBrush",
        json!({"brush": {"tip": {"sampled": {"width": 3, "height": 3, "data": [0.0, 1.0, 0.0, 1.0, 1.0, 1.0, 0.0, 1.0, 0.0]}}, "hardness": 0.0}}),
    )
    .unwrap();
    h.run_steps(4);
    assert!(h.state().session.tools.brush.tip.bitmap().is_some(), "the Selection Brush holds a sampled tip");
    history_log(h.state_mut());
    log.borrow_mut().clear();
    let journaled = h.state().session.journal.len();

    let reply = crate::lifecycle_tests::answered(&mut h, &transport, "ui.key", json!({"key": "]", "shift": true}));
    assert_eq!(reply["ok"], true, "{reply}");
    h.run_steps(4);
    assert!(h.state().session.journal.len() > journaled, "the key stepped the hardness: {:?}", h.state().session.journal);
    history_log(h.state_mut());
    assert_eq!(*log.borrow(), "", "the injected key is the client's");

    h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::CloseBracket);
    h.run_steps(4);
    history_log(h.state_mut());
    assert_ne!(*log.borrow(), "", "the user's own key is logged");
}

#[test]
fn a_view_shortcut_a_control_client_presses_is_not_logged_and_the_users_is() {
    let (mut h, transport, log) = window();
    let journaled = h.state().session.journal.len();
    let reply = crate::lifecycle_tests::answered(&mut h, &transport, "ui.key", json!({"key": "0", "command": true}));
    assert_eq!(reply["ok"], true, "{reply}");
    h.run_steps(4);
    assert!(
        h.state().session.journal[journaled..].iter().any(|(id, _)| id.starts_with("view.")),
        "the shortcut ran a view step: {:?}",
        h.state().session.journal
    );
    history_log(h.state_mut());
    assert_eq!(*log.borrow(), "", "the injected view shortcut is the client's");

    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Num0);
    h.run_steps(4);
    history_log(h.state_mut());
    assert_eq!(*log.borrow(), "view.fitOnScreen\n", "the user's own view shortcut is logged, alone");
}

#[test]
fn a_canvas_click_a_control_client_sends_is_not_logged() {
    let (mut h, transport, log) = window();
    let journaled = h.state().session.journal.len();
    let events = json!([{"kind": "down", "x": 4.0, "y": 4.0}, {"kind": "up", "x": 4.0, "y": 4.0}]);
    let reply = crate::lifecycle_tests::answered(&mut h, &transport, "ui.pointer", json!({"tool": "PaintBucket", "events": events}));
    assert_eq!(reply["ok"], true, "{reply}");
    h.run_steps(6);
    assert!(h.state().session.journal[journaled..].iter().any(|(id, _)| id == "paint.bucket"), "the click filled: {:?}", h.state().session.journal);
    history_log(h.state_mut());
    assert_eq!(*log.borrow(), "", "the client's click is not logged");
}

#[test]
fn a_type_paste_a_control_client_asks_the_window_for_is_not_logged_and_the_users_next_is() {
    let (mut h, transport, log) = window();
    let ctx = h.ctx.clone();
    let layer =
        photocraft_doc::LayerId(h.state_mut().run("type.create", json!({"text": "Hello", "size": 12, "x": 4, "y": 4})).unwrap()["layer"].as_u64().unwrap());
    // An existing type layer: its edits are journaled as their own steps, not folded into the text's creation.
    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    h.state_mut().run("layer.select", json!({"layer": layer.0})).unwrap();
    crate::menus::invoke(h.state_mut(), &ctx, "type.editText", json!({})).unwrap();
    h.run_steps(2);
    let text = |h: &egui_kittest::Harness<'static, Box<PhotocraftApp>>| match &h.state().session.active().unwrap().doc.layer(layer).unwrap().content {
        photocraft_doc::LayerContent::Text(t) => t.text.clone(),
        _ => panic!("a type layer"),
    };
    history_log(h.state_mut());
    log.borrow_mut().clear();

    // No clipboard here to read at once: each paste asks the window, whose text arrives on a later pass.
    let requests = [("ui.menu.invoke", json!({"command": "edit.paste"})), ("ui.key", json!({"key": "V", "command": true}))];
    for (method, params) in requests {
        let reply = crate::lifecycle_tests::answered(&mut h, &transport, method, params);
        assert_eq!(reply["result"]["pending"], true, "{method}: {reply}");
        let before = text(&h);
        h.event(egui::Event::Paste("World".into()));
        h.run_steps(3);
        assert_ne!(text(&h), before, "{method}: the window's text was pasted");
        assert!(h.state().session.journal.last().is_some_and(|(id, _)| id == "type.edit"), "{method}: {:?}", h.state().session.journal);
        history_log(h.state_mut());
        assert_eq!(*log.borrow(), "", "{method}: the client's paste is not logged");

        let before = text(&h);
        h.event(egui::Event::Paste("Again".into()));
        h.run_steps(3);
        assert_ne!(text(&h), before, "{method}: the user's paste was pasted");
        history_log(h.state_mut());
        assert_ne!(*log.borrow(), "", "{method}: the user's own paste after it is logged");
        log.borrow_mut().clear();
    }
}

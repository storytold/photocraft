use egui::{Key, Modifiers};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::testing::{key, move_to, press, release};
use crate::state::Tool;
use crate::tools::brush_refusal::brush_refusal_alert_tests::alerts;

pub(super) const ALERT: &str = "Could not use the gradient tool because the layer is locked.";
pub(super) const START: [f64; 2] = [25.0, 60.0];
pub(super) const END: [f64; 2] = [175.0, 60.0];

pub(super) fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 120, "background": "transparent"})).unwrap();
    app.ui.tool = Tool::Gradient;
    app.ui.tool_options.gradient_classic = false;
    app
}

pub(super) fn new_layer(app: &mut PhotocraftApp, command: &str, params: Value) -> u64 {
    app.run(command, params).unwrap()["layer"].as_u64().unwrap()
}

pub(super) fn select(app: &mut PhotocraftApp, layers: &[u64]) {
    app.run("layer.select", json!({"layers": layers})).unwrap();
    let state = app.session.active().unwrap();
    assert_eq!(state.active_layer.map(|id| id.0), layers.last().copied());
    assert_eq!(state.selected_layers().len(), layers.len());
}

pub(super) fn lock_all(app: &mut PhotocraftApp, layer: u64) {
    app.run("layer.setProps", json!({"layer": layer, "locks": {"all": true}})).unwrap();
}

pub(super) fn snapshot(app: &PhotocraftApp) -> (usize, usize) {
    let state = app.session.active().unwrap();
    (state.history.past_len(), state.doc.layer_count())
}

pub(super) fn drag(app: &mut PhotocraftApp) {
    press(app, START, Modifiers::NONE);
    move_to(app, END, Modifiers::NONE);
    assert!(alerts(app).is_empty(), "this is a release-time alert");
    release(app, END, Modifiers::NONE);
}

pub(super) fn refused(app: &mut PhotocraftApp) {
    let before = snapshot(app);
    let error = app.session.execute("gradient.fill.create", json!({"from": START, "to": END, "respectTargetLocks": true})).unwrap_err();
    assert_eq!(error.to_string(), ALERT);
    assert_eq!(snapshot(app), before);

    drag(app);
    assert_eq!(alerts(app), [ALERT]);
    assert_eq!(snapshot(app), before, "no layer and no History entry");
    key(app, Key::Enter, Modifiers::NONE);
    assert!(alerts(app).is_empty(), "Enter closes the one-button alert");
    assert_eq!(snapshot(app), before);
}

#[test]
fn live_gradient_refuses_a_locked_layer_group_or_child() {
    for target in ["painted", "empty", "group", "child"] {
        let mut app = app();
        let layer = new_layer(&mut app, "layer.new.layer", json!({}));
        if target == "painted" {
            app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
        }
        if matches!(target, "group" | "child") {
            let group = new_layer(&mut app, "layer.new.group", json!({}));
            app.run("layer.moveTo", json!({"layer": layer, "target": group, "position": "into"})).unwrap();
            lock_all(&mut app, group);
            select(&mut app, &[if target == "group" { group } else { layer }]);
        } else {
            lock_all(&mut app, layer);
            select(&mut app, &[layer]);
        }
        refused(&mut app);
    }
}

#[test]
fn live_gradient_lock_alert_preserves_the_previous_status() {
    for was_error in [false, true] {
        let mut app = app();
        let layer = new_layer(&mut app, "layer.new.layer", json!({}));
        lock_all(&mut app, layer);
        let before = snapshot(&app);
        app.ui.status = "Previous status".into();
        app.ui.status_error = was_error;

        drag(&mut app);
        assert_eq!(alerts(&app), [ALERT]);
        assert_eq!((app.ui.status.as_str(), app.ui.status_error), ("Previous status", was_error));
        key(&mut app, Key::Enter, Modifiers::NONE);
        assert!(alerts(&app).is_empty());
        assert_eq!((app.ui.status.as_str(), app.ui.status_error), ("Previous status", was_error));
        assert_eq!(snapshot(&app), before);
    }
}

#[test]
fn partial_locks_still_allow_a_live_gradient_and_existing_automation_keeps_placement() {
    for lock in ["transparency", "pixels", "position"] {
        let mut app = app();
        let layer = new_layer(&mut app, "layer.new.layer", json!({}));
        app.run("layer.setProps", json!({"layer": layer, "locks": { (lock): true }})).unwrap();
        let before = snapshot(&app);
        drag(&mut app);
        assert!(alerts(&app).is_empty());
        assert_eq!(snapshot(&app), (before.0 + 1, before.1 + 1));
        assert!(app.session.active().unwrap().doc.effective_locks(photocraft_doc::LayerId(layer)).any());
    }

    let mut app = app();
    let group = new_layer(&mut app, "layer.new.group", json!({}));
    lock_all(&mut app, group);
    let before = snapshot(&app);
    let fill = new_layer(&mut app, "gradient.fill.create", json!({"from": START, "to": END}));
    assert_eq!(snapshot(&app), (before.0 + 1, before.1 + 1));
    let doc = &app.session.active().unwrap().doc;
    assert_eq!(doc.path_of(photocraft_doc::LayerId(fill)).unwrap().len(), 1, "the new layer still goes above the locked group");
}

//! Make Work Path shares Tolerance across documents, commands and the Paths button (#29307).

use std::sync::Arc;

use craft::draw::ui::paths::{PathsEvent, PathsFooterButton};
use craft::keymap::Mods;
use craft::settings::testing::MemoryFiles;
use craft::ui::patterns::form_dialogs::{FieldValue, HostedParamDialog};
use egui_kittest::Harness;
use photocraft_engine::actions_cmds::ActionsExt;
use serde_json::json;

use super::pen_dialogs;
use super::tests::{app, confirm_hosted, hosted};
use crate::PhotocraftApp;

const COMMAND: &str = "select.toWorkPath";

fn select(app: &mut PhotocraftApp) {
    app.run("select.rect", json!({"x": 2, "y": 2, "width": 20, "height": 20})).unwrap();
}

fn check_dialog_and_button(app: &mut PhotocraftApp, expected: f64) {
    select(app);
    pen_dialogs::open(app, COMMAND, "");
    assert_eq!(hosted(app).fields().number("tolerance"), Some(expected));
    hosted(app).set_field("tolerance", FieldValue::Number(9.0));
    let ctx = app.ctx().clone();
    assert!(app.framework.dialogs.cancel::<HostedParamDialog>(&ctx));
    crate::vector_ui::apply_paths_event(app, PathsEvent::footer(PathsFooterButton::WorkPath, vec![], Mods::NONE));
    let (id, params) = app.session.journal.last().unwrap();
    assert_eq!(id, COMMAND);
    assert_eq!(params["tolerance"].as_f64(), Some(expected), "button after cancel");
    assert!(app.session.active().unwrap().doc.selection.is_none());
}

#[test]
fn confirmed_tolerance_survives_a_new_document_and_a_restart() {
    let files = Arc::new(MemoryFiles::default());
    let launch = || {
        let files = Arc::clone(&files);
        let mut h = Harness::builder().build_eframe(move |cc| {
            PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
            let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::testing::services_over(&files));
            app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
            app
        });
        h.run_steps(4);
        h
    };
    let mut h = launch();
    let app = h.state_mut();
    check_dialog_and_button(app, 2.0);
    select(app);
    pen_dialogs::open(app, COMMAND, "");
    hosted(app).set_field("tolerance", FieldValue::Number(5.5));
    let ctx = app.ctx().clone();
    confirm_hosted(app, &ctx);
    app.run("file.new", json!({"width": 40, "height": 40})).unwrap();
    check_dialog_and_button(app, 5.5);
    h.run_steps(4);
    drop(h);
    check_dialog_and_button(launch().state_mut(), 5.5);
}

#[test]
fn only_successful_explicit_in_range_values_replace_the_choice() {
    let mut app = app();
    select(&mut app);
    app.run("actions.record", json!({"name": "Trace"})).unwrap();
    app.run(COMMAND, json!({"tolerance": 3})).unwrap();
    app.run("actions.stop", json!({})).unwrap();
    check_dialog_and_button(&mut app, 3.0);
    select(&mut app);
    app.run(COMMAND, json!({"tolerance": 7})).unwrap();
    assert!(app.run(COMMAND, json!({"tolerance": 8})).is_err(), "no selection");
    for params in [json!({}), json!({"tolerance": 0.1}), json!({"tolerance": 99})] {
        select(&mut app);
        app.run(COMMAND, params).unwrap();
    }
    check_dialog_and_button(&mut app, 7.0);
    select(&mut app);
    let list = &app.session.actions().list;
    let trace = (0..64).find(|&i| list.action(i).is_some_and(|a| a.name == "Trace")).unwrap();
    crate::panels::actions::runner::play_targets(&mut app, &[trace], 0, 0).unwrap();
    check_dialog_and_button(&mut app, 3.0);
}

/// Records action `name` with one Make Work Path step that passes `params`.
fn record_trace(app: &mut PhotocraftApp, name: &str, params: serde_json::Value) {
    select(app);
    app.run("actions.record", json!({"name": name})).unwrap();
    app.run(COMMAND, params).unwrap();
    app.run("actions.stop", json!({})).unwrap();
}

#[test]
fn a_step_inside_a_conditional_is_remembered_in_execution_order() {
    let mut app = app();
    record_trace(&mut app, "Trace", json!({"tolerance": 3.0}));
    record_trace(&mut app, "Wide", json!({"tolerance": 9.0}));
    select(&mut app);
    app.run(COMMAND, json!({"tolerance": 7})).unwrap();
    check_dialog_and_button(&mut app, 7.0);
    select(&mut app);
    app.run("actions.conditional", json!({"if": "always", "then": "Trace"})).unwrap();
    check_dialog_and_button(&mut app, 3.0);
    // A direct run after a nested one, and a nested one after a direct one, each end on the later run.
    select(&mut app);
    app.run(COMMAND, json!({"tolerance": 6})).unwrap();
    select(&mut app);
    app.run("actions.conditional", json!({"if": "always", "then": "Wide"})).unwrap();
    check_dialog_and_button(&mut app, 9.0);
    select(&mut app);
    app.run("actions.conditional", json!({"if": "always", "then": "Trace"})).unwrap();
    select(&mut app);
    app.run(COMMAND, json!({"tolerance": 4})).unwrap();
    check_dialog_and_button(&mut app, 4.0);
}

#[test]
fn a_conditional_step_without_a_usable_tolerance_keeps_the_choice() {
    let mut app = app();
    record_trace(&mut app, "Default", json!({}));
    record_trace(&mut app, "Out", json!({"tolerance": 99.0}));
    select(&mut app);
    app.run(COMMAND, json!({"tolerance": 7})).unwrap();
    for name in ["Default", "Out"] {
        select(&mut app);
        app.run("actions.conditional", json!({"if": "always", "then": name})).unwrap();
    }
    check_dialog_and_button(&mut app, 7.0);
}

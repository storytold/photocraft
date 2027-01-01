//! #30691: Lens Blur opens with the depth source of the last OK on the same document.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{FieldValue, HostedParamDialog};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::filter_dialog;

const LENS_BLUR: &str = "filter.blur.lensBlur";

/// A document with a painted layer and the alpha channels "First" and "Second".
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    new_document(&mut app);
    app
}

fn new_document(app: &mut PhotocraftApp) {
    app.run("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    app.run("channel.new", json!({"name": "First", "fill": "white"})).unwrap();
    app.run("channel.new", json!({"name": "Second", "fill": "black"})).unwrap();
}

fn passes(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    for _ in 0..3 {
        crate::testing::run_ui(&ctx, Default::default(), |ui| crate::dialogs::run(app, ui));
    }
}

/// Opens the dialog; the source it shows.
fn open(app: &mut PhotocraftApp) -> (DialogId, String) {
    // The channels made for the test are the panel's target, not the layer.
    app.run("channel.target", json!({"channel": "composite"})).unwrap();
    let id = filter_dialog::open(app, LENS_BLUR).unwrap();
    passes(app);
    let source = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields().text("depthMap").unwrap().to_owned();
    (id, source)
}

fn choose(app: &mut PhotocraftApp, id: DialogId, source: &str) {
    app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id).unwrap().set_field("depthMap", FieldValue::Text(source.into()));
    passes(app);
}

fn ok(app: &mut PhotocraftApp, id: DialogId) {
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
    passes(app);
    assert!(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).is_none(), "OK closes the dialog: {}", app.ui.status);
}

fn cancel(app: &mut PhotocraftApp, id: DialogId) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.cancel_by_id(&ctx, id);
    passes(app);
}

/// The source the next opening shows; the dialog is cancelled again.
fn next(app: &mut PhotocraftApp) -> String {
    let (id, source) = open(app);
    cancel(app, id);
    source
}

/// Confirms the dialog with `source`.
fn confirm_with(app: &mut PhotocraftApp, source: &str) {
    let (id, _) = open(app);
    choose(app, id, source);
    ok(app, id);
}

#[test]
fn the_source_of_the_last_ok_is_shown_again_and_cancel_keeps_it() {
    let mut app = app();
    assert_eq!(next(&mut app), "none");
    for source in ["transparency", "channel:1", "none"] {
        confirm_with(&mut app, source);
        assert_eq!(next(&mut app), source);
    }
    confirm_with(&mut app, "channel:0");
    let (id, _) = open(&mut app);
    choose(&mut app, id, "transparency");
    cancel(&mut app, id);
    assert_eq!(next(&mut app), "channel:0", "Cancel changes nothing");
}

#[test]
fn a_channel_is_followed_when_the_list_changes_and_dropped_when_it_is_gone() {
    let mut app = app();
    confirm_with(&mut app, "channel:1");
    app.run("channel.delete", json!({"channel": "First"})).unwrap();
    assert_eq!(next(&mut app), "channel:0", "the same channel at its new place");
    app.run("channel.delete", json!({"channel": "Second"})).unwrap();
    app.run("channel.new", json!({"name": "Second", "fill": "white"})).unwrap();
    assert_eq!(next(&mut app), "none", "another channel with the name is not it");
    assert!(!app.ui.status_error, "{}", app.ui.status);
}

#[test]
fn another_document_does_not_take_the_source_over() {
    let mut app = app();
    confirm_with(&mut app, "channel:1");
    new_document(&mut app);
    assert_eq!(next(&mut app), "none");
    app.session.set_active(0);
    assert_eq!(next(&mut app), "channel:1", "the first document still has it");
}

/// Alt + Cancel is Reset: back to the values the dialog opened with, the remembered ones.
#[test]
fn reset_goes_back_to_the_source_the_dialog_opened_with() {
    use crate::shape_blur_dialog_ok_tests::{app as window, click};
    let mut h = window(false);
    h.state_mut().run("channel.new", json!({"name": "First", "fill": "white"})).unwrap();
    confirm_with(h.state_mut(), "transparency");
    let (id, source) = open(h.state_mut());
    assert_eq!(source, "transparency");
    choose(h.state_mut(), id, "channel:0");
    h.run_steps(4);
    click(&mut h, "Cancel", egui::Modifiers::ALT);
    let dialog = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("Reset keeps the dialog open");
    assert_eq!(dialog.fields().text("depthMap"), Some("transparency"));
}

/// A step that names no source runs without one, whatever the menu dialog used last. One that names it keeps its own.
#[test]
fn the_editor_of_a_recorded_step_does_not_take_the_source_over() {
    let mut app = app();
    confirm_with(&mut app, "transparency");
    app.run("channel.target", json!({"channel": "composite"})).unwrap();
    let id = crate::panels::actions::open_recorded_editor(&mut app, LENS_BLUR, &json!({"radius": 4})).unwrap();
    passes(&mut app);
    let source = |app: &PhotocraftApp, id| app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields().text("depthMap").map(str::to_owned);
    assert_eq!(source(&app, id).as_deref(), Some("none"));
    cancel(&mut app, id);
    assert_eq!(next(&mut app), "transparency", "the menu dialog still has it");
}

/// Reset in a recorded step's editor goes back to the step's values, not to those of the last OK in the menu dialog.
#[test]
fn reset_in_the_editor_of_a_recorded_step_gives_the_steps_values_back() {
    use crate::shape_blur_dialog_ok_tests::{app as window, click};
    let mut h = window(false);
    let (id, _) = open(h.state_mut());
    let set = |app: &mut PhotocraftApp, id, radius: f64| {
        let ctx = app.ctx().clone();
        app.framework.dialogs.set_json_field(&ctx, id, "radius", json!(radius)).unwrap();
        passes(app);
    };
    set(h.state_mut(), id, 9.0);
    ok(h.state_mut(), id);
    let id = crate::panels::actions::open_recorded_editor(h.state_mut(), LENS_BLUR, &json!({"radius": 4})).unwrap();
    let radius = |app: &PhotocraftApp| app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open").fields().number("radius");
    passes(h.state_mut());
    assert_eq!(radius(h.state()), Some(4.0));
    set(h.state_mut(), id, 7.0);
    h.run_steps(4);
    click(&mut h, "Cancel", egui::Modifiers::ALT);
    assert_eq!(radius(h.state()), Some(4.0));
}

/// A step recorded with no values opens on the dialog's defaults as well: Reset gives those back, not the menu's last radius.
#[test]
fn reset_in_the_editor_of_an_empty_recorded_step_gives_the_defaults_back() {
    reset_gives_the_defaults_back_for_step_values(json!({}));
}

/// Null is the other form of no values: a step stored that way opens on the defaults as well.
#[test]
fn reset_in_the_editor_of_a_recorded_step_with_null_values_gives_the_defaults_back() {
    reset_gives_the_defaults_back_for_step_values(Value::Null);
}

fn reset_gives_the_defaults_back_for_step_values(step_values: Value) {
    use crate::shape_blur_dialog_ok_tests::{app as window, click};
    let mut h = window(false);
    let (id, _) = open(h.state_mut());
    let set = |app: &mut PhotocraftApp, id, radius: f64| {
        let ctx = app.ctx().clone();
        app.framework.dialogs.set_json_field(&ctx, id, "radius", json!(radius)).unwrap();
        passes(app);
    };
    let default = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open").fields().number("radius");
    set(h.state_mut(), id, 9.0);
    ok(h.state_mut(), id);
    let id = crate::panels::actions::open_recorded_editor(h.state_mut(), LENS_BLUR, &step_values).unwrap();
    let radius = |app: &PhotocraftApp| app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open").fields().number("radius");
    passes(h.state_mut());
    set(h.state_mut(), id, 7.0);
    h.run_steps(4);
    click(&mut h, "Cancel", egui::Modifiers::ALT);
    assert_ne!(radius(h.state()), Some(9.0));
    assert_eq!(radius(h.state()), default);
}

/// The editor of a recorded step names its alpha channel in the document it opened on: another document that becomes
/// active is refused, as in the menu dialog.
#[test]
fn the_editor_of_a_recorded_step_refuses_a_channel_of_another_document() {
    let mut app = app();
    app.run("channel.target", json!({"channel": "composite"})).unwrap();
    let id = crate::panels::actions::open_recorded_editor(&mut app, LENS_BLUR, &json!({"radius": 4})).unwrap();
    passes(&mut app);
    let opened = crate::dialogs::params::captured(&app, LENS_BLUR);
    assert!(filter_dialog::validate_lens_blur_document(&app, LENS_BLUR, &opened, Some("channel")).is_ok());
    new_document(&mut app);
    assert!(filter_dialog::validate_lens_blur_document(&app, LENS_BLUR, &opened, Some("channel")).is_err());
    cancel(&mut app, id);
}

/// A native file keeps its id, so the document opened from it later can have the id of one that was closed.
#[test]
fn a_closed_document_opened_again_starts_without_a_source() {
    let mut app = app();
    confirm_with(&mut app, "transparency");
    let file = app.session.active().unwrap().doc.clone();
    app.session.close(0);
    app.session.add_document(photocraft_doc::Document::clone(&file), None);
    app.sync_views();
    assert_eq!(app.session.active().unwrap().doc.id, file.id);
    assert_eq!(next(&mut app), "none");
}

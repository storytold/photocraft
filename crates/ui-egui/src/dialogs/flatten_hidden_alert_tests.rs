//! Layer › Flatten Image asks before it discards hidden layers (#30584).

use craft::ui::dialog::{StackDialog as _, StandardPrompt};
use serde_json::{Value, json};

use super::alerts;
use super::flatten_hidden_alert::{FlattenHidden, PREF};
use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};

/// A Background and two layers; with `hidden`, the lower one is hidden.
fn app(hidden: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    add_document(&mut app, hidden);
    app
}

fn add_document(app: &mut PhotocraftApp, hidden: bool) {
    app.run("file.new", json!({"width": 1600, "height": 900})).unwrap();
    let lower = app.run("layer.new.layer", json!({})).unwrap()["layer"].clone();
    app.run("layer.new.layer", json!({})).unwrap();
    if hidden {
        app.run("layer.setProps", json!({"layer": lower, "visible": false})).unwrap();
    }
}

fn menu(app: &mut PhotocraftApp) -> Value {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, "layer.flattenImage", json!({})).unwrap()
}

fn asking(app: &PhotocraftApp) -> bool {
    alerts::prompt_tagged::<FlattenHidden>(app).is_some()
}

fn answer(app: &mut PhotocraftApp, choice: &str, skip: bool) {
    let id = alerts::prompt_tagged::<FlattenHidden>(app).unwrap();
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "choice", json!(choice)).unwrap();
    app.framework.dialogs.set_json_field(&ctx, id, "skip", json!(skip)).unwrap();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

fn layers(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().doc.layers.len()
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

#[test]
fn ok_flattens_in_one_state() {
    let mut app = app(true);
    let before = steps(&app);
    menu(&mut app);
    assert!(asking(&app));
    assert_eq!((layers(&app), steps(&app)), (3, before), "it waits for the answer");
    let fields = app.framework.dialogs.get::<StandardPrompt>().and_then(|p| p.json_fields()).unwrap();
    assert_eq!(fields["skip"], json!(false));
    answer(&mut app, "proceed", false);
    assert_eq!((layers(&app), steps(&app)), (1, before + 1));
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Flatten Image"));
}

#[test]
fn cancel_and_escape_change_nothing() {
    let mut app = app(true);
    let before = steps(&app);
    menu(&mut app);
    answer(&mut app, "cancel", true);
    assert!(!alerts::dismissed(&app, PREF), "a Cancel keeps nothing");
    menu(&mut app);
    let id = alerts::prompt_tagged::<FlattenHidden>(&app).unwrap();
    let ctx = app.ctx().clone();
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    assert!(!asking(&app));
    assert_eq!((layers(&app), steps(&app)), (3, before));
}

#[test]
fn a_layer_hidden_in_a_group_asks_too() {
    let mut app = app(true);
    app.run("select.allLayers", json!({})).unwrap();
    app.run("layer.groupLayers", json!({})).unwrap();
    menu(&mut app);
    assert!(asking(&app));
}

/// The issue leaves a visible layer in a hidden group unmeasured, so it flattens at once as before.
#[test]
fn a_hidden_group_of_visible_layers_does_not_ask() {
    let mut app = app(false);
    app.run("select.allLayers", json!({})).unwrap();
    let group = app.run("layer.groupLayers", json!({})).unwrap()["layer"].clone();
    app.run("layer.setProps", json!({"layer": group, "visible": false})).unwrap();
    menu(&mut app);
    assert!(!asking(&app));
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Flatten Image"));
}

#[test]
fn ok_shows_the_new_state_and_layer_in_their_panels() {
    let mut app = app(true);
    menu(&mut app);
    app.pending_reveal = None;
    app.ui.history_reveal = None;
    answer(&mut app, "proceed", false);
    assert!(app.pending_reveal.is_some());
    assert!(app.ui.history_reveal.is_some());
}

/// [`app`] with a paragraph text layer whose bottom handle is held 80 px lower, not applied yet.
fn app_with_a_held_type_box() -> Box<PhotocraftApp> {
    let mut app = app(true);
    app.sync_views();
    app.ui.extras.rulers = false;
    app.ui.extras.snap = false;
    app.ui.tool = crate::state::Tool::Type;
    app.run("type.create", json!({"text": "Text", "size": 32, "x": 300, "y": 420, "box": [300, 300, 240, 180]})).unwrap();
    let ctx = app.ctx().clone();
    crate::type_tool::edit_active(&mut app, &ctx).unwrap();
    app.background_jobs = true;
    tool_event(&mut app, ToolEvent::Down { x: 420.0, y: 480.0, pressure: 1.0 }, egui::Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Move { x: 420.0, y: 560.0, pressure: 1.0 }, egui::Modifiers::NONE);
    assert!(app.type_box_preview.is_some());
    app
}

#[test]
fn a_held_type_box_is_applied_by_ok_and_not_by_cancel() {
    let mut app = app_with_a_held_type_box();
    let revision = |app: &PhotocraftApp| app.session.active().unwrap().revision;
    let (before, unchanged) = (steps(&app), revision(&app));
    menu(&mut app);
    answer(&mut app, "cancel", false);
    assert_eq!((steps(&app), revision(&app)), (before, unchanged));
    assert!(app.type_box_preview.is_some(), "the box is still held");
    menu(&mut app);
    answer(&mut app, "proceed", false);
    // Flatten Image runs as a background job: let it land.
    let ctx = app.ctx().clone();
    let start = std::time::Instant::now();
    while app.session.active_job().is_some() && start.elapsed() < std::time::Duration::from_secs(10) {
        crate::jobs_ui::tick(&mut app, &ctx);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(app.type_box_preview.is_none());
    assert_eq!((layers(&app), steps(&app)), (1, before + 2), "the box, then Flatten Image");
}

#[test]
fn without_hidden_layers_and_from_scripts_it_never_asks() {
    let mut visible = app(false);
    menu(&mut visible);
    assert!(!asking(&visible));
    assert_eq!(layers(&visible), 1);
    let mut scripted = app(true);
    scripted.run("layer.flattenImage", json!({})).unwrap();
    assert!(!asking(&scripted));
    assert_eq!(layers(&scripted), 1);
    let mut automated = app(true);
    automated.automation_input = true;
    menu(&mut automated);
    assert!(!asking(&automated));
    assert_eq!(layers(&automated), 1);
}

#[test]
fn dont_show_again_lasts_until_the_warnings_are_reset() {
    let mut app = app(true);
    menu(&mut app);
    answer(&mut app, "proceed", true);
    assert!(alerts::dismissed(&app, PREF));
    app.run("edit.undo", json!({})).unwrap();
    menu(&mut app);
    assert!(!asking(&app));
    assert_eq!(layers(&app), 1);
    app.run("edit.undo", json!({})).unwrap();
    assert!(photocraft_engine::prefs::WARNING_DIALOG_KEYS.contains(&PREF));
    app.run(photocraft_engine::prefs::RESET_WARNING_DIALOGS, json!({})).unwrap();
    menu(&mut app);
    assert!(asking(&app));
}

#[test]
fn ok_never_flattens_a_document_that_changed_or_another_one() {
    let mut app = app(true);
    menu(&mut app);
    app.run("layer.new.layer", json!({})).unwrap();
    answer(&mut app, "proceed", false);
    assert_eq!(layers(&app), 4, "the document changed");

    menu(&mut app);
    add_document(&mut app, true);
    answer(&mut app, "proceed", false);
    assert_eq!(layers(&app), 3, "another document is active");
    assert!(app.session.documents().iter().all(|st| st.doc.layers.len() > 1));
}

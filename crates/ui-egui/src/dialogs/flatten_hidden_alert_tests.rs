//! Layer › Flatten Image asks before it discards hidden layers (#30584).

use craft::ui::dialog::{StackDialog as _, StandardPrompt};
use serde_json::{Value, json};

use super::alerts;
use super::flatten_hidden_alert::{FlattenHidden, PREF};
use crate::PhotocraftApp;

/// A Background and two layers; with `hidden`, the lower one is hidden.
fn app(hidden: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    add_document(&mut app, hidden);
    app
}

fn add_document(app: &mut PhotocraftApp, hidden: bool) {
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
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

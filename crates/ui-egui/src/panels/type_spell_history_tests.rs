//! #14177: every change made in one Check Spelling run is one history state named "Spell Check",
//! and one undo restores every changed layer. A run without a change adds no state; headless
//! corrections keep one state each, under the same name. The dialog is the hosted one, driven
//! through its buttons.

use craft::automation::actions::ActionStep;
use craft::ui::dialog::StackDialog as _;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::{LayerContent, LayerId};
use photocraft_engine::actions_cmds::ActionsExt as _;
use serde_json::json;

use super::*;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The last word is left unchecked, so Done ends a run in its middle.
const BOTTOM: &str = "Teh cat xjqvzkwp";

/// `BOTTOM` on the bottom type layer and `top` on the active one above it.
fn two_layers(top: &str) -> (Box<PhotocraftApp>, LayerId, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 300, "height": 120, "background": "white"})).unwrap();
    app.run("type.create", json!({"x": 10, "y": 60, "text": BOTTOM})).unwrap();
    let bottom = app.session.active().unwrap().active_layer.unwrap();
    app.run("type.create", json!({"x": 10, "y": 100, "text": top})).unwrap();
    let top = app.session.active().unwrap().active_layer.unwrap();
    app.sync_views();
    (app, bottom, top)
}

/// The dialog host of `app`, with Edit > Check Spelling... opened as the menu does.
fn open(mut app: Box<PhotocraftApp>) -> H {
    reopen(&mut app);
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_context(ctx).with_size(egui::vec2(1000.0, 700.0)).build_ui_state(|ui, app| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(3);
    h
}

fn reopen(app: &mut PhotocraftApp) {
    super::super::menu(app, "edit.checkSpelling", &json!({})).unwrap().unwrap();
}

fn press(h: &mut H, button: &str) {
    h.get_by_label(button).click();
    h.run_steps(3);
}

/// Change To set to `to`, then `button` (Change or Change All).
fn change(h: &mut H, button: &str, to: &str) {
    let ctx = h.ctx.clone();
    let id = h.state().framework.dialogs.get::<CheckSpellingDialog>().expect("the dialog").id();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "changeTo", json!(to)).unwrap();
    h.run_steps(1);
    press(h, button);
}

fn text(app: &PhotocraftApp, id: LayerId) -> String {
    match &app.session.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Text(t) => t.text.clone(),
        _ => String::new(),
    }
}

fn rows(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().history.entries()
}

#[test]
fn a_run_without_changes_adds_no_state_and_one_with_changes_adds_one_for_every_layer() {
    let (app, bottom, top) = two_layers("Teh brwon brwon");
    let before = rows(&app);
    // The highlight moves the active layer through the checked layers (#14188), which moves the revision on: compare
    // the layers themselves.
    let layers = app.session.active().unwrap().doc.layers.clone();
    let mut h = open(app);
    press(&mut h, "Ignore");
    press(&mut h, "Ignore All");
    press(&mut h, "Ignore");
    press(&mut h, "Add");
    // Nothing is left to check, so "Spell check complete." ends the run.
    press(&mut h, "OK");
    assert!(h.state().ui.type_panels.spell.is_none());
    assert_eq!(rows(h.state()), before);
    assert!(h.state().session.active().unwrap().doc.layers == layers, "the document did not change");

    reopen(h.state_mut());
    h.run_steps(3);
    change(&mut h, "Change", "The");
    change(&mut h, "Change All", "brown");
    change(&mut h, "Change", "The");
    press(&mut h, "OK");
    let app = h.state_mut();
    assert!(app.ui.type_panels.spell.is_none());
    assert_eq!((text(app, top), text(app, bottom)), ("The brown brown".into(), "The cat xjqvzkwp".into()));
    assert_eq!(rows(app).len(), before.len() + 1, "{:?}", rows(app));
    assert_eq!(rows(app).last().map(String::as_str), Some("Spell Check"));
    assert_eq!(app.session.active().unwrap().active_layer, Some(top), "the active layer stays");
    assert!(app.session.undo());
    assert_eq!((text(app, top), text(app, bottom)), ("Teh brwon brwon".into(), BOTTOM.into()));
    assert_eq!(rows(app), before);
    assert!(app.session.redo());
    assert_eq!((text(app, top), text(app, bottom)), ("The brown brown".into(), "The cat xjqvzkwp".into()));
}

#[test]
fn another_edit_or_an_undo_during_a_run_keeps_its_own_place_in_the_history() {
    let (app, bottom, top) = two_layers("Teh brwon");
    let mut h = open(app);
    let before = rows(h.state()).len();
    change(&mut h, "Change", "The");
    h.state_mut().run("layer.renameLayer", json!({"layer": top.0, "name": "Renamed"})).unwrap();
    change(&mut h, "Change", "brown");
    press(&mut h, "Done");
    let app = h.state_mut();
    let labels = &rows(app)[before..];
    assert_eq!(labels.len(), 3, "{labels:?}");
    assert_eq!((labels[0].as_str(), labels[2].as_str()), ("Spell Check", "Spell Check"), "{labels:?}");
    assert!(app.session.undo());
    assert_eq!(text(app, top), "The brwon", "the rename is not part of the later correction's state");
    assert_eq!(app.session.active().unwrap().doc.layer(top).unwrap().name, "Renamed");

    // A correction undone while the run is open is not part of the run's state.
    let before = rows(app);
    reopen(app);
    h.run_steps(3);
    change(&mut h, "Change", "brown");
    assert!(h.state_mut().session.undo());
    h.run_steps(1);
    change(&mut h, "Change", "The");
    press(&mut h, "Done");
    let app = h.state_mut();
    assert_eq!((text(app, top), text(app, bottom)), ("The brwon".into(), "The cat xjqvzkwp".into()), "the undone change stays undone");
    assert_eq!(rows(app)[..before.len()], before[..]);
    assert_eq!(rows(app)[before.len()..], ["Spell Check"]);
    assert!(!app.session.redo(), "the new correction dropped the undone one");
}

#[test]
fn headless_changes_keep_one_spell_check_state_each() {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    s.execute("type.create", json!({"x": 4, "y": 32, "text": "Teh Teh"})).unwrap();
    let before = s.active().unwrap().history.entries().len();
    for start in [0, 4] {
        s.execute("edit.checkSpelling", json!({"action": "change", "start": start, "end": start + 3, "word": "Teh", "replace": "The"})).unwrap();
    }
    assert_eq!(s.active().unwrap().history.entries()[before..], ["Spell Check", "Spell Check"]);
}

#[test]
fn a_host_cancel_keeps_changes_but_a_reopened_run_has_its_own_state() {
    let (app, bottom, top) = two_layers("Teh dog");
    let mut h = open(app);
    let before = rows(h.state()).len();
    change(&mut h, "Change", "The");
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.cancel::<CheckSpellingDialog>(&ctx);
    h.run_steps(3);
    assert!(h.state().ui.type_panels.spell.is_none());
    assert_eq!(rows(h.state())[before..], ["Spell Check"]);
    reopen(h.state_mut());
    h.run_steps(3);
    change(&mut h, "Change", "The");
    press(&mut h, "Done");
    assert_eq!(rows(h.state())[before..], ["Spell Check", "Spell Check"]);
    assert!(h.state_mut().session.undo());
    assert_eq!((text(h.state(), top), text(h.state(), bottom)), ("The dog".into(), BOTTOM.into()));
}

#[test]
fn a_stale_run_edits_neither_document_and_records_the_current_all_layers_checkbox() {
    let (mut app, _, _) = two_layers("Teh dog");
    let duplicate = app.session.active().unwrap().doc.as_ref().clone();
    let second = app.session.add_document(duplicate, None);
    assert!(app.session.set_active(0));
    app.run("actions.record", json!({"name":"Stale spelling"})).unwrap();
    let mut h = open(app);
    assert!(h.state().framework.dialogs.get::<CheckSpellingDialog>().unwrap().all_layers_checked());
    let docs: Vec<_> = h.state().session.documents().iter().map(|st| (st.doc.clone(), st.history.entries())).collect();
    assert!(h.state_mut().session.set_active(second));
    change(&mut h, "Change All", "The");
    assert!(h.state().ui.status_error, "the stale spelling run is refused");
    assert_eq!(h.state().ui.status, "The active document changed while Check Spelling was open", "relisting must preserve the real refusal");
    (h.state_mut().ui.status, h.state_mut().ui.status_error) = (String::new(), false);
    let ctx = h.ctx.clone();
    let id = h.state().framework.dialogs.get::<CheckSpellingDialog>().unwrap().id();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "allLayers", json!(false)).unwrap();
    h.run_steps(3);
    assert!(h.state().ui.status_error);
    assert_eq!(h.state().ui.status, "The active document changed while Check Spelling was open");
    assert!(!h.state().ui.type_panels.spell.as_ref().unwrap().all_layers, "Done must record the current checkbox despite refusing the stale relist");
    press(&mut h, "Done");
    h.state_mut().run("actions.stop", json!({})).unwrap();
    let action = h.state().session.actions().list.action(0).unwrap();
    assert_eq!(action.steps, vec![ActionStep::new("edit.checkSpelling", json!({"allLayers":false}))]);
    assert_eq!(action.dialogs.iter().copied().collect::<Vec<_>>(), [0]);
    assert!(h.state().ui.type_panels.spell.is_none());
    for (st, (doc, history)) in h.state().session.documents().iter().zip(docs) {
        assert_eq!(st.doc.as_ref(), doc.as_ref(), "the stale Change All, checkbox and Done edit neither document");
        assert_eq!(st.history.entries(), history);
    }
}

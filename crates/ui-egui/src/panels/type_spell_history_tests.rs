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
fn changes_in_one_run_are_one_spell_check_state_and_one_undo_restores_every_layer() {
    let (app, bottom, top) = two_layers("Teh brwon brwon");
    let mut h = open(app);
    let before = rows(h.state());
    change(&mut h, "Change", "The");
    change(&mut h, "Change All", "brown");
    change(&mut h, "Change", "The");
    press(&mut h, "Done");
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
fn a_run_with_ignore_ignore_all_and_add_adds_no_state() {
    let (app, _, _) = two_layers("Teh brwon brwon xjqvzkwp");
    let mut h = open(app);
    let before = rows(h.state());
    // The highlight moves the active layer through the checked layers (#14188), which moves the revision on: compare
    // the layers themselves.
    let layers = h.state().session.active().unwrap().doc.layers.clone();
    press(&mut h, "Ignore");
    press(&mut h, "Ignore All");
    press(&mut h, "Add");
    press(&mut h, "Done");
    let app = h.state();
    assert!(app.ui.type_panels.spell.is_none());
    assert_eq!(rows(app), before);
    assert!(app.session.active().unwrap().doc.layers == layers, "the document did not change");
}

#[test]
fn each_run_is_a_state_of_its_own() {
    let (app, bottom, top) = two_layers("Teh dog");
    let mut h = open(app);
    let before = rows(h.state()).len();
    change(&mut h, "Change", "The");
    press(&mut h, "Done");
    reopen(h.state_mut());
    h.run_steps(3);
    change(&mut h, "Change", "The");
    press(&mut h, "Done");
    let app = h.state_mut();
    assert_eq!(rows(app)[before..], ["Spell Check", "Spell Check"]);
    assert!(app.session.undo());
    assert_eq!((text(app, top), text(app, bottom)), ("The dog".into(), BOTTOM.into()), "one undo takes back only the later run");
}

#[test]
fn an_edit_between_corrections_keeps_its_own_state() {
    let (app, _, top) = two_layers("Teh brwon");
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
}

#[test]
fn headless_changes_keep_one_spell_check_state_each() {
    let (mut app, bottom, top) = two_layers("Teh dog");
    let before = rows(&app).len();
    for layer in [top, bottom] {
        app.run("edit.checkSpelling", json!({"action": "change", "layer": layer.0, "start": 0, "end": 3, "word": "Teh", "replace": "The"})).unwrap();
    }
    assert_eq!(rows(&app)[before..], ["Spell Check", "Spell Check"]);
}

#[test]
fn recording_a_run_records_one_step_and_one_spell_check_state() {
    let (mut app, _, _) = two_layers("Teh brwon brwon");
    app.run("actions.record", json!({"name": "Spell"})).unwrap();
    let mut h = open(app);
    let before = rows(h.state()).len();
    change(&mut h, "Change", "The");
    change(&mut h, "Change All", "brown");
    press(&mut h, "Done");
    let app = h.state_mut();
    app.run("actions.stop", json!({})).unwrap();
    let action = app.session.actions().list.action(0).unwrap();
    assert_eq!(action.steps, vec![ActionStep::new("edit.checkSpelling", json!({"allLayers": true}))], "no coalesce key in the step");
    assert_eq!(action.dialogs.iter().copied().collect::<Vec<_>>(), [0]);
    assert_eq!(rows(app)[before..], ["Spell Check"]);
}

/// #5496: Escape, like the close box, is Done, so it keeps the run's changes as one state.
#[test]
fn escape_keeps_the_run_as_one_state() {
    let (app, _, top) = two_layers("Teh brwon");
    let mut h = open(app);
    let before = rows(h.state()).len();
    change(&mut h, "Change", "The");
    change(&mut h, "Change", "brown");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    let app = h.state();
    assert!(app.ui.type_panels.spell.is_none(), "Escape closed Check Spelling");
    assert_eq!(text(app, top), "The brown");
    assert_eq!(rows(app)[before..], ["Spell Check"]);
}

#[test]
fn an_undo_in_the_run_drops_that_change_and_leaves_one_state() {
    let (app, _, top) = two_layers("Teh brwon");
    let mut h = open(app);
    let before = rows(h.state());
    change(&mut h, "Change", "The");
    assert!(h.state_mut().session.undo());
    h.run_steps(1);
    change(&mut h, "Change", "brown");
    press(&mut h, "Done");
    let app = h.state_mut();
    assert_eq!(text(app, top), "Teh brown", "the undone change stays undone");
    assert_eq!(rows(app)[..before.len()], before[..]);
    assert_eq!(rows(app)[before.len()..], ["Spell Check"]);
    assert!(!app.session.redo(), "the new correction dropped the undone one");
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
fn a_stale_ordinary_run_cannot_change_another_document() {
    let (app, _, _) = two_layers("Teh dog");
    let mut h = open(app);
    let source = h.state().session.active().unwrap().doc.clone();
    let source_history = rows(h.state());
    let session = &mut h.state_mut().session;
    session.execute("file.new", json!({"width": 80, "height": 60, "name": "Other"})).unwrap();
    session.execute("type.create", json!({"x": 5, "y": 30, "text": "Teh other"})).unwrap();
    let other = session.active().unwrap().doc.clone();
    let other_history = session.active().unwrap().history.entries();
    change(&mut h, "Change All", "The");
    assert_eq!(h.state().session.documents()[0].doc.as_ref(), source.as_ref());
    assert_eq!(h.state().session.documents()[0].history.entries(), source_history);
    assert_eq!(h.state().session.documents()[1].doc.as_ref(), other.as_ref());
    assert_eq!(h.state().session.documents()[1].history.entries(), other_history);
    assert!(h.state().ui.status_error, "the stale spelling run is refused");
    assert_eq!(h.state().ui.status, "The active document changed while Check Spelling was open", "relisting must preserve the real refusal");
    press(&mut h, "Done");
}

#[test]
fn a_refused_relist_preserves_misspellings_when_the_original_document_returns() {
    let (app, _, _) = two_layers("Teh dog");
    let mut h = open(app);
    let before = h.state().framework.dialogs.get::<CheckSpellingDialog>().unwrap().items().to_vec();
    assert!(!before.is_empty());
    h.state_mut().session.execute("file.new", json!({"width": 80, "height": 60, "name": "Other"})).unwrap();
    change(&mut h, "Change All", "The");
    assert!(h.state().ui.status_error);
    assert_eq!(h.state().framework.dialogs.get::<CheckSpellingDialog>().unwrap().items(), before.as_slice());
    assert!(h.state_mut().session.set_active(0));
    h.run_steps(3);
    let dialog = h.state().framework.dialogs.get::<CheckSpellingDialog>().expect("the spelling run remains open");
    assert!(dialog.current().is_some(), "remaining misspellings must not become a completed run");
    assert_eq!(dialog.items(), before.as_slice());
}

#[test]
fn a_stale_run_records_the_current_all_layers_checkbox_without_editing_either_document() {
    let (mut app, _, _) = two_layers("Teh dog");
    let duplicate = app.session.active().unwrap().doc.as_ref().clone();
    let second = app.session.add_document(duplicate, None);
    assert!(app.session.set_active(0));
    app.run("actions.record", json!({"name":"Stale spelling"})).unwrap();
    let mut h = open(app);
    assert!(h.state().framework.dialogs.get::<CheckSpellingDialog>().unwrap().all_layers_checked());
    let docs: Vec<_> = h.state().session.documents().iter().map(|st| (st.doc.clone(), st.history.entries())).collect();
    assert!(h.state_mut().session.set_active(second));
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
        assert_eq!(st.doc.as_ref(), doc.as_ref(), "the stale checkbox and Done edit neither document");
        assert_eq!(st.history.entries(), history);
    }
}

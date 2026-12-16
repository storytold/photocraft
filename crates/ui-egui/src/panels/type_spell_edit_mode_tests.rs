//! #14186: Check Spelling opened while editing type checks only that layer, from the caret to the end of its text
//! (no wrap) or only the selected text, with Check All Layers greyed and unticked; the edit stays on after Done.
//! Opened without an edit, it checks as before. The dialog is the hosted one, driven through its buttons.

use craft::ui::dialog::StackDialog as _;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::LayerId;
use serde_json::json;

use super::*;

type H = Harness<'static, Box<PhotocraftApp>>;

/// `text` on the active type layer, with "Teh other" on a type layer below it.
fn app_with(text: &str) -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 160, "background": "white"})).unwrap();
    app.run("type.create", json!({"x": 10, "y": 60, "text": "Teh other"})).unwrap();
    app.run("type.create", json!({"x": 10, "y": 120, "text": text})).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap();
    app.sync_views();
    (app, id)
}

/// Edits the active type layer with the selection `anchor..caret` (a caret when they are equal).
fn edit(app: &mut PhotocraftApp, anchor: usize, caret: usize) {
    let ctx = app.ctx().clone();
    crate::type_tool::edit_active(app, &ctx).unwrap();
    let ed = app.ui.text_edit.as_mut().expect("the edit is open");
    (ed.anchor, ed.caret) = (anchor, caret);
}

/// The dialog host of `app`, with Edit > Check Spelling... chosen from the menu.
fn open(mut app: Box<PhotocraftApp>) -> H {
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "edit.checkSpelling", json!({})).unwrap();
    let mut h = Harness::builder().with_context(ctx).with_size(egui::vec2(1000.0, 700.0)).build_ui_state(|ui, app| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(3);
    h
}

fn press(h: &mut H, button: &str) {
    h.get_by_label(button).click();
    h.run_steps(3);
}

fn dialog(h: &H) -> &CheckSpellingDialog {
    h.state().framework.dialogs.get::<CheckSpellingDialog>().expect("the Check Spelling dialog is open")
}

fn words(h: &H) -> Vec<String> {
    dialog(h).items().iter().map(|item| item.word.clone()).collect()
}

/// The measured case: the caret after "quick" checks only "brwn", not "Teh" before it nor the other layer.
#[test]
fn a_caret_checks_from_it_to_the_end_of_the_edited_layer() {
    let (mut app, id) = app_with("Teh quick brwn fox");
    edit(&mut app, 9, 9);
    let mut h = open(app);
    assert_eq!(words(&h), ["brwn"], "only the word after the caret, in the edited layer");
    assert!(dialog(&h).items().iter().all(|item| item.object == id.0));
    press(&mut h, "Ignore");
    assert!(h.query_all_by_label("Spell check complete.").next().is_some(), "no wrap to the start: the check is complete");
}

/// The measured case: "Teh qu" selected checks only "Teh".
#[test]
fn a_selection_checks_only_the_selected_text() {
    let (mut app, _) = app_with("Teh quick brwn fox");
    edit(&mut app, 0, 6);
    let h = open(app);
    assert_eq!(words(&h), ["Teh"]);
}

/// A correction that makes the selected text longer keeps the selection's end with the text after it.
#[test]
fn a_change_inside_the_selection_keeps_its_end_with_the_text() {
    let (mut app, id) = app_with("brwn quik Teh");
    // "brwn quik" selected.
    edit(&mut app, 0, 9);
    let mut h = open(app);
    assert_eq!(words(&h), ["brwn", "quik"]);
    let ctx = h.ctx.clone();
    let dialog_id = dialog(&h).id();
    h.state_mut().framework.dialogs.set_json_field(&ctx, dialog_id, "changeTo", json!("brown brown")).unwrap();
    h.run_steps(1);
    press(&mut h, "Change");
    assert_eq!(text_of(h.state(), id.0), "brown brown quik Teh");
    assert_eq!(words(&h), ["quik"], "the rest of the selection, and not \"Teh\" after it");
}

/// Check All Layers is greyed and unticked, cannot be turned on, and its remembered state is kept; Done leaves the
/// edit on with the last word selected.
#[test]
fn check_all_layers_is_greyed_and_the_edit_stays_on_after_done() {
    let (mut app, id) = app_with("Teh quick brwn fox");
    app.ui.type_panels.spell_all_layers = Some(true);
    edit(&mut app, 9, 9);
    let session = app.ui.text_edit.as_ref().unwrap().session.clone();
    let mut h = open(app);
    let fields = dialog(&h).json_fields().unwrap();
    assert_eq!(fields["allLayers"], json!(false), "shown unticked");
    let ctx = h.ctx.clone();
    let dialog_id = dialog(&h).id();
    assert!(h.state_mut().framework.dialogs.set_json_field(&ctx, dialog_id, "allLayers", json!(true)).is_err(), "and cannot be turned on");
    h.run_steps(3);
    assert_eq!(words(&h), ["brwn"], "the check stays in the edited text");
    press(&mut h, "Done");
    let app = h.state();
    assert!(app.ui.type_panels.spell.is_none());
    assert_eq!(app.ui.type_panels.spell_all_layers, Some(true), "the remembered state is unchanged");
    let ed = app.ui.text_edit.as_ref().expect("the edit stays on after Done");
    assert_eq!((ed.layer, ed.session.as_str()), (id.0, session.as_str()), "the same edit");
    assert_eq!((ed.anchor.min(ed.caret), ed.anchor.max(ed.caret)), (10, 14), "with the last word shown selected");
}

/// Without an edit the check covers the layers as before: Check All Layers on lists both layers' words.
#[test]
fn without_an_edit_the_check_is_as_before() {
    let (mut app, _) = app_with("Teh quick brwn fox");
    app.ui.type_panels.spell_all_layers = Some(true);
    let h = open(app);
    let mut listed = words(&h);
    listed.sort();
    assert_eq!(listed, ["Teh", "Teh", "brwn"]);
    assert_eq!(dialog(&h).json_fields().unwrap()["allLayers"], json!(true));
}

/// The engine refuses a range outside the layer's text, and one without a layer id.
#[test]
fn a_range_outside_the_text_is_refused() {
    let (mut app, id) = app_with("Teh fox");
    assert!(app.run("edit.checkSpelling", json!({"action": "list", "layer": id.0, "range": [2, 99]})).is_err());
    assert!(app.run("edit.checkSpelling", json!({"action": "list", "layer": id.0, "range": [5, 2]})).is_err());
    assert!(app.run("edit.checkSpelling", json!({"action": "list", "range": [0, 3]})).is_err());
    let listed = app.run("edit.checkSpelling", json!({"action": "list", "layer": id.0, "range": [0, 7]})).unwrap();
    assert_eq!(listed["count"], json!(1), "the whole text as a range lists its one misspelling");
}

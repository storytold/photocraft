//! #14186: Check Spelling opened while editing type checks only that layer, from the caret to the end of its text (no
//! wrap) or only the selected text, with Check All Layers greyed and unticked and its remembered state kept; the edit
//! stays on after Done. Opened without an edit, it checks as before. The dialog is opened from the menu and driven
//! through its buttons.

use craft::text::ui::spelling::CheckSpellingDialog;
use craft::ui::dialog::StackDialog as _;
use egui::accesskit::{Role, Toggled};
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerId;
use serde_json::{Value, json};

use super::*;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The whole app with "Teh other" on a type layer and `text` on the active type layer above it.
fn harness(text: &str) -> (H, LayerId, LayerId) {
    let mut h = Harness::builder().with_size(vec2(1600.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.run("file.new", json!({"width": 400, "height": 200, "background": "white"})).unwrap();
        app
    });
    let other = h.state_mut().run("type.create", json!({"x": 10, "y": 60, "text": "Teh other", "size": 20})).unwrap()["layer"].as_u64().unwrap();
    let edited = h.state_mut().run("type.create", json!({"x": 10, "y": 140, "text": text, "size": 20})).unwrap()["layer"].as_u64().unwrap();
    h.run_steps(3);
    (h, LayerId(edited), LayerId(other))
}

/// Edits the active type layer with the selection `anchor..caret` (a caret when they are equal).
fn edit(h: &mut H, anchor: usize, caret: usize) {
    let ctx = h.ctx.clone();
    crate::type_tool::edit_active(h.state_mut(), &ctx).unwrap();
    h.run_steps(3);
    let ed = h.state_mut().ui.text_edit.as_mut().expect("the edit is open");
    (ed.anchor, ed.caret) = (anchor, caret);
}

/// Edit › Check Spelling…, as the menu runs it.
fn open(h: &mut H) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.checkSpelling", json!({})).unwrap();
    h.run_steps(4);
}

fn dialog(h: &H) -> &CheckSpellingDialog {
    h.state().framework.dialogs.get::<CheckSpellingDialog>().expect("the Check Spelling dialog is open")
}

fn words(h: &H) -> Vec<String> {
    dialog(h).items().iter().map(|item| item.word.clone()).collect()
}

fn press(h: &mut H, button: &str) {
    h.get_by_label(button).click();
    h.run_steps(3);
}

/// The measured case: with the caret after "quick", only "brwn" comes up, not "Teh" before the caret nor the other
/// layer's "Teh"; after it the check is complete, without wrapping to the start.
#[test]
fn a_caret_checks_from_it_to_the_end_of_the_edited_layer() {
    let (mut h, edited, _) = harness("Teh quick brwn fox");
    edit(&mut h, 9, 9);
    open(&mut h);
    assert_eq!(words(&h), ["brwn"], "only the word after the caret, in the edited layer");
    assert!(dialog(&h).items().iter().all(|item| item.object == edited.0));
    press(&mut h, "Ignore");
    assert!(dialog(&h).current().is_none(), "no wrap to the text before the caret or to the other layer");
}

/// The measured case: with "Teh qu" selected, only "Teh" comes up; "brwn" after the selection does not.
#[test]
fn a_selection_checks_only_the_selected_text() {
    let (mut h, _, _) = harness("Teh quick brwn fox");
    edit(&mut h, 0, 6);
    open(&mut h);
    assert_eq!(words(&h), ["Teh"]);
}

/// A correction that makes the selected text longer keeps the end of the selection with the text after it: the rest
/// of the selection is still checked, and the text after it still is not.
#[test]
fn a_longer_correction_keeps_the_end_of_the_selection_with_the_text() {
    let (mut h, edited, _) = harness("brwn quik Teh");
    // "brwn quik" selected.
    edit(&mut h, 0, 9);
    open(&mut h);
    assert_eq!(words(&h), ["brwn", "quik"]);
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.get_mut::<CheckSpellingDialog>().unwrap().set_json_field(&ctx, "changeTo", json!("brown brown")).unwrap();
    h.run_steps(1);
    press(&mut h, "Change");
    assert_eq!(text_of(h.state(), edited.0), "brown brown quik Teh");
    assert_eq!(words(&h), ["quik"], "the rest of the selection, and not \"Teh\" after it");
}

/// Check All Layers is greyed and unticked, takes no input, and keeps its remembered state (on, the menu's default)
/// through a correction's new search.
#[test]
fn check_all_layers_is_greyed_unticked_and_keeps_its_state() {
    let (mut h, _, _) = harness("Teh quick brwn fox");
    edit(&mut h, 0, 0);
    open(&mut h);
    let check = h.get_by_role_and_label(Role::CheckBox, "Check All Layers");
    assert_ne!(check.accesskit_node().toggled(), Some(Toggled::True), "shown unticked");
    assert!(check.accesskit_node().is_disabled(), "and greyed");
    assert_eq!(dialog(&h).json_fields().unwrap()["allLayers"], json!(false), "automation reads it as shown");
    let ctx = h.ctx.clone();
    let refused = h.state_mut().framework.dialogs.get_mut::<CheckSpellingDialog>().unwrap().set_json_field(&ctx, "allLayers", json!(true));
    assert!(refused.is_err(), "it cannot be turned on");
    h.run_steps(3);
    assert_eq!(words(&h), ["Teh", "brwn"], "the check stays in the edited text");
    h.state_mut().framework.dialogs.get_mut::<CheckSpellingDialog>().unwrap().set_json_field(&ctx, "changeTo", json!("The")).unwrap();
    h.run_steps(1);
    press(&mut h, "Change");
    assert_eq!(words(&h), ["brwn"], "the new search after the correction stays in the edited text");
    assert!(dialog(&h).all_layers_checked(), "the remembered Check All Layers state is unchanged");
    assert_eq!(h.state().ui.type_panels.spell.as_ref().map(|spell| spell.all_layers), Some(true), "also in the session");
}

/// Done closes the dialog and leaves the same type edit open.
#[test]
fn the_edit_stays_on_after_done() {
    let (mut h, edited, _) = harness("Teh quick brwn fox");
    edit(&mut h, 9, 9);
    let session = h.state().ui.text_edit.as_ref().unwrap().session.clone();
    open(&mut h);
    press(&mut h, "Done");
    assert!(h.state().ui.type_panels.spell.is_none(), "the dialog closed");
    let ed = crate::type_tool::active_edit(h.state()).expect("the edit stays on after Done");
    assert_eq!((ed.layer, ed.session.as_str()), (edited.0, session.as_str()), "the same edit");
}

/// Without an edit the check covers the layers as before: Check All Layers on and enabled, both layers' words.
#[test]
fn without_an_edit_the_check_is_as_before() {
    let (mut h, _, _) = harness("Teh quick brwn fox");
    open(&mut h);
    let mut listed = words(&h);
    listed.sort();
    assert_eq!(listed, ["Teh", "Teh", "brwn"]);
    assert_eq!(dialog(&h).json_fields().unwrap()["allLayers"], json!(true));
    assert!(!h.get_by_role_and_label(Role::CheckBox, "Check All Layers").accesskit_node().is_disabled());
}

/// The engine's `range`: only the words in it, refused outside the layer's text or without a layer.
#[test]
fn the_list_range_is_checked_against_the_layer_text() {
    let (mut h, edited, _) = harness("Teh fox brwn");
    let app: &mut PhotocraftApp = h.state_mut();
    let count = |app: &mut PhotocraftApp, range: Value| {
        app.run("edit.checkSpelling", json!({"action": "list", "layer": edited.0, "range": range})).map(|r| r["count"].clone())
    };
    assert_eq!(count(app, json!([0, 12])), Ok(json!(2)), "the whole text");
    assert_eq!(count(app, json!([4, 12])), Ok(json!(1)), "from a caret before \"fox\"");
    assert_eq!(count(app, json!([12, 12])), Ok(json!(0)), "a caret at the end checks nothing");
    assert!(count(app, json!([2, 99])).is_err(), "past the end of the text");
    assert!(count(app, json!([5, 2])).is_err(), "start after end");
    assert!(count(app, json!([0])).is_err(), "not a pair");
    assert!(app.run("edit.checkSpelling", json!({"action": "list", "range": [0, 3]})).is_err(), "without a layer");
}

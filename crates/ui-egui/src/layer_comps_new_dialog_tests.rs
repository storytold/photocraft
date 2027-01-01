//! #30474: the Layer Comps panel's Create new layer comp button opens the New Layer Comp dialog (Name, Apply To
//! Layers, Comment) instead of making the comp at once. OK makes the comp with the dialog's values as one history
//! step named Create New Layer Comp; Cancel makes nothing. The next dialog and Alt+click use the boxes of the last OK.
//! `layerComp.new` with explicit params still runs without a dialog, as Actions, the CLI and MCP send it.

use craft::behavior::dock::Action;
use egui::accesskit::Role;
use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use crate::PhotocraftApp;

const PANEL: &str = "layerComps";
const CREATE: &str = "Create new layer comp";

type H = Harness<'static, Box<PhotocraftApp>>;

/// The app with a 32 x 24 document and the Layer Comps panel open.
fn harness() -> H {
    let mut h = Harness::builder().with_size(vec2(1600.0, 1000.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 32, "height": 24})).unwrap();
        crate::panel_docking::apply(&mut app, vec![Action::set_iconic(PANEL.to_owned(), false), Action::resize_column(PANEL.to_owned(), 380.0)]).unwrap();
        crate::panel_docking::show_panel(&mut app, PANEL, Some(true)).unwrap();
        app
    });
    h.run_steps(6);
    h
}

fn comps(h: &H) -> Vec<photocraft_doc::LayerComp> {
    h.state().session.active().unwrap().doc.layer_comps.clone()
}

fn history_len(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

/// The values of the one open dialog, after a host pass has loaded them.
fn dialog_fields(h: &mut H) -> Option<Value> {
    crate::dialogs::testing::show(h.state_mut());
    let shown = h.state().framework.dialogs.open_dialogs();
    assert!(shown.len() <= 1, "at most one dialog is open");
    shown.first().map(|d| d.fields.clone().expect("the dialog lists its values"))
}

fn dialog_id(h: &H) -> craft::ui::dialog::DialogId {
    h.state().framework.dialogs.open_dialogs()[0].id
}

fn set(h: &mut H, key: &str, value: Value) {
    let id = dialog_id(h);
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value).unwrap();
}

fn ok(h: &mut H) -> Result<(), String> {
    let id = dialog_id(h);
    let r = crate::dialogs::testing::confirm(h.state_mut(), id);
    h.run_steps(2);
    r
}

fn cancel(h: &mut H) {
    let id = dialog_id(h);
    crate::dialogs::testing::cancel(h.state_mut(), id).unwrap();
    h.run_steps(2);
}

fn click_create(h: &mut H) {
    h.get_by_label(CREATE).click();
    h.run_steps(3);
}

fn alt_click_create(h: &mut H) {
    h.get_by_label(CREATE).click_modifiers(Modifiers::ALT);
    h.run_steps(3);
}

fn boxes(fields: &Value) -> [bool; 3] {
    ["visibility", "position", "appearance"].map(|k| fields[k].as_bool().unwrap_or_else(|| panic!("a {k} box")))
}

fn recorded(c: &photocraft_doc::LayerComp) -> [bool; 3] {
    [c.apply_visibility, c.apply_position, c.apply_appearance]
}

#[test]
fn the_button_opens_the_dialog_with_the_first_defaults_and_makes_nothing_yet() {
    let mut h = harness();
    let before = history_len(&h);
    click_create(&mut h);
    let fields = dialog_fields(&mut h).expect("the button opens the New Layer Comp dialog");
    assert_eq!(fields["name"], json!("Layer Comp 1"));
    assert_eq!(boxes(&fields), [true, false, false], "Visibility on, Position and Appearance off");
    assert_eq!(fields["comment"], json!(""));
    assert!(comps(&h).is_empty(), "nothing made before OK");
    assert_eq!(history_len(&h), before);
}

#[test]
fn cancel_makes_nothing() {
    let mut h = harness();
    let before = history_len(&h);
    click_create(&mut h);
    assert!(dialog_fields(&mut h).is_some());
    set(&mut h, "name", json!("Never"));
    cancel(&mut h);
    assert!(dialog_fields(&mut h).is_none());
    assert!(comps(&h).is_empty());
    assert_eq!(history_len(&h), before, "no history state");
}

#[test]
fn ok_makes_the_comp_with_the_dialogs_values_selected_and_applied_as_one_step() {
    let mut h = harness();
    h.state_mut().run("layerComp.new", json!({"name": "First"})).unwrap();
    let before = history_len(&h);
    click_create(&mut h);
    assert!(dialog_fields(&mut h).is_some());
    set(&mut h, "name", json!("Night"));
    set(&mut h, "visibility", json!(false));
    set(&mut h, "position", json!(true));
    set(&mut h, "comment", json!("two\nlines"));
    ok(&mut h).unwrap();
    assert!(dialog_fields(&mut h).is_none(), "OK closes the dialog");
    let all = comps(&h);
    assert_eq!(all.len(), 2);
    let made = all.last().expect("the new comp goes to the end of the list");
    assert_eq!(made.name, "Night");
    assert_eq!(made.comment, "two\nlines");
    assert_eq!(recorded(made), [false, true, false]);
    let st = h.state().session.active().unwrap();
    assert_eq!(st.doc.last_applied_comp, Some(made.id), "it has the apply marker");
    assert_eq!(st.history.past_len(), before + 1, "one history state");
    assert_eq!(st.history.current_label(), "Create New Layer Comp");
    assert_eq!(crate::panels::comps_ui::target(h.state()), Some(made.id), "it is the selected comp");
}

#[test]
fn an_empty_name_and_no_boxes_are_accepted() {
    let mut h = harness();
    click_create(&mut h);
    assert!(dialog_fields(&mut h).is_some());
    set(&mut h, "name", json!(""));
    set(&mut h, "visibility", json!(false));
    ok(&mut h).unwrap();
    let all = comps(&h);
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].name, "");
    assert_eq!(recorded(&all[0]), [false, false, false]);
}

#[test]
fn the_next_dialog_starts_with_the_boxes_of_the_last_ok_not_of_a_cancelled_one() {
    let mut h = harness();
    click_create(&mut h);
    assert!(dialog_fields(&mut h).is_some());
    set(&mut h, "visibility", json!(false));
    set(&mut h, "appearance", json!(true));
    ok(&mut h).unwrap();

    click_create(&mut h);
    let fields = dialog_fields(&mut h).unwrap();
    assert_eq!(boxes(&fields), [false, false, true], "the boxes of the last OK");
    set(&mut h, "position", json!(true));
    set(&mut h, "appearance", json!(false));
    cancel(&mut h);

    click_create(&mut h);
    let fields = dialog_fields(&mut h).unwrap();
    assert_eq!(boxes(&fields), [false, false, true], "a cancelled dialog stores nothing");
    assert_eq!(fields["comment"], json!(""), "the comment starts empty each time");
}

#[test]
fn alt_click_makes_the_comp_without_the_dialog_with_the_remembered_boxes() {
    let mut h = harness();
    alt_click_create(&mut h);
    assert!(dialog_fields(&mut h).is_none(), "Alt+click opens no dialog");
    let all = comps(&h);
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].name, "Layer Comp 1");
    assert_eq!(recorded(&all[0]), [true, false, false], "the first dialog's boxes before any OK");

    click_create(&mut h);
    assert!(dialog_fields(&mut h).is_some());
    set(&mut h, "position", json!(true));
    ok(&mut h).unwrap();

    alt_click_create(&mut h);
    let all = comps(&h);
    assert_eq!(all.len(), 3);
    let made = all.last().unwrap();
    assert_eq!(made.name, "Layer Comp 3");
    assert_eq!(recorded(made), [true, true, false], "the boxes of the last OK");
    assert_eq!(h.state().session.active().unwrap().doc.last_applied_comp, Some(made.id));
    assert_eq!(crate::panels::comps_ui::target(h.state()), Some(made.id));
}

#[test]
fn enter_in_the_comment_adds_a_line_and_keeps_the_dialog_open() {
    let mut h = harness();
    click_create(&mut h);
    assert!(dialog_fields(&mut h).is_some());
    // The Name field reports a text input too; Comment is the tallest one.
    let comment =
        |h: &H| h.query_all_by_role(Role::MultilineTextInput).map(|n| n.rect()).max_by(|a, b| a.height().total_cmp(&b.height())).expect("the Comment field");
    let at = comment(&h).center();
    h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    h.event(egui::Event::Text("one".into()));
    h.run_steps(1);
    h.key_press(Key::Enter);
    h.run_steps(1);
    h.event(egui::Event::Text("two".into()));
    h.run_steps(2);
    let fields = dialog_fields(&mut h).expect("Enter in Comment does not close the dialog");
    assert_eq!(fields["comment"], json!("one\ntwo"));
    assert!(comps(&h).is_empty());
}

#[test]
fn the_default_name_does_not_reuse_a_deleted_comps_number() {
    let mut h = harness();
    let app = h.state_mut();
    app.run("layerComp.new", json!({})).unwrap();
    app.run("layerComp.new", json!({})).unwrap();
    app.run("layerComp.delete", json!({"comp": "Layer Comp 1"})).unwrap();
    app.run("layerComp.new", json!({})).unwrap();
    // The highest number deleted too.
    app.run("layerComp.delete", json!({"comp": "Layer Comp 3"})).unwrap();
    let names: Vec<String> = comps(&h).iter().map(|c| c.name.clone()).collect();
    assert_eq!(names, ["Layer Comp 2"]);
    click_create(&mut h);
    assert_eq!(dialog_fields(&mut h).expect("the dialog")["name"], json!("Layer Comp 4"));
    cancel(&mut h);
    h.state_mut().run("layerComp.new", json!({})).unwrap();
    assert_eq!(comps(&h).last().unwrap().name, "Layer Comp 4", "the command's default name skips deleted numbers too");
}

/// Today's behaviour, which this change keeps: explicit params make the comp at once, without a dialog, and a box
/// left out still defaults to on (only the dialog starts with Position and Appearance off).
#[test]
fn the_command_with_explicit_params_runs_without_a_dialog() {
    let mut h = harness();
    let r = h.state_mut().run("layerComp.new", json!({"name": "Scripted", "comment": "c", "position": false})).unwrap();
    h.run_steps(2);
    assert!(dialog_fields(&mut h).is_none(), "no dialog");
    let all = comps(&h);
    assert_eq!(all.len(), 1);
    assert_eq!(r["comp"], json!(all[0].id));
    assert_eq!((all[0].name.as_str(), all[0].comment.as_str()), ("Scripted", "c"));
    assert_eq!(recorded(&all[0]), [true, false, true]);
}

/// Not measured (a length limit of the name field): today's behaviour, no limit, is kept. A long name reaches the
/// comp whole through the command.
#[test]
fn a_long_name_is_kept_whole_by_the_command() {
    let mut h = harness();
    let long = "Ä".repeat(300);
    h.state_mut().run("layerComp.new", json!({"name": long})).unwrap();
    assert_eq!(comps(&h)[0].name, long);
}

/// Not measured (a length limit of the name field): the dialog adds none either, also past the 1024 characters a
/// single-line field keeps by default.
#[test]
fn a_long_name_is_kept_whole_by_the_dialog() {
    let mut h = harness();
    let long = "Ä".repeat(2000);
    click_create(&mut h);
    assert!(dialog_fields(&mut h).is_some());
    h.run_steps(2);
    // Typed over the Name field's text, which the dialog opens focused and selected: the field's own limit applies.
    h.event(egui::Event::Text(long.clone()));
    h.run_steps(2);
    assert_eq!(dialog_fields(&mut h).expect("the dialog")["name"].as_str().map(|n| n.chars().count()), Some(2000), "the field keeps every character");
    ok(&mut h).unwrap();
    assert_eq!(comps(&h)[0].name, long);
}

/// The dialog belongs to the document it opened on: after another document is activated OK is refused and nothing is
/// made in either document.
#[test]
fn switching_documents_refuses_ok() {
    let mut h = harness();
    click_create(&mut h);
    assert!(dialog_fields(&mut h).is_some());
    h.state_mut().run("file.new", json!({"width": 16, "height": 16})).unwrap();
    assert!(ok(&mut h).is_err(), "OK is refused");
    assert!(comps(&h).is_empty(), "the other document gets no comp");
    h.state_mut().session.set_active(0);
    assert!(comps(&h).is_empty(), "nor the first");
}

/// Not measured (whether the boxes are kept over a restart): the boxes of an OK are kept for the app run only, so a new
/// app (a new egui context) opens with the first defaults again. Today nothing is stored at all.
#[test]
fn a_new_app_run_starts_with_the_first_boxes() {
    let mut first = harness();
    click_create(&mut first);
    assert!(dialog_fields(&mut first).is_some());
    set(&mut first, "position", json!(true));
    ok(&mut first).unwrap();
    drop(first);
    let mut second = harness();
    click_create(&mut second);
    assert_eq!(boxes(&dialog_fields(&mut second).expect("the dialog")), [true, false, false]);
}

/// CodeRabbit: a comp numbered with the largest number leaves no next one; the default name is then the first number
/// no comp uses, never a second comp with the same name.
#[test]
fn the_default_name_after_the_largest_number_is_not_a_duplicate() {
    let mut h = harness();
    h.state_mut().run("layerComp.new", json!({"name": format!("Layer Comp {}", u32::MAX)})).unwrap();
    h.state_mut().run("layerComp.new", json!({})).unwrap();
    let names: Vec<String> = comps(&h).iter().map(|c| c.name.clone()).collect();
    assert_eq!(names, [format!("Layer Comp {}", u32::MAX), "Layer Comp 1".to_string()]);
}

/// A job or a smart-object update that visits another document and puts the user's back doesn't refuse OK: the dialog
/// checks which document is active, and the comp is made in the one it opened on.
#[test]
fn another_document_activated_and_left_again_does_not_refuse_ok() {
    let mut h = harness();
    click_create(&mut h);
    assert!(dialog_fields(&mut h).is_some());
    h.state_mut().run("file.new", json!({"width": 16, "height": 16})).unwrap();
    h.state_mut().session.set_active(0);
    ok(&mut h).expect("OK is accepted on the document the dialog opened on");
    assert_eq!(comps(&h).iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Layer Comp 1"]);
    h.state_mut().session.set_active(1);
    assert!(comps(&h).is_empty(), "the other document gets no comp");
}

/// An undone comp is still in the history's redo states: the next default name doesn't use its number.
#[test]
fn the_default_name_skips_an_undone_comps_number() {
    let mut h = harness();
    h.state_mut().run("layerComp.new", json!({})).unwrap();
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert!(comps(&h).is_empty(), "the comp is undone");
    click_create(&mut h);
    assert_eq!(dialog_fields(&mut h).expect("the dialog")["name"], json!("Layer Comp 2"));
}

/// Today's behaviour, kept: a named `layerComp.new` without a document is refused, not run.
#[test]
fn a_named_comp_without_a_document_is_refused() {
    let mut s = photocraft_engine::Session::new();
    assert!(s.execute("layerComp.new", json!({"name": "Named"})).is_err());
    assert!(s.execute("layerComp.new", json!({})).is_err());
}

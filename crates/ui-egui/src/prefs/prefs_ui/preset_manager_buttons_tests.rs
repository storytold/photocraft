//! #26025: the Preset Manager's buttons are Done, Load… / Save Set… and Rename… / Delete. Save Set…, Rename… and Delete
//! are greyed while nothing is selected; Rename… opens a name dialog over the selected preset, and after Rename… or
//! Delete nothing is selected. Done closes it and keeps every edit, with no History step.

use craft::ui::dialog::DialogId;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::{NAME, load_names};
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// A document with Edit › Presets › Preset Manager… open on Tools.
fn manager() -> (H, DialogId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    let ctx = app.ctx().clone();
    let reply = crate::menus::invoke(&mut app, &ctx, "edit.presets.presetManager", json!({})).unwrap();
    let id = app.framework.dialogs.open_dialogs().into_iter().find(|d| reply["dialog"] == json!(d.id.value().to_string())).expect("the manager opened").id;
    let mut h = Harness::builder()
        .with_size(egui::vec2(1280.0, 800.0))
        .with_step_dt(1.0 / 60.0)
        .with_max_steps(64)
        .with_context(ctx)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    set(&mut h, id, "kind", json!("tools"));
    h.run_steps(4);
    assert!(load_names(h.state_mut(), "tools").len() >= 3, "the default tool presets");
    (h, id)
}

fn set(h: &mut H, id: DialogId, field: &str, value: Value) {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, field, value).unwrap_or_else(|e| panic!("{field}: {e}"));
}

/// The manager's fields as automation reads them.
fn fields(h: &H, id: DialogId) -> Value {
    h.state().framework.dialogs.open_dialogs().into_iter().find(|d| d.id == id).and_then(|d| d.fields).unwrap_or(Value::Null)
}

/// The rows the manager has selected.
fn selected(h: &H, id: DialogId) -> Vec<u64> {
    fields(h, id)["selected"].as_array().map(|rows| rows.iter().filter_map(Value::as_u64).collect()).unwrap_or_default()
}

/// The dialog button labelled `label`.
fn button<'a>(h: &'a H, label: &'a str) -> egui_kittest::Node<'a> {
    h.query_all_by_role_and_label(Role::Button, label).next().unwrap_or_else(|| panic!("the manager shows {label}"))
}

fn greyed(h: &H, label: &str) -> bool {
    button(h, label).accesskit_node().is_disabled()
}

/// The open name dialog of Rename….
fn name_dialog(h: &H) -> Option<DialogId> {
    h.state().framework.dialogs.open_dialogs().into_iter().find(|d| d.key.as_deref() == Some(NAME)).map(|d| d.id)
}

fn steps(h: &H) -> usize {
    h.state().session.active().unwrap().history.entries().len()
}

#[test]
fn the_buttons_are_done_load_save_set_rename_and_delete() {
    let (h, _) = manager();
    let order = ["Done", "Load…", "Save Set…", "Rename…", "Delete"];
    let rects: Vec<egui::Rect> = order.iter().map(|label| button(&h, label).rect()).collect();
    for (pair, labels) in rects.windows(2).zip(order.windows(2)) {
        let follows = pair[0].bottom() <= pair[1].top() || pair[0].right() <= pair[1].left();
        assert!(follows, "{} comes after {}", labels[1], labels[0]);
    }
    for absent in ["OK", "Cancel"] {
        assert!(h.query_all_by_role_and_label(Role::Button, absent).next().is_none(), "no {absent} button");
    }
}

#[test]
fn save_set_rename_and_delete_are_greyed_until_a_preset_is_selected() {
    let (mut h, id) = manager();
    for label in ["Save Set…", "Rename…", "Delete"] {
        assert!(greyed(&h, label), "{label} is greyed with nothing selected");
    }
    assert!(!greyed(&h, "Done") && !greyed(&h, "Load…"), "Done and Load… take a press");
    set(&mut h, id, "selected", json!([1]));
    h.run_steps(4);
    for label in ["Save Set…", "Rename…", "Delete"] {
        assert!(!greyed(&h, label), "{label} takes a press with a preset selected");
    }
    button(&h, "Save Set…").click();
    h.run_steps(4);
    assert!(h.state().ui.status_error);
    assert_eq!(h.state().ui.status, "Saving a set of presets is not supported yet.");
}

#[test]
fn rename_opens_the_name_dialog_and_cancel_keeps_the_name() {
    let (mut h, id) = manager();
    let before = load_names(h.state_mut(), "tools");
    set(&mut h, id, "selected", json!([1]));
    h.run_steps(4);
    button(&h, "Rename…").click();
    h.run_steps(4);
    let name = name_dialog(&h).expect("Rename… opens the name dialog");
    assert!(h.query_all_by_label("Tool Preset Name").next().is_some(), "the name dialog is titled for the kind");
    assert_eq!(fields(&h, name)["name"].as_str(), Some(before[1].as_str()), "the field holds the current name");
    assert!(selected(&h, id).is_empty(), "nothing is selected after Rename…");
    let ctx = h.ctx.clone();
    crate::dialogs::cancel(h.state_mut(), &ctx, name).unwrap();
    h.run_steps(4);
    assert!(name_dialog(&h).is_none());
    assert_eq!(load_names(h.state_mut(), "tools"), before, "Cancel keeps the old name");
}

#[test]
fn a_renamed_preset_keeps_240_characters() {
    let (mut h, id) = manager();
    set(&mut h, id, "selected", json!([0]));
    h.run_steps(4);
    button(&h, "Rename…").click();
    h.run_steps(4);
    let name = name_dialog(&h).expect("Rename… opens the name dialog");
    let long = "N".repeat(300);
    let limit = "N".repeat(240);
    assert_eq!(super::cut_name(&long), limit);
    let ctx = h.ctx.clone();
    let previous = fields(&h, name)["name"].clone();
    assert!(h.state_mut().framework.dialogs.set_json_field(&ctx, name, "name", json!(long)).is_err());
    assert_eq!(fields(&h, name)["name"], previous);
    set(&mut h, name, "name", json!(&limit));
    h.state_mut().run("layer.layerStyle.contours.new", json!({"contour": "Cone", "name": "Other library"})).unwrap();
    crate::dialogs::confirm(h.state_mut(), &ctx, name).unwrap();
    h.run_steps(4);
    let renamed = load_names(h.state_mut(), "tools")[0].clone();
    assert_eq!(renamed, limit);
}

#[test]
fn a_same_name_move_during_rename_or_delete_keeps_both_tools() {
    use photocraft_engine::presets::{PresetsExt, tools::ToolPreset};
    for (action, second) in [("Rename…", "crop"), ("Delete", "crop"), ("Delete", "brush")] {
        let (mut h, id) = manager();
        h.state_mut().session.presets_mut().tool_presets =
            ["brush", second].map(|tool| ToolPreset { name: "Twin".into(), tool: tool.into(), options: json!({}) }).into();
        set(&mut h, id, "kind", json!("tools"));
        h.run_steps(4);
        set(&mut h, id, "selected", json!([0]));
        h.run_steps(4);
        button(&h, action).click();
        h.run_steps(4);
        if action == "Rename…" {
            let name = name_dialog(&h).unwrap();
            set(&mut h, name, "name", json!("Changed"));
        }
        h.state_mut().run("edit.presets.presetManager", json!({"kind": "tools", "action": "move", "index": 0, "to": 1})).unwrap();
        button(&h, "OK").click();
        h.run_steps(4);
        let rows = &h.state().session.presets().tool_presets;
        assert_eq!(rows.iter().map(|r| (r.name.as_str(), r.tool.as_str())).collect::<Vec<_>>(), [("Twin", second), ("Twin", "brush")]);
    }
}

#[test]
fn an_empty_name_keeps_the_name_dialog_open() {
    let (mut h, id) = manager();
    let before = load_names(h.state_mut(), "tools");
    set(&mut h, id, "selected", json!([0]));
    h.run_steps(4);
    button(&h, "Rename…").click();
    h.run_steps(4);
    let name = name_dialog(&h).expect("Rename… opens the name dialog");
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, name, "name", json!("   ")).unwrap();
    assert!(crate::dialogs::confirm(h.state_mut(), &ctx, name).is_err(), "a blank name is refused");
    h.run_steps(4);
    assert_eq!(name_dialog(&h), Some(name), "the name dialog is still open");
    assert_eq!(load_names(h.state_mut(), "tools"), before);
}

#[test]
fn keyboard_deletion_uses_the_tool_preset_confirmation() {
    for (key, answer) in [(egui::Key::Delete, "Cancel"), (egui::Key::Backspace, "OK")] {
        let (mut h, id) = manager();
        let before = load_names(h.state_mut(), "tools");
        let row = format!("{}, ", before[1]);
        h.get_by_label_contains(&row).click();
        h.run_steps(4);
        assert_eq!(selected(&h, id), [1]);
        h.key_press(key);
        h.run_steps(4);
        assert_eq!(load_names(h.state_mut(), "tools"), before);
        button(&h, answer).click();
        h.run_steps(4);
        let mut expected = before;
        if answer == "OK" {
            expected.remove(1);
        }
        assert_eq!(load_names(h.state_mut(), "tools"), expected);
    }
}

#[test]
fn delete_removes_the_selected_presets_and_clears_the_selection() {
    let (mut h, id) = manager();
    let before = load_names(h.state_mut(), "tools");
    let history = steps(&h);
    set(&mut h, id, "selected", json!([0, 2]));
    h.run_steps(4);
    button(&h, "Delete").click();
    h.run_steps(4);
    assert_eq!(load_names(h.state_mut(), "tools"), before);
    button(&h, "OK").click();
    h.run_steps(4);
    let after = load_names(h.state_mut(), "tools");
    let mut expected = before.clone();
    expected.remove(2);
    expected.remove(0);
    assert_eq!(after, expected, "both selected tool presets are gone, the others kept in order");
    assert!(selected(&h, id).is_empty(), "nothing is selected after Delete");
    assert_eq!(fields(&h, id)["rows"], json!(after), "the list shows what is left");
    // Done closes the manager, keeps the edit and adds no History step.
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(2);
    assert!(h.state().framework.dialogs.open_dialogs().iter().all(|d| d.id != id), "Done closes the manager");
    assert_eq!(load_names(h.state_mut(), "tools"), after);
    assert_eq!(steps(&h), history, "no History step");
}

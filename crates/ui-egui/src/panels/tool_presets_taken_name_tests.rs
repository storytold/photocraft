//! #31407: a name another tool preset has is refused with an alert, each time, in Rename Tool Preset… and in New Tool
//! Preset…. The dialog stays open for another name, and the preset list is unchanged.

use craft::ui::dialog::{DialogId, StackDialog as _};
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::presets::{PresetsExt, tools::ToolPreset};
use serde_json::json;

use super::{TOOL_PRESET_NAME, ToolPresetNameAlert};
use crate::PhotocraftApp;
use crate::dialogs::alerts::prompt_tagged;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::preset_panels::new_tool_preset;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

const FIRST: &str = "Taken fixture five";
const SECOND: &str = "Taken fixture sixty ä";

fn harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.ui.tool = Tool::Brush;
    app.session.presets_mut().tool_presets = [FIRST, SECOND].map(|name| ToolPreset { name: name.into(), tool: "brush".into(), options: json!({}) }).into();
    let mut h = app_harness(app);
    h.run_steps(2);
    h
}

fn click(h: &mut H, at: Pos2, button: PointerButton) {
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(4);
}

fn key(h: &mut H, key: Key, modifiers: Modifiers) {
    h.key_press_modifiers(modifiers, key);
    h.run_steps(4);
}

fn type_text(h: &mut H, text: &str) {
    h.event(Event::Text(text.into()));
    h.run_steps(3);
}

fn names(h: &H) -> Vec<String> {
    h.state().session.presets().tool_presets.iter().map(|preset| preset.name.clone()).collect()
}

/// The open hosted dialog with the key `key`.
fn hosted(h: &H, key: &str) -> Option<DialogId> {
    let dialogs = &h.state().framework.dialogs;
    dialogs.stack().ids().find(|id| dialogs.get_by_id::<HostedParamDialog>(*id).is_some_and(|d| d.key() == Some(key)))
}

fn field(h: &H, id: DialogId) -> String {
    h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).and_then(|d| d.fields().text("name")).unwrap_or_default().to_owned()
}

/// The first shown node of `role` whose label holds `label`, inside `within` when given.
fn find(h: &H, role: Role, label: &str, within: Option<Rect>) -> Rect {
    h.query_all_by_role(role)
        .filter(|node| node.accesskit_node().label().is_some_and(|text| text.contains(label)))
        .map(|node| node.rect())
        .find(|rect| within.is_none_or(|outer| outer.contains(rect.center())))
        .unwrap_or_else(|| panic!("{role:?} {label:?} is shown"))
}

/// Opens the options bar's picker, and Rename Tool Preset… from the row menu of `preset`.
fn open_rename(h: &mut H, preset: &str) -> DialogId {
    if !h.state().ui.tool_preset_picker {
        let icon = h.query_all_by_label(Tool::Brush.label()).map(|n| n.rect()).min_by(|a, b| a.top().total_cmp(&b.top())).expect("the tool icon");
        click(h, icon.center(), PointerButton::Primary);
    }
    let picker = find(h, Role::Dialog, "Tool Preset Picker", None);
    let row = h.query_all_by_label_contains(preset).map(|n| n.rect()).find(|r| picker.contains(r.center())).expect("the preset's row");
    click(h, row.center(), PointerButton::Secondary);
    let rename = find(h, Role::MenuItem, "Rename Tool Preset", None);
    click(h, rename.center(), PointerButton::Primary);
    hosted(h, TOOL_PRESET_NAME).expect("Rename opens the Tool Preset Name dialog")
}

/// The alert is shown with the taken-name message, which names no command.
fn assert_taken_alert(h: &H, when: &str) {
    assert!(prompt_tagged::<ToolPresetNameAlert>(h.state()).is_some(), "{when}: an alert opens");
    assert!(h.query_all_by_label_contains("already exists").next().is_some(), "{when}: it says that the name is taken");
    assert!(!h.state().ui.status.contains("tool.presets"), "{when}: no command id in the status bar: {}", h.state().ui.status);
}

#[test]
fn renaming_to_a_taken_name_alerts_every_time_and_goes_back_to_the_dialog() {
    let mut h = harness();
    let before = names(&h);
    // Twice in one dialog, then again in a dialog opened anew.
    for opened in ["the first dialog", "a dialog opened again"] {
        let id = open_rename(&mut h, FIRST);
        for _ in 0..2 {
            key(&mut h, Key::A, Modifiers::COMMAND);
            type_text(&mut h, SECOND);
            assert_eq!(field(&h, id), SECOND, "{opened}: the keys reach the name field");
            key(&mut h, Key::Enter, Modifiers::NONE);
            assert_taken_alert(&h, opened);
            assert_eq!(names(&h), before, "{opened}: nothing is renamed");
            key(&mut h, Key::Enter, Modifiers::NONE);
            assert!(prompt_tagged::<ToolPresetNameAlert>(h.state()).is_none(), "{opened}: Enter answers the alert");
            assert_eq!(hosted(&h, TOOL_PRESET_NAME), Some(id), "{opened}: the rename dialog is back");
            assert_eq!(field(&h, id), FIRST, "{opened}: with the preset's own name");
        }
        crate::dialogs::testing::cancel(h.state_mut(), id).unwrap();
        h.run_steps(4);
    }

    // The name is selected after the alert: typing replaces it.
    let id = open_rename(&mut h, FIRST);
    key(&mut h, Key::A, Modifiers::COMMAND);
    type_text(&mut h, SECOND);
    key(&mut h, Key::Enter, Modifiers::NONE);
    key(&mut h, Key::Enter, Modifiers::NONE);
    type_text(&mut h, "Free name");
    assert_eq!(field(&h, id), "Free name", "typing replaces the selected name");
    key(&mut h, Key::Enter, Modifiers::NONE);
    assert!(hosted(&h, TOOL_PRESET_NAME).is_none(), "a free name closes the dialog");
    assert_eq!(names(&h), ["Free name", SECOND]);
}

#[test]
fn renaming_a_preset_to_its_own_name_is_no_conflict() {
    let mut h = harness();
    let before = names(&h);
    open_rename(&mut h, FIRST);
    key(&mut h, Key::Enter, Modifiers::NONE);
    assert!(hosted(&h, TOOL_PRESET_NAME).is_none(), "the dialog closes");
    assert!(prompt_tagged::<ToolPresetNameAlert>(h.state()).is_none());
    assert_eq!(names(&h), before);
}

#[test]
fn a_long_name_that_is_cut_to_a_taken_one_is_refused() {
    let mut h = harness();
    let cut = "x".repeat(photocraft_engine::presets::tools::MAX_TOOL_PRESET_NAME);
    h.state_mut().run("tool.presets.edit", json!({"action": "rename", "preset": SECOND, "name": cut})).unwrap();
    let before = names(&h);
    let id = open_rename(&mut h, FIRST);
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "name", json!(format!("{cut}more"))).unwrap();
    assert!(crate::dialogs::testing::confirm(h.state_mut(), id).is_err());
    h.run_steps(3);
    assert_taken_alert(&h, "a cut name");
    assert_eq!(names(&h), before);
}

#[test]
fn a_new_preset_with_a_taken_name_alerts_and_keeps_the_dialog() {
    let mut h = harness();
    let before = names(&h);
    let id = new_tool_preset::open(h.state_mut(), Tool::Brush).unwrap();
    h.run_steps(4);
    // Case does not make a new name free, also not outside ASCII.
    for taken in [SECOND.to_owned(), SECOND.to_uppercase()] {
        let ctx = h.ctx.clone();
        h.state_mut().framework.dialogs.set_json_field(&ctx, id, "name", json!(taken)).unwrap();
        h.run_steps(3);
        let ok = find(&h, Role::Button, "OK", None);
        click(&mut h, ok.center(), PointerButton::Primary);
        assert_taken_alert(&h, &taken);
        assert_eq!(names(&h), before, "{taken}: nothing is added");
        key(&mut h, Key::Enter, Modifiers::NONE);
        assert!(prompt_tagged::<ToolPresetNameAlert>(h.state()).is_none(), "{taken}: Enter answers the alert");
        assert_eq!(hosted(&h, new_tool_preset::KEY), Some(id), "{taken}: the dialog is still open");
    }
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "name", json!("Free name")).unwrap();
    h.run_steps(3);
    key(&mut h, Key::Enter, Modifiers::NONE);
    assert!(hosted(&h, new_tool_preset::KEY).is_none(), "a free name is saved");
    assert_eq!(names(&h).len(), before.len() + 1);
    assert!(names(&h).contains(&"Free name".to_owned()));
}

#[test]
fn a_name_taken_after_ok_was_accepted_is_refused() {
    let mut h = harness();
    let id = new_tool_preset::open(h.state_mut(), Tool::Brush).unwrap();
    h.run_steps(4);
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "name", json!("Shared")).unwrap();
    let dialogs = &mut h.state_mut().framework.dialogs;
    dialogs.confirm_by_id(&ctx, id);
    let result = dialogs.get_mut_by_id::<HostedParamDialog>(id).and_then(HostedParamDialog::take_ok).expect("the dialog files its OK");
    // A command adds the name between the dialog's OK and its result.
    h.state_mut().run("tool.presets.edit", json!({"action": "rename", "preset": SECOND, "name": "Shared"})).unwrap();
    let before = names(&h);
    new_tool_preset::run_ok(h.state_mut(), &ctx, result);
    h.run_steps(3);
    assert_taken_alert(&h, "a name taken meanwhile");
    assert_eq!(names(&h), before, "nothing is added");
}

#[test]
fn a_new_preset_with_a_long_name_cut_to_a_taken_one_is_refused() {
    let mut h = harness();
    let cut = "x".repeat(photocraft_engine::presets::tools::MAX_TOOL_PRESET_NAME);
    h.state_mut().run("tool.presets.edit", json!({"action": "rename", "preset": SECOND, "name": cut})).unwrap();
    let before = names(&h);
    let id = new_tool_preset::open(h.state_mut(), Tool::Brush).unwrap();
    h.run_steps(4);
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "name", json!(format!("{}MORE", cut.to_uppercase()))).unwrap();
    h.run_steps(3);
    let ok = find(&h, Role::Button, "OK", None);
    click(&mut h, ok.center(), PointerButton::Primary);
    assert_taken_alert(&h, "a cut new name");
    assert_eq!(names(&h), before, "nothing is added");
    assert_eq!(hosted(&h, new_tool_preset::KEY), Some(id), "the dialog is still open");
}

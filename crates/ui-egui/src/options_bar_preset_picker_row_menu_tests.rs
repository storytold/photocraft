//! #19787: a right-click on a row of the tool preset picker applies that preset, as a left click does, and opens New
//! Tool Preset…, Rename Tool Preset…, Delete Tool Preset and Convert to Brush Preset at the pointer while the picker
//! stays open. Escape closes only the menu; Rename opens the Tool Preset Name dialog over the open picker; a
//! right-click below the rows opens nothing.

use egui::accesskit::Role;
use egui::{Key, Modifiers, PointerButton, Pos2, Rect};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::presets::PresetsExt as _;
use photocraft_engine::presets::tools::ToolPreset;
use serde_json::json;

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

const PICKER: &str = "Tool Preset Picker";

/// The app with a new document and `tool` chosen.
fn harness(tool: Tool) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.ui.tool = tool;
    app_harness(app)
}

/// The options bar's tool icon: the highest node named after the tool (the toolbar's button for it is lower).
fn tool_icon(h: &H, tool: Tool) -> Rect {
    h.query_all_by_label(tool.label()).map(|n| n.rect()).min_by(|a, b| a.top().total_cmp(&b.top())).expect("the options bar's tool icon")
}

/// The picker's popover, while it is shown.
fn picker(h: &H) -> Option<Rect> {
    h.query_all_by_role(Role::Dialog).find(|n| n.accesskit_node().label().as_deref() == Some(PICKER)).map(|n| n.rect())
}

/// The picker's row of the preset `name`, inside the popover.
fn row(h: &H, name: &str) -> Rect {
    let popover = picker(h).expect("the picker is open");
    h.query_all_by_label_contains(name).map(|n| n.rect()).find(|r| popover.contains(r.center())).expect("the row inside the picker")
}

fn click(h: &mut H, at: Pos2, button: PointerButton) {
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(3);
}

/// The app with `tool` chosen and the picker open.
fn opened(tool: Tool) -> H {
    let mut h = harness(tool);
    let icon = tool_icon(&h, tool);
    click(&mut h, icon.center(), PointerButton::Primary);
    assert!(picker(&h).is_some(), "a click on the tool icon opens the picker");
    h
}

/// The rows of the open popup menus, as (label, enabled, rect).
fn menu_rows(h: &H) -> Vec<(String, bool, Rect)> {
    let is_row = |role: Role| matches!(role, Role::MenuItem | Role::MenuItemCheckBox | Role::MenuItemRadio);
    h.query_all_by_role(Role::Menu)
        .flat_map(|menu| {
            menu.children_recursive()
                .filter(|node| is_row(node.accesskit_node().role()))
                .map(|node| (node.accesskit_node().label().unwrap_or_default().to_string(), !node.accesskit_node().is_disabled(), node.rect()))
                .collect::<Vec<_>>()
        })
        .collect()
}

fn labels(h: &H) -> Vec<String> {
    menu_rows(h).into_iter().map(|(label, ..)| label).collect()
}

fn selected(h: &H) -> Option<String> {
    h.state().ui.presets_ui.selected.get("toolPresets").cloned()
}

fn gradient_style(h: &H) -> String {
    h.state().ui.tool_options.gradient_style.clone()
}

fn dialog_open(h: &H, title: &str) -> bool {
    h.query_all_by_role(Role::Dialog).any(|n| n.accesskit_node().label().as_deref() == Some(title))
}

#[test]
fn a_right_click_on_a_row_applies_the_preset_and_opens_its_menu_at_the_pointer() {
    let mut h = opened(Tool::Gradient);
    let before = gradient_style(&h);
    let ran = h.state().session.journal.len();
    let at = row(&h, "Reflected Gradient").center();
    click(&mut h, at, PointerButton::Secondary);
    assert_ne!(gradient_style(&h), before, "the preset applied");
    assert_eq!(selected(&h).as_deref(), Some("Reflected Gradient"), "the row is selected");
    let selects = h.state().session.journal[ran..].iter().filter(|(id, _)| id == "tool.presets.select").count();
    assert_eq!(selects, 1, "through the same command as a left click");
    assert_eq!(labels(&h), ["New Tool Preset…", "Rename Tool Preset…", "Delete Tool Preset", "Convert to Brush Preset"]);
    let first = menu_rows(&h)[0].2;
    assert!(
        (first.left() - at.x).abs() <= 12.0 && first.top() >= at.y - 12.0 && first.top() - at.y <= 24.0,
        "the menu opens at the pointer: {first:?} vs {at:?}"
    );
    assert!(picker(&h).is_some() && h.state().ui.tool_preset_picker, "the picker stays open");
}

#[test]
fn convert_to_brush_preset_is_greyed_for_a_preset_without_a_brush() {
    let mut h = opened(Tool::Gradient);
    let at = row(&h, "Radial Gradient").center();
    click(&mut h, at, PointerButton::Secondary);
    let rows = menu_rows(&h);
    let convert = rows.iter().find(|(label, ..)| label == "Convert to Brush Preset").expect("the Convert row");
    assert!(!convert.1, "greyed for a Gradient preset: {rows:?}");
    assert!(rows.iter().filter(|(label, ..)| label != "Convert to Brush Preset").all(|(_, on, _)| *on), "the other rows are live: {rows:?}");

    // A preset of the Brush tool converts.
    let mut h = harness(Tool::Brush);
    h.state_mut().session.presets_mut().tool_presets = vec![ToolPreset { name: "Row menu brush".into(), tool: "brush".into(), options: json!({}) }];
    let icon = tool_icon(&h, Tool::Brush);
    click(&mut h, icon.center(), PointerButton::Primary);
    let at = row(&h, "Row menu brush").center();
    click(&mut h, at, PointerButton::Secondary);
    let rows = menu_rows(&h);
    assert!(rows.iter().any(|(label, on, _)| label == "Convert to Brush Preset" && *on), "live for a Brush preset: {rows:?}");
}

#[test]
fn escape_closes_only_the_menu_and_the_picker_keeps_the_row_selected() {
    let mut h = opened(Tool::Gradient);
    let at = row(&h, "Reflected Gradient").center();
    click(&mut h, at, PointerButton::Secondary);
    assert!(!menu_rows(&h).is_empty(), "the menu is open");
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(menu_rows(&h).is_empty(), "Escape closes the menu");
    assert!(picker(&h).is_some() && h.state().ui.tool_preset_picker, "the picker stays open");
    assert_eq!(selected(&h).as_deref(), Some("Reflected Gradient"), "with the row selected");
}

#[test]
fn rename_opens_the_tool_preset_name_dialog_over_the_open_picker_and_cancel_leaves_it_unchanged() {
    let mut h = opened(Tool::Gradient);
    let at = row(&h, "Reflected Gradient").center();
    click(&mut h, at, PointerButton::Secondary);
    let rename = menu_rows(&h).into_iter().find(|(label, ..)| label == "Rename Tool Preset…").expect("the Rename row").2;
    click(&mut h, rename.center(), PointerButton::Primary);
    h.run_steps(4);
    assert!(dialog_open(&h, "Tool Preset Name"), "Rename opens the Tool Preset Name dialog");
    assert!(picker(&h).is_some() && h.state().ui.tool_preset_picker, "the picker stays open behind it");
    let names = |h: &H| h.state().session.presets().tool_presets.iter().map(|p| p.name.clone()).collect::<Vec<_>>();
    let before = names(&h);
    let cancel = h.query_all_by_role_and_label(Role::Button, "Cancel").map(|n| n.rect()).next().expect("the dialog's Cancel");
    click(&mut h, cancel.center(), PointerButton::Primary);
    h.run_steps(4);
    assert!(!dialog_open(&h, "Tool Preset Name"), "Cancel closes the dialog");
    assert!(picker(&h).is_some() && h.state().ui.tool_preset_picker, "the picker is still open");
    assert_eq!(names(&h), before, "nothing renamed");
    assert_eq!(selected(&h).as_deref(), Some("Reflected Gradient"), "the row stays selected");
}

#[test]
fn delete_asks_as_the_tool_presets_panel_does() {
    let mut h = opened(Tool::Gradient);
    let at = row(&h, "Reflected Gradient").center();
    click(&mut h, at, PointerButton::Secondary);
    let delete = menu_rows(&h).into_iter().find(|(label, ..)| label == "Delete Tool Preset").expect("the Delete row").2;
    let count = h.state().session.presets().tool_presets.len();
    click(&mut h, delete.center(), PointerButton::Primary);
    h.run_steps(4);
    assert!(dialog_open(&h, "Delete Tool Preset"), "the panel's confirmation opens");
    assert_eq!(h.state().session.presets().tool_presets.len(), count, "nothing deleted before the answer");
}

#[test]
fn a_right_click_below_the_rows_opens_nothing_and_keeps_the_picker_open() {
    let mut h = opened(Tool::Gradient);
    let click_row = row(&h, "Reflected Gradient").center();
    click(&mut h, click_row, PointerButton::Primary);
    let style = gradient_style(&h);
    let popover = picker(&h).expect("the picker is open");
    let check = h
        .query_all_by_role_and_label(Role::CheckBox, "Current Tool Only")
        .map(|n| n.rect())
        .find(|r| popover.contains_rect(*r))
        .expect("the picker's check box");
    let last_bottom =
        h.query_all_by_label_contains("Gradient Tool").map(|n| n.rect()).filter(|r| popover.contains_rect(*r)).map(|r| r.bottom()).fold(f32::MIN, f32::max);
    let below = Pos2::new(click_row.x, (last_bottom + check.top()) / 2.0);
    click(&mut h, below, PointerButton::Secondary);
    assert!(menu_rows(&h).is_empty(), "no menu opens");
    assert!(picker(&h).is_some() && h.state().ui.tool_preset_picker, "the picker stays open");
    assert_eq!(gradient_style(&h), style, "nothing applied");
    assert_eq!(selected(&h).as_deref(), Some("Reflected Gradient"), "the selection stays");
}

#[test]
fn picker_menu_targets_the_second_same_named_tool_preset() {
    let mut h = harness(Tool::Brush);
    h.state_mut().session.presets_mut().tool_presets = vec![
        ToolPreset { name: "Ink".into(), tool: "brush".into(), options: json!({"brush": {"size": 20.0}}) },
        ToolPreset { name: "Ink".into(), tool: "brush".into(), options: json!({"brush": {"size": 80.0}}) },
    ];
    let icon = tool_icon(&h, Tool::Brush);
    click(&mut h, icon.center(), PointerButton::Primary);
    let popover = picker(&h).expect("picker open");
    let mut rows: Vec<_> = h.query_all_by_label_contains("Ink").map(|n| n.rect()).filter(|r| popover.contains(r.center())).collect();
    rows.sort_by(|a, b| a.top().total_cmp(&b.top()));
    assert_eq!(rows.len(), 2);
    click(&mut h, rows[1].center(), PointerButton::Secondary);
    assert_eq!(selected(&h).as_deref(), Some(r#"tool-row:["Ink",1]"#));
    let convert = menu_rows(&h).into_iter().find(|(label, ..)| label == "Convert to Brush Preset").expect("convert menu");
    click(&mut h, convert.2.center(), PointerButton::Primary);
    assert_eq!(h.state().session.tools.presets.last().unwrap().brush.size, 80.0);
}

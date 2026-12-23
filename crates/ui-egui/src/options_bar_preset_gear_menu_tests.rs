//! #16797: the tool preset picker's gear button opens the Tool Presets panel menu's rows, without the dock's Close
//! rows and without shortcuts, with the panel menu's enabled and checked rules; a pick runs the panel menu's command
//! and keeps the picker open.

use egui::accesskit::Role;
use egui::{Modifiers, Pos2, Rect};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use craft::ui::dialog::StackDialog as _;

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

const PICKER: &str = "Tool Preset Picker";
const GEAR: &str = "Tool Preset Options";

/// The reference application's gear rows that the Tool Presets panel menu has today, in its order: #17820 (later)
/// added the preset set rows after Preset Manager….
const ROWS: [&str; 20] = [
    "New Tool Preset…",
    "Rename Tool Preset…",
    "Delete Tool Preset",
    "Sort by Tool",
    "Show All Tool Presets",
    "Show Current Tool Presets",
    "Text Only",
    "Small List",
    "Large List",
    "Reset Tool",
    "Reset All Tools",
    "Preset Manager…",
    "Reset Tool Presets…",
    "Load Tool Presets…",
    "Save Tool Presets…",
    "Replace Tool Presets…",
    "Convert to Brush Preset",
    "Convert All to Brush Presets…",
    "Print Size Presets",
    "Type Size Presets",
];

/// The app with a new document, `tool` chosen and the picker open.
fn opened(tool: Tool) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.ui.tool = tool;
    let mut h = app_harness(app);
    let icon = h.query_all_by_label(tool.label()).map(|n| n.rect()).min_by(|a, b| a.top().total_cmp(&b.top())).expect("the options bar's tool icon");
    click(&mut h, icon.center());
    assert!(picker(&h).is_some(), "the picker opened");
    h
}

/// The picker's popover, while it is shown.
fn picker(h: &H) -> Option<Rect> {
    h.query_all_by_role(Role::Dialog).find(|n| n.accesskit_node().label().as_deref() == Some(PICKER)).map(|n| n.rect())
}

fn click(h: &mut H, at: Pos2) {
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(3);
}

/// Current Tool Only, the Tool Presets panel's setting, as `ui.inspect` reports it.
fn only(h: &H) -> serde_json::Value {
    crate::panels::preset_panels::tool_presets::inspect_picker(h.state())["currentToolOnly"].clone()
}

/// Clicks the picker's gear button.
fn open_gear(h: &mut H) {
    let popover = picker(h).expect("the picker is open");
    let gear = h.query_all_by_label(GEAR).map(|n| n.rect()).find(|r| popover.contains_rect(*r)).expect("the gear inside the picker");
    click(h, gear.center());
}

/// The open gear menu's rows, top to bottom: (label, enabled, checked, shortcut). The menu bar's items stand above the
/// picker.
fn rows(h: &H) -> Vec<(String, bool, Option<bool>, Option<String>)> {
    let below = picker(h).expect("the picker is open").top();
    let mut nodes: Vec<_> = h
        .query_all_by_role(Role::MenuItem)
        .chain(h.query_all_by_role(Role::MenuItemRadio))
        .chain(h.query_all_by_role(Role::MenuItemCheckBox))
        .filter(|n| n.rect().top() >= below)
        .map(|n| {
            let node = n.accesskit_node();
            let checked = node.toggled().map(|t| t == egui::accesskit::Toggled::True);
            (n.rect().top(), (node.label().unwrap_or_default(), !node.is_disabled(), checked, node.data().keyboard_shortcut().map(str::to_owned)))
        })
        .collect();
    nodes.sort_by(|a, b| a.0.total_cmp(&b.0));
    nodes.into_iter().map(|(_, row)| row).collect()
}

/// Clicks the open menu's row `label`.
fn pick(h: &mut H, label: &str) {
    let at = h
        .query_all_by_label(label)
        .find(|n| matches!(n.accesskit_node().role(), Role::MenuItem | Role::MenuItemRadio | Role::MenuItemCheckBox))
        .unwrap_or_else(|| panic!("the menu row {label}"))
        .rect()
        .center();
    click(h, at);
}

#[test]
fn the_gear_lists_the_panel_menus_rows_in_order_without_close_or_shortcuts() {
    let mut h = opened(Tool::Gradient);
    open_gear(&mut h);
    let rows = rows(&h);
    let labels: Vec<&str> = rows.iter().map(|(label, ..)| label.as_str()).collect();
    assert_eq!(labels, ROWS, "the panel menu's rows, in the reference application's order");
    assert!(!labels.iter().any(|label| label.starts_with("Close")), "no Close or Close Tab Group");
    assert!(rows.iter().all(|(.., shortcut)| shortcut.is_none()), "no shortcuts: {rows:?}");
    let row = |label: &str| rows.iter().find(|(l, ..)| l == label).unwrap();
    assert!(!row("Rename Tool Preset…").1 && !row("Delete Tool Preset").1, "nothing selected: Rename and Delete are greyed");
    assert!(row("New Tool Preset…").1 && row("Reset Tool").1);
    assert_eq!(row("Show Current Tool Presets").2, Some(true), "Current Tool Only starts on");
    assert_ne!(row("Show All Tool Presets").2, Some(true), "Show All is not ticked");
}

#[test]
fn a_selected_row_enables_rename_and_delete() {
    let mut h = opened(Tool::Gradient);
    let popover = picker(&h).unwrap();
    let at = h.query_all_by_label_contains("Radial Gradient").map(|n| n.rect()).find(|r| popover.contains(r.center())).expect("the row").center();
    click(&mut h, at);
    open_gear(&mut h);
    let rows = rows(&h);
    let enabled = |label: &str| rows.iter().find(|(l, ..)| l == label).is_some_and(|(_, on, ..)| *on);
    assert!(enabled("Rename Tool Preset…") && enabled("Delete Tool Preset"), "{rows:?}");
    pick(&mut h, "Rename Tool Preset…");
    h.run_steps(4);
    crate::dialogs::testing::show(h.state_mut());
    let dialog = h.state().framework.dialogs.get::<craft::ui::patterns::form_dialogs::HostedParamDialog>().expect("Rename opens a dialog");
    assert_eq!(dialog.key(), Some("toolPresets.name"), "the panel menu's Tool Preset Name dialog");
}

#[test]
fn a_pick_keeps_the_picker_open_and_updates_it() {
    let mut h = opened(Tool::Gradient);
    assert_eq!(only(&h), true);
    open_gear(&mut h);
    pick(&mut h, "Show All Tool Presets");
    assert_eq!(only(&h), false, "Show All turns Current Tool Only off, as in the panel");
    let popover = picker(&h).expect("the picker stays open");
    let others = h
        .query_all_by_label_contains(", ")
        .filter(|n| popover.contains(n.rect().center()))
        .filter_map(|n| n.accesskit_node().label())
        .filter(|label| !label.ends_with("Gradient Tool"))
        .count();
    assert!(others > 0, "the list shows the other tools' presets at once");
    open_gear(&mut h);
    let checked = rows(&h).into_iter().find(|(l, ..)| l == "Show All Tool Presets").and_then(|(_, _, checked, _)| checked);
    assert_eq!(checked, Some(true), "the menu follows");
}

#[test]
fn convert_to_brush_preset_follows_the_selected_preset_s_tool() {
    let mut h = opened(Tool::Brush);
    h.state_mut().run("tool.presets.new", json!({"name": "Gear Brush", "tool": "brush"})).unwrap();
    h.run_steps(3);
    let popover = picker(&h).unwrap();
    open_gear(&mut h);
    let convert = |h: &H| rows(h).into_iter().find(|(l, ..)| l == "Convert to Brush Preset").map(|(_, on, ..)| on);
    assert_eq!(convert(&h), Some(false), "no row selected: greyed");
    // Close the menu, select the new row, open it again.
    h.event(egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
    h.run_steps(3);
    let at = h.query_all_by_label_contains("Gear Brush").map(|n| n.rect()).find(|r| popover.contains(r.center())).expect("the row").center();
    click(&mut h, at);
    if rows(&h).is_empty() {
        open_gear(&mut h);
    }
    assert_eq!(convert(&h), Some(true), "a Brush preset converts");
    let before = h.state().session.tools.presets.len();
    pick(&mut h, "Convert to Brush Preset");
    assert_eq!(h.state().session.tools.presets.len(), before + 1, "the brush preset is added");
    assert!(picker(&h).is_some(), "the picker stays open");
}

//! #16796: a click on the options bar's tool icon opens the tool preset picker under it. It lists the Tool Presets
//! panel's presets, filtered by the panel's Current Tool Only; a click on a row applies the preset and keeps the picker
//! open, a double click applies it and closes the picker.

use egui::Key;
use egui::accesskit::Role;
use egui::{Modifiers, Pos2, Rect};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::state::Tool;

#[path = "options_bar_preset_picker_click_outside_tests.rs"]
mod options_bar_preset_picker_click_outside_tests;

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
fn row(h: &H, name: &str) -> Option<Rect> {
    let popover = picker(h)?;
    h.query_all_by_label_contains(name).map(|n| n.rect()).find(|r| popover.contains(r.center()))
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

fn double_click(h: &mut H, at: Pos2) {
    h.hover_at(at);
    h.run_steps(1);
    for _ in 0..2 {
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            h.run_steps(1);
        }
    }
    h.run_steps(3);
}

/// The app with `tool` chosen and the picker open.
fn opened(tool: Tool) -> H {
    let mut h = harness(tool);
    let icon = tool_icon(&h, tool);
    click(&mut h, icon.center());
    h
}

fn gradient_style(h: &H) -> String {
    h.state().ui.tool_options.gradient_style.clone()
}

#[test]
fn a_click_on_the_tool_icon_opens_the_picker_under_it_and_a_second_click_or_escape_closes_it() {
    let mut h = harness(Tool::Gradient);
    assert!(picker(&h).is_none(), "closed until the icon is clicked");
    let icon = tool_icon(&h, Tool::Gradient);
    click(&mut h, icon.center());
    let popover = picker(&h).expect("a click on the tool icon opens the picker");
    assert!(popover.top() >= icon.bottom(), "the picker hangs below the icon: {popover:?} vs {icon:?}");
    assert!((popover.left() - icon.left()).abs() <= 1.0, "left edges aligned: {popover:?} vs {icon:?}");
    assert!(h.state().ui.tool_preset_picker);

    let style = gradient_style(&h);
    click(&mut h, icon.center());
    assert!(picker(&h).is_none(), "a second click closes it");
    click(&mut h, icon.center());
    assert!(picker(&h).is_some());
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(picker(&h).is_none() && !h.state().ui.tool_preset_picker, "Escape closes it");
    assert_eq!(gradient_style(&h), style, "closing changes nothing");
}

#[test]
fn the_arrow_toggles_the_picker_and_reports_its_expanded_state() {
    let mut h = harness(Tool::Gradient);
    let opener = |h: &H| {
        let button =
            h.query_all_by_label(Tool::Gradient.label()).min_by(|a, b| a.rect().top().total_cmp(&b.rect().top())).expect("the options bar's picker button");
        (button.rect(), button.accesskit_node().data().is_expanded())
    };
    let (button, expanded) = opener(&h);
    assert_eq!(expanded, Some(false));
    let arrow = Pos2::new(button.right() - button.width() * 0.15, button.center().y);
    click(&mut h, arrow);
    assert!(picker(&h).is_some());
    assert_eq!(opener(&h).1, Some(true));
    click(&mut h, arrow);
    assert!(picker(&h).is_none());
    assert_eq!(opener(&h).1, Some(false));
}

#[test]
fn the_rows_are_the_tool_presets_and_current_tool_only_filters_them() {
    let mut h = opened(Tool::Gradient);
    assert!(row(&h, "Radial Gradient").is_some() && row(&h, "Reflected Gradient").is_some(), "the Gradient tool's presets are listed");
    assert!(row(&h, "Hexagon").is_none(), "Current Tool Only starts on and hides the other tools' presets");
    let popover = picker(&h).unwrap();
    let check = h
        .query_all_by_role_and_label(Role::CheckBox, "Current Tool Only")
        .map(|n| n.rect())
        .find(|r| popover.contains_rect(*r))
        .expect("the picker's check box");
    click(&mut h, check.center());
    let popover = picker(&h).expect("the picker stays open");
    let others = h
        .query_all_by_label_contains(", ")
        .filter(|n| popover.contains(n.rect().center()))
        .filter_map(|n| n.accesskit_node().label())
        .filter(|label| !label.ends_with("Gradient Tool"))
        .count();
    assert!(others > 0, "with Current Tool Only off, the other tools' presets are listed");
    let shared = crate::panels::preset_panels::tool_presets::inspect_picker(h.state())["currentToolOnly"].clone();
    assert_eq!(shared, false, "the check box is the Tool Presets panel's setting");
}

#[test]
fn a_click_on_a_row_applies_the_preset_and_keeps_the_picker_open() {
    let mut h = opened(Tool::Gradient);
    let before = gradient_style(&h);
    let at = row(&h, "Reflected Gradient").expect("the row").center();
    click(&mut h, at);
    assert_ne!(gradient_style(&h), before, "the preset applied");
    assert_eq!(h.state().ui.presets_ui.selected.get("toolPresets").map(String::as_str), Some("Reflected Gradient"), "as a pick in the panel does");
    assert!(picker(&h).is_some(), "the picker stays open");
}

#[test]
fn a_double_click_on_a_row_applies_the_preset_and_closes_the_picker() {
    let mut h = opened(Tool::Gradient);
    let before = gradient_style(&h);
    let at = row(&h, "Radial Gradient").expect("the row").center();
    double_click(&mut h, at);
    assert_ne!(gradient_style(&h), before, "the preset applied");
    assert!(!h.state().ui.tool_preset_picker, "the picker closed");
    h.run_steps(4);
    assert!(picker(&h).is_none(), "the picker is gone");
    assert!(!h.query_all_by_role(Role::TextInput).any(|n| n.accesskit_node().is_focused()), "no rename started");
}

#[test]
fn a_double_click_on_a_row_applies_the_preset_once() {
    let mut h = opened(Tool::Gradient);
    let ran = h.state().session.journal.len();
    let at = row(&h, "Radial Gradient").expect("the row").center();
    double_click(&mut h, at);
    let selects = h.state().session.journal[ran..].iter().filter(|(id, _)| id == "tool.presets.select").count();
    assert_eq!(selects, 1, "one double click, one apply");
}

#[test]
fn the_picker_closes_when_the_options_bar_is_hidden_and_stays_closed_when_it_returns() {
    let mut h = opened(Tool::Gradient);
    assert!(picker(&h).is_some());
    h.state_mut().ui.panels.options_bar = false;
    h.run_steps(4);
    assert!(!h.state().ui.tool_preset_picker, "not drawn, so not open");
    let inspected = crate::panels::preset_panels::tool_presets::inspect_picker(h.state());
    assert_eq!(inspected["open"], false, "ui.inspect reports it closed: {inspected}");
    h.state_mut().ui.panels.options_bar = true;
    h.run_steps(4);
    assert!(picker(&h).is_none(), "the bar comes back without the picker");
}

#[test]
fn ui_set_refuses_to_open_the_picker_while_the_options_bar_is_hidden() {
    let mut h = harness(Tool::Gradient);
    let ctx = h.ctx.clone();
    let call = |h: &mut H, params: Value| {
        let (req, _rx) = crate::control::ControlRequest::new("ui.set", params);
        match crate::control::handle(h.state_mut(), &ctx, &req) {
            crate::control::Reply::Done(v) => v,
            _ => panic!("ui.set: expected an immediate reply"),
        }
    };
    h.state_mut().ui.panels.options_bar = false;
    h.run_steps(2);
    let refused = call(&mut h, json!({"toolPresetPicker": true}));
    assert_eq!(refused["ok"], false, "{refused}");
    assert!(!h.state().ui.tool_preset_picker, "nothing was applied");
    assert_eq!(call(&mut h, json!({"toolPresetPicker": false}))["ok"], true, "closing is always accepted");
    h.state_mut().ui.panels.options_bar = true;
    h.run_steps(2);
    assert_eq!(call(&mut h, json!({"toolPresetPicker": true}))["ok"], true);
}

#[test]
fn a_tool_without_presets_shows_the_empty_notice() {
    let h = opened(Tool::Brush);
    let popover = picker(&h).expect("the picker opens for a tool without presets");
    let notice = h.query_all_by_label_contains("No Tool Presets Defined for Current Tool.").map(|n| n.rect()).find(|r| popover.contains_rect(*r));
    assert!(notice.is_some(), "the empty notice shows inside the picker");
}

#[test]
fn the_access_tree_and_the_control_channel_report_the_picker() {
    let mut h = harness(Tool::Gradient);
    let ctx = h.ctx.clone();
    let call = |h: &mut H, method: &str, params: Value| {
        let (req, _rx) = crate::control::ControlRequest::new(method, params);
        match crate::control::handle(h.state_mut(), &ctx, &req) {
            crate::control::Reply::Done(v) => v,
            _ => panic!("{method}: expected an immediate reply"),
        }
    };
    assert_eq!(call(&mut h, "ui.inspect", json!({}))["result"]["toolPresetPicker"]["open"], false);
    assert_eq!(call(&mut h, "ui.set", json!({"toolPresetPicker": true}))["ok"], true);
    h.run_steps(4);
    let popover = picker(&h).expect("the control channel opens the picker, a dialog in the access tree");
    let rows: Vec<String> =
        h.query_all_by_label_contains("Gradient Tool").filter(|n| popover.contains_rect(n.rect())).filter_map(|n| n.accesskit_node().label()).collect();
    assert!(rows.iter().any(|label| label.starts_with("Radial Gradient")), "each row is named after its preset and tool: {rows:?}");
    let inspected = call(&mut h, "ui.inspect", json!({}))["result"]["toolPresetPicker"].clone();
    assert_eq!(inspected["open"], true);
    let listed: Vec<&str> = inspected["presets"].as_array().unwrap().iter().filter_map(|p| p["name"].as_str()).collect();
    assert!(listed.contains(&"Radial Gradient") && !listed.contains(&"Hexagon"), "{inspected}");
    assert_eq!(call(&mut h, "ui.set", json!({"toolPresetPicker": false}))["ok"], true);
    h.run_steps(4);
    assert!(picker(&h).is_none());
}

/// The control channel applies a row as docs/control-protocol.md says: `ui.click {label}` with the row's accessible
/// name, `<preset>, <tool>`, clicks it through its own action.
#[test]
fn the_control_channel_applies_a_row_by_its_accessible_name() {
    let mut h = harness(Tool::Gradient);
    let ctx = h.ctx.clone();
    craft::ui::runtime::windows::WindowHost::of(&ctx).keep_access_trees();
    let call = |h: &mut H, method: &str, params: Value| {
        let (req, _rx) = crate::control::ControlRequest::new(method, params.clone());
        crate::control::handle(h.state_mut(), &ctx, &req)
    };
    assert!(matches!(call(&mut h, "ui.set", json!({"toolPresetPicker": true})), crate::control::Reply::Done(_)));
    h.run_steps(4);
    let before = gradient_style(&h);
    match call(&mut h, "ui.click", json!({"label": "Reflected Gradient, Gradient Tool"})) {
        crate::control::Reply::AfterInput => {}
        crate::control::Reply::Done(v) => panic!("ui.click by the row's name was refused: {v}"),
        _ => panic!("ui.click: expected to wait for input"),
    }
    h.run_steps(4);
    assert_ne!(gradient_style(&h), before, "the preset applied");
    assert!(picker(&h).is_some(), "the picker stays open");
}

/// The node named `label` inside the picker.
fn in_picker<'a>(h: &'a H, label: &'a str) -> egui_kittest::Node<'a> {
    let popover = picker(h).expect("the picker is open");
    h.query_all_by_label(label).find(|n| popover.contains_rect(n.rect())).unwrap_or_else(|| panic!("{label} inside the picker"))
}

/// The tooltip a hover over `at` shows on the node named `label`: its access description, none when empty.
fn tooltip(h: &mut H, at: Pos2, label: &str, highest: bool) -> Option<String> {
    h.hover_at(at);
    h.run_steps(30);
    let nodes = h.query_all_by_label(label);
    let node = if highest { nodes.min_by(|a, b| a.rect().top().total_cmp(&b.rect().top())) } else { nodes.into_iter().find(|n| n.rect().contains(at)) };
    node.and_then(|n| n.accesskit_node().description()).filter(|d| !d.is_empty())
}

#[test]
fn the_gear_and_new_buttons_stand_right_of_the_list_and_only_new_has_a_tooltip() {
    let mut h = opened(Tool::Gradient);
    let popover = picker(&h).expect("the picker is open");
    let gear = in_picker(&h, "Tool Preset Options").rect();
    let new = in_picker(&h, "Create new tool preset").rect();
    let list = row(&h, "Radial Gradient").expect("a row");
    assert!(gear.left() >= list.right() && new.left() >= list.right(), "the buttons stand right of the list: {gear:?} {new:?} vs {list:?}");
    assert!(gear.bottom() <= new.top(), "the gear sits above New: {gear:?} vs {new:?}");
    assert!(popover.contains_rect(gear) && popover.contains_rect(new), "both inside the picker");

    assert_eq!(tooltip(&mut h, gear.center(), "Tool Preset Options", false), None, "the gear has no tooltip");
    assert_eq!(tooltip(&mut h, new.center(), "Create new tool preset", false).as_deref(), Some("Create new tool preset"));
    let icon = tool_icon(&h, Tool::Gradient);
    assert_eq!(tooltip(&mut h, icon.center(), Tool::Gradient.label(), true), None, "the picker button has no tooltip");
}

#[test]
fn new_opens_the_panels_new_tool_preset_dialog_with_its_default_name() {
    use crate::panels::preset_panels::new_tool_preset;
    use craft::ui::dialog::StackDialog as _;
    use craft::ui::patterns::form_dialogs::HostedParamDialog;
    use photocraft_engine::presets::PresetsExt as _;
    let name = |h: &H| {
        let dialogs = &h.state().framework.dialogs;
        let id = dialogs
            .stack()
            .ids()
            .find(|id| dialogs.get_by_id::<HostedParamDialog>(*id).is_some_and(|d| d.key().is_some_and(new_tool_preset::owns)))
            .expect("the New Tool Preset dialog is open");
        crate::new_layer_ui::testing::fields(h.state(), id).text("name").map(str::to_owned).expect("its name")
    };
    let mut h = opened(Tool::RectMarquee);
    let before = h.state().session.presets().tool_presets.len();
    let at = in_picker(&h, "Create new tool preset").rect().center();
    click(&mut h, at);
    let from_picker = name(&h);
    assert_eq!(h.state().session.presets().tool_presets.len(), before, "New asks for a name first and adds nothing yet");

    // The Tool Presets panel menu's New Tool Preset… on the same app state.
    let mut panel = harness(Tool::RectMarquee);
    let ctx = panel.ctx.clone();
    let _ = crate::panels::preset_browser::tool_presets_run(panel.state_mut(), &ctx, &crate::panels::preset_browser::ToolPresetsCommand::New.into());
    panel.run_steps(4);
    assert_eq!(from_picker, name(&panel), "the same dialog and default name as the panel's New");
    assert!(from_picker.starts_with(Tool::RectMarquee.label()), "named after the tool: {from_picker}");
}

//! #31474: a right-click on a Tool Presets row selects the row and applies its preset, as a click does, and opens New
//! Tool Preset…, Rename Tool Preset…, Delete Tool Preset and Convert to Brush Preset. Rename opens the Tool Preset Name
//! dialog. Every row acts on the preset the menu was opened on.

use craft::ui::patterns::form_dialogs::{FieldValue, HostedParamDialog};
use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, Pos2, Rect};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::presets::{PresetsExt, tools::ToolPreset};
use serde_json::json;

use crate::input::shortcut_dispatch::tests::app_harness;
use crate::{PhotocraftApp, Services, Tool};

const PEN: &str = "Pen Shape Layer";
const ELLIPSE: &str = "Ellipse Work Path";
const CROP: &str = "Crop Keeping Pixels";
const BRUSH: &str = "Row menu brush";
/// A preset whose stored brush cannot be read, so it cannot be applied.
const BROKEN: &str = "Row menu broken brush";

type H = Harness<'static, Box<PhotocraftApp>>;

/// The floating Tool Presets panel with the presets of every tool, "Pen Shape Layer" clicked.
fn panel() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    let presets = &mut app.session.presets_mut().tool_presets;
    presets.retain(|preset| [PEN, ELLIPSE, CROP].contains(&preset.name.as_str()));
    assert_eq!(presets.len(), 3, "the default set has the presets these tests click");
    presets.push(ToolPreset { name: BRUSH.into(), tool: "brush".into(), options: json!({}) });
    presets.push(ToolPreset { name: BROKEN.into(), tool: "brush".into(), options: json!({"brush": {"size": "wide"}}) });
    super::remember_current_tool_only(&mut app, false);
    let mut h = app_harness(app);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.toolPresets", json!({"show": true})).unwrap();
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.window", json!({"panel": "toolPresets", "native": false})).unwrap();
    h.run_steps(6);
    let at = row(&h, PEN).center();
    click(&mut h, at, PointerButton::Primary);
    assert_eq!((h.state().ui.tool, selected(&h).as_deref()), (Tool::Pen, Some(PEN)));
    h
}

fn row(h: &H, name: &str) -> Rect {
    h.get_by_label_contains(name).rect()
}

fn click(h: &mut H, at: Pos2, button: PointerButton) {
    h.event(Event::PointerMoved(at));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(3);
}

fn right_click(h: &mut H, name: &str) {
    let at = row(h, name).center();
    click(h, at, PointerButton::Secondary);
}

fn choose(h: &mut H, item: &str) {
    let at = h.get_by_role_and_label(Role::MenuItem, item).rect().center();
    click(h, at, PointerButton::Primary);
    h.run_steps(4);
}

/// The open menu's rows, as (label, enabled).
fn menu_rows(h: &H) -> Vec<(String, bool)> {
    h.query_all_by_role(Role::Menu)
        .flat_map(|menu| {
            menu.children_recursive()
                .filter(|node| node.accesskit_node().role() == Role::MenuItem)
                .map(|node| (node.accesskit_node().label().unwrap_or_default().to_string(), !node.accesskit_node().is_disabled()))
                .collect::<Vec<_>>()
        })
        .collect()
}

fn selected(h: &H) -> Option<String> {
    h.state().ui.presets_ui.selected.get("toolPresets").cloned()
}

fn history(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

/// The name the open Tool Preset Name dialog shows.
fn dialog_name(h: &H) -> Option<String> {
    match h.state().framework.dialogs.get::<HostedParamDialog>()?.fields().get("name")? {
        FieldValue::Text(name) => Some(name.clone()),
        _ => None,
    }
}

#[test]
fn a_right_click_applies_the_row_and_opens_the_whole_menu() {
    let mut h = panel();
    let steps = history(&h);
    let ran = h.state().session.journal.len();
    right_click(&mut h, ELLIPSE);
    assert_eq!((h.state().ui.tool, selected(&h).as_deref()), (Tool::EllipseShape, Some(ELLIPSE)), "the row is selected and its tool chosen");
    let selects = h.state().session.journal[ran..].iter().filter(|(id, _)| id == "tool.presets.select").count();
    assert_eq!(selects, 1, "applied once, by the command a click runs");
    assert_eq!(history(&h), steps, "no history state");
    let rows = menu_rows(&h);
    let labels: Vec<&str> = rows.iter().map(|(label, _)| label.as_str()).collect();
    assert_eq!(labels, ["New Tool Preset…", "Rename Tool Preset…", "Delete Tool Preset", "Convert to Brush Preset"]);
    assert_eq!(rows.iter().map(|(_, on)| *on).collect::<Vec<_>>(), [true, true, true, false], "Convert is grey for a shape preset");
}

#[test]
fn a_right_click_on_a_crop_preset_starts_no_crop() {
    let mut h = panel();
    right_click(&mut h, CROP);
    assert_eq!((h.state().ui.tool, selected(&h).as_deref()), (Tool::Crop, Some(CROP)));
    assert!(!crate::crop_ui::pending(h.state()), "the crop waits for the user");
}

#[test]
fn rename_opens_the_name_dialog_on_the_clicked_row() {
    let mut h = panel();
    right_click(&mut h, ELLIPSE);
    choose(&mut h, "Rename Tool Preset…");
    assert_eq!(dialog_name(&h).as_deref(), Some(ELLIPSE));
}

/// A preset that cannot be applied leaves the other row selected; its menu must not rename or delete that one.
#[test]
fn the_menu_of_a_preset_that_does_not_apply_acts_on_that_preset() {
    let mut h = panel();
    right_click(&mut h, BROKEN);
    assert_eq!((h.state().ui.tool, selected(&h).as_deref()), (Tool::Pen, Some(PEN)), "the preset does not apply");
    choose(&mut h, "Rename Tool Preset…");
    assert_eq!(dialog_name(&h).as_deref(), Some(BROKEN));

    let mut h = panel();
    right_click(&mut h, BROKEN);
    choose(&mut h, "Delete Tool Preset");
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(4);
    let names: Vec<&str> = h.state().session.presets().tool_presets.iter().map(|preset| preset.name.as_str()).collect();
    assert_eq!(names, [CROP, PEN, ELLIPSE, BRUSH], "only the clicked preset is deleted");
    assert_eq!(selected(&h).as_deref(), Some(PEN), "the other preset stays selected");
}

/// Right-clicking a Gradient preset applies its gradient, which is a write to the presets but no change of the list.
#[test]
fn the_menu_works_on_a_gradient_preset_whose_right_click_changes_the_gradient() {
    let mut h = panel();
    let presets = h.state_mut().session.presets_mut();
    let mut gradient = presets.gradient.clone();
    gradient.name = "Row menu ramp".into();
    let options = json!({"gradient": gradient});
    presets.tool_presets.push(ToolPreset { name: "Row menu gradient".into(), tool: "gradient".into(), options });
    h.run_steps(4);
    right_click(&mut h, "Row menu gradient");
    assert_eq!(h.state().session.presets().gradient, gradient, "the right-click applies it");
    choose(&mut h, "Rename Tool Preset…");
    assert_eq!(dialog_name(&h).as_deref(), Some("Row menu gradient"));
}

/// The middle one of three presets of a name has its menu open when the first is deleted from outside.
#[test]
fn a_menu_opened_before_the_rows_moved_acts_on_none_of_them() {
    let mut h = panel();
    let ink = |tool: &str| ToolPreset { name: "Ink".into(), tool: tool.into(), options: json!({}) };
    h.state_mut().session.presets_mut().tool_presets = vec![ink("brush"), ink("eraser"), ink("pen")];
    h.run_steps(4);
    right_click(&mut h, "Ink, Eraser");
    let item = h.get_by_role_and_label(Role::MenuItem, "Rename Tool Preset…").rect().center();
    h.state_mut().run("tool.presets.edit", json!({"action": "delete", "preset": "Ink", "occurrence": 0})).unwrap();
    h.run_steps(2);
    click(&mut h, item, PointerButton::Primary);
    h.run_steps(4);
    assert_eq!(dialog_name(&h), None, "the menu was opened on another row");
    assert_eq!(h.state().session.presets().tool_presets, [ink("eraser"), ink("pen")]);
}

#[test]
fn convert_from_the_row_menu_adds_the_brush_preset() {
    let mut h = panel();
    right_click(&mut h, BRUSH);
    choose(&mut h, "Convert to Brush Preset");
    let brushes = h.state_mut().run("brush.presets.list", json!({})).unwrap().to_string();
    assert!(brushes.contains(BRUSH), "the brush preset is in the library");
}

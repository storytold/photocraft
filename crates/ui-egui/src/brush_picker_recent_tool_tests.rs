//! #25077: the picker's recent row holds 7 entries; each keeps the tip, the size it was used at and the tool it was
//! used in (tooltip "Name (Tool Name)", the tool's icon), and a click on one applies that tip at that size and
//! switches to its tool, keeping the picker open.

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::rig::{Rig, bar, canvas, click_at, names, open_chip, picker_open};
use crate::PhotocraftApp;
use crate::state::Tool;

/// Uses preset `name` at `size` in the current tool, as a frame notes it.
fn use_brush(h: &mut Rig, name: &str, size: u32) {
    h.state_mut().run("tools.setBrush", json!({"preset": name})).unwrap();
    h.state_mut().run("tools.setBrush", json!({"brush": {"size": size}})).unwrap();
    h.run_steps(3);
}

/// Chooses `tool` the way the toolbar does.
fn choose(h: &mut Rig, tool: Tool) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, &crate::tool_shortcuts::id(tool), json!({})).unwrap();
    h.run_steps(3);
}

/// The rect of the recent tile named `name` (its accessible name starts with it).
fn tile(h: &Rig, name: &str) -> egui::Rect {
    h.root()
        .children_recursive()
        .find(|node| node.accesskit_node().label().is_some_and(|label| label.starts_with(name)))
        .unwrap_or_else(|| panic!("the recent tile {name}: {:?}", names(h)))
        .rect()
}

fn preset_names(app: &PhotocraftApp) -> Vec<String> {
    app.session.tools.presets.iter().map(|p| p.name.clone()).collect()
}

#[test]
fn the_row_holds_seven_entries() {
    let mut h = canvas(Tool::Brush);
    let n = preset_names(h.state());
    for name in n.iter().take(10) {
        use_brush(&mut h, name, 20);
    }
    assert_eq!(h.state().ui.brush_picker_state.recent.len(), 7, "the reference application's row holds seven");
}

#[test]
fn an_entry_keeps_its_size_and_tool_and_names_the_tool() {
    let mut h = canvas(Tool::Eraser);
    use_brush(&mut h, "Hard Round", 100);
    choose(&mut h, Tool::Brush);
    use_brush(&mut h, "Soft Round", 13);
    let entry = &h.state().ui.brush_picker_state.recent[1];
    assert_eq!((entry.size, entry.tool.as_ref().map(|t| t.id.as_str())), (Some(100.0), Some(Tool::Eraser.id())), "the Eraser entry");
    let label = names(&h).into_iter().find(|name| name.starts_with("Hard Round (")).unwrap_or_default();
    assert!(label.starts_with("Hard Round (Eraser Tool)"), "the entry names its tool: {label:?}");
    assert!(label.contains("100"), "and the size it was used at: {label:?}");
    let at = tile(&h, "Hard Round (").center();
    let tips = super::rig::tooltip_at(&mut h, at);
    assert!(tips.iter().any(|t| t == "Hard Round (Eraser Tool)"), "the tooltip: {tips:?}");
}

#[test]
fn a_tool_switch_notes_no_entry_from_the_outgoing_tools_brush() {
    let mut h = canvas(Tool::Eraser);
    use_brush(&mut h, "Soft Round", 13);
    choose(&mut h, Tool::Brush);
    use_brush(&mut h, "Hard Round", 100);
    // The toolbar's and the keys' route: the tool changes now, its brush loads later in the next frame.
    crate::tool_memory::select(h.state_mut(), Tool::Eraser);
    h.run_steps(3);
    let recent = &h.state().ui.brush_picker_state.recent;
    let stray = recent.iter().find(|e| e.tool.as_ref().is_some_and(|t| t.id == Tool::Eraser.id()) && e.size == Some(100.0));
    assert!(stray.is_none(), "the Brush's 100 px brush is not noted as the Eraser's: {recent:?}");
}

#[test]
fn an_entry_keeps_a_fractional_size_and_restores_it() {
    let mut h = canvas(Tool::Eraser);
    h.state_mut().run("tools.setBrush", json!({"preset": "Hard Round"})).unwrap();
    h.state_mut().run("tools.setBrush", json!({"brush": {"size": 12.5}})).unwrap();
    h.run_steps(3);
    choose(&mut h, Tool::Brush);
    use_brush(&mut h, "Soft Round", 30);
    assert_eq!(h.state().ui.brush_picker_state.recent[1].size, Some(12.5), "the size as used");
    let at = tile(&h, "Hard Round (").center();
    click_at(&mut h, at);
    assert_eq!(h.state().session.tools.brush.size, 12.5, "the entry restores the size it was used at");
}

#[test]
fn an_entry_whose_preset_fails_to_load_leaves_the_size() {
    let mut h = canvas(Tool::Brush);
    use_brush(&mut h, "Soft Round", 30);
    // A preset `tools.setBrush` refuses, as it refuses a sampled tip whose file is gone.
    let entry = super::RecentBrush::new(super::BrushKey::Preset("Not there".into())).size(100.0);
    let ctx = h.ctx.clone();
    super::run_recent(h.state_mut(), &ctx, entry, &[]);
    let app = h.state();
    assert_eq!(app.session.tools.current_preset.as_deref(), Some("Soft Round"), "the failed pick keeps the brush");
    assert_eq!(app.session.tools.brush.size, 30.0, "and its size");
}

#[test]
fn a_click_on_an_entry_applies_it_at_its_size_and_switches_to_its_tool() {
    let mut h = canvas(Tool::Eraser);
    use_brush(&mut h, "Hard Round", 100);
    choose(&mut h, Tool::Brush);
    use_brush(&mut h, "Soft Round", 13);
    let at = tile(&h, "Hard Round (").center();
    click_at(&mut h, at);
    let app = h.state();
    assert_eq!(app.ui.tool, Tool::Eraser, "the entry's tool");
    assert_eq!(app.session.tools.brush.size, 100.0, "the entry's size");
    assert_eq!(app.session.tools.current_preset.as_deref(), Some("Hard Round"), "the entry's tip");
    assert!(app.ui.brush_picker.is_some(), "the canvas picker stays open");
}

#[test]
fn the_options_bar_picker_stays_open_under_the_new_tools_chip() {
    let mut h = bar(Tool::Eraser);
    use_brush(&mut h, "Hard Round", 100);
    choose(&mut h, Tool::Brush);
    use_brush(&mut h, "Soft Round", 13);
    open_chip(&mut h);
    let at = tile(&h, "Hard Round (").center();
    click_at(&mut h, at);
    assert_eq!(h.state().ui.tool, Tool::Eraser, "the entry's tool");
    assert!(picker_open(&h), "the picker stays open");
    let chip = h.query_all_by_role(Role::ComboBox).find(|n| n.accesskit_node().label().as_deref() == Some("Brush Preset picker")).map(|n| n.rect());
    let popover = h.query_all_by_role(Role::Dialog).find(|n| n.accesskit_node().label().as_deref() == Some("Brush Preset picker")).map(|n| n.rect());
    let (chip, popover) = (chip.expect("the Eraser's chip"), popover.expect("the popover"));
    assert!(popover.top() >= chip.bottom() - 1.0, "the popover sits under the chip: {chip:?} / {popover:?}");
}

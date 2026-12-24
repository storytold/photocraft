//! #19815: a right-click on the empty part of the Tool Presets list opens no menu, also while a preset is selected,
//! and the selection stays. A right-click on a row still opens its row menu, and a left click on the empty area keeps
//! the selection.

use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, Pos2, Rect, pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::presets::{PresetsExt, tools::ToolPreset};
use serde_json::json;

use crate::input::shortcut_dispatch::tests::app_harness;
use crate::{PhotocraftApp, Services, Tool};

const FIRST: &str = "Empty area fixture brush";
const LAST: &str = "Empty area fixture second brush";

type H = Harness<'static, Box<PhotocraftApp>>;

/// The Tool Presets panel in its own floating window over two Brush presets, `selected` the selected one.
fn open_panel(selected: Option<&str>) -> Result<H, String> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 64, "height": 48}))?;
    app.ui.tool = Tool::Brush;
    app.session.presets_mut().tool_presets = [FIRST, LAST].map(|name| ToolPreset { name: name.into(), tool: "brush".into(), options: json!({}) }).into();
    if let Some(name) = selected {
        crate::panels::preset_panels::tool_presets::remember_selection(&mut app, name);
    }
    let mut h = app_harness(app);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.toolPresets", json!({"show": true}))?;
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.window", json!({"panel": "toolPresets", "native": false}))?;
    h.run_steps(6);
    Ok(h)
}

fn row(h: &H, name: &str) -> Rect {
    h.get_by_label_contains(name).rect()
}

/// A point of the list below its last row: two row heights under it, still inside the list (with the fix reverted a
/// right-click there opens the selected preset's menu, so the point is on the list).
fn below_the_rows(h: &H) -> Pos2 {
    let (first, last) = (row(h, FIRST), row(h, LAST));
    pos2(last.center().x, last.bottom() + 2.0 * (last.top() - first.top()).abs())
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

/// The labels of the rows of the open popup menus (the menu bar's titles are not in a popup).
fn menu_rows(h: &H) -> Vec<String> {
    let is_row = |role: Role| matches!(role, Role::MenuItem | Role::MenuItemCheckBox | Role::MenuItemRadio);
    h.query_all_by_role(Role::Menu)
        .flat_map(|menu| {
            menu.children_recursive()
                .filter(|node| is_row(node.accesskit_node().role()))
                .map(|node| node.accesskit_node().label().unwrap_or_default().to_string())
                .collect::<Vec<_>>()
        })
        .collect()
}

fn selected(h: &H) -> Option<String> {
    h.state().ui.presets_ui.selected.get("toolPresets").cloned()
}

#[test]
fn a_right_click_below_the_rows_opens_no_menu_with_or_without_a_selection() -> Result<(), String> {
    for selection in [None, Some(LAST)] {
        let mut h = open_panel(selection)?;
        let at = below_the_rows(&h);
        assert_eq!(menu_rows(&h), Vec::<String>::new(), "no menu before the click ({selection:?})");
        click(&mut h, at, PointerButton::Secondary);
        assert_eq!(menu_rows(&h), Vec::<String>::new(), "a right-click below the rows opens no menu ({selection:?})");
        assert_eq!(selected(&h).as_deref(), selection, "the selection stays ({selection:?})");
    }
    Ok(())
}

#[test]
fn a_right_click_on_a_row_still_opens_its_menu() -> Result<(), String> {
    let mut h = open_panel(Some(LAST))?;
    let at = row(&h, FIRST).center();
    click(&mut h, at, PointerButton::Secondary);
    let rows = menu_rows(&h);
    assert!(rows.iter().any(|row| row.starts_with("Rename")), "a right-click on a row opens its menu with Rename: {rows:?}");
    Ok(())
}

#[test]
fn a_left_click_below_the_rows_keeps_the_selection() -> Result<(), String> {
    let mut h = open_panel(Some(LAST))?;
    let at = below_the_rows(&h);
    click(&mut h, at, PointerButton::Primary);
    assert_eq!(selected(&h).as_deref(), Some(LAST), "a left click on the empty area does not deselect");
    assert_eq!(menu_rows(&h), Vec::<String>::new(), "and opens no menu");
    Ok(())
}

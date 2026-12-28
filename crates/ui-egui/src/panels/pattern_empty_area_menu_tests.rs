//! #31575: a right-click on the empty part of the Patterns list opens no menu, also while a pattern is selected, and
//! the selection stays. A right-click on a pattern still opens its menu, a left click on the empty area keeps the
//! selection, and a right-click on the footer keeps today's behaviour (not measured in the reference application).

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::presets::PresetsExt;
use serde_json::json;

use crate::input::shortcut_dispatch::tests::app_harness;
use crate::{PhotocraftApp, Services};

const FIRST: &str = "Checkerboard";
/// The last group, collapsed, so the last row of the list.
const LAST_GROUP: &str = "Textures";
const SELECTED: &str = "Grid";

type H = Harness<'static, Box<PhotocraftApp>>;

/// The Patterns panel in its own floating window over the built-in patterns, the one named `selected` selected.
fn open_panel(selected: Option<&str>) -> Result<H, String> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 64, "height": 48}))?;
    app.session.presets_mut().pattern_groups = photocraft_engine::presets::patterns::builtin_groups();
    if let Some(name) = selected {
        let id = app.session.patterns.items.iter().find(|p| p.name == name).map(|p| p.id.clone()).ok_or("no such pattern")?;
        app.ui.presets_ui.selected.insert("patterns".into(), id);
    }
    let mut h = app_harness(app);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.patterns", json!({"show": true}))?;
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.float", json!({"panel": "patterns"}))?;
    h.run_steps(6);
    Ok(h)
}

fn row(h: &H, name: &str) -> Rect {
    h.get_by_role_and_label(Role::ListItem, name).rect()
}

/// A point of the list below its last group row: two row heights under it, still inside the list (with the fix reverted a
/// right-click there opens the selected pattern's menu, so the point is on the list).
fn below_the_patterns(h: &H) -> Pos2 {
    let (first, last) = (row(h, FIRST), h.get_by_role_and_label(Role::Heading, LAST_GROUP).rect());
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

/// The name of the selected pattern.
fn selected(h: &H) -> Option<String> {
    let id = h.state().ui.presets_ui.selected.get("patterns")?;
    h.state().session.patterns.items.iter().find(|p| &p.id == id).map(|p| p.name.clone())
}

#[test]
fn a_right_click_below_the_patterns_opens_no_menu_with_or_without_a_selection() -> Result<(), String> {
    for selection in [None, Some(SELECTED)] {
        let mut h = open_panel(selection)?;
        let at = below_the_patterns(&h);
        assert_eq!(menu_rows(&h), Vec::<String>::new(), "no menu before the click ({selection:?})");
        click(&mut h, at, PointerButton::Secondary);
        assert_eq!(menu_rows(&h), Vec::<String>::new(), "a right-click below the patterns opens no menu ({selection:?})");
        assert_eq!(selected(&h).as_deref(), selection, "the selection stays ({selection:?})");
    }
    Ok(())
}

#[test]
fn a_right_click_on_a_pattern_still_opens_its_menu() -> Result<(), String> {
    let mut h = open_panel(Some(SELECTED))?;
    let at = row(&h, FIRST).center();
    click(&mut h, at, PointerButton::Secondary);
    let rows = menu_rows(&h);
    assert!(rows.iter().any(|row| row.starts_with("Rename")), "a right-click on a pattern opens its menu with Rename: {rows:?}");
    Ok(())
}

#[test]
fn a_left_click_below_the_patterns_keeps_the_selection() -> Result<(), String> {
    let mut h = open_panel(Some(SELECTED))?;
    let at = below_the_patterns(&h);
    click(&mut h, at, PointerButton::Primary);
    assert_eq!(selected(&h).as_deref(), Some(SELECTED), "a left click on the empty area does not deselect");
    assert_eq!(menu_rows(&h), Vec::<String>::new(), "and opens no menu");
    Ok(())
}

/// A point on the footer's count label ("7 presets"), under the list.
fn on_the_footer(h: &H) -> Pos2 {
    h.get_by_role_and_label(Role::Label, "7 presets").rect().center()
}

#[test]
fn a_right_click_on_the_footer_keeps_its_behaviour() -> Result<(), String> {
    let mut h = open_panel(Some(SELECTED))?;
    let at = on_the_footer(&h);
    click(&mut h, at, PointerButton::Secondary);
    assert_eq!(menu_rows(&h), Vec::<String>::new(), "a right-click on the footer opens no menu");
    assert_eq!(selected(&h).as_deref(), Some(SELECTED), "the selection stays");
    Ok(())
}

#[test]
fn a_right_click_on_a_group_still_opens_its_menu() -> Result<(), String> {
    let mut h = open_panel(Some(SELECTED))?;
    let at = h.get_by_role_and_label(Role::Heading, LAST_GROUP).rect().center();
    click(&mut h, at, PointerButton::Secondary);
    let rows = menu_rows(&h);
    assert!(rows.iter().any(|row| row.starts_with("Rename")), "a right-click on a group opens its menu with Rename: {rows:?}");
    Ok(())
}

#[test]
fn the_menu_key_still_opens_the_selected_patterns_menu() -> Result<(), String> {
    let mut h = open_panel(None)?;
    let at = row(&h, SELECTED).center();
    click(&mut h, at, PointerButton::Primary);
    h.key_press_modifiers(Modifiers::SHIFT, Key::F10);
    h.run_steps(3);
    let rows = menu_rows(&h);
    assert!(rows.iter().any(|row| row.starts_with("Rename")), "the menu key opens the menu of the selected pattern: {rows:?}");
    assert_eq!(selected(&h).as_deref(), Some(SELECTED));
    Ok(())
}

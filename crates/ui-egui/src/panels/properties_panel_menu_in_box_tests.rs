//! #25389: the Properties tab group always shows its panel menu button, whose menu holds Tab Group, Close and Close Tab
//! Group. While a transform box is open and has been changed, the two closing rows are greyed there and in the tab's
//! right-click menu, Tab Group stays enabled, and Escape with the menu open closes the menu alone.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::panel_docking;
use crate::{PhotocraftApp, Services};

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

const TAB_GROUP: &str = "Tab Group";
const CLOSE: &str = "Close";
const CLOSE_GROUP: &str = "Close Tab Group";

/// The app with two selected pixel layers and Properties docked and shown.
fn harness() -> AppHarness {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    let mut layers = Vec::new();
    for x in [40, 200] {
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("select.rect", json!({"x": x, "y": 60, "width": 80, "height": 80})).unwrap();
        app.run("edit.fill", json!({"color": "#cc6644"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        layers.push(app.session.active().unwrap().active_layer.unwrap().0);
    }
    for layer in layers {
        app.run("layer.select", json!({"layer": layer, "mode": "add"})).unwrap();
    }
    assert_eq!(app.session.active().unwrap().selected_layers().len(), 2, "both layers are selected");
    panel_docking::show_panel(&mut app, "properties", Some(true)).unwrap();
    app_harness(app)
}

fn press(h: &mut AppHarness, at: Pos2, button: PointerButton) {
    h.event(Event::PointerMoved(at));
    h.run_steps(4);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    // The dock's popup shows a few passes after the request.
    h.run_steps(12);
}

fn open_panel_menu(h: &mut AppHarness) {
    let at = h.get_by_role_and_label(Role::TabPanel, "Properties").get_by_role_and_label(Role::Button, "Panel Menu").rect().center();
    press(h, at, PointerButton::Primary);
}

fn open_tab_menu(h: &mut AppHarness, tab: &str) {
    let at = h.get_by_role_and_label(Role::Tab, tab).rect().center();
    press(h, at, PointerButton::Secondary);
}

/// The rows of the open menu that holds Close Tab Group, top to bottom, each with whether it is enabled; empty while no
/// such menu is open.
fn menu(h: &AppHarness) -> Vec<(String, bool)> {
    let is_row = |role: Role| matches!(role, Role::MenuItem | Role::MenuItemCheckBox | Role::MenuItemRadio);
    let mut rows: Vec<(f32, String, bool)> = h
        .query_all_by_role(Role::Menu)
        .find(|menu| menu.children_recursive().any(|n| n.accesskit_node().label().as_deref() == Some(CLOSE_GROUP)))
        .map(|menu| {
            menu.children_recursive()
                .filter(|n| is_row(n.accesskit_node().role()))
                .map(|n| (n.rect().top(), n.accesskit_node().label().unwrap_or_default().to_string(), !n.accesskit_node().is_disabled()))
                .collect()
        })
        .unwrap_or_default();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter().map(|(_, label, enabled)| (label, enabled)).collect()
}

fn rows(expected: &[(&str, bool)]) -> Vec<(String, bool)> {
    expected.iter().map(|(label, enabled)| ((*label).to_owned(), *enabled)).collect()
}

fn escape(h: &mut AppHarness) {
    h.key_press(Key::Escape);
    h.run_steps(6);
}

fn open_box(h: &mut AppHarness) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.transform.skew", json!({})).unwrap();
    h.run_steps(6);
    assert!(h.state().ui.transform.as_ref().is_some_and(|t| t.untouched() && t.layers.len() == 2), "an unchanged box over both layers");
}

fn change_box(h: &mut AppHarness) {
    h.state_mut().ui.transform.as_mut().unwrap().edit_box(|b| b.quad[0].x += 40.0);
    h.run_steps(6);
}

#[test]
fn the_panel_menu_is_always_there_with_tab_group_close_and_close_tab_group() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness();
    open_panel_menu(&mut h);
    assert_eq!(menu(&h), rows(&[(TAB_GROUP, true), (CLOSE, true), (CLOSE_GROUP, true)]));
}

#[test]
fn a_changed_box_greys_the_closing_rows_until_it_ends_and_escape_closes_only_the_menu() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness();
    open_box(&mut h);
    open_panel_menu(&mut h);
    assert_eq!(menu(&h), rows(&[(TAB_GROUP, true), (CLOSE, true), (CLOSE_GROUP, true)]), "an unchanged box greys nothing");
    escape(&mut h);

    change_box(&mut h);
    open_panel_menu(&mut h);
    assert_eq!(menu(&h), rows(&[(TAB_GROUP, true), (CLOSE, false), (CLOSE_GROUP, false)]), "a changed box");
    escape(&mut h);
    assert!(menu(&h).is_empty(), "Escape closes the menu");
    assert!(h.state().ui.transform.as_ref().is_some_and(|t| !t.untouched()), "and leaves the changed box open");

    escape(&mut h);
    assert!(h.state().ui.transform.is_none(), "the next Escape cancels the box");
    open_panel_menu(&mut h);
    assert_eq!(menu(&h), rows(&[(TAB_GROUP, true), (CLOSE, true), (CLOSE_GROUP, true)]), "the rows are back after the box");
}

/// The tab's right-click menu greys the same two rows and no other; the other tab of the group keeps its own.
#[test]
fn a_changed_box_greys_the_closing_rows_of_the_properties_tab_menu_only() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness();
    open_box(&mut h);
    change_box(&mut h);
    open_tab_menu(&mut h, "Properties");
    let greyed: Vec<String> = menu(&h).into_iter().filter(|(_, enabled)| !enabled).map(|(label, _)| label).collect();
    assert_eq!(greyed, [CLOSE, CLOSE_GROUP]);
    escape(&mut h);

    panel_docking::show_panel(h.state_mut(), "adjustments", Some(true)).unwrap();
    h.run_steps(6);
    assert!(h.state().ui.transform.as_ref().is_some_and(|t| !t.untouched()), "the box is still open and changed");
    open_tab_menu(&mut h, "Adjustments");
    let rows = menu(&h);
    assert!(!rows.is_empty() && rows.iter().all(|(_, enabled)| *enabled), "Adjustments keeps its rows: {rows:?}");
}

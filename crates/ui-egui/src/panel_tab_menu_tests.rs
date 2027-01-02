//! #11405: a right click on a docked panel tab opens the reference application's short tab menu (Close · Close Tab
//! Group · Minimize ― Collapse to Icons · Auto-Collapse Iconic Panels · Auto-Show Hidden Panels · Interface
//! Options…), and one on a collapsed dock icon the icon's menu (Close · Close Tab Group ― Expand Panels ·
//! Auto-Collapse Iconic Panels · Auto-Show Hidden Panels · Interface Options…). The panel's own flyout stays on its
//! menu button; the two toggles show and set the Preferences › Workspace settings; Interface Options… opens Preferences.

use egui::accesskit::{Role, Toggled};
use egui::{Event, Modifiers, PointerButton, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use craft::ui::runtime::commands::CommandRef;

use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::panel_docking;
use crate::{PhotocraftApp, Services};

#[path = "panels/icon_grip_menu_tests.rs"]
mod icon_grip_menu_tests;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

const AUTO_SHOW: &str = "Auto-Show Hidden Panels";
const AUTO_COLLAPSE: &str = "Auto-Collapse Iconic Panels";
const INTERFACE_OPTIONS: &str = "Interface Options…";

/// The app with a document, Layers docked in the expanded column and Navigator in the column of icons.
fn harness() -> AppHarness {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    panel_docking::show_panel(&mut app, "layers", Some(true)).unwrap();
    app_harness(app)
}

fn press(h: &mut AppHarness, at: Pos2, button: PointerButton) {
    // The pointer rests on the target for a few passes first, so the press finds it hovered.
    h.event(Event::PointerMoved(at));
    h.run_steps(4);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    // The dock's popup opens a few passes after the request: the group takes it in its next pass, and the menu shows
    // in the overlay after that.
    h.run_steps(12);
}

/// The centre of the node with `role` and `label`, outside any menu.
fn centre_of(h: &AppHarness, role: Role, label: &str) -> Pos2 {
    h.query_all_by_role(role)
        .find(|node| node.accesskit_node().label().as_deref() == Some(label))
        .unwrap_or_else(|| panic!("a {role:?} named {label}"))
        .rect()
        .center()
}

/// A right click on the docked tab of `panel`.
fn right_click_tab(h: &mut AppHarness, panel: &str) {
    let at = centre_of(h, Role::Tab, panel);
    press(h, at, PointerButton::Secondary);
}

/// A right click on the icon of `panel` in the column of icons.
fn right_click_icon(h: &mut AppHarness, panel: &str) {
    let at = centre_of(h, Role::Button, panel);
    press(h, at, PointerButton::Secondary);
}

/// A row of an open menu: its label and whether it shows a check mark.
#[derive(Clone, Debug, PartialEq)]
struct Shown {
    label: String,
    checked: bool,
}

/// The rows of the open menu that holds `marker`, top to bottom, in the popup's own order.
fn menu_rows(h: &AppHarness, marker: &str) -> Vec<Shown> {
    let is_row = |role: Role| matches!(role, Role::MenuItem | Role::MenuItemCheckBox | Role::MenuItemRadio);
    let popup = h
        .query_all_by_role(Role::Menu)
        .find(|menu| menu.children_recursive().any(|n| n.accesskit_node().label().as_deref() == Some(marker)))
        .unwrap_or_else(|| {
            let open: Vec<Vec<String>> = h
                .query_all_by_role(Role::Menu)
                .map(|menu| menu.children_recursive().filter_map(|n| n.accesskit_node().label().map(|l| l.to_string())).collect())
                .collect();
            panic!("a menu with {marker} is open; the open menus show {open:?}")
        });
    popup
        .children_recursive()
        .filter(|node| is_row(node.accesskit_node().role()))
        .map(|node| {
            let n = node.accesskit_node();
            Shown { label: n.label().unwrap_or_default().to_string(), checked: n.toggled() == Some(Toggled::True) }
        })
        .collect()
}

fn labels(rows: &[Shown]) -> Vec<&str> {
    rows.iter().map(|row| row.label.as_str()).collect()
}

/// Clicks the row `label` of the open menu that holds it.
fn pick(h: &mut AppHarness, label: &str) {
    let at = h
        .query_all_by_role(Role::Menu)
        .flat_map(|menu| {
            menu.children_recursive().filter(|n| n.accesskit_node().label().as_deref() == Some(label)).map(|n| n.rect().center()).collect::<Vec<_>>()
        })
        .next()
        .unwrap_or_else(|| panic!("an open menu shows {label}"));
    press(h, at, PointerButton::Primary);
}

fn close_menus(h: &mut AppHarness) {
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
}

fn checked(h: &AppHarness, label: &str) -> bool {
    menu_rows(h, INTERFACE_OPTIONS).iter().find(|row| row.label == label).unwrap_or_else(|| panic!("the menu shows {label}")).checked
}

#[test]
fn a_docked_tab_right_click_shows_the_short_tab_menu_in_the_measured_order() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness();
    right_click_tab(&mut h, "Layers");
    let rows = menu_rows(&h, INTERFACE_OPTIONS);
    assert_eq!(
        labels(&rows),
        ["Close", "Close Tab Group", "Minimize", "Collapse to Icons", AUTO_COLLAPSE, AUTO_SHOW, INTERFACE_OPTIONS],
        "the tab menu, without the panel's flyout and without Float, Move Panel To or Float Tab Group"
    );

    // #27814: the empty room right of the group's last tab opens the front tab's menu too.
    close_menus(&mut h);
    let layers = centre_of(&h, Role::Tab, "Layers");
    let right =
        h.query_all_by_role(Role::Tab).map(|tab| tab.rect()).filter(|tab| tab.y_range().contains(layers.y)).map(|tab| tab.right()).fold(layers.x, f32::max);
    press(&mut h, Pos2::new(right + 8.0, layers.y), PointerButton::Secondary);
    assert_eq!(menu_rows(&h, INTERFACE_OPTIONS), rows, "the empty tab row opens the front tab's menu");
    pick(&mut h, "Close");
    assert!(!panel_docking::is_shown(h.state(), "layers"), "its Close row closes the front panel");
    assert!(panel_docking::is_shown(h.state(), "channels"), "its Close row acts on the front tab only, not on the group");
}

/// #28301: a panel row below the documents is in no dock column, so its tab menu has no Collapse to Icons.
#[test]
fn a_bottom_dock_tab_right_click_shows_the_short_tab_menu_without_collapse_to_icons() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness();
    let ctx = h.ctx.clone();
    let below = json!({"panel": "channels", "anchor": "canvas", "zone": "bottom"});
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.move", below).expect("dock Channels below the documents");
    h.run_steps(6);
    right_click_tab(&mut h, "Channels");
    let rows = menu_rows(&h, INTERFACE_OPTIONS);
    assert_eq!(labels(&rows), ["Close", "Close Tab Group", "Minimize", AUTO_COLLAPSE, AUTO_SHOW, INTERFACE_OPTIONS]);
}

/// #27828: a floating window's tab opens the docked tab's menu, Collapse to Icons there makes it an icon window, and its
/// icon opens the docked icon's menu.
#[test]
fn a_floating_window_s_tab_and_icon_show_the_docked_menus() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness();
    let ctx = h.ctx.clone();
    let float = json!({"panel": "channels", "x": 120.0, "y": 120.0, "width": 260.0, "height": 300.0});
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.float", float).expect("float Channels");
    h.run_steps(6);
    right_click_tab(&mut h, "Channels");
    let rows = menu_rows(&h, INTERFACE_OPTIONS);
    assert_eq!(labels(&rows), ["Close", "Close Tab Group", "Minimize", "Collapse to Icons", AUTO_COLLAPSE, AUTO_SHOW, INTERFACE_OPTIONS]);
    assert!(checked(&h, AUTO_SHOW), "the preference shows in the window's menu too");
    pick(&mut h, "Collapse to Icons");
    right_click_icon(&mut h, "Channels");
    let rows = menu_rows(&h, INTERFACE_OPTIONS);
    assert_eq!(labels(&rows), ["Close", "Close Tab Group", "Expand Panels", AUTO_COLLAPSE, AUTO_SHOW, INTERFACE_OPTIONS]);
}

#[test]
fn a_collapsed_dock_icon_right_click_shows_the_icon_menu_in_the_measured_order() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness();
    right_click_icon(&mut h, "Navigator");
    let rows = menu_rows(&h, INTERFACE_OPTIONS);
    assert_eq!(labels(&rows), ["Close", "Close Tab Group", "Expand Panels", AUTO_COLLAPSE, AUTO_SHOW, INTERFACE_OPTIONS]);
}

#[test]
fn the_panel_menu_button_keeps_the_panel_s_own_flyout() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness();
    right_click_tab(&mut h, "Layers");
    assert!(!labels(&menu_rows(&h, INTERFACE_OPTIONS)).contains(&"Flatten Image"), "the tab menu holds none of the flyout");
    close_menus(&mut h);
    let panel = h.get_by_role_and_label(Role::TabPanel, "Layers");
    let at = panel.get_by_role_and_label(Role::Button, "Panel Menu").rect().center();
    press(&mut h, at, PointerButton::Primary);
    let rows = menu_rows(&h, "Flatten Image");
    assert!(!labels(&rows).contains(&INTERFACE_OPTIONS), "the panel menu is the flyout, not the tab menu: {rows:?}");
}

#[test]
fn auto_show_hidden_panels_follows_and_sets_the_preference() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness();
    let pref = |h: &AppHarness| h.state().session.prefs().workspace.auto_show_hidden_panels;
    assert!(pref(&h), "on by default");
    right_click_tab(&mut h, "Layers");
    assert!(checked(&h, AUTO_SHOW), "checked while the preference is on");
    pick(&mut h, AUTO_SHOW);
    assert!(!pref(&h), "the row turned the preference off");
    right_click_tab(&mut h, "Layers");
    assert!(!checked(&h, AUTO_SHOW), "unchecked while it is off");
    close_menus(&mut h);
    // Set elsewhere, as Preferences › Workspace sets it: the row follows.
    h.state_mut().run("prefs.set", json!({"path": "workspace.autoShowHiddenPanels", "value": true})).unwrap();
    h.run_steps(2);
    right_click_icon(&mut h, "Navigator");
    assert!(checked(&h, AUTO_SHOW), "the icon menu's row is checked again");
    pick(&mut h, AUTO_SHOW);
    assert!(!pref(&h), "and the icon menu's row turns it off too");
}

#[test]
fn auto_collapse_iconic_panels_follows_and_sets_the_preference() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness();
    let pref = |h: &AppHarness| h.state().session.prefs().workspace.auto_collapse_icon_panels;
    assert!(!pref(&h), "off by default");
    right_click_tab(&mut h, "Layers");
    assert!(!checked(&h, AUTO_COLLAPSE), "unchecked while the preference is off");
    pick(&mut h, AUTO_COLLAPSE);
    assert!(pref(&h), "the row turned the preference on");
    right_click_tab(&mut h, "Layers");
    assert!(checked(&h, AUTO_COLLAPSE), "checked while it is on");
    pick(&mut h, AUTO_COLLAPSE);
    assert!(!pref(&h), "and off again");
}

#[test]
fn interface_options_opens_preferences_at_workspace() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness();
    assert!(!crate::prefs_ui::window_open(h.state()), "Preferences starts closed");
    right_click_tab(&mut h, "Layers");
    pick(&mut h, INTERFACE_OPTIONS);
    assert!(crate::prefs_ui::window_open(h.state()), "Interface Options… opened Preferences");
    assert_eq!(h.state().ui.palette.recents.first(), Some(&CommandRef::new("edit.preferences.workspace")), "through Edit › Preferences › Workspace…");
}

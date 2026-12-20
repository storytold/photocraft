//! #19814: every panel menu starts with Tab Group ▸ and a separator. The submenu lists the tabs of the panel's group by
//! their tab labels in tab order with the active one checked (a lone floating panel lists only itself), and picking a
//! tab makes it the group's active one, as a click on the tab does.

use egui::accesskit::{Role, Toggled};
use egui::{Event, Modifiers, PointerButton, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::panel_docking;
use crate::{PhotocraftApp, Services};

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

const TAB_GROUP: &str = "Tab Group";

/// The app with a document and Layers docked and shown.
fn harness() -> AppHarness {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    panel_docking::show_panel(&mut app, "layers", Some(true)).unwrap();
    app_harness(app)
}

fn hover(h: &mut AppHarness, at: Pos2) {
    h.event(Event::PointerMoved(at));
    h.run_steps(12);
}

fn click(h: &mut AppHarness, at: Pos2) {
    h.event(Event::PointerMoved(at));
    h.run_steps(4);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    // The dock's popup shows a few passes after the request.
    h.run_steps(12);
}

/// A row of an open menu: its label and whether it shows a check mark.
#[derive(Clone, Debug, PartialEq)]
struct Shown {
    label: String,
    checked: bool,
    at: Pos2,
}

/// The rows of the smallest open menu that holds `marker`, top to bottom.
fn menu_rows(h: &AppHarness, marker: &str) -> Vec<Shown> {
    let is_row = |role: Role| matches!(role, Role::MenuItem | Role::MenuItemCheckBox | Role::MenuItemRadio);
    h.query_all_by_role(Role::Menu)
        .filter(|menu| menu.children_recursive().any(|n| n.accesskit_node().label().as_deref() == Some(marker)))
        .map(|menu| {
            let mut rows: Vec<Shown> = menu
                .children_recursive()
                .filter(|node| is_row(node.accesskit_node().role()))
                .map(|node| {
                    let n = node.accesskit_node();
                    Shown { label: n.label().unwrap_or_default().to_string(), checked: n.toggled() == Some(Toggled::True), at: node.rect().center() }
                })
                .collect();
            rows.sort_by(|a, b| a.at.y.total_cmp(&b.at.y));
            rows
        })
        .min_by_key(Vec::len)
        .unwrap_or_else(|| panic!("an open menu shows {marker}"))
}

/// The labels of the docked tabs in the strip of `panel`'s tab, left to right.
fn tab_strip(h: &AppHarness, panel: &str) -> Vec<String> {
    let tabs: Vec<(String, egui::Rect)> =
        h.query_all_by_role(Role::Tab).map(|tab| (tab.accesskit_node().label().unwrap_or_default().to_string(), tab.rect())).collect();
    let row = tabs.iter().find(|(label, _)| label == panel).map(|(_, rect)| *rect).unwrap_or_else(|| panic!("a tab named {panel}"));
    let mut strip: Vec<&(String, egui::Rect)> = tabs.iter().filter(|(_, rect)| (rect.center().y - row.center().y).abs() < 1.0).collect();
    strip.sort_by(|a, b| a.1.left().total_cmp(&b.1.left()));
    strip.into_iter().map(|(label, _)| label.clone()).collect()
}

/// Opens the panel menu of the shown panel `panel` from its menu button.
fn open_panel_menu(h: &mut AppHarness, panel: &str) {
    let at = h.get_by_role_and_label(Role::TabPanel, panel).get_by_role_and_label(Role::Button, "Panel Menu").rect().center();
    click(h, at);
}

#[test]
fn a_docked_panel_menu_starts_with_the_tab_group_submenu_of_its_tabs() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness();
    let strip = tab_strip(&h, "Layers");
    assert!(strip.len() > 1, "Layers shares its group with other tabs: {strip:?}");
    open_panel_menu(&mut h, "Layers");
    let rows = menu_rows(&h, TAB_GROUP);
    assert_eq!(rows.first().map(|row| row.label.as_str()), Some(TAB_GROUP), "Tab Group is the menu's first row: {rows:?}");
    assert!(rows.len() > 1, "the panel's own rows follow it");

    hover(&mut h, rows[0].at);
    let tabs = menu_rows(&h, "Layers");
    let labels: Vec<&str> = tabs.iter().map(|row| row.label.as_str()).collect();
    assert_eq!(labels, strip.iter().map(String::as_str).collect::<Vec<_>>(), "the submenu lists the group's tabs in tab order");
    let checked: Vec<&str> = tabs.iter().filter(|row| row.checked).map(|row| row.label.as_str()).collect();
    assert_eq!(checked, ["Layers"], "only the active tab is checked");
}

/// Gradient picker rows belong to the host panel and precede the dock's own management actions (#picker-gradients-parity).
#[test]
fn a_gradient_panel_menu_lists_picker_actions_before_dock_management() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    panel_docking::show_panel(&mut app, "gradients", Some(true)).unwrap();
    let mut h = app_harness(app);
    open_panel_menu(&mut h, "Gradients");

    let rows = menu_rows(&h, "New Gradient Preset…");
    let labels: Vec<&str> = rows.iter().map(|row| row.label.as_str()).collect();
    let picker_rows = [
        "Tab Group",
        "New Gradient Preset…",
        "New Gradient Group…",
        "Rename Gradients…",
        "Delete Gradients…",
        "Text Only",
        "Small Thumbnail",
        "Large Thumbnail",
        "Small List",
        "Large List",
        "Wrap List",
        "Show Search Bar",
        "Show Recents",
        "Append Default Gradients…",
        "Import Gradients…",
        "Export Selected Gradients…",
    ];
    assert!(labels.starts_with(&picker_rows), "picker rows precede dock management rows: {labels:?}");

    let row_y = |label: &str| rows.iter().find(|row| row.label == label).expect("menu row").at.y;
    assert!(row_y("New Gradient Preset…") < row_y("New Gradient Group…"));
    assert!(row_y("New Gradient Group…") < row_y("Rename Gradients…"));
    assert!(row_y("Delete Gradients…") < row_y("Text Only"));
    assert!(row_y("Large List") < row_y("Wrap List"));
    assert!(row_y("Show Recents") < row_y("Append Default Gradients…"));

    let close = rows.iter().position(|row| row.label == "Close").expect("dock Close row");
    let export = rows.iter().position(|row| row.label == "Export Selected Gradients…").expect("gradient export row");
    assert!(export < close, "dock management starts after the complete gradient picker section: {labels:?}");
    for label in ["Rename Gradients…", "Delete Gradients…", "Export Selected Gradients…"] {
        assert!(rows.iter().find(|row| row.label == label).is_some(), "{label} is present");
    }
}

#[test]
fn picking_a_tab_in_the_submenu_makes_it_the_active_one() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness();
    let other = tab_strip(&h, "Layers").into_iter().find(|label| label != "Layers").expect("another tab in the Layers group");
    open_panel_menu(&mut h, "Layers");
    let tab_group = menu_rows(&h, TAB_GROUP)[0].at;
    hover(&mut h, tab_group);
    let row = menu_rows(&h, "Layers").into_iter().find(|row| row.label == other).expect("the other tab's row");
    click(&mut h, row.at);
    h.run_steps(4);
    assert!(h.query_by_role_and_label(Role::TabPanel, &other).is_some(), "{other} is the shown panel now");
    assert!(h.query_by_role_and_label(Role::TabPanel, "Layers").is_none(), "Layers is no longer the shown one");
}

#[test]
fn a_lone_floating_panel_lists_only_itself() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness();
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.toolPresets", json!({"show": true})).unwrap();
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.window", json!({"panel": "toolPresets", "native": false})).unwrap();
    h.run_steps(6);
    open_panel_menu(&mut h, "Tool Presets");
    let rows = menu_rows(&h, TAB_GROUP);
    assert_eq!(rows.first().map(|row| row.label.as_str()), Some(TAB_GROUP), "Tab Group starts the floating panel's menu too: {rows:?}");
    hover(&mut h, rows[0].at);
    let tabs = menu_rows(&h, "Tool Presets");
    assert_eq!(tabs, [Shown { label: "Tool Presets".into(), checked: true, at: tabs[0].at }], "a lone panel lists only itself, checked");
}

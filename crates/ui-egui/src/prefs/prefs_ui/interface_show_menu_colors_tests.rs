//! #25065: Preferences › Interface › Options has a Show Menu Colors checkbox, on by default, bound to
//! `interface.showMenuColors`. Unchecking it and pressing OK draws the menus plain while Edit › Menus keeps the colours;
//! Cancel changes nothing. The Menus tab says where the switch is.

use craft::ui::menu::PanelRow;
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::prefs::MenuCustomization;
use serde_json::json;

use super::notifications_page_tests::{app_with_json, prefs_harness};
use crate::PhotocraftApp;
use crate::panels::{panel_docking, registry};

type H = Harness<'static, Box<PhotocraftApp>>;

const SHOW_MENU_COLORS: &str = "Show Menu Colors";
const HINT: &str = "To turn off menu colors, go to the Interface Preference panel and uncheck Show Menu Colors.";

/// Whether the Options box of the open page shows the checkbox ticked.
fn ticked(h: &H) -> bool {
    let options = h.get_by_role_and_label(Role::Group, "Options");
    options.get_by_role_and_label(Role::CheckBox, SHOW_MENU_COLORS).accesskit_node().toggled() == Some(Toggled::True)
}

/// Brings the checkbox into the page's view and clicks it.
fn toggle(h: &mut H) {
    h.get_by_role_and_label(Role::CheckBox, SHOW_MENU_COLORS).scroll_to_me();
    h.run_steps(4);
    h.get_by_role_and_label(Role::CheckBox, SHOW_MENU_COLORS).click();
    h.run_steps(3);
}

fn press(h: &mut H, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(4);
}

/// The id Edit › Menus gives the first command row of the Info panel's flyout.
fn info_item(app: &PhotocraftApp) -> String {
    let rows = (registry::entry("info").expect("the Info panel").rows)(app);
    let command = rows.iter().find_map(panel_docking::panel_row_command).expect("a command row");
    MenuCustomization::panel_item_id("info", &command.key())
}

/// Whether the Info panel's flyout draws a row tinted.
fn tinted(app: &PhotocraftApp) -> bool {
    fn is_tinted(row: &PanelRow) -> bool {
        match row {
            PanelRow::Tinted(..) => true,
            PanelRow::Keyed(_, row) | PanelRow::Hidden(row) => is_tinted(row),
            _ => false,
        }
    }
    panel_docking::customized_rows(app, "info").iter().any(is_tinted)
}

#[test]
fn the_options_box_shows_show_menu_colors_checked_by_default() {
    let (app, files) = app_with_json(&json!({}));
    drop(app);
    let h = prefs_harness(&files, "interface");
    assert!(ticked(&h), "Show Menu Colors sits in Interface › Options, checked");
}

#[test]
fn unchecking_it_and_ok_draws_plain_menus_and_cancel_changes_nothing() {
    let (app, files) = app_with_json(&json!({}));
    drop(app);
    let mut h = prefs_harness(&files, "interface");
    let item = info_item(h.state());
    h.state_mut().run("edit.menus", json!({"color": {(item.clone()): "red"}})).expect("a colour is set");
    assert!(tinted(h.state()), "the coloured flyout row is tinted to begin with");

    toggle(&mut h);
    assert!(!ticked(&h), "the click unchecks it");
    press(&mut h, "Cancel");
    assert!(h.state().session.prefs().interface.show_menu_colors && tinted(h.state()), "Cancel leaves the menus coloured");
    drop(h);

    let mut h = prefs_harness(&files, "interface");
    h.state_mut().run("edit.menus", json!({"color": {(item.clone()): "red"}})).expect("a colour is set");
    toggle(&mut h);
    press(&mut h, "OK");
    let app = h.state();
    assert!(!app.session.prefs().interface.show_menu_colors, "OK saves the switch off");
    assert!(!tinted(app), "the flyout row is drawn plain");
    assert_eq!(app.session.prefs().menus.colors.get(&item).map(String::as_str), Some("red"), "the colour stays assigned");
}

#[test]
fn the_menus_tab_points_to_the_switch() {
    let mut h = super::super::shortcut_capture_tests::harness();
    crate::prefs_ui::open_shortcuts(h.state_mut(), 1);
    h.run_steps(2);
    assert!(
        h.query_all_by_role(Role::Label).any(|node| node.accesskit_node().label().is_some_and(|label| label.contains(HINT))),
        "the Menus tab names the Interface switch"
    );
}

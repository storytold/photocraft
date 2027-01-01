//! #14363: the Color Table dialog's Table menu.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable, by};
use photocraft_engine::mode_cmds::preset_table;
use serde_json::json;

use super::filter_dialog::open;
use crate::PhotocraftApp;

const COMMAND: &str = "image.mode.colorTable";
const MENU: [&str; 7] = ["Custom", "―", "Black Body", "Grayscale", "Spectrum", "System (Mac OS)", "System (Windows)"];

type H = Harness<'static, Box<PhotocraftApp>>;

/// The dialogs over an Indexed Color document.
fn harness() -> H {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(900.0, 1000.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.state_mut().run("file.new", json!({"width": 2, "height": 1})).unwrap();
    h.state_mut().run("image.mode.indexedColor", json!({"palette": "exact", "forced": "none"})).unwrap();
    h
}

/// Opens the dialog of a step recorded with `web`.
fn open_web_step(h: &mut H) {
    crate::panels::actions::open_recorded_editor(h.state_mut(), COMMAND, &json!({"table": "web"})).unwrap();
    h.run_steps(3);
}

/// What the closed Table menu shows.
fn shown(h: &H) -> String {
    h.get_by_role_and_label(Role::ComboBox, "Table").value().unwrap_or_default()
}

/// Opens the Table menu and lists its entries, `―` for a separator.
fn listed(h: &mut H) -> Vec<String> {
    h.get_by_role_and_label(Role::ComboBox, "Table").click();
    h.run_steps(3);
    // The dialog's swatches are options of a list too; the menu's list is the one that opened last.
    let menu = h.query_all_by_role(Role::ListBox).last().expect("the open menu");
    menu.query_all(by().predicate(|n| n.role() == Role::ListBoxOption || (n.role() == Role::ListItem && n.is_hidden())))
        .map(|n| if n.accesskit_node().role() == Role::ListBoxOption { n.accesskit_node().label().unwrap_or_default() } else { "―".into() })
        .collect()
}

/// Picks `table` in the open menu and confirms the dialog.
fn pick(h: &mut H, table: &str) {
    h.get_by_role_and_label(Role::ListBoxOption, table).click();
    h.run_steps(3);
    press_ok(h);
}

fn press_ok(h: &mut H) {
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(3);
}

/// The table the document holds.
fn colors(h: &H) -> Vec<[u8; 3]> {
    h.state().session.active().unwrap().doc.color_table.as_ref().unwrap().colors.clone()
}

#[test]
fn the_table_menu_is_ordered_labelled_and_grouped() {
    let mut h = harness();
    open(h.state_mut(), COMMAND).unwrap();
    h.run_steps(3);
    assert_eq!(shown(&h), "Custom");
    assert_eq!(listed(&mut h), MENU);
    pick(&mut h, "System (Windows)");
    assert_eq!(colors(&h), preset_table("systemWindows").unwrap());
}

/// The dialog of a step recorded with `web` opens on it, applies it and lists it after the other tables. The menu
/// command's dialog doesn't, also right after that step.
#[test]
fn a_step_recorded_with_web_keeps_it() {
    let mut h = harness();
    open_web_step(&mut h);
    assert_eq!(shown(&h), "Web");
    press_ok(&mut h);
    assert_eq!(colors(&h), preset_table("web").unwrap());

    open(h.state_mut(), COMMAND).unwrap();
    h.run_steps(3);
    assert_eq!(shown(&h), "Custom");
    assert_eq!(listed(&mut h), MENU);
    pick(&mut h, "Spectrum");
    assert_eq!(colors(&h), preset_table("spectrum").unwrap());

    open_web_step(&mut h);
    assert_eq!(listed(&mut h), [&MENU[..], &["Web"]].concat());
    pick(&mut h, "Grayscale");
    assert_eq!(colors(&h), preset_table("grayscale").unwrap());
}

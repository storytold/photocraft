//! #25167: Edit › Keyboard Shortcuts lists Application Menus as the menus' tree. The top-level menus open closed and
//! open and close by click or arrow key, a submenu is a row of its own ending in ">" with its commands under it, a
//! second key shows on its own row below its command, and a search shows the menus over every hit open.

use craft::keymap::{Binding, CommandRef, Policy};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable as _, by};

use super::shortcut_capture_tests::harness;
use super::shortcuts::{assign, search};
use crate::PhotocraftApp;

fn label(n: &egui_kittest::Node<'_>) -> String {
    n.accesskit_node().label().map(|l| l.to_string()).unwrap_or_default()
}

/// Opens the dialog on Application Menus and lets it settle.
fn open(h: &mut Harness<'_, Box<PhotocraftApp>>) {
    crate::prefs_ui::open_shortcuts(h.state_mut(), 0);
    h.run_steps(5);
}

/// The command rows the table shows, top to bottom.
fn rows(h: &mut Harness<'_, Box<PhotocraftApp>>) -> Vec<String> {
    h.run_steps(2);
    h.query_all(by().role(Role::Row)).map(|n| label(&n)).collect()
}

/// The menu rows the table shows, top to bottom.
fn menus(h: &mut Harness<'_, Box<PhotocraftApp>>) -> Vec<String> {
    h.run_steps(2);
    h.query_all(by().role(Role::Heading)).map(|n| label(&n)).collect()
}

/// Clicks the menu row `name`.
fn click_menu(h: &mut Harness<'_, Box<PhotocraftApp>>, name: &str) {
    h.query_all(by().role(Role::Heading)).find(|n| label(n) == name).unwrap_or_else(|| panic!("no menu row {name:?}")).click();
    h.run_steps(3);
}

/// The dialog opens with the top-level menus listed and closed; a click opens one and a second click closes it, and
/// with a menu row holding the lead the arrow keys do the same.
#[test]
fn the_top_level_menus_open_closed_and_toggle() {
    let mut h = harness();
    open(&mut h);
    let shown = menus(&mut h);
    for menu in ["File", "Edit", "Image", "Layer", "Select", "Filter", "View", "Window", "Help"] {
        assert!(shown.iter().any(|m| m == menu), "{menu} is listed: {shown:?}");
    }
    assert!(!rows(&mut h).iter().any(|row| row == "Cut"), "Edit is closed on opening");

    click_menu(&mut h, "Edit");
    let shown = rows(&mut h);
    assert!(shown.iter().any(|row| row == "Cut"), "a click opens Edit: {shown:?} {:?}", menus(&mut h));
    h.key_press(egui::Key::ArrowLeft);
    assert!(!rows(&mut h).iter().any(|row| row == "Cut"), "Left closes the menu row holding the lead");
    h.key_press(egui::Key::ArrowRight);
    assert!(rows(&mut h).iter().any(|row| row == "Cut"), "Right opens it again");
    click_menu(&mut h, "Edit");
    assert!(!rows(&mut h).iter().any(|row| row == "Cut"), "a second click closes it");
}

/// A submenu is a row ending in ">" under its menu, and its commands show only once it is opened.
#[test]
fn a_submenu_is_a_row_ending_in_a_chevron_with_its_commands_under_it() {
    let mut h = harness();
    open(&mut h);
    assert!(!menus(&mut h).iter().any(|m| m == "Adjustments>"), "the submenu waits in its closed menu");
    click_menu(&mut h, "Image");
    let shown = menus(&mut h);
    let image = shown.iter().position(|m| m == "Image").expect("Image");
    let adjustments = shown.iter().position(|m| m == "Adjustments>").unwrap_or_else(|| panic!("Adjustments> is a row: {shown:?}"));
    assert!(adjustments > image, "the submenu is listed under its menu");
    assert!(!rows(&mut h).iter().any(|row| row == "Levels…"), "its commands wait under it");
    click_menu(&mut h, "Adjustments>");
    assert!(rows(&mut h).iter().any(|row| row == "Levels…"), "opening the submenu shows its commands");
}

/// A second key shows on its own row right below its command's, a row whose command cell is empty, named after its
/// command.
#[test]
fn a_second_key_has_a_row_of_its_own() {
    let mut h = harness();
    open(&mut h);
    assign(h.state_mut(), &CommandRef::from("edit.cut"), Binding::parse("F2").expect("a chord"), Policy::Keep).expect("assigns");
    click_menu(&mut h, "Edit");
    let first = h.query_all(by().role(Role::Button)).find(|n| label(n).starts_with("Cut") && label(n).ends_with("X")).expect("Cut's first key");
    let first = first.rect();
    let second = h.query_all(by().role(Role::Button)).find(|n| label(n).starts_with("Cut") && label(n).ends_with("F2")).expect("Cut's F2");
    let second = second.rect();
    assert!(second.min.y >= first.max.y, "F2 is on the row below the first key: {first:?} {second:?}");
    let cut_rows = rows(&mut h).iter().filter(|row| row.starts_with("Cut")).count();
    assert_eq!(cut_rows, 2, "a row per key");
}

/// A search shows every menu over a hit open, a submenu too, while the tree is closed without one.
#[test]
fn a_search_opens_the_menus_over_every_hit() {
    let mut h = harness();
    open(&mut h);
    let ctx = h.ctx.clone();
    search(h.state_mut(), &ctx, "Levels").expect("searches");
    h.run_steps(3);
    let shown = menus(&mut h);
    assert!(shown.iter().any(|m| m == "Image") && shown.iter().any(|m| m == "Adjustments>"), "the hit's menus show: {shown:?}");
    assert!(rows(&mut h).iter().any(|row| row == "Levels…"), "and the hit under them");
    search(h.state_mut(), &ctx, "").expect("clears");
    h.run_steps(3);
    assert!(!rows(&mut h).iter().any(|row| row == "Levels…"), "without the search the tree is closed again");
}

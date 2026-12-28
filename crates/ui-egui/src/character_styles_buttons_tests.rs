//! #27591: the Character Styles panel has four bottom buttons, which run the commands their names say.

use std::sync::Arc;

use craft::settings::testing::MemoryFiles;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, Node};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

const CLEAR: &str = "Clear Override";
const REDEFINE: &str = "Update the character style with the text's overrides";
const NEW: &str = "Create a character style";
const DELETE: &str = "Delete the character style";

/// The app with `panel` in a window of its own, over a type layer in the style "Loud" with a size of its own.
fn harness(panel: &str) -> AppHarness {
    let files = Arc::new(MemoryFiles::new());
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::testing::services_over(&files));
    app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    let layer = app.run("type.create", json!({"text": "Hello World", "x": 20, "y": 120, "size": 12})).unwrap()["layer"].clone();
    let kind = panel.trim_end_matches('s');
    let loud = app.run(&format!("type.{kind}.new"), json!({"name": "Loud", "attrs": {"size": 40}, "fromSelection": false})).unwrap()["id"].clone();
    app.run(&format!("type.{kind}.apply"), json!({"id": loud})).unwrap();
    app.run("type.setStyle", json!({"layer": layer, "size": 30})).unwrap();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, &format!("window.panel.{panel}"), json!({"show": true})).unwrap();
    crate::menus::invoke(&mut app, &ctx, "window.panel.float", json!({"panel": panel})).unwrap();
    // It lies under the panel and would take a click meant for it.
    app.ui.panels.context_task_bar = false;
    let mut h = app_harness(app);
    h.run_steps(8);
    h
}

/// The styles panel the harness opened.
fn panel(h: &AppHarness) -> Node<'_> {
    h.query_by_role_and_label(Role::TabPanel, "Character Styles").unwrap_or_else(|| h.get_by_role_and_label(Role::TabPanel, "Paragraph Styles"))
}

/// The names of the buttons below the list, from left to right.
fn bottom_buttons(h: &AppHarness) -> Vec<String> {
    let panel = panel(h);
    let list = panel.query_all_by_role(Role::ListItem).map(|row| row.rect().bottom()).fold(f32::MIN, f32::max);
    let mut buttons: Vec<_> = panel.query_all_by_role(Role::Button).filter(|button| button.rect().top() >= list).collect();
    buttons.sort_by(|a, b| a.rect().left().total_cmp(&b.rect().left()));
    buttons.iter().map(|button| button.accesskit_node().label().unwrap_or_default()).collect()
}

fn click(h: &mut AppHarness, button: &str) {
    panel(h).get_by_role_and_label(Role::Button, button).click();
    h.run_steps(8);
}

/// The name and the size of each character style.
fn styles(h: &AppHarness) -> Vec<(String, Option<f64>)> {
    let styles = &h.state().session.active().unwrap().doc.text_styles.character;
    styles.iter().map(|style| (style.name.clone(), style.attrs.get("size_pt").and_then(Value::as_f64))).collect()
}

/// Whether the text overrides its style.
fn overridden(h: &mut AppHarness) -> bool {
    h.state_mut().run("type.characterStyle.list", json!({})).unwrap()["current"]["characterOverride"] == json!(true)
}

/// Picks `item` in the panel menu, or with `row` in the menu a right-click on the row of "Loud" opens.
fn pick(h: &mut AppHarness, row: bool, item: &str) {
    if row {
        panel(h).get_by_role_and_label(Role::ListItem, "Loud, overridden").click_secondary();
    } else {
        panel(h).get_by_role_and_label(Role::Button, "Panel Menu").click();
    }
    h.run_steps(12);
    h.get_by_role_and_label(Role::MenuItem, item).click();
    h.run_steps(12);
}

#[test]
fn the_character_styles_panel_has_four_bottom_buttons() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    assert_eq!(bottom_buttons(&harness("characterStyles")), [CLEAR, REDEFINE, NEW, DELETE]);
}

#[test]
fn each_bottom_button_runs_its_command() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness("characterStyles");
    assert!(overridden(&mut h));
    click(&mut h, CLEAR);
    assert!(!overridden(&mut h), "Clear Override");
    assert_eq!(styles(&h), [("Loud".to_owned(), Some(40.0))], "the style keeps its size");

    let mut h = harness("characterStyles");
    click(&mut h, REDEFINE);
    assert_eq!(styles(&h), [("Loud".to_owned(), Some(30.0))], "Redefine gives the style the text's size");

    let mut h = harness("characterStyles");
    click(&mut h, NEW);
    assert_eq!(styles(&h).len(), 2, "New");

    let mut h = harness("characterStyles");
    click(&mut h, DELETE);
    assert_eq!(styles(&h).len(), 1, "Delete asks first (#27579)");
    h.get_by_role_and_label(Role::Button, "Yes").click();
    h.run_steps(8);
    assert_eq!(styles(&h), [], "Delete");
}

#[test]
fn both_menus_still_open_style_options_and_duplicate_a_style() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    for row in [false, true] {
        let mut h = harness("characterStyles");
        pick(&mut h, row, "Style Options…");
        assert!(crate::panels::type_panels_ui::options_dialog::current(h.state()).is_some(), "row menu: {row}");
        let mut h = harness("characterStyles");
        pick(&mut h, row, "Duplicate Style");
        assert_eq!(styles(&h).len(), 2, "row menu: {row}");
    }
}

#[test]
fn the_paragraph_styles_panel_keeps_its_six_buttons() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let buttons = bottom_buttons(&harness("paragraphStyles"));
    assert_eq!(buttons.len(), 6, "{buttons:?}");
    assert!(buttons.iter().any(|name| name == "Style Options…") && buttons.iter().any(|name| name == "Duplicate style"), "{buttons:?}");
}

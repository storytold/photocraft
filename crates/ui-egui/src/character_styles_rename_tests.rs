//! #27589: Rename Style in the Character Styles panel menu edits the name of the selected style in its row.

use std::sync::Arc;

use craft::settings::testing::MemoryFiles;
use egui::accesskit::Role;
use egui::{Event, Key};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, Node};
use photocraft_doc::LayerContent;
use serde_json::json;

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::type_panels_ui::options_dialog;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

const RENAME: &str = "Rename Style";

/// The app with `panel` in a window of its own. With `document`, it holds a type layer in the style "Loud" with a size
/// of its own, and the style "Quiet" next to it.
fn harness(panel: &str, document: bool) -> AppHarness {
    let files = Arc::new(MemoryFiles::new());
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::testing::services_over(&files));
    if document {
        app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
        let layer = app.run("type.create", json!({"text": "Hello World", "x": 20, "y": 120, "size": 12})).unwrap()["layer"].clone();
        let kind = panel.trim_end_matches('s');
        let new = |app: &mut PhotocraftApp, name: &str, size: u32| {
            app.run(&format!("type.{kind}.new"), json!({"name": name, "attrs": {"size": size}, "fromSelection": false})).unwrap()["id"].clone()
        };
        let loud = new(&mut app, "Loud", 40);
        new(&mut app, "Quiet", 8);
        app.run(&format!("type.{kind}.apply"), json!({"id": loud})).unwrap();
        app.run("type.setStyle", json!({"layer": layer, "size": 30})).unwrap();
    }
    // Without a document the Home screen would hide the panel.
    app.session.prefs.edit(|prefs| prefs.general.auto_show_home_screen = false);
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, &format!("window.panel.{panel}"), json!({"show": true})).unwrap();
    crate::menus::invoke(&mut app, &ctx, "window.panel.float", json!({"panel": panel})).unwrap();
    // It lies under the panel and would take a click meant for a row.
    app.ui.panels.context_task_bar = false;
    let mut h = app_harness(app);
    h.run_steps(8);
    h
}

/// The styles panel the harness opened.
fn panel(h: &AppHarness) -> Node<'_> {
    h.query_by_role_and_label(Role::TabPanel, "Character Styles").unwrap_or_else(|| h.get_by_role_and_label(Role::TabPanel, "Paragraph Styles"))
}

/// Clicks the row `name` `times` times, too late to go on with an earlier double click.
fn click_row(h: &mut AppHarness, name: &str, times: usize) {
    h.input_mut().time = Some(h.ctx.input(|i| i.time) + 2.0);
    h.step();
    h.input_mut().time = None;
    for _ in 0..times {
        panel(h).get_by_role_and_label(Role::ListItem, name).click();
        h.step();
    }
    h.run_steps(6);
}

fn open_menu(h: &mut AppHarness) {
    panel(h).get_by_role_and_label(Role::Button, "Panel Menu").click();
    h.run_steps(12);
}

/// Whether the panel menu offers Rename Style.
fn offered(h: &mut AppHarness) -> bool {
    open_menu(h);
    let enabled = !h.get_by_role_and_label(Role::MenuItem, RENAME).accesskit_node().is_disabled();
    h.key_press(Key::Escape);
    h.run_steps(6);
    enabled
}

/// Picks Rename Style in the panel menu.
fn rename(h: &mut AppHarness) {
    open_menu(h);
    h.get_by_role_and_label(Role::MenuItem, RENAME).click();
    h.run_steps(12);
}

/// The name field open in a row: its accessible name and its text.
fn field(h: &AppHarness) -> Option<(String, String)> {
    panel(h).query_all_by_role(Role::TextInput).map(|field| field.accesskit_node()).find_map(|node| {
        let label = node.label().unwrap_or_default();
        if node.is_hidden() {
            return None;
        }
        assert!(node.is_focused(), "the field has the keyboard focus");
        Some((label, node.value().unwrap_or_default()))
    })
}

/// Types `text` over the selection, or erases it when `text` is empty, then presses Enter.
fn enter(h: &mut AppHarness, text: &str) {
    if text.is_empty() {
        h.key_press(Key::Backspace);
    } else {
        h.event(Event::Text(text.to_owned()));
    }
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(6);
}

fn names(h: &AppHarness) -> Vec<String> {
    h.state().session.active().unwrap().doc.text_styles.character.iter().map(|style| style.name.clone()).collect()
}

fn history(h: &AppHarness) -> usize {
    h.state().session.active().unwrap().history.entries().len()
}

#[test]
fn rename_style_is_offered_for_a_named_style_alone() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness("characterStyles", true);
    click_row(&mut h, "Quiet", 1);
    assert!(offered(&mut h), "a named style");
    click_row(&mut h, "None", 1);
    assert!(!offered(&mut h), "None");
    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    h.run_steps(6);
    click_row(&mut h, "Quiet", 1);
    assert!(offered(&mut h), "a named style, with a layer active that is not type");
    h.state_mut().run("file.close", json!({"save": false})).unwrap();
    h.run_steps(6);
    assert!(!offered(&mut h), "the document closed with the style selected");
    assert!(!offered(&mut harness("characterStyles", false)), "no document");
}

#[test]
fn rename_style_is_greyed_for_type_that_uses_several_styles() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness("characterStyles", true);
    let doc = h.state().session.active().unwrap();
    let (layer, loud) = (doc.active_layer.unwrap().0, doc.doc.text_styles.character[0].id);
    click_row(&mut h, "Quiet", 1);
    assert!(offered(&mut h), "one style in use");
    h.state_mut().run("type.characterStyle.apply", json!({"id": loud, "layer": layer, "range": [0, 5]})).unwrap();
    h.run_steps(6);
    assert!(!offered(&mut h), "Loud and Quiet in use, Quiet clicked before");
}

#[test]
fn enter_gives_the_style_its_new_name_and_the_list_the_focus_back() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness("characterStyles", true);
    click_row(&mut h, "Quiet", 1);
    rename(&mut h);
    assert_eq!(field(&h), Some(("Quiet".to_owned(), "Quiet".to_owned())));
    h.state_mut().perf.last_command = String::new();
    enter(&mut h, "Soft");
    assert_eq!(h.state().perf.last_command, "type.characterStyle.rename", "a changed name runs the rename command last");
    assert_eq!(names(&h), ["Loud", "Soft"], "typing replaced the whole name");
    assert_eq!(field(&h), None, "the field closed");
    assert!(options_dialog::current(h.state()).is_none(), "Enter in the field opens no Style Options");
    // Clicking applied the style, whose size the text overrides.
    panel(&h).get_by_role_and_label(Role::ListItem, "Soft, overridden");
    let lead = |h: &AppHarness| h.state().ui.type_panels.style_selection[0].lead;
    let before = lead(&h);
    h.key_press(Key::ArrowUp);
    h.run_steps(6);
    assert!(lead(&h).is_some() && lead(&h) != before, "the list has the focus: an arrow key moves its selection");
}

#[test]
fn an_overridden_style_is_renamed_by_its_plain_name_and_an_empty_or_same_name_changes_nothing() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness("characterStyles", true);
    let before = (names(&h), history(&h));
    for typed in ["", "Loud"] {
        rename(&mut h);
        assert_eq!(field(&h), Some(("Loud".to_owned(), "Loud".to_owned())), "the row reads Loud+");
        h.state_mut().perf.last_command = String::new();
        enter(&mut h, typed);
        assert_eq!(field(&h), None, "Enter closed the field: {typed:?}");
        assert_ne!(h.state().perf.last_command, "type.characterStyle.rename", "no rename command ran: {typed:?}");
        assert_eq!((names(&h), history(&h)), before, "{typed:?}");
    }
}

#[test]
fn escape_keeps_the_old_name_and_a_click_on_another_row_commits_the_typed_one() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness("characterStyles", true);
    click_row(&mut h, "Quiet", 1);
    for (escape, expected) in [(true, ["Loud", "Quiet"]), (false, ["Loud", "Soft"])] {
        rename(&mut h);
        h.event(Event::Text("Soft".to_owned()));
        h.run_steps(2);
        if escape {
            h.key_press(Key::Escape);
            h.run_steps(6);
        } else {
            click_row(&mut h, "Loud", 1);
        }
        assert_eq!(field(&h), None, "the field closed, Escape: {escape}");
        assert_eq!(names(&h), expected, "Escape: {escape}");
    }
}

#[test]
fn during_a_text_edit_the_typed_name_and_its_keys_stay_out_of_the_text() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    for (key, expected) in [(Key::Escape, ["Loud", "Quiet"]), (Key::Enter, ["Soft", "Quiet"])] {
        let mut h = harness("characterStyles", true);
        let app = h.state_mut();
        let ctx = app.ctx().clone();
        crate::type_tool::edit_active(app, &ctx).unwrap();
        h.run_steps(4);
        rename(&mut h);
        assert!(field(&h).is_some(), "the field opens during the edit");
        h.event(Event::Text("Soft".to_owned()));
        h.run_steps(2);
        h.key_press(key);
        h.run_steps(6);
        assert_eq!(names(&h), expected, "{key:?}");
        assert!(h.state().ui.text_edit.is_some(), "{key:?} doesn't end the edit");
        let doc = h.state().session.active().unwrap();
        let Some(LayerContent::Text(text)) = doc.doc.layer(doc.active_layer.unwrap()).map(|layer| &layer.content) else { panic!("a type layer") };
        assert_eq!(text.text, "Hello World", "{key:?}");
    }
}

#[test]
fn a_document_switch_closes_the_open_field_and_renames_in_neither_document() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness("characterStyles", true);
    click_row(&mut h, "Quiet", 1);
    rename(&mut h);
    h.event(Event::Text("Soft".to_owned()));
    h.run_steps(2);
    assert_eq!(field(&h), Some(("Quiet".to_owned(), "Soft".to_owned())), "the field is open");
    let id = h.state().session.active().unwrap().doc.text_styles.character[1].id;
    let app = h.state_mut();
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    for name in ["Wide", "Narrow"] {
        app.run("type.characterStyle.new", json!({"name": name, "attrs": {}, "fromSelection": false})).unwrap();
    }
    assert_eq!(app.session.active().unwrap().doc.text_styles.character[1].id, id, "both documents have a style with the id being renamed");
    h.run_steps(6);
    assert_eq!(field(&h), None, "the field closed");
    h.key_press(Key::Enter);
    h.run_steps(6);
    assert_eq!(names(&h), ["Wide", "Narrow"]);
    h.state_mut().run("document.activate", json!({"document": 0})).unwrap();
    h.run_steps(6);
    assert_eq!(field(&h), None, "the field stays closed back in the first document");
    h.key_press(Key::Enter);
    h.run_steps(6);
    assert_eq!(names(&h), ["Loud", "Quiet"]);
}

#[test]
fn a_double_click_opens_style_options_and_no_name_field() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness("characterStyles", true);
    click_row(&mut h, "Quiet", 2);
    assert!(options_dialog::current(h.state()).is_some());
    assert_eq!(field(&h), None);
}

#[test]
fn the_paragraph_styles_menu_has_no_rename_style() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness("paragraphStyles", true);
    open_menu(&mut h);
    assert!(h.query_by_role_and_label(Role::MenuItem, "Delete Style").is_some(), "the panel menu is open");
    assert!(h.query_by_role_and_label(Role::MenuItem, RENAME).is_none());
}

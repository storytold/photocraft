//! #27582: Ctrl+click selects several rows of the Character Styles panel, and Delete removes them together.

use std::sync::Arc;

use craft::settings::testing::MemoryFiles;
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, Node};
use photocraft_doc::{LayerContent, LayerId, TextLayer};
use serde_json::json;

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;

pub(crate) type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// The Character Styles panel's bottom buttons (#27591).
pub(crate) const TRASH: &str = "Delete the character style";
const NEW: &str = "Create a character style";
const REDEFINE: &str = "Update the character style with the text's overrides";
/// The Paragraph Styles panel's bin.
pub(crate) const PARAGRAPH_TRASH: &str = "Delete the paragraph style";

/// The selected type layer "Hello World", the styles "Loud", "Quiet" and "Plain" of `panel`, and `panel` in a window of
/// its own.
pub(crate) fn harness(panel: &str) -> (AppHarness, u64) {
    let files = Arc::new(MemoryFiles::new());
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::testing::services_over(&files));
    app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    let layer = app.run("type.create", json!({"text": "Hello World", "x": 20, "y": 120, "size": 12})).unwrap()["layer"].as_u64().unwrap();
    let kind = panel.trim_end_matches('s');
    for (name, size) in [("Loud", 40), ("Quiet", 8), ("Plain", 12)] {
        app.run(&format!("type.{kind}.new"), json!({"name": name, "attrs": {"size": size}, "fromSelection": false})).unwrap();
    }
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, &format!("window.panel.{panel}"), json!({"show": true})).unwrap();
    crate::menus::invoke(&mut app, &ctx, "window.panel.float", json!({"panel": panel})).unwrap();
    // It lies under the panel and would take a click meant for a row.
    app.ui.panels.context_task_bar = false;
    let mut h = app_harness(app);
    h.run_steps(8);
    (h, layer)
}

fn names(h: &AppHarness) -> Vec<String> {
    h.state().session.active().unwrap().doc.text_styles.character.iter().map(|d| d.name.clone()).collect()
}

pub(crate) fn text(h: &AppHarness, layer: u64) -> TextLayer {
    match &h.state().session.active().unwrap().doc.layer(LayerId(layer)).unwrap().content {
        LayerContent::Text(t) => t.clone(),
        other => panic!("not type: {other:?}"),
    }
}

/// The id of the character style the text uses.
fn in_use(h: &AppHarness, layer: u64) -> Option<u32> {
    text(h, layer).char_runs()[0].style.style_sheet
}

/// The styles panel the harness opened.
pub(crate) fn panel(h: &AppHarness) -> Node<'_> {
    h.query_by_role_and_label(Role::TabPanel, "Character Styles").unwrap_or_else(|| h.get_by_role_and_label(Role::TabPanel, "Paragraph Styles"))
}

/// Clicks the row `name` with `mods` held, too late to be the second click of a double click.
pub(crate) fn click_row(h: &mut AppHarness, name: &str, mods: Modifiers) {
    h.input_mut().time = Some(h.ctx.input(|i| i.time) + 2.0);
    h.step();
    h.input_mut().time = None;
    let row = panel(h).get_by_role_and_label(Role::ListItem, name);
    if mods.is_none() {
        row.click()
    } else {
        row.click_modifiers(mods)
    }
    h.run_steps(6);
}

/// The names of the selected rows, in list order.
pub(crate) fn picked(h: &AppHarness) -> Vec<String> {
    panel(h)
        .get_all_by_role(Role::ListItem)
        .filter(|row| row.accesskit_node().is_selected() == Some(true))
        .filter_map(|row| row.accesskit_node().label())
        .collect()
}

pub(crate) fn enabled(h: &AppHarness, role: Role, name: &str) -> bool {
    !h.get_by_role_and_label(role, name).accesskit_node().is_disabled()
}

/// Whether the panel menu offers `name`; Duplicate is in the menus alone (#27591).
fn menu_enabled(h: &mut AppHarness, name: &str) -> bool {
    panel(h).get_by_role_and_label(Role::Button, "Panel Menu").click();
    h.run_steps(12);
    let enabled = enabled(h, Role::MenuItem, name);
    h.key_press(Key::Escape);
    h.run_steps(6);
    enabled
}

/// Deletes with the footer button, or the Delete key, and agrees where the panel asks first (#27579).
pub(crate) fn delete(h: &mut AppHarness, by_key: bool) {
    if by_key {
        h.key_press(Key::Delete);
    } else {
        let paragraph = h.query_by_role_and_label(Role::TabPanel, "Paragraph Styles").is_some();
        h.get_by_role_and_label(Role::Button, if paragraph { PARAGRAPH_TRASH } else { TRASH }).click();
    }
    h.run_steps(6);
    agree(h);
}

/// Answers the question before a delete, where the panel asks one.
pub(crate) fn agree(h: &mut AppHarness) {
    if h.state().dialog_open() {
        h.key_press(Key::Enter);
        h.run_steps(6);
        assert!(!h.state().dialog_open(), "one question for all of them");
    }
}

#[test]
fn ctrl_click_selects_both_rows_and_applies_nothing_until_a_plain_click() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, layer) = harness("characterStyles");
    click_row(&mut h, "Loud", Modifiers::NONE);
    let loud = in_use(&h, layer);
    assert!(loud.is_some(), "a click applies the style");
    let state = |h: &AppHarness| (h.state().session.active().unwrap().history.entries(), text(h, layer));
    let before = state(&h);
    click_row(&mut h, "Plain", Modifiers::COMMAND);
    assert_eq!(picked(&h), ["Loud", "Plain"]);
    assert!(state(&h) == before, "nothing applied, no history state");

    click_row(&mut h, "Quiet", Modifiers::NONE);
    assert_eq!(picked(&h), ["Quiet"]);
    assert!(in_use(&h, layer).is_some_and(|id| Some(id) != loud), "and applies as a click does");
}

#[test]
fn several_rows_leave_only_delete_in_the_footer_and_the_panel_menu() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    for several in [false, true] {
        let (mut h, layer) = harness("characterStyles");
        click_row(&mut h, "Loud", Modifiers::NONE);
        // The footer offers Redefine only for overrides (#27586).
        h.state_mut().run("type.setStyle", json!({"layer": layer, "size": 30})).unwrap();
        h.run_steps(6);
        if several {
            click_row(&mut h, "Plain", Modifiers::COMMAND);
        }
        for name in [NEW, REDEFINE] {
            assert_eq!(enabled(&h, Role::Button, name), !several, "{name}, several {several}");
        }
        assert!(enabled(&h, Role::Button, TRASH));
        panel(&h).get_by_role_and_label(Role::Button, "Panel Menu").click();
        h.run_steps(12);
        for name in ["New Character Style", "Redefine Style", "Duplicate Style", "Style Options…"] {
            assert_eq!(enabled(&h, Role::MenuItem, name), !several, "menu {name}, several {several}");
        }
        assert!(enabled(&h, Role::MenuItem, "Delete Style"));
    }
}

#[test]
fn delete_removes_every_selected_style_but_none_and_the_text_keeps_its_look() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    for by_key in [false, true] {
        let (mut h, layer) = harness("characterStyles");
        click_row(&mut h, "Loud", Modifiers::NONE);
        let before = text(&h, layer).char_runs()[0].style.clone();
        click_row(&mut h, "None", Modifiers::COMMAND);
        click_row(&mut h, "Plain", Modifiers::COMMAND);
        assert_eq!(picked(&h).len(), 3);
        delete(&mut h, by_key);
        assert_eq!(names(&h), ["Quiet"], "by key {by_key}");
        assert_eq!(panel(&h).query_all_by_role(Role::ListItem).count(), 2, "None stays in the list");
        let after = text(&h, layer).char_runs()[0].style.clone();
        assert_eq!(after, photocraft_doc::text::CharStyle { style_sheet: None, ..before });
        // The deleted rows no longer count: the panel is back to at most one row.
        assert!(h.state().ui.type_panels.style_selection[0].items.len() < 2);
        assert!(enabled(&h, Role::Button, NEW), "by key {by_key}");
    }
}

#[test]
fn a_deleted_style_is_no_longer_the_selected_row() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, _) = harness("characterStyles");
    click_row(&mut h, "Loud", Modifiers::NONE);
    assert!(menu_enabled(&mut h, "Duplicate Style"));
    delete(&mut h, false);
    assert_eq!(names(&h), ["Quiet", "Plain"]);
    assert!(!menu_enabled(&mut h, "Duplicate Style"), "the deleted style is not the menu's target");
}

#[test]
fn a_selection_does_not_carry_over_to_another_document() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, _) = harness("characterStyles");
    click_row(&mut h, "Loud", Modifiers::NONE);
    click_row(&mut h, "Plain", Modifiers::COMMAND);
    assert_eq!(picked(&h), ["Loud", "Plain"]);
    let ids = |h: &AppHarness| h.state().session.active().unwrap().doc.text_styles.character.iter().map(|d| d.id).collect::<Vec<_>>();
    let first = ids(&h);
    let app = h.state_mut();
    app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    for name in ["One", "Two", "Three"] {
        app.run("type.characterStyle.new", json!({"name": name, "attrs": {"size": 20}, "fromSelection": false})).unwrap();
    }
    h.run_steps(8);
    assert_eq!(ids(&h), first, "both documents use the same style ids");
    assert!(picked(&h).is_empty(), "{:?}", picked(&h));
    assert!(!enabled(&h, Role::Button, TRASH), "nothing is selected here");
}

#[test]
fn a_selection_does_not_carry_over_to_the_document_opened_again() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, _) = harness("characterStyles");
    click_row(&mut h, "Loud", Modifiers::NONE);
    click_row(&mut h, "Plain", Modifiers::COMMAND);
    assert_eq!(picked(&h), ["Loud", "Plain"]);
    // Closed and opened again between two frames, as while the panel is hidden. A file keeps its document id.
    let app = h.state_mut();
    let doc = app.session.active().unwrap().doc.clone();
    app.run("file.close", json!({"save": false})).unwrap();
    app.session.add_document((*doc).clone(), None);
    h.run_steps(8);
    assert_eq!(h.state().session.active().unwrap().doc.id, doc.id);
    assert!(picked(&h).is_empty(), "{:?}", picked(&h));
}

#[test]
fn shift_click_selects_no_range() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, _) = harness("characterStyles");
    click_row(&mut h, "Loud", Modifiers::NONE);
    click_row(&mut h, "Plain", Modifiers::SHIFT);
    assert_eq!(picked(&h), ["Plain"]);
}

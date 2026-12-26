//! #27590: the Character Styles panel menu has the reference application's entries in its order, and none that is
//! enabled without doing something.

use std::sync::Arc;

use craft::behavior::Selection;
use craft::settings::testing::MemoryFiles;
use craft::ui::menu::PanelRow;
use egui::Key;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, Node};
use serde_json::json;

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

const LOAD: &str = "Load Default Type Styles";
const SAVE: &str = "Save Default Type Styles";
const LOAD_FILE: &str = "Load Character Styles…";
/// The panel's own entries, in order.
const ENTRIES: [&str; 9] =
    ["New Character Style", "Style Options…", "Duplicate Style", "Delete Style", "Redefine Style", LOAD_FILE, "Clear Override", LOAD, SAVE];

/// The app with `panel` in a window of its own. With `document`, it holds a type layer in the style "Loud" with a size
/// of its own.
fn harness(panel: &str, document: bool) -> AppHarness {
    let files = Arc::new(MemoryFiles::new());
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::testing::services_over(&files));
    if document {
        app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
        let layer = app.run("type.create", json!({"text": "Hello World", "x": 20, "y": 120, "size": 12})).unwrap()["layer"].clone();
        let style = app.run("type.characterStyle.new", json!({"name": "Loud", "attrs": {"size": 40}, "fromSelection": false})).unwrap();
        app.run("type.characterStyle.apply", json!({"id": style["id"]})).unwrap();
        app.run("type.setStyle", json!({"layer": layer, "size": 30})).unwrap();
    }
    // Without a document the Home screen would hide the panel.
    app.session.prefs.edit(|prefs| prefs.general.auto_show_home_screen = false);
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, &format!("window.panel.{panel}"), json!({"show": true})).unwrap();
    crate::menus::invoke(&mut app, &ctx, "window.panel.float", json!({"panel": panel})).unwrap();
    // It lies under the panel and would take a click meant for it.
    app.ui.panels.context_task_bar = false;
    let mut h = app_harness(app);
    h.run_steps(8);
    h
}

fn panel(h: &AppHarness) -> Node<'_> {
    h.query_by_role_and_label(Role::TabPanel, "Character Styles").unwrap_or_else(|| h.get_by_role_and_label(Role::TabPanel, "Paragraph Styles"))
}

fn open_menu(h: &mut AppHarness) {
    panel(h).get_by_role_and_label(Role::Button, "Panel Menu").click();
    h.run_steps(12);
}

/// The open menu's entries from `first` on, with whether each is enabled.
fn entries(h: &AppHarness, first: &str) -> Vec<(String, bool)> {
    h.query_all_by_role(Role::MenuItem)
        .map(|item| item.accesskit_node())
        .map(|node| (node.label().unwrap_or_default(), !node.is_disabled()))
        .skip_while(|(label, _)| label != first)
        .collect()
}

/// Opens the panel menu, picks `entry` and lets it run.
fn pick(h: &mut AppHarness, entry: &str) {
    open_menu(h);
    h.get_by_role_and_label(Role::MenuItem, entry).click();
    h.run_steps(12);
}

fn styles(h: &AppHarness) -> Vec<String> {
    h.state().session.active().unwrap().doc.text_styles.character.iter().map(|style| style.name.clone()).collect()
}

#[test]
fn the_entries_come_in_order_before_the_docks_own() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness("characterStyles", true);
    let rows = crate::panels::panel_docking::customized_rows(h.state(), "characterStyles");
    let groups: Vec<usize> = rows.split(|row| matches!(row, PanelRow::Separator)).map(<[_]>::len).collect();
    assert_eq!(groups, [2, 4, 1, 2], "a separator between the groups");
    open_menu(&mut h);
    let shown: Vec<String> = entries(&h, ENTRIES[0]).into_iter().map(|(label, _)| label).collect();
    assert_eq!(shown[..ENTRIES.len()], ENTRIES);
    assert!(shown[ENTRIES.len()..].iter().any(|label| label == "Close"), "{shown:?}");
    assert!(!shown.iter().any(|label| label == "Select All Unused"));
}

#[test]
fn without_a_document_the_panels_own_entries_are_greyed() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness("characterStyles", false);
    open_menu(&mut h);
    let own = &entries(&h, ENTRIES[0])[..ENTRIES.len()];
    assert!(own.iter().all(|(_, enabled)| !enabled), "{own:?}");
}

#[test]
fn with_several_styles_selected_the_load_and_save_entries_are_greyed() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness("characterStyles", true);
    h.state_mut().run("type.characterStyle.new", json!({"name": "Quiet", "attrs": {"size": 8}, "fromSelection": false})).unwrap();
    let ids: Vec<u64> = h.state().session.active().unwrap().doc.text_styles.character.iter().map(|style| u64::from(style.id)).collect();
    h.state_mut().ui.type_panels.style_selection[0] = Selection::new(ids.clone(), Some(ids[0]), Some(ids[0]));
    h.run_steps(4);
    open_menu(&mut h);
    let greyed: Vec<String> = entries(&h, ENTRIES[0]).into_iter().filter(|(_, enabled)| !enabled).map(|(label, _)| label).collect();
    for entry in [LOAD_FILE, LOAD, SAVE] {
        assert!(greyed.iter().any(|label| label == entry), "{entry}: {greyed:?}");
    }
}

#[test]
fn the_default_type_styles_entries_run_the_type_menus_commands() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness("characterStyles", true);
    pick(&mut h, SAVE);
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);
    // Load adds the saved styles to a document that has type.
    h.state_mut().run("file.new", json!({"width": 64, "height": 64})).unwrap();
    h.state_mut().run("type.create", json!({"text": "Abc", "x": 4, "y": 32, "size": 12})).unwrap();
    h.run_steps(6);
    assert!(styles(&h).is_empty());
    pick(&mut h, LOAD);
    assert_eq!(styles(&h), ["Loud"]);
}

#[test]
fn every_enabled_entry_does_something() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness("characterStyles", true);
    open_menu(&mut h);
    let own = entries(&h, ENTRIES[0])[..ENTRIES.len()].to_vec();
    assert!(own.iter().all(|(_, enabled)| *enabled), "a type layer that overrides its style: {own:?}");
    h.key_press(Key::Escape);
    h.run_steps(6);

    // Changes to the list of styles add no history step (#27593), so the list counts too.
    let state = |h: &AppHarness| {
        let active = h.state().session.active().unwrap();
        let list: Vec<_> = active.doc.text_styles.character.iter().map(|style| (style.name.clone(), style.attrs.clone())).collect();
        (list, active.history.entries().len())
    };
    for entry in ["New Character Style", "Duplicate Style", "Delete Style", "Redefine Style", "Clear Override"] {
        let mut h = harness("characterStyles", true);
        let before = state(&h);
        pick(&mut h, entry);
        if entry == "Delete Style" {
            // It asks first (#27579).
            h.get_by_role_and_label(Role::Button, "Yes").click();
            h.run_steps(6);
        }
        assert!(state(&h) != before, "{entry}: {}", h.state().ui.status);
    }
    pick(&mut h, "Style Options…");
    assert!(h.state().ui.type_panels.options.is_some());
}

#[test]
fn the_paragraph_styles_menu_has_its_entries_with_the_load_after_redefine() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness("paragraphStyles", true);
    open_menu(&mut h);
    let shown: Vec<String> = entries(&h, "Clear Override").into_iter().map(|(label, _)| label).collect();
    let expected =
        ["Clear Override", "Redefine Style", "Load Paragraph Styles…", "New Style", "Duplicate Style", "Delete Style", "Style Options…", "Select All Unused"];
    assert_eq!(shown[..expected.len()], expected);
}

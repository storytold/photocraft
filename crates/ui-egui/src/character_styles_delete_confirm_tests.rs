//! #27579: Delete in the Character Styles panel asks first, as in the reference application.

use std::sync::Arc;

use craft::behavior::Selection;
use craft::settings::testing::MemoryFiles;
use egui::Key;
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{LayerContent, LayerId, TextLayer};
use photocraft_engine::prefs::RESET_WARNING_DIALOGS;
use serde_json::json;

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::{app_harness, tap};

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// Delete on the Character Styles panel and on the Paragraph Styles panel.
const TRASH: [&str; 2] = ["Delete the character style", "Delete style"];
const SKIP: &str = "Don't show again";
const DELETE_LOUD: &str = "Delete the character style \"Loud\"?";
const DELETE_SELECTED: &str = "Delete selected character styles?";

/// One launch of the app with its preferences in `files`: the selected type layer "Hello World",
/// the styles "Loud", "Quiet" and "Plain" of `panel`, and `panel` in a window of its own.
fn launch(files: &Arc<MemoryFiles>, panel: &str) -> (AppHarness, u64) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::testing::services_over(files));
    app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    let layer = app.run("type.create", json!({"text": "Hello World", "x": 20, "y": 120, "size": 12})).unwrap()["layer"].as_u64().unwrap();
    let kind = panel.trim_end_matches('s');
    for (name, size) in [("Loud", 40), ("Quiet", 8), ("Plain", 12)] {
        app.run(&format!("type.{kind}.new"), json!({"name": name, "attrs": {"size": size}, "fromSelection": false})).unwrap();
    }
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, &format!("window.panel.{panel}"), json!({"show": true})).unwrap();
    crate::menus::invoke(&mut app, &ctx, "window.panel.float", json!({"panel": panel})).unwrap();
    // It lies under the panel and comes to the front when a dialog closes, so it would take the next click on Delete.
    app.ui.panels.context_task_bar = false;
    let mut h = app_harness(app);
    h.run_steps(8);
    (h, layer)
}

fn harness() -> (AppHarness, u64) {
    launch(&Arc::new(MemoryFiles::new()), "characterStyles")
}

fn names(h: &AppHarness) -> Vec<String> {
    h.state().session.active().unwrap().doc.text_styles.character.iter().map(|d| d.name.clone()).collect()
}

fn text(h: &AppHarness, layer: u64) -> TextLayer {
    match &h.state().session.active().unwrap().doc.layer(LayerId(layer)).unwrap().content {
        LayerContent::Text(t) => t.clone(),
        other => panic!("not type: {other:?}"),
    }
}

/// Selects the styles `names` in the panel, as its rows do.
fn pick(h: &mut AppHarness, names: &[&str]) {
    let ids: Vec<u64> = {
        let list = &h.state().session.active().unwrap().doc.text_styles.character;
        names.iter().map(|name| u64::from(list.iter().find(|d| d.name == *name).unwrap().id)).collect()
    };
    h.state_mut().ui.type_panels.style_selection[0] = Selection::new(ids.clone(), ids.first().copied(), ids.first().copied());
    h.run_steps(4);
}

fn trash(h: &mut AppHarness) {
    h.query_by_role_and_label(Role::Button, TRASH[0]).unwrap_or_else(|| h.get_by_role_and_label(Role::Button, TRASH[1])).click();
    h.run_steps(6);
}

fn press(h: &mut AppHarness, key: Key) {
    h.key_press(key);
    h.run_steps(6);
}

fn click(h: &mut AppHarness, role: Role, label: &str) {
    h.get_by_role_and_label(role, label).click();
    h.run_steps(6);
}

fn asks(h: &AppHarness, question: &str) -> bool {
    h.state().dialog_open() && h.query_all_by_label(question).next().is_some()
}

#[test]
fn the_trash_button_and_the_menu_entry_ask_and_name_the_style() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    for menu in [false, true] {
        let (mut h, _) = harness();
        h.get_all_by_label("Loud").next().unwrap().click();
        h.run_steps(4);
        if menu {
            h.get_by_role_and_label(Role::TabPanel, "Character Styles").get_by_role_and_label(Role::Button, "Panel Menu").click();
            h.run_steps(12);
            click(&mut h, Role::MenuItem, "Delete Style");
        } else {
            trash(&mut h);
        }
        assert_eq!(names(&h), ["Loud", "Quiet", "Plain"], "nothing is deleted before the answer, menu {menu}");
        assert!(asks(&h, DELETE_LOUD), "menu {menu}");
        assert_eq!(h.get_by_role_and_label(Role::CheckBox, SKIP).accesskit_node().toggled(), Some(Toggled::False));
        click(&mut h, Role::Button, "Yes");
        assert_eq!(names(&h), ["Quiet", "Plain"], "menu {menu}");
        assert!(!h.state().dialog_open());
        pick(&mut h, &["Quiet"]);
        trash(&mut h);
        assert!(asks(&h, "Delete the character style \"Quiet\"?"), "without the box ticked it asks each time, menu {menu}");
    }
}

#[test]
fn several_styles_get_one_question() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, _) = harness();
    pick(&mut h, &["Loud", "Plain"]);
    trash(&mut h);
    assert!(asks(&h, DELETE_SELECTED));
    assert_eq!(names(&h).len(), 3);
    press(&mut h, Key::Enter);
    assert_eq!(names(&h), ["Quiet"]);
    assert!(!h.state().dialog_open(), "no second question");
}

#[test]
fn enter_is_yes_and_the_text_keeps_its_look() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, layer) = harness();
    let id = h.state().session.active().unwrap().doc.text_styles.character[0].id;
    h.state_mut().run("type.characterStyle.apply", json!({"id": id, "layer": layer})).unwrap();
    h.run_steps(4);
    let before = text(&h, layer).char_runs()[0].style.clone();
    assert_eq!((before.size_pt, before.style_sheet), (40.0, Some(id)));
    trash(&mut h);
    assert!(asks(&h, DELETE_LOUD), "without a picked row it is the style in use");
    press(&mut h, Key::Enter);
    assert_eq!(names(&h), ["Quiet", "Plain"]);
    let after = text(&h, layer).char_runs()[0].style.clone();
    assert_eq!(after, photocraft_doc::text::CharStyle { style_sheet: None, ..before });
}

#[test]
fn no_and_escape_leave_the_list_and_the_history_unchanged() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    for escape in [false, true] {
        let (mut h, _) = harness();
        pick(&mut h, &["Loud"]);
        let state = |h: &AppHarness| {
            let st = h.state().session.active().unwrap();
            (st.doc.text_styles.clone(), st.history.entries(), st.revision)
        };
        let before = state(&h);
        trash(&mut h);
        assert!(asks(&h, DELETE_LOUD));
        // A box ticked before No is not kept.
        click(&mut h, Role::CheckBox, SKIP);
        if escape {
            press(&mut h, Key::Escape);
        } else {
            click(&mut h, Role::Button, "No");
        }
        assert!(!h.state().dialog_open());
        assert!(state(&h) == before, "escape {escape}");
        trash(&mut h);
        assert!(asks(&h, DELETE_LOUD), "it asks again, escape {escape}");
    }
}

#[test]
fn dont_show_again_deletes_at_once_until_the_warnings_are_reset() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let files = Arc::new(MemoryFiles::new());
    let (mut h, _) = launch(&files, "characterStyles");
    pick(&mut h, &["Loud"]);
    trash(&mut h);
    click(&mut h, Role::CheckBox, SKIP);
    press(&mut h, Key::Enter);
    assert_eq!(names(&h), ["Quiet", "Plain"]);
    drop(h);

    let (mut h, _) = launch(&files, "characterStyles");
    pick(&mut h, &["Loud"]);
    trash(&mut h);
    assert!(!h.state().dialog_open());
    assert_eq!(names(&h), ["Quiet", "Plain"], "deleted without a question");
    pick(&mut h, &["Quiet", "Plain"]);
    trash(&mut h);
    assert!(!h.state().dialog_open());
    assert!(names(&h).is_empty(), "several styles too");
    drop(h);

    let (mut h, _) = launch(&files, "characterStyles");
    h.state_mut().run(RESET_WARNING_DIALOGS, json!({})).unwrap();
    pick(&mut h, &["Loud"]);
    trash(&mut h);
    assert!(asks(&h, DELETE_LOUD), "Reset All Warning Dialogs brings the question back");
    // As the other questions do once after a reset.
    assert_eq!(h.get_by_role_and_label(Role::CheckBox, SKIP).accesskit_node().toggled(), Some(Toggled::True));
    assert_eq!(names(&h).len(), 3);
}

#[test]
fn an_answer_after_the_document_changed_deletes_nothing() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    for change in ["type.characterStyle.rename", "file.new", "file.close"] {
        let (mut h, _) = harness();
        pick(&mut h, &["Loud"]);
        trash(&mut h);
        assert!(asks(&h, DELETE_LOUD));
        let id = h.state().session.active().unwrap().doc.text_styles.character[0].id;
        // A script or the control channel: the open question keeps the user from doing it.
        let (p, expected) = match change {
            "file.new" => (json!({"width": 8, "height": 8}), vec![3, 1]),
            "file.close" => (json!({"save": false}), vec![]),
            _ => (json!({"id": id, "name": "Louder"}), vec![3]),
        };
        h.state_mut().session.execute(change, p).unwrap();
        if change == "file.new" {
            // The same id in the other document must not be hit either.
            h.state_mut().session.execute("type.characterStyle.new", json!({"name": "Other"})).unwrap();
        }
        press(&mut h, Key::Enter);
        assert!(!h.state().dialog_open());
        let app = h.state();
        let counts: Vec<usize> = app.session.documents().iter().map(|st| st.doc.text_styles.character.len()).collect();
        assert_eq!(counts, expected, "{change}");
        assert!(app.ui.status_error, "{change}: the status bar says why");
    }
}

/// A file closed and opened again has the same document id and the same styles.
#[test]
fn yes_does_not_reach_a_document_opened_again() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, _) = harness();
    pick(&mut h, &["Loud"]);
    trash(&mut h);
    assert!(asks(&h, DELETE_LOUD));
    let session = &mut h.state_mut().session;
    let doc = (*session.active().unwrap().doc).clone();
    let id = doc.id;
    session.execute("file.close", json!({"save": false})).unwrap();
    session.add_document(doc, None);
    assert_eq!(session.active().unwrap().doc.id, id);
    press(&mut h, Key::Enter);
    assert!(!h.state().dialog_open());
    assert_eq!(names(&h), ["Loud", "Quiet", "Plain"]);
    assert!(h.state().ui.status_error, "the status bar says why");
}

/// A playing timeline sets its frame all the time: that moves the document's revision and no style.
#[test]
fn yes_deletes_while_a_timeline_plays() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, _) = harness();
    h.state_mut().run("timeline.create", json!({"duration": 10, "fps": 30.0})).unwrap();
    pick(&mut h, &["Loud", "Quiet"]);
    trash(&mut h);
    assert!(asks(&h, DELETE_SELECTED));
    let revision = |h: &AppHarness| h.state().session.active().unwrap().revision;
    let asked = revision(&h);
    h.state_mut().run("timeline.setFrame", json!({"frame": 5})).unwrap();
    assert_ne!(revision(&h), asked);
    press(&mut h, Key::Enter);
    assert_eq!(names(&h), ["Plain"]);
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);
}

/// The panel drops its picked rows when another document comes to the front (#27582), so this asks for the delete itself.
#[test]
fn a_picked_style_the_document_lacks_is_refused_without_a_question() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, _) = harness();
    let plain = u64::from(h.state().session.active().unwrap().doc.text_styles.character.iter().find(|d| d.name == "Plain").unwrap().id);
    h.state_mut().run("file.new", json!({"width": 8, "height": 8})).unwrap();
    h.run_steps(4);
    crate::dialogs::delete_character_styles_prompt::request(h.state_mut(), &[plain]);
    h.run_steps(6);
    assert!(!h.state().dialog_open());
    assert!(h.state().ui.status_error, "the status bar says why");
    let counts: Vec<usize> = h.state().session.documents().iter().map(|st| st.doc.text_styles.character.len()).collect();
    assert_eq!(counts, [3, 0]);
}

#[test]
fn it_asks_during_a_text_edit_and_its_keys_stay_out_of_the_text() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    for (key, left) in [(Key::Enter, vec!["Quiet", "Plain"]), (Key::Escape, vec!["Loud", "Quiet", "Plain"])] {
        let (mut h, layer) = harness();
        let app = h.state_mut();
        let ctx = crate::canvas::testing::ctx(app);
        crate::type_tool::edit_active(app, &ctx).unwrap();
        h.run_steps(4);
        pick(&mut h, &["Loud"]);
        trash(&mut h);
        assert!(asks(&h, DELETE_LOUD));
        press(&mut h, key);
        assert!(!h.state().dialog_open());
        assert_eq!(names(&h), left, "{key:?}");
        assert_eq!(text(&h, layer).text, "Hello World", "{key:?}");
        assert!(h.state().ui.text_edit.is_some(), "{key:?} doesn't end the edit");
    }
}

/// The question holds the keyboard: an Undo pressed over it doesn't take back what was typed before.
#[test]
fn undo_while_it_is_open_leaves_the_typed_text_and_its_history() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, layer) = harness();
    let app = h.state_mut();
    let ctx = crate::canvas::testing::ctx(app);
    crate::type_tool::edit_active(app, &ctx).unwrap();
    let session = app.ui.text_edit.as_ref().expect("the edit starts").session.clone();
    app.run("type.edit", json!({"layer": layer, "text": "Hello there", "coalesce": session})).unwrap();
    h.run_steps(4);
    pick(&mut h, &["Loud"]);
    trash(&mut h);
    assert!(asks(&h, DELETE_LOUD));
    let entries = |h: &AppHarness| h.state().session.active().unwrap().history.entries();
    let before = entries(&h);
    tap(&mut h, Key::Z, egui::Modifiers::COMMAND);
    assert!(asks(&h, DELETE_LOUD), "it is still open");
    assert_eq!((text(&h, layer).text.as_str(), entries(&h)), ("Hello there", before.clone()));
    press(&mut h, Key::Escape);
    assert_eq!((text(&h, layer).text.as_str(), entries(&h)), ("Hello there", before));
}

#[test]
fn the_command_itself_does_not_ask() {
    let (mut h, _) = harness();
    let id = h.state().session.active().unwrap().doc.text_styles.character[0].id;
    h.state_mut().run("type.characterStyle.delete", json!({"id": id})).unwrap();
    assert!(!h.state().dialog_open());
    assert_eq!(names(&h), ["Quiet", "Plain"]);
}

#[test]
fn the_paragraph_styles_panel_still_deletes_at_once() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, _) = launch(&Arc::new(MemoryFiles::new()), "paragraphStyles");
    let id = h.state().session.active().unwrap().doc.text_styles.paragraph[0].id;
    h.state_mut().ui.type_panels.style_selection[1] = Selection::single(u64::from(id));
    h.run_steps(4);
    trash(&mut h);
    assert!(!h.state().dialog_open());
    assert_eq!(h.state().session.active().unwrap().doc.text_styles.paragraph.len(), 2);
}

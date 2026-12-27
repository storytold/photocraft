//! #31491: Delete in the Paragraph Styles panel asks first, with a "Don't show again" of its own.

use std::sync::Arc;

use craft::behavior::Selection;
use craft::settings::testing::MemoryFiles;
use egui::Key;
use egui::accesskit::Role;
use photocraft_engine::prefs::RESET_WARNING_DIALOGS;
use serde_json::json;

use crate::character_styles_delete_confirm_tests::{AppHarness, SKIP, asks, click, launch, press, trash};

const DELETE_LOUD: &str = "Delete the paragraph style \"Loud\"?";

fn names(h: &AppHarness) -> Vec<String> {
    h.state().session.active().unwrap().doc.text_styles.paragraph.iter().map(|d| d.name.clone()).collect()
}

/// Selects the styles `names` in the panel, as its rows do.
fn pick(h: &mut AppHarness, names: &[&str]) {
    let ids: Vec<u64> = {
        let list = &h.state().session.active().unwrap().doc.text_styles.paragraph;
        names.iter().map(|name| u64::from(list.iter().find(|d| d.name == *name).unwrap().id)).collect()
    };
    h.state_mut().ui.type_panels.style_selection[1] = Selection::new(ids.clone(), ids.first().copied(), ids.first().copied());
    h.run_steps(4);
}

#[test]
fn it_asks_once_for_all_picked_styles_and_no_keeps_them() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, _) = launch(&Arc::new(MemoryFiles::new()), "paragraphStyles");
    let entries = |h: &AppHarness| h.state().session.active().unwrap().history.entries();
    let before = entries(&h);
    pick(&mut h, &["Loud"]);
    trash(&mut h);
    assert!(asks(&h, DELETE_LOUD));
    click(&mut h, Role::Button, "No");
    assert!(!h.state().dialog_open());
    assert_eq!((names(&h).len(), entries(&h)), (3, before));

    pick(&mut h, &["Loud", "Plain"]);
    trash(&mut h);
    assert!(asks(&h, "Delete selected paragraph styles?"));
    assert_eq!(names(&h).len(), 3, "nothing is deleted before the answer");
    press(&mut h, Key::Enter);
    assert_eq!(names(&h), ["Quiet"]);
    assert!(!h.state().dialog_open(), "no second question");

    let id = h.state().session.active().unwrap().doc.text_styles.paragraph[0].id;
    h.state_mut().run("type.paragraphStyle.delete", json!({"id": id})).unwrap();
    assert!(!h.state().dialog_open(), "the command itself does not ask");
    assert!(names(&h).is_empty());
}

#[test]
fn a_style_renamed_meanwhile_is_kept() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, _) = launch(&Arc::new(MemoryFiles::new()), "paragraphStyles");
    pick(&mut h, &["Loud"]);
    trash(&mut h);
    let id = h.state().session.active().unwrap().doc.text_styles.paragraph[0].id;
    // A script or the control channel: the open question keeps the user from doing it.
    h.state_mut().session.execute("type.paragraphStyle.rename", json!({"id": id, "name": "Louder"})).unwrap();
    press(&mut h, Key::Enter);
    assert!(!h.state().dialog_open());
    assert_eq!(names(&h), ["Louder", "Quiet", "Plain"]);
    assert_eq!((h.state().ui.status.as_str(), h.state().ui.status_error), ("The document changed. Please request deletion again.", true));
}

#[test]
fn a_style_made_again_with_the_same_id_and_name_is_kept() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, _) = launch(&Arc::new(MemoryFiles::new()), "paragraphStyles");
    // "Plain" has the highest id, so its id is free again once it is deleted.
    pick(&mut h, &["Plain"]);
    trash(&mut h);
    let id = h.state().session.active().unwrap().doc.text_styles.paragraph[2].id;
    h.state_mut().session.execute("type.paragraphStyle.delete", json!({"id": id})).unwrap();
    h.state_mut().session.execute("type.paragraphStyle.new", json!({"name": "Plain", "attrs": {"size": 40}, "fromSelection": false})).unwrap();
    let replaced = h.state().session.active().unwrap().doc.text_styles.paragraph.clone();
    assert_eq!(replaced[2].id, id, "the replacement has the id the question asked about");
    click(&mut h, Role::CheckBox, SKIP);
    press(&mut h, Key::Enter);
    assert!(!h.state().dialog_open());
    assert_eq!(h.state().session.active().unwrap().doc.text_styles.paragraph, replaced);
    assert_eq!((h.state().ui.status.as_str(), h.state().ui.status_error), ("The document changed. Please request deletion again.", true));
    assert!(!crate::dialogs::alerts::dismissed(h.state(), "type.paragraphStyle.delete.confirmation"), "a refused Yes keeps no \"Don't show again\"");
}

#[test]
fn dont_show_again_is_the_panels_own_until_the_warnings_are_reset() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let files = Arc::new(MemoryFiles::new());
    let (mut h, _) = launch(&files, "paragraphStyles");
    pick(&mut h, &["Loud"]);
    trash(&mut h);
    click(&mut h, Role::CheckBox, SKIP);
    press(&mut h, Key::Enter);
    assert_eq!(names(&h), ["Quiet", "Plain"]);
    drop(h);

    let (mut h, _) = launch(&files, "characterStyles");
    let id = h.state().session.active().unwrap().doc.text_styles.character[0].id;
    h.state_mut().ui.type_panels.style_selection[0] = Selection::single(u64::from(id));
    h.run_steps(4);
    trash(&mut h);
    assert!(asks(&h, "Delete the character style \"Loud\"?"), "the Character Styles panel still asks");
    drop(h);

    let (mut h, _) = launch(&files, "paragraphStyles");
    pick(&mut h, &["Quiet"]);
    trash(&mut h);
    assert!(!h.state().dialog_open());
    assert_eq!(names(&h), ["Loud", "Plain"], "deleted without a question");
    h.state_mut().run(RESET_WARNING_DIALOGS, json!({})).unwrap();
    pick(&mut h, &["Loud"]);
    trash(&mut h);
    assert!(asks(&h, DELETE_LOUD), "Reset All Warning Dialogs brings the question back");
}

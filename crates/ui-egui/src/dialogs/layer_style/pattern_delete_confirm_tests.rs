//! #31077: Delete Pattern… in the Pattern Overlay picker's gear asks "Delete the pattern "<name>"?" before it removes
//! the pattern from the library, because Cancel on Layer Style and Undo cannot bring a preset back. Only OK deletes,
//! and only that pattern.
use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::pattern_field::PendingPatternDelete;
use super::pattern_overlay_gear_tests::{field, gear_row, library, opened, set_field};

type H = egui_kittest::Harness<'static, Box<crate::PhotocraftApp>>;

/// Answers the open question with OK.
pub(super) fn confirm(h: &mut H) {
    let app = h.state_mut();
    let id = crate::dialogs::alerts::prompt_tagged::<PendingPatternDelete>(app).expect("Delete Pattern… asks first");
    crate::dialogs::testing::confirm(app, id).expect("the question closes");
    h.run_steps(4);
}

/// The gear row asks and removes nothing yet. The question names the library's entry, the one OK deletes, also when the
/// document's copy of the pattern carries another name. It closes with Layer Style, here when another document opens.
#[test]
fn delete_pattern_asks_and_names_the_librarys_pattern() {
    let mut h = opened();
    let held = h.state().session.active().expect("a document").doc.patterns[0].id.clone();
    // As after importing another pattern of that id: the rename command would rename the copy too.
    h.state_mut().session.patterns.items.iter_mut().find(|pattern| pattern.id == held).expect("in the library").name = "Library name".to_string();
    assert_ne!(h.state().session.active().expect("a document").doc.patterns[0].display_name(), "Library name", "the copy keeps its name");
    let before = library(&h);
    gear_row(&mut h, "Delete Pattern…");
    assert!(h.query_all_by_label("Delete the pattern \"Library name\"?").next().is_some(), "the question names the library's pattern");
    h.state_mut().run("file.new", json!({"width": 8, "height": 8})).expect("another document");
    h.run_steps(6);
    assert!(crate::dialogs::alerts::prompt_tagged::<PendingPatternDelete>(h.state()).is_none(), "the question closed with Layer Style");
    assert_eq!(library(&h), before, "nothing is deleted without OK");
}

/// The picker closes under the question, so Escape reaches it: Cancel, which leaves the library and the field as they
/// were and Layer Style open.
#[test]
fn cancel_leaves_the_library_and_the_field_unchanged() {
    let mut h = opened();
    set_field(&mut h, "tile-1");
    let before = library(&h);
    gear_row(&mut h, "Delete Pattern…");
    assert!(h.query_all_by_label("Pattern Options").next().is_none(), "the picker closed");
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert!(crate::dialogs::alerts::prompt_tagged::<PendingPatternDelete>(h.state()).is_none(), "the question closed");
    assert_eq!(library(&h), before, "the library is unchanged");
    assert_eq!(field(&h), "tile-1", "the field is unchanged");
}

/// A pattern renamed while the question is open is no longer the one the question named, so OK keeps it.
#[test]
fn ok_keeps_a_pattern_changed_while_the_question_is_open() {
    let mut h = opened();
    set_field(&mut h, "tile-1");
    let before = library(&h);
    gear_row(&mut h, "Delete Pattern…");
    h.state_mut().run("pattern.presets.edit", json!({"action": "rename", "preset": "tile-1", "name": "Renamed"})).expect("renamed");
    confirm(&mut h);
    assert!(h.state().ui.status_error, "the refusal is reported");
    assert_eq!(library(&h), before, "nothing is deleted");
    assert_eq!(field(&h), "tile-1", "the field is unchanged");
}

/// A value the field got while the question was open stays after OK deletes the pattern asked about.
#[test]
fn ok_keeps_a_field_value_chosen_while_the_question_is_open() {
    let mut h = opened();
    set_field(&mut h, "tile-1");
    gear_row(&mut h, "Delete Pattern…");
    set_field(&mut h, "tile-2");
    confirm(&mut h);
    assert!(!library(&h).contains(&"tile-1".to_string()), "the pattern is gone");
    assert_eq!(field(&h), "tile-2", "the newer value stays");
}

/// A pattern whose name is another pattern's id: a field changed to that id while the question was open names the other
/// pattern, which the library resolves by id first, so OK deletes the asked pattern and keeps the field.
#[test]
fn ok_keeps_a_field_naming_another_pattern_by_the_id_the_asked_one_carries_as_name() {
    let mut h = opened();
    h.state_mut().session.patterns.items.iter_mut().find(|pattern| pattern.id == "tile-1").expect("in the library").name = "tile-2".to_string();
    set_field(&mut h, "tile-1");
    gear_row(&mut h, "Delete Pattern…");
    set_field(&mut h, "tile-2");
    confirm(&mut h);
    assert!(!library(&h).contains(&"tile-1".to_string()), "the pattern is gone");
    assert!(library(&h).contains(&"tile-2".to_string()), "the other pattern stays");
    assert_eq!(field(&h), "tile-2", "the newer value stays");
}

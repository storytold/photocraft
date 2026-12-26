//! #31077: Delete Pattern… in the Pattern Overlay picker's gear asks "Delete the pattern "<name>"?" before it removes
//! the pattern from the library, because Cancel on Layer Style and Undo cannot bring a preset back. Only OK deletes,
//! and only that pattern.
use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::pattern_field::PendingPatternDelete;
use super::pattern_overlay_gear_tests::{field, gear_row, library, opened, set_field};

type H = egui_kittest::Harness<'static, Box<crate::PhotocraftApp>>;

/// Answers the open question: OK when `ok`, else Cancel.
pub(super) fn confirm(h: &mut H, ok: bool) {
    let app = h.state_mut();
    let id = crate::dialogs::alerts::prompt_tagged::<PendingPatternDelete>(app).expect("Delete Pattern… asks first");
    let result = if ok { crate::dialogs::testing::confirm(app, id) } else { crate::dialogs::testing::cancel(app, id) };
    result.expect("the question closes");
    h.run_steps(4);
}

/// The gear row asks, naming the pattern, and removes nothing yet.
#[test]
fn delete_pattern_asks_and_names_the_pattern() {
    let mut h = opened();
    let held = h.state().session.active().expect("a document").doc.patterns[0].clone();
    let before = library(&h);
    gear_row(&mut h, "Delete Pattern…");
    assert!(crate::dialogs::alerts::prompt_tagged::<PendingPatternDelete>(h.state()).is_some(), "a question is open");
    let question = format!("Delete the pattern \"{}\"?", held.display_name());
    assert!(h.query_all_by_label(&question).next().is_some(), "the question names the pattern: {question}");
    assert_eq!(library(&h), before, "nothing is deleted before OK");
}

/// Cancel leaves the library and the field as they were.
#[test]
fn cancel_leaves_the_library_and_the_field_unchanged() {
    let mut h = opened();
    set_field(&mut h, "tile-1");
    let before = library(&h);
    gear_row(&mut h, "Delete Pattern…");
    confirm(&mut h, false);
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
    confirm(&mut h, true);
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
    confirm(&mut h, true);
    assert!(!library(&h).contains(&"tile-1".to_string()), "the pattern is gone");
    assert_eq!(field(&h), "tile-2", "the newer value stays");
}

/// OK removes the field's pattern and no other.
#[test]
fn ok_removes_only_that_pattern() {
    let mut h = opened();
    set_field(&mut h, "tile-1");
    let before = library(&h);
    assert!(before.contains(&"tile-1".to_string()));
    gear_row(&mut h, "Delete Pattern…");
    confirm(&mut h, true);
    let after = library(&h);
    assert!(!after.contains(&"tile-1".to_string()), "the pattern is gone: {after:?}");
    assert!(before.iter().filter(|id| *id != "tile-1").all(|id| after.contains(id)), "the others stay: {before:?} then {after:?}");
}

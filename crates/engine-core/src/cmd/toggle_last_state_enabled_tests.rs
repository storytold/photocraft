//! #29663: Edit › Toggle Last State is greyed after Edit › Undo and Redo, until the next new step. A toggle keeps it
//! enabled. Step Backward, Step Forward, a click on a History state and Use Legacy Undo Shortcuts leave it as it was.

use serde_json::json;

use crate::Session;
use crate::prefs::SavedPrefsExt;

const TOGGLE: &str = "edit.toggleLastState";
const UNDO: &str = "edit.undo";
const REDO: &str = "edit.redo";

/// A document with four steps on top of its opening state.
fn session(legacy: bool) -> Session {
    let mut s = crate::session();
    s.load_prefs_json(&json!({"useLegacyUndoShortcuts": legacy}).to_string()).unwrap();
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    for id in ["layer.new.layer", "select.all", "select.deselect", "layer.new.layer"] {
        press(&mut s, id);
    }
    s
}

fn press(s: &mut Session, id: &str) {
    s.execute(id, json!({})).unwrap_or_else(|e| panic!("{id}: {e}"));
}

/// The current state's place in the History list.
fn at(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

/// The command is greyed, and running it anyway (the shortcut) is refused and moves nothing.
fn assert_greyed(s: &mut Session, when: &str) {
    assert!(!s.is_enabled(TOGGLE), "greyed after {when}");
    let (doc, place) = (s.active().unwrap().doc.clone(), at(s));
    assert!(s.execute(TOGGLE, json!({})).is_err(), "refused after {when}");
    assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &doc) && at(s) == place, "nothing moved after {when}");
}

#[test]
fn undo_and_redo_grey_it_until_the_next_new_step() {
    let mut s = session(false);
    assert!(s.is_enabled(TOGGLE), "after a new step");
    let newest = at(&s);
    press(&mut s, UNDO);
    assert_greyed(&mut s, "Undo");
    press(&mut s, UNDO);
    press(&mut s, REDO);
    assert_greyed(&mut s, "Redo with a later state left");
    press(&mut s, REDO);
    assert_eq!(at(&s), newest);
    assert_greyed(&mut s, "Redo to the newest state");
    press(&mut s, "history.undo");
    assert_greyed(&mut s, "Undo under its History name");

    press(&mut s, "select.all");
    assert!(s.is_enabled(TOGGLE), "after the next new step");
}

#[test]
fn a_toggle_keeps_it_enabled_and_swaps_the_last_two_states() {
    let mut s = session(false);
    let newest = at(&s);
    for want in [newest - 1, newest, newest - 1] {
        press(&mut s, TOGGLE);
        assert_eq!(at(&s), want);
        assert!(s.is_enabled(TOGGLE), "after a toggle to {want}");
    }
    press(&mut s, UNDO);
    assert_eq!(at(&s), newest - 2, "Undo goes on from the state shown");
    assert_greyed(&mut s, "Undo after a toggle");
}

#[test]
fn a_step_that_is_taken_back_leaves_it_greyed() {
    let mut s = session(false);
    press(&mut s, UNDO);
    s.edit("failed step", |doc, _| {
        doc.name.push('x');
        Ok(())
    })
    .unwrap();
    assert!(s.is_enabled(TOGGLE));
    s.rollback();
    assert_greyed(&mut s, "Undo and a step taken back");
}

#[test]
fn steps_and_a_click_in_the_history_panel_leave_it_enabled() {
    // Also right after an Undo, which greyed it.
    for undone in [false, true] {
        let mut s = session(false);
        if undone {
            press(&mut s, UNDO);
        }
        let mut left_by_click = at(&s);
        for (id, params) in [("history.stepBackward", json!({})), ("history.stepForward", json!({})), ("history.selectState", json!({"state": 1}))] {
            left_by_click = at(&s);
            s.execute(id, params).unwrap();
            assert!(s.is_enabled(TOGGLE), "after {id}, undone first: {undone}");
        }
        press(&mut s, TOGGLE);
        // Changed by #30339: right after a click it returns to the state the click left.
        assert_eq!(at(&s), left_by_click, "it returns to the state before the click");
    }
}

#[test]
fn legacy_undo_shortcuts_keep_it_enabled_after_undo_and_redo() {
    let mut s = session(true);
    for id in [UNDO, REDO] {
        press(&mut s, id);
        assert!(s.is_enabled(TOGGLE), "after {id}");
    }
}

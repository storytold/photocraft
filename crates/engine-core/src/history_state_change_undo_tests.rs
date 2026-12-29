//! #30338: Undo after clicking a state in the History panel (`history.selectState`) returns to
//! the state that was current before the click, without adding a row to the list.

use serde_json::json;

use crate::Session;

/// Document with `edits` New Layer steps on top of New (rows `0..=edits`, `edits + 1` layers at the end).
fn session_with_states(edits: usize) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    for _ in 0..edits {
        s.execute("layer.new.layer", json!({})).unwrap();
    }
    s
}

/// Every row of the History list: earlier states and the current one, then the dimmed later states.
fn listed(s: &Session) -> Vec<String> {
    let st = s.active().unwrap();
    st.history.entries().into_iter().chain(st.history.redo_labels().map(str::to_string)).collect()
}

fn past(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

fn layers(s: &Session) -> usize {
    s.active().unwrap().doc.layers.len()
}

#[test]
fn undo_after_clicking_earlier_state_returns_to_pre_click_state_then_steps_back() {
    let mut s = session_with_states(16);
    let rows_before = listed(&s);
    assert_eq!(past(&s), 16);
    assert_eq!(layers(&s), 17);

    // Click state 8 while on state 16: no row added, Edit › Undo reads "State Change".
    let res = s.execute("history.selectState", json!({"state": 8})).unwrap();
    assert_eq!(res["changed"], json!(true));
    assert_eq!(past(&s), 8);
    assert_eq!(layers(&s), 9);
    assert_eq!(listed(&s), rows_before, "clicking a state adds no row");
    assert_eq!(s.active().unwrap().history.undo_label(), Some("State Change"));
    assert!(s.is_enabled("edit.undo"));

    // First Undo returns to state 16 with its document content restored.
    assert_eq!(s.execute("edit.undo", json!({})).unwrap(), json!(true));
    assert_eq!(past(&s), 16);
    assert_eq!(layers(&s), 17);
    assert_eq!(listed(&s), rows_before, "undoing the click adds no row");
    assert_eq!(s.active().unwrap().history.undo_label(), Some("New Layer"));
    // Redo after the Undo that took a click back keeps today's behaviour (nothing to redo at the last state).
    assert!(!s.is_enabled("edit.redo"));

    // Next Undo steps back one state from 16 to 15.
    assert_eq!(s.execute("edit.undo", json!({})).unwrap(), json!(true));
    assert_eq!(past(&s), 15);
    assert_eq!(layers(&s), 16);
}

#[test]
fn undo_after_clicking_oldest_state_returns_to_pre_click_state() {
    let mut s = session_with_states(5);
    let rows_before = listed(&s);
    assert_eq!(past(&s), 5);
    assert_eq!(layers(&s), 6);

    s.execute("history.selectState", json!({"state": 0})).unwrap();
    assert_eq!(past(&s), 0);
    assert_eq!(layers(&s), 1);
    assert_eq!(listed(&s), rows_before);
    assert!(s.active().unwrap().history.can_undo(), "Undo stays enabled at state 0 after a click");
    assert!(s.is_enabled("edit.undo"));
    assert_eq!(s.active().unwrap().history.undo_label(), Some("State Change"));

    assert_eq!(s.execute("edit.undo", json!({})).unwrap(), json!(true));
    assert_eq!(past(&s), 5);
    assert_eq!(layers(&s), 6);

    assert_eq!(s.execute("edit.undo", json!({})).unwrap(), json!(true));
    assert_eq!(past(&s), 4);
    assert_eq!(layers(&s), 5);
}

#[test]
fn clicking_current_state_does_not_record_state_change() {
    let mut s = session_with_states(4);
    let res = s.execute("history.selectState", json!({"state": 4})).unwrap();
    assert_eq!(res["changed"], json!(false));
    assert_eq!(s.active().unwrap().history.undo_label(), Some("New Layer"));

    assert_eq!(s.execute("edit.undo", json!({})).unwrap(), json!(true));
    assert_eq!(past(&s), 3);
    assert_eq!(layers(&s), 4);
}

#[test]
fn recording_new_edit_after_click_clears_remembered_state_change() {
    let mut s = session_with_states(5);
    s.execute("history.selectState", json!({"state": 2})).unwrap();
    assert_eq!(s.active().unwrap().history.undo_label(), Some("State Change"));

    s.execute("select.all", json!({})).unwrap();
    assert_eq!(past(&s), 3);
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Select Canvas"));

    assert_eq!(s.execute("edit.undo", json!({})).unwrap(), json!(true));
    assert_eq!(past(&s), 2, "Undo takes back the new edit, not the earlier click");
    assert_eq!(layers(&s), 3);
}

#[test]
fn step_backward_stays_disabled_at_oldest_state_after_click() {
    let mut s = session_with_states(4);
    let rows_before = listed(&s);
    s.execute("history.selectState", json!({"state": 0})).unwrap();

    assert!(s.is_enabled("edit.undo"), "Undo can still return to the pre-click state");
    assert!(!s.is_enabled("history.stepBackward"), "Step Backward has no earlier state at row 0");
    let err = s.execute("history.stepBackward", json!({})).unwrap_err().to_string();
    assert!(err.contains("no earlier state"), "unexpected error: {err}");
    assert_eq!(past(&s), 0);
    assert_eq!(listed(&s), rows_before);

    // Refused Step Backward leaves Undo State Change intact.
    assert_eq!(s.execute("edit.undo", json!({})).unwrap(), json!(true));
    assert_eq!(past(&s), 4);
}

#[test]
fn purge_undo_stays_disabled_at_oldest_state_after_click() {
    let mut s = session_with_states(4);
    let rows_before = listed(&s);
    s.execute("history.selectState", json!({"state": 0})).unwrap();

    assert!(!s.is_enabled("edit.purge.undo"), "Purge Undo has no past undo state at row 0");
    let err = s.execute("edit.purge.undo", json!({})).unwrap_err().to_string();
    assert!(err.contains("nothing to purge"), "unexpected error: {err}");
    assert_eq!(listed(&s), rows_before, "refused Purge Undo must keep redo states intact");

    // Refused Purge Undo leaves Undo State Change intact.
    assert_eq!(s.execute("edit.undo", json!({})).unwrap(), json!(true));
    assert_eq!(past(&s), 4);
}

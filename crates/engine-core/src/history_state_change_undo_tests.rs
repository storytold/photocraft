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

#[test]
fn linear_delete_state_after_forward_click_steps_back_one_row_without_discarding_middle_states() {
    let mut s = session_with_states(5);
    let rows_before = listed(&s);
    assert_eq!(past(&s), 5);

    // Step back from 5 to 1 via ordinary Undo, then click forward to row 4 (selected_from = row 1).
    for _ in 0..4 {
        assert_eq!(s.execute("edit.undo", json!({})).unwrap(), json!(true));
    }
    assert_eq!(past(&s), 1);
    s.execute("history.selectState", json!({"state": 4})).unwrap();
    assert_eq!(past(&s), 4);
    assert_eq!(s.active().unwrap().history.undo_label(), Some("State Change"));

    // Deleting row 4 in linear history must remove only rows 4..=5 and leave row 3 current,
    // keeping rows 0..=3 intact (not jumping back to row 1 and discarding rows 2..=3).
    s.execute("history.deleteState", json!({"state": 4})).unwrap();
    assert_eq!(past(&s), 3);
    assert_eq!(layers(&s), 4);
    assert_eq!(listed(&s), rows_before[..4]);
    assert_eq!(s.active().unwrap().history.undo_label(), Some("New Layer"));
}

#[test]
fn consecutive_clicks_keep_normal_step_back_undo_behaviour() {
    // Two clicks in a row: 5 -> 3 -> 1 -> Undo steps back to 0 (not back to 3).
    let mut s = session_with_states(5);
    s.execute("history.selectState", json!({"state": 3})).unwrap();
    assert_eq!(s.active().unwrap().history.undo_label(), Some("State Change"));
    s.execute("history.selectState", json!({"state": 1})).unwrap();
    assert_eq!(past(&s), 1);
    assert_eq!(s.active().unwrap().history.undo_label(), Some("New Layer"));
    assert_eq!(s.execute("edit.undo", json!({})).unwrap(), json!(true));
    assert_eq!(past(&s), 0);
    assert_eq!(layers(&s), 1);

    // Three clicks in a row: 5 -> 3 -> 1 -> 2 -> Undo steps back to 1 (not back to 1 via State Change,
    // and label stays New Layer rather than State Change).
    let mut s = session_with_states(5);
    s.execute("history.selectState", json!({"state": 3})).unwrap();
    s.execute("history.selectState", json!({"state": 1})).unwrap();
    s.execute("history.selectState", json!({"state": 2})).unwrap();
    assert_eq!(past(&s), 2);
    assert_eq!(s.active().unwrap().history.undo_label(), Some("New Layer"));
    assert_eq!(s.execute("edit.undo", json!({})).unwrap(), json!(true));
    assert_eq!(past(&s), 1);
    assert_eq!(layers(&s), 2);

    // After Undo resets the click chain, a fresh single click records State Change again.
    s.execute("history.selectState", json!({"state": 4})).unwrap();
    assert_eq!(past(&s), 4);
    assert_eq!(s.active().unwrap().history.undo_label(), Some("State Change"));
    assert_eq!(s.execute("edit.undo", json!({})).unwrap(), json!(true));
    assert_eq!(past(&s), 1);
}

#[test]
fn failed_compound_command_rollback_preserves_pending_state_change_undo() {
    // A backward click leaves the pre-click state on the redo side. Undo must still reach it
    // after a failed edit in either mode, even at the state limit or with a later brush source.
    for (non_linear, brush_source) in [(false, None), (false, Some(4)), (false, Some(5)), (true, None)] {
        let mut s = session_with_states(5);
        let history = &mut s.active_mut().unwrap().history;
        history.non_linear = non_linear;
        history.max_states = 6;
        s.execute("paint.setSymmetry", json!({"mode": "vertical"})).unwrap();
        let symmetry = s.active().unwrap().symmetry.clone();
        let rows_before = listed(&s);
        s.execute("history.selectState", json!({"state": 2})).unwrap();
        if let Some(state) = brush_source {
            s.execute("history.setSource", json!({"state": state})).unwrap();
        }
        assert_eq!(past(&s), 2);
        assert_eq!(s.active().unwrap().history.undo_label(), Some("State Change"));
        assert_ne!(s.active().unwrap().symmetry, symmetry);

        for _ in 0..2 {
            s.edit("failed step", |doc, _| {
                doc.name.push('x');
                Ok(())
            })
            .unwrap();
            assert_eq!(s.active().unwrap().history.undo_label(), Some("failed step"));
            if !non_linear {
                assert!(!s.is_enabled("edit.redo"));
            }

            assert!(s.rollback());
            assert_eq!(past(&s), 2);
            assert_eq!(listed(&s), rows_before);
            let history = &s.active().unwrap().history;
            assert_eq!(history.undo_label(), Some("State Change"));
            assert_eq!(history.brush_source(), Some(brush_source.unwrap_or(0)));
        }

        assert_eq!(s.execute("edit.undo", json!({})).unwrap(), json!(true));
        assert_eq!(past(&s), 5);
        assert_eq!(layers(&s), 6);
        assert_eq!(s.active().unwrap().symmetry, symmetry);
    }
}

#[test]
fn failed_compound_command_rollback_preserves_forward_state_change_undo() {
    // Linear history after a forward click (row 1 -> click row 4): row 1 stays on the undo side,
    // so rolling back a failed step on row 4 also restores the pending "State Change" Undo.
    let mut s = session_with_states(5);
    for _ in 0..4 {
        assert_eq!(s.execute("edit.undo", json!({})).unwrap(), json!(true));
    }
    assert_eq!(past(&s), 1);
    s.execute("history.selectState", json!({"state": 4})).unwrap();
    assert_eq!(past(&s), 4);
    assert_eq!(s.active().unwrap().history.undo_label(), Some("State Change"));

    s.edit("failed step", |doc, _| {
        doc.name.push('x');
        Ok(())
    })
    .unwrap();
    assert_eq!(s.active().unwrap().history.undo_label(), Some("failed step"));

    assert!(s.rollback());
    assert_eq!(past(&s), 4);
    assert_eq!(s.active().unwrap().history.undo_label(), Some("State Change"));

    assert_eq!(s.execute("edit.undo", json!({})).unwrap(), json!(true));
    assert_eq!(past(&s), 1);
    assert_eq!(layers(&s), 2);
}

#[test]
fn successful_edit_after_backward_click_releases_discarded_redo_and_purge_matches() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    for i in 1..=4 {
        s.edit(&format!("Paint {i}"), |doc, _| {
            let id = doc.layers[0].id;
            doc.layer_mut(id).unwrap().surface_mut().unwrap().write_pixel(1, 1, &[i as f32 / 8.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
    }
    let bytes_all = s.active().unwrap().memory_bytes();
    s.execute("history.selectState", json!({"state": 2})).unwrap();
    assert_eq!(past(&s), 2);
    assert_eq!(s.active().unwrap().history.undo_label(), Some("State Change"));

    // An ordinary successful command discards the redo branch and releases it immediately.
    s.execute("layer.new.layer", json!({})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.history.redo_labels().count(), 0);
    let bytes_after_edit = st.memory_bytes();
    assert!(bytes_after_edit < bytes_all, "successful edit should release discarded redo pixel tiles");
    assert_eq!(st.history.documents().count(), st.history.past_len() + 1, "no discarded redo documents remain reachable after a successful command");

    // Purge Histories frees the remaining history bytes and reports the exact delta.
    let res = s.execute("edit.purge.histories", json!({})).unwrap();
    let freed = res["bytes"].as_u64().unwrap() as usize;
    let bytes_after_purge = s.active().unwrap().memory_bytes();
    assert_eq!(freed, bytes_after_edit.saturating_sub(bytes_after_purge));
    assert!(freed > 0);
}

#[test]
fn successful_command_releases_rollback_redo_and_moves_only_the_revision_of_a_document_that_held_it() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    for _ in 0..3 {
        s.execute("layer.new.layer", json!({})).unwrap();
    }
    s.execute("history.selectState", json!({"state": 1})).unwrap();
    let other = |s: &Session| s.documents()[0].revision;
    let other_before = other(&s);

    // A click's redo branch is held for a rollback until the command that made the step succeeds.
    s.edit("held", |doc, _| {
        doc.name.push('x');
        Ok(())
    })
    .unwrap();
    assert!(s.active().unwrap().history.holds_rollback_redo());
    s.execute("layer.new.layer", json!({})).unwrap();
    assert!(!s.active().unwrap().history.holds_rollback_redo(), "a successful command lets go of it");
    assert_eq!(other(&s), other_before, "a document with nothing to release keeps its revision");
}

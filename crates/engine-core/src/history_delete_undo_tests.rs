//! Edit › Undo right after a History panel deletion brings the deleted rows back (#30343): deleted
//! states with the deleted state current, a deleted snapshot with its name and content.
//! Not measured (today's behaviour kept): Redo after that Undo, and how long the rows can come back
//! once a new step was made.

use serde_json::json;

use crate::Session;

/// New, then New Layer L1 … L`steps`: state `k` (0 = New) holds `k` layers above the Background.
fn session(steps: usize, non_linear: bool) -> Session {
    let mut s = crate::session();
    s.execute("history.options", json!({"allowNonLinearHistory": non_linear})).unwrap();
    s.execute("file.new", json!({"width": 16, "height": 12, "background": "white"})).unwrap();
    for k in 1..=steps {
        s.execute("layer.new.layer", json!({"name": format!("L{k}")})).unwrap();
    }
    s
}

/// (state labels, index of the current state, redo labels, layer count of the document).
fn rows(s: &Session) -> (Vec<String>, usize, Vec<String>, usize) {
    let st = s.active().unwrap();
    (st.history.entries(), st.history.past_len(), st.history.redo_labels().map(str::to_string).collect(), st.doc.layers.len())
}

/// Every row label in list order: the states, then the later ones.
fn all_rows(s: &Session) -> Vec<String> {
    let (mut states, _, redo, _) = rows(s);
    states.extend(redo);
    states
}

fn undo_label(s: &Session) -> Option<String> {
    s.active().unwrap().history.undo_label().map(str::to_string)
}

#[test]
fn undo_after_deleting_a_state_brings_the_rows_back_with_it_current() {
    // 16 rows: New and 15 New Layers. Delete the fifth row (state 4): it and every later row go.
    let mut s = session(15, false);
    let before = all_rows(&s);
    assert_eq!(before.len(), 16);
    s.execute("history.deleteState", json!({"state": 4})).unwrap();
    assert_eq!(rows(&s).0.len(), 4, "the rows from the fifth on are gone");
    assert_eq!(undo_label(&s).as_deref(), Some("Delete States"));
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(all_rows(&s), before, "every deleted row is back");
    let (_, current, redo, layers) = rows(&s);
    assert_eq!(current, 4, "the deleted state is current");
    assert_eq!(redo.len(), 11, "the rows after it are later states");
    assert_eq!(layers, 5, "the document is that state: Background and L1…L4");
}

#[test]
fn undo_after_deleting_the_current_state_puts_it_back() {
    let mut s = session(3, false);
    let before = rows(&s);
    s.execute("history.deleteState", json!({})).unwrap();
    assert_eq!(rows(&s).3, 3, "back to the state before");
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(rows(&s), before);
}

#[test]
fn undo_after_a_non_linear_delete_brings_the_state_back_current() {
    // A past state: only it goes and the document stays; Undo puts it back and makes it current.
    let mut s = session(4, true);
    let before = all_rows(&s);
    s.execute("history.deleteState", json!({"state": 2})).unwrap();
    assert_eq!(all_rows(&s).len(), 4);
    assert_eq!(rows(&s).3, 5, "the document is unchanged");
    assert_eq!(undo_label(&s).as_deref(), Some("Delete States"));
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(all_rows(&s), before);
    assert_eq!((rows(&s).1, rows(&s).3), (2, 3), "the deleted state is current");

    // The current state.
    let mut s = session(4, true);
    let before = all_rows(&s);
    s.execute("history.deleteState", json!({})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(all_rows(&s), before);
    assert_eq!((rows(&s).1, rows(&s).3), (4, 5));

    // A later (dimmed) state.
    let mut s = session(4, true);
    s.execute("history.selectState", json!({"state": 1})).unwrap();
    let before = all_rows(&s);
    s.execute("history.deleteState", json!({"state": 3})).unwrap();
    assert_eq!(all_rows(&s).len(), 4);
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(all_rows(&s), before);
    assert_eq!((rows(&s).1, rows(&s).3), (3, 4), "the deleted later state is current");
}

#[test]
fn undo_after_deleting_a_snapshot_brings_it_back_with_its_name_and_content() {
    let mut s = session(2, false);
    let snap = s.execute("history.newSnapshot", json!({"name": "Lesson"})).unwrap()["snapshot"].as_u64().unwrap();
    s.execute("layer.new.layer", json!({"name": "L3"})).unwrap();
    s.execute("history.newSnapshot", json!({})).unwrap();
    let names = |s: &Session| s.active().unwrap().snapshots().iter().map(|snap| snap.name.clone()).collect::<Vec<_>>();
    let before_names = names(&s);
    let doc = s.active().unwrap().snapshots()[1].doc.clone();
    let before = rows(&s);
    s.execute("history.deleteSnapshot", json!({"snapshot": snap})).unwrap();
    assert_eq!(names(&s).len(), 2);
    assert_eq!(undo_label(&s).as_deref(), Some("Delete Snapshot"));
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(names(&s), before_names, "back in its place, with its name");
    let back = &s.active().unwrap().snapshots()[1];
    assert_eq!(back.id, snap);
    assert!(std::sync::Arc::ptr_eq(&back.doc, &doc), "with its content");
    assert_eq!(rows(&s), before, "the states and the document are unchanged");
}

/// A snapshot deleted while the oldest state is the only one: Undo is enabled for it.
#[test]
fn a_deleted_snapshot_can_be_undone_with_no_past_state() {
    let mut s = session(0, false);
    let first = s.active().unwrap().snapshots()[0].id;
    s.execute("history.deleteSnapshot", json!({"snapshot": first})).unwrap();
    assert!(s.is_enabled("edit.undo"));
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(s.active().unwrap().snapshots().len(), 1);
    assert!(!s.is_enabled("edit.undo"), "nothing else to undo");
}

/// Not measured: a new step after the delete. Undo then takes back only that step; the deleted rows
/// stay gone (today's behaviour).
#[test]
fn a_new_step_after_the_delete_keeps_the_rows_gone() {
    let mut s = session(4, false);
    s.execute("history.deleteState", json!({"state": 2})).unwrap();
    s.execute("layer.new.layer", json!({"name": "M"})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    let (states, current, redo, layers) = rows(&s);
    assert_eq!((states.len(), current, layers), (2, 1, 2));
    assert_eq!(redo, ["New Layer"], "only the new step is redoable");

    let mut s = session(2, false);
    let first = s.active().unwrap().snapshots()[0].id;
    s.execute("history.deleteSnapshot", json!({"snapshot": first})).unwrap();
    s.execute("layer.new.layer", json!({"name": "M"})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    assert!(s.active().unwrap().snapshots().is_empty(), "the snapshot stays deleted");
}

/// Not measured: Redo right after the delete has nothing to redo (today's behaviour).
#[test]
fn redo_after_the_delete_has_nothing_to_redo() {
    let mut s = session(4, false);
    s.execute("history.deleteState", json!({"state": 2})).unwrap();
    assert!(!s.is_enabled("edit.redo"));
}

/// Two deletions in a row: Undo takes back the last one.
#[test]
fn undo_takes_back_the_last_of_two_deletions() {
    let mut s = session(5, false);
    s.execute("history.deleteState", json!({"state": 4})).unwrap();
    let after_first = all_rows(&s);
    s.execute("history.deleteState", json!({"state": 2})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(all_rows(&s), after_first);
    assert_eq!(rows(&s).1, 2);
}

/// Labels and ids of every row in list order.
fn row_ids(s: &Session) -> Vec<(u64, String)> {
    let st = s.active().unwrap();
    st.history.row_ids().zip(all_rows(s)).collect()
}

/// Plays one action of `steps` with Create Single History State on.
fn play(s: &mut Session, steps: Vec<(&str, serde_json::Value)>) {
    s.execute("actions.setHistory", json!({"singleState": true})).unwrap();
    play_set(s, steps);
}

/// [`play`] with Create Single History State already on, so nothing runs between the steps before and the action.
fn play_set(s: &mut Session, steps: Vec<(&str, serde_json::Value)>) {
    use crate::actions_cmds::{Action, ActionList, ActionStep, ActionsExt, ActionsFile};
    let action = Action::new("Spell", steps.into_iter().map(|(id, p)| ActionStep::from((id.to_string(), p))).collect());
    s.actions_mut().list = ActionList::from_file(ActionsFile::new(vec![action], Vec::new()));
    let result = s.execute("actions.play", json!({"action": 0})).unwrap();
    assert!(result.get("failed").is_none(), "{result}");
}

/// Review of #34317: an action that deletes a past state (and the rows after it, linear history) and
/// takes the deletion back with Undo ends with the deleted rows still there. Its one state is made
/// from the history before the deletion.
#[test]
fn an_action_that_undoes_its_deletion_of_a_past_state_keeps_the_rows() {
    let mut s = session(4, false);
    let before = row_ids(&s);
    play(&mut s, vec![("history.deleteState", json!({"state": 2})), ("history.undo", json!({}))]);
    let after = row_ids(&s);
    assert_eq!(after.len(), before.len() + 1, "every row is back, and the action's one state after them: {after:?}");
    assert_eq!(after[..before.len()], before[..], "with their ids and labels");
    assert_eq!(after.last().map(|(_, label)| label.as_str()), Some("Action: Spell"));
    assert_eq!(rows(&s).3, 3, "the action's state is the restored one: Background, L1 and L2");
}

/// Review of #34317: an action that deletes the current state, its starting point, and takes the
/// deletion back with Undo: the document is as the action found it, so the action makes no state,
/// and the row keeps its label. Also with Allow Non-Linear History, where the deletion steps back
/// without an earlier step of the action having saved the history it left.
#[test]
fn an_action_that_undoes_its_deletion_of_the_current_state_makes_no_state() {
    for non_linear in [false, true] {
        let mut s = session(4, non_linear);
        let before = row_ids(&s);
        play(&mut s, vec![("history.deleteState", json!({})), ("history.undo", json!({}))]);
        assert_eq!(row_ids(&s), before, "non-linear {non_linear}: no Action state, and the deleted row is back as it was");
        assert_eq!(rows(&s).1, 4, "non-linear {non_linear}");
    }
}

/// Review of #34317: an action whose first step deletes a state that is not the current one, in non-linear history,
/// joins the channel views of the steps beside it as the same deletion outside an action does: Undo and Redo after
/// the action show the same channels.
#[test]
fn an_action_deleting_a_past_spot_channel_state_joins_the_channel_views_as_outside() {
    let build = || {
        let mut s = session(0, true);
        s.execute("channel.newSpot", json!({"name": "Ink", "fromSelection": false})).unwrap();
        s.execute("layer.new.layer", json!({"name": "L1"})).unwrap();
        s.execute("layer.new.layer", json!({"name": "L2"})).unwrap();
        s
    };
    let look = |s: &Session| {
        let st = s.active().unwrap();
        (st.channel_view.clone(), st.doc.channels.iter().map(|c| c.name.clone()).collect::<Vec<_>>(), st.doc.layers.len())
    };
    // The state of the spot channel is the second row: a past state, the current one is the third layer.
    let mut outside = build();
    outside.execute("history.deleteState", json!({"state": 1})).unwrap();
    outside.execute("layer.new.layer", json!({"name": "L3"})).unwrap();

    let mut acted = build();
    play(&mut acted, vec![("history.deleteState", json!({"state": 1})), ("layer.new.layer", json!({"name": "L3"}))]);
    assert_eq!(look(&acted), look(&outside), "after the action");
    for step in 0..6 {
        let (a, o) = if step < 3 { (acted.undo(), outside.undo()) } else { (acted.redo(), outside.redo()) };
        assert_eq!(a, o, "step {step}: the same steps are there");
        assert_eq!(look(&acted).0, look(&outside).0, "step {step}: the channel view");
        assert_eq!(look(&acted).1, look(&outside).1, "step {step}: the channels");
    }
}

/// Review of #34317: the same when an earlier step of the action captured the boundary already, by deleting the
/// current state or by an ordinary edit: the boundary's channel views are joined too, so the action ends with the views
/// the same steps outside an action leave.
#[test]
fn an_action_that_deleted_or_edited_before_deleting_a_past_spot_channel_state_joins_the_channel_views_as_outside() {
    let build = || {
        let mut s = session(0, true);
        s.execute("channel.newSpot", json!({"name": "Ink", "fromSelection": false})).unwrap();
        s.execute("layer.new.layer", json!({"name": "L1"})).unwrap();
        s.execute("layer.new.layer", json!({"name": "L2"})).unwrap();
        s
    };
    let look = |s: &Session| {
        let st = s.active().unwrap();
        (st.channel_view.clone(), st.doc.channels.iter().map(|c| c.name.clone()).collect::<Vec<_>>(), st.doc.layers.len())
    };
    // (the action's steps, the steps outside an action that Undo takes back for each state of the action's history)
    let cases = [
        (vec![("history.deleteState", json!({})), ("history.deleteState", json!({"state": 1})), ("layer.new.layer", json!({"name": "L4"}))], vec![1, 1]),
        (
            vec![("layer.new.layer", json!({"name": "L3"})), ("history.deleteState", json!({"state": 1})), ("layer.new.layer", json!({"name": "L4"}))],
            vec![2, 1, 1],
        ),
    ];
    for (steps, per_state) in cases {
        let mut outside = build();
        for (id, params) in steps.clone() {
            outside.execute(id, params).unwrap();
        }
        let mut acted = build();
        play(&mut acted, steps);
        assert_eq!(look(&acted), look(&outside), "after the action");
        for &undos in &per_state {
            assert!(acted.undo());
            for _ in 0..undos {
                assert!(outside.undo());
            }
            assert_eq!(look(&acted), look(&outside), "undone, {per_state:?}");
        }
        for &redos in per_state.iter().rev() {
            assert!(acted.redo());
            for _ in 0..redos {
                assert!(outside.redo());
            }
            assert_eq!(look(&acted).0, look(&outside).0, "redone, {per_state:?}");
        }
    }
}

/// Review of #34317: a coalesced edit after Delete Snapshot is a step of its own, which Undo takes
/// back first. The snapshot stays deleted.
#[test]
fn an_edit_after_deleting_a_snapshot_is_undone_first() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    let id = s.execute("layer.newAdjustmentLayer.vibrance", json!({})).unwrap()["layer"].as_u64().unwrap();
    let vibrance = |s: &Session| match &s.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap().content {
        photocraft_doc::LayerContent::Adjustment(photocraft_doc::Adjustment::Vibrance { vibrance, .. }) => *vibrance,
        other => panic!("{other:?}"),
    };
    let edit = |s: &mut Session, v: i32| {
        s.execute("layer.setAdjustment", json!({"layer": id, "vibrance": v, "coalesce": "properties:layer-1"})).unwrap();
    };
    edit(&mut s, 20);
    let snap = s.execute("history.newSnapshot", json!({})).unwrap()["snapshot"].as_u64().unwrap();
    let snapshots = s.active().unwrap().snapshots().len();
    s.execute("history.deleteSnapshot", json!({"snapshot": snap})).unwrap();
    edit(&mut s, 40);
    assert_eq!(undo_label(&s).as_deref(), Some("Modify Color and vibrance Layer"));
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(vibrance(&s), 20.0, "Undo takes back the edit made after the deletion");
    assert_eq!(s.active().unwrap().snapshots().len(), snapshots - 1, "the snapshot stays deleted");
}

/// Review of #34317: New Snapshot with Replace Existing takes another snapshot off the list while
/// a snapshot deletion is held. Its place would be another one now, so it can't be undone any more.
#[test]
fn replacing_a_snapshot_forgets_a_held_snapshot_deletion() {
    let mut s = session(1, false);
    for name in ["A", "B", "C"] {
        s.execute("history.newSnapshot", json!({"name": name})).unwrap();
    }
    let names = |s: &Session| s.active().unwrap().snapshots().iter().map(|snap| snap.name.clone()).collect::<Vec<_>>();
    let b = s.active().unwrap().snapshots().iter().find(|snap| snap.name == "B").unwrap().id;
    s.execute("history.deleteSnapshot", json!({"snapshot": b})).unwrap();
    s.execute("history.newSnapshot", json!({"name": "A", "replaceExisting": true})).unwrap();
    let after = names(&s);
    assert!(!s.active().unwrap().history.is_deleted(), "the deletion can't be undone any more");
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(names(&s), after, "Undo doesn't put B back in another snapshot's place");
}

/// Review of #34317: the History Brush source is a snapshot that is deleted. While it is deleted
/// there is no source; Undo of the deletion brings it back as the source, as before the delete.
#[test]
fn undo_of_a_deleted_source_snapshot_makes_it_the_source_again() {
    use crate::history_source_cmds::{HistorySource, source};
    let mut s = session(2, false);
    let snap = s.execute("history.newSnapshot", json!({})).unwrap()["snapshot"].as_u64().unwrap();
    s.execute("history.setSource", json!({"snapshot": snap})).unwrap();
    s.execute("history.deleteSnapshot", json!({"snapshot": snap})).unwrap();
    assert_eq!(source(s.active().unwrap()), None);
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(source(s.active().unwrap()), Some(HistorySource::Snapshot(snap)));
}

/// Review of #34317: choosing another History Brush source after a deletion. Undo would bring back
/// the old source with the rows, beside the new choice: the deletion can't be undone any more.
#[test]
fn choosing_a_source_forgets_a_held_deletion() {
    let mut s = session(4, false);
    s.execute("history.deleteState", json!({"state": 3})).unwrap();
    s.execute("history.setSource", json!({"state": 1})).unwrap();
    assert!(!s.active().unwrap().history.is_deleted());
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(all_rows(&s).len(), 3, "Undo steps back instead: the deleted rows stay gone");
    assert_eq!(rows(&s).1, 1);
}

/// Review of #34317: a state the deletion took off keeps its painting symmetry while the deletion is
/// held, also when the symmetry is set as a tool setting meanwhile; Undo brings both back.
#[test]
fn undo_of_a_deletion_brings_back_the_states_symmetry() {
    let mut s = session(3, false);
    s.execute("paint.setSymmetry", json!({"mode": "vertical"})).unwrap();
    let vertical = s.active().unwrap().symmetry.clone();
    assert!(vertical.is_some());
    s.execute("history.deleteState", json!({})).unwrap();
    s.execute("paint.setSymmetry", json!({"mode": "horizontal"})).unwrap();
    assert_ne!(s.active().unwrap().symmetry, vertical);
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(rows(&s).1, 3, "the deleted state is current");
    assert_eq!(s.active().unwrap().symmetry, vertical, "with its own symmetry");
}

/// Review of #34317: the History & Cache memory budget was lowered while a deletion was held. The
/// list Undo puts back fits it as well: a trim right after drops nothing more.
#[test]
fn undo_of_a_deletion_keeps_the_memory_budget() {
    let mut s = crate::session();
    s.execute("history.options", json!({"allowNonLinearHistory": true})).unwrap();
    s.execute("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
    for _ in 0..5 {
        s.execute("image.adjustments.invert", json!({})).unwrap();
    }
    s.execute("history.deleteState", json!({"state": 3})).unwrap();
    let st = s.active_mut().unwrap();
    // As a lower History & Cache budget applies: `prefs` sets it and trims each document.
    st.history.max_bytes = 1;
    assert!(st.trim_history() > 0, "the live list is trimmed");
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(s.active_mut().unwrap().trim_history(), 0, "the restored list already fits the budget");
}

/// Review of #34317: Edit › Purge › Undo while a deletion is held purges only that deletion, as it
/// purges only Clear History's rows: the later states stay.
#[test]
fn purge_undo_forgets_only_a_held_deletion() {
    let mut s = session(3, false);
    for _ in 0..3 {
        s.execute("edit.undo", json!({})).unwrap();
    }
    assert!(!s.is_enabled("edit.purge.undo"), "nothing to purge at the oldest state");
    let first = s.active().unwrap().snapshots()[0].id;
    let before = rows(&s);
    s.execute("history.deleteSnapshot", json!({"snapshot": first})).unwrap();
    s.execute("edit.purge.undo", json!({})).unwrap();
    assert_eq!(rows(&s), before, "the later states stay");
    assert!(!s.active().unwrap().history.is_deleted());
    assert!(s.active().unwrap().snapshots().is_empty(), "the snapshot stays deleted");
}

/// The shown alpha and spot channels and the targeted one, by name.
fn channel_view(s: &Session) -> (Vec<String>, Option<String>) {
    let st = s.active().unwrap();
    let names: Vec<String> = st.doc.channels.iter().map(|c| c.name.clone()).collect();
    let shown = names.iter().enumerate().filter(|(i, _)| st.channel_view.alpha_shown(*i)).map(|(_, n)| n.clone()).collect();
    let target = match st.channel_view.target {
        crate::channel_cmds::ChannelTarget::Alpha(i) => names.get(i).cloned(),
        _ => None,
    };
    (shown, target)
}

/// Alpha 1 targeted, then two new spot channels, First and Second, with Allow Non-Linear History; `undone` steps back.
/// Returns the index of the state before First.
fn spot_states(s: &mut Session, undone: usize) -> usize {
    s.execute("history.options", json!({"allowNonLinearHistory": true})).unwrap();
    s.execute("file.new", json!({"width": 16, "height": 8, "background": "white"})).unwrap();
    s.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
    s.execute("channel.target", json!({"channel": "Alpha 1"})).unwrap();
    let start = s.active().unwrap().history.past_len();
    for name in ["First", "Second"] {
        s.execute("channel.newSpot", json!({"name": name, "fromSelection": false})).unwrap();
    }
    for _ in 0..undone {
        assert!(s.undo());
    }
    start
}

/// With Allow Non-Linear History, deleting a state joins the channel views its step kept with the next step's
/// (`join_views`). Undo of the deletion brings the state back, and with it what its step kept: from then on Undo and
/// Redo show the channels they show in the same history without the deletion.
#[test]
fn undo_after_deleting_a_state_brings_back_the_channel_view_of_its_step() {
    // The state goes while it is an earlier state, the current one and a later one.
    for undone in 0..=2 {
        let mut s = crate::session();
        let start = spot_states(&mut s, undone);
        s.execute("history.deleteState", json!({"state": start + 1})).unwrap();
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(s.active().unwrap().history.past_len(), start + 1, "{undone} undone: the deleted state is current again");
        // The same history without the deletion, moved to that state as the Undo of the deletion moves: from Second it
        // steps back, from the state before it forward.
        let mut kept = crate::session();
        spot_states(&mut kept, undone);
        match undone {
            0 => assert!(kept.undo()),
            1 => assert!(kept.undo() && kept.redo()),
            _ => assert!(kept.redo()),
        }
        assert_eq!(channel_view(&s), channel_view(&kept), "{undone} undone: the deleted state");
        assert!(s.undo() && kept.undo());
        assert_eq!(channel_view(&s), channel_view(&kept), "{undone} undone: the state before it");
        assert!(s.redo() && kept.redo());
        assert_eq!(channel_view(&s), channel_view(&kept), "{undone} undone: the deleted state redone");
        assert!(s.redo() && kept.redo());
        assert_eq!(channel_view(&s), channel_view(&kept), "{undone} undone: the state after it");
    }
}

/// Review of #34317: the History & Cache memory budget was lowered while a snapshot deletion was held. The snapshot's
/// pixels count against it again once Undo brings it back, and Undo trims the list to it: a trim right after drops
/// nothing more.
#[test]
fn undo_of_a_snapshot_deletion_keeps_the_memory_budget() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
    s.execute("filter.noise.addNoise", json!({"amount": 25, "distribution": "uniform", "monochromatic": true, "seed": 3})).unwrap();
    let snap = s.execute("history.newSnapshot", json!({})).unwrap()["snapshot"].as_u64().unwrap();
    // The noise state goes, so only the snapshot holds its pixels.
    s.execute("edit.undo", json!({})).unwrap();
    for _ in 0..4 {
        s.execute("image.adjustments.invert", json!({})).unwrap();
    }
    s.execute("history.deleteSnapshot", json!({"snapshot": snap})).unwrap();
    let st = s.active_mut().unwrap();
    // As a lower History & Cache budget applies: `prefs` sets it and trims each document. Without the snapshot the list
    // fits it.
    let without = st.memory_bytes();
    st.history.max_bytes = without;
    assert_eq!(st.trim_history(), 0, "the list fits without the snapshot");
    s.execute("edit.undo", json!({})).unwrap();
    let st = s.active_mut().unwrap();
    assert!(st.snapshots().iter().any(|sn| sn.id == snap), "the snapshot is back");
    assert_eq!(st.trim_history(), 0, "Undo already trimmed the list to the budget");
    assert!(st.memory_bytes() <= without || st.history.entries().len() == 1, "within the budget, or nothing left to drop");
}

/// Review of #34317: an action whose only step deletes the current state (non-linear history, so the document stays
/// as it was) makes no state, and Undo right after it still takes the deletion back.
#[test]
fn undo_after_an_action_that_only_deletes_the_current_state_brings_it_back() {
    let mut s = session(4, true);
    let before = row_ids(&s);
    play(&mut s, vec![("history.deleteState", json!({}))]);
    assert_ne!(row_ids(&s), before, "the state is gone");
    assert!(s.active().unwrap().history.is_deleted(), "the deletion is held after the action");
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(row_ids(&s), before, "the deleted row is back with its id and label");
}

/// Review of #34317: an action that deletes a state and then makes steps that leave the document as it was makes no
/// state; those steps forgot the deletion, so it is not held after the action either.
#[test]
fn a_deletion_later_steps_of_the_action_forgot_stays_forgotten() {
    let mut s = session(4, true);
    play(&mut s, vec![("history.deleteState", json!({"state": 2})), ("image.adjustments.invert", json!({})), ("image.adjustments.invert", json!({}))]);
    assert!(!s.active().unwrap().history.is_deleted(), "no deletion is held after the action");
}

/// Review of #34317: an action that deletes a state, makes steps that leave the document as it was (forgetting that
/// deletion) and then deletes a snapshot: after the action Undo takes back the snapshot deletion, not the state one.
#[test]
fn after_an_action_undo_takes_back_its_snapshot_deletion_not_a_forgotten_state_deletion() {
    let mut s = session(4, true);
    let first = s.active().unwrap().snapshots()[0].id;
    play(
        &mut s,
        vec![
            ("history.deleteState", json!({"state": 2})),
            ("image.adjustments.invert", json!({})),
            ("image.adjustments.invert", json!({})),
            ("history.deleteSnapshot", json!({"snapshot": first})),
        ],
    );
    let rows_after = row_ids(&s);
    assert!(s.active().unwrap().snapshots().is_empty(), "the snapshot is deleted");
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(s.active().unwrap().snapshots().len(), 1, "Undo brings the snapshot back");
    assert_eq!(row_ids(&s), rows_after, "and leaves the states as they were");
}

/// Review of #34317: an action that brings back a held snapshot deletion, renames the snapshot and deletes it again:
/// Undo after the action brings it back with the name it had when the action deleted it.
#[test]
fn undo_after_an_action_that_renames_and_deletes_a_snapshot_again_brings_back_the_new_name() {
    let mut s = session(2, false);
    s.execute("actions.setHistory", json!({"singleState": true})).unwrap();
    let snap = s.execute("history.newSnapshot", json!({"name": "Old"})).unwrap()["snapshot"].as_u64().unwrap();
    s.execute("history.deleteSnapshot", json!({"snapshot": snap})).unwrap();
    assert!(s.active().unwrap().history.is_deleted(), "the deletion is held as the action starts");
    play_set(
        &mut s,
        vec![
            ("history.undo", json!({})),
            ("history.renameSnapshot", json!({"snapshot": snap, "name": "New"})),
            ("history.deleteSnapshot", json!({"snapshot": snap})),
        ],
    );
    assert!(s.active().unwrap().snapshots().iter().all(|sn| sn.id != snap), "the snapshot is deleted after the action");
    s.execute("edit.undo", json!({})).unwrap();
    let names: Vec<String> = s.active().unwrap().snapshots().iter().filter(|sn| sn.id == snap).map(|sn| sn.name.clone()).collect();
    assert_eq!(names, ["New"]);
}

/// Review of #34317: an action that only deletes a snapshot, after a coalescing edit: the next edit with the same key
/// is a step of its own, which Undo takes back first, as after a deletion outside an action.
#[test]
fn an_edit_after_an_action_that_deletes_a_snapshot_is_undone_first() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    let id = s.execute("layer.newAdjustmentLayer.vibrance", json!({})).unwrap()["layer"].as_u64().unwrap();
    let vibrance = |s: &Session| match &s.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap().content {
        photocraft_doc::LayerContent::Adjustment(photocraft_doc::Adjustment::Vibrance { vibrance, .. }) => *vibrance,
        other => panic!("{other:?}"),
    };
    let edit = |s: &mut Session, v: i32| {
        s.execute("layer.setAdjustment", json!({"layer": id, "vibrance": v, "coalesce": "properties:layer-1"})).unwrap();
    };
    let snap = s.execute("history.newSnapshot", json!({})).unwrap()["snapshot"].as_u64().unwrap();
    let snapshots = s.active().unwrap().snapshots().len();
    s.execute("actions.setHistory", json!({"singleState": true})).unwrap();
    edit(&mut s, 10);
    edit(&mut s, 20);
    assert!(s.active().unwrap().coalesce.is_some(), "the edit is open for merging as the action starts");
    play_set(&mut s, vec![("history.deleteSnapshot", json!({"snapshot": snap}))]);
    edit(&mut s, 40);
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(vibrance(&s), 20.0, "Undo takes back the edit made after the action");
    assert_eq!(s.active().unwrap().snapshots().len(), snapshots - 1, "the snapshot stays deleted");
}

/// Review of #34317: a coalescing edit, then an action whose edits cancel out and that deletes a snapshot: the next
/// edit with the same key is a step of its own, which Undo takes back first.
#[test]
fn an_edit_after_an_action_whose_edits_cancel_out_and_that_deletes_a_snapshot_is_undone_first() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    let background = s.active().unwrap().doc.layers[0].id;
    let id = s.execute("layer.newAdjustmentLayer.vibrance", json!({})).unwrap()["layer"].as_u64().unwrap();
    let vibrance = |s: &Session| match &s.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap().content {
        photocraft_doc::LayerContent::Adjustment(photocraft_doc::Adjustment::Vibrance { vibrance, .. }) => *vibrance,
        other => panic!("{other:?}"),
    };
    let edit = |s: &mut Session, v: i32| {
        s.execute("layer.setAdjustment", json!({"layer": id, "vibrance": v, "coalesce": "properties:layer-1"})).unwrap();
    };
    let snap = s.execute("history.newSnapshot", json!({})).unwrap()["snapshot"].as_u64().unwrap();
    s.execute("layer.select", json!({"layer": background.0})).unwrap();
    s.execute("actions.setHistory", json!({"singleState": true})).unwrap();
    edit(&mut s, 10);
    edit(&mut s, 20);
    assert!(s.active().unwrap().coalesce.is_some(), "the edit is open for merging as the action starts");
    play_set(
        &mut s,
        vec![("image.adjustments.invert", json!({})), ("image.adjustments.invert", json!({})), ("history.deleteSnapshot", json!({"snapshot": snap}))],
    );
    assert!(s.active().unwrap().snapshots().iter().all(|sn| sn.id != snap), "the snapshot is deleted");
    edit(&mut s, 40);
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(vibrance(&s), 20.0, "Undo takes back only the edit made after the action");
}

/// Review of #34317: an action whose only step deletes a state in linear history (the current one, or an earlier one and
/// every row after it) makes no state; Undo right after it brings the deleted rows back, with the deleted state current.
#[test]
fn undo_after_a_linear_action_that_only_deletes_a_state_brings_the_rows_back() {
    for state in [None, Some(2)] {
        let mut s = session(4, false);
        let before = row_ids(&s);
        let params = state.map_or(json!({}), |state| json!({ "state": state }));
        play(&mut s, vec![("history.deleteState", params)]);
        assert_ne!(row_ids(&s), before, "{state:?}: the rows are gone");
        assert_eq!(undo_label(&s).as_deref(), Some("Delete States"), "{state:?}");
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(row_ids(&s), before, "{state:?}: the deleted rows are back with their ids and labels, and no Action state");
        assert_eq!(rows(&s).1, state.unwrap_or(4), "{state:?}: the deleted state is current");
    }
}

/// Review of #34317: an action whose edits cancel out and that then deletes a past state (non-linear history) or
/// the state before the edits (linear) makes no state either, and Undo takes the deletion back without the rows of the
/// action's own steps.
#[test]
fn undo_after_an_action_whose_edits_cancel_out_and_that_deletes_a_state_brings_the_rows_back() {
    for non_linear in [false, true] {
        let mut s = session(4, non_linear);
        let before = row_ids(&s);
        play(&mut s, vec![("image.adjustments.invert", json!({})), ("image.adjustments.invert", json!({})), ("history.deleteState", json!({"state": 2}))]);
        assert!(s.active().unwrap().history.is_deleted(), "non-linear {non_linear}: the deletion is held after the action");
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(row_ids(&s), before, "non-linear {non_linear}: the deleted rows are back, and none of the action's steps");
        assert_eq!(rows(&s).1, 2, "non-linear {non_linear}: the deleted state is current");
    }
}

/// Review of #34317: an action that sets a painting symmetry as a tool setting (no state, but it saves the history),
/// brings back a deleted snapshot, renames it and deletes it again: Undo after the action brings it back with the new
/// name, not the one the history saved at the start of the action held.
#[test]
fn undo_after_an_action_that_saved_the_history_first_brings_back_the_newest_deletion_of_a_snapshot() {
    let mut s = session(2, false);
    s.execute("actions.setHistory", json!({"singleState": true})).unwrap();
    let snap = s.execute("history.newSnapshot", json!({"name": "Old"})).unwrap()["snapshot"].as_u64().unwrap();
    s.execute("history.deleteSnapshot", json!({"snapshot": snap})).unwrap();
    play_set(
        &mut s,
        vec![
            ("paint.setSymmetry", json!({"mode": "vertical"})),
            ("history.undo", json!({})),
            ("history.renameSnapshot", json!({"snapshot": snap, "name": "New"})),
            ("history.deleteSnapshot", json!({"snapshot": snap})),
        ],
    );
    assert!(s.active().unwrap().snapshots().iter().all(|sn| sn.id != snap), "the snapshot is deleted after the action");
    s.execute("edit.undo", json!({})).unwrap();
    let names: Vec<String> = s.active().unwrap().snapshots().iter().filter(|sn| sn.id == snap).map(|sn| sn.name.clone()).collect();
    assert_eq!(names, ["New"]);
}

/// Review of #34317: an action that clears the history and then deletes a snapshot: Undo takes the snapshot back first,
/// and the next Undo brings the cleared states back.
#[test]
fn undo_after_an_action_that_clears_the_history_and_deletes_a_snapshot_takes_the_snapshot_back_first() {
    let mut s = session(3, false);
    let snap = s.active().unwrap().snapshots()[0].id;
    let before = row_ids(&s);
    play(&mut s, vec![("paint.setSymmetry", json!({"mode": "vertical"})), ("history.clear", json!({})), ("history.deleteSnapshot", json!({"snapshot": snap}))]);
    assert!(s.active().unwrap().snapshots().is_empty(), "the snapshot is deleted");
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(s.active().unwrap().snapshots().len(), 1, "the first Undo brings the snapshot back");
    assert!(s.active().unwrap().history.is_cleared(), "and leaves the history cleared");
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(row_ids(&s), before, "the second Undo brings the cleared states back");
}

/// Review of #34317: Content Credentials apply to every state Undo can bring back, those of a held deletion too
/// (Revert reloads what the file says, so a deleted Revert state can have the other setting).
#[test]
fn content_credentials_switch_the_states_a_held_deletion_would_bring_back() {
    let mut s = session(1, false);
    s.edit("Revert", |doc, _| {
        doc.content_credentials = true;
        Ok(())
    })
    .unwrap();
    s.execute("history.deleteState", json!({})).unwrap();
    assert!(s.active().unwrap().history.is_deleted());
    assert!(!s.active().unwrap().doc.content_credentials, "the document has them off, as the setting to come");
    s.execute("file.setContentCredentials", json!({"enabled": false})).unwrap();
    let _ = s.execute("edit.undo", json!({}));
    let st = s.active().unwrap();
    assert!(!st.doc.content_credentials, "Undo does not bring the other setting back");
    assert!(st.history.documents().all(|doc| !doc.content_credentials), "no state that is left has it on");
}

/// Review of #34317: Toggle Last State takes a held deletion back, also when a later state could be stepped forward to
/// (a snapshot deleted after stepping back to an earlier state): a step forward would forget the deletion.
#[test]
fn toggle_last_state_takes_back_a_deletion_before_stepping_forward() {
    let mut s = session(3, false);
    let snapshots = s.active().unwrap().snapshots().len();
    let snap = s.active().unwrap().snapshots()[0].id;
    s.execute("history.selectState", json!({"state": 1})).unwrap();
    s.execute("history.deleteSnapshot", json!({"snapshot": snap})).unwrap();
    assert!(s.active().unwrap().history.can_redo(), "a later state could be stepped forward to");
    s.execute("edit.toggleLastState", json!({})).unwrap();
    assert_eq!(s.active().unwrap().snapshots().len(), snapshots, "the snapshot is back");
    assert_eq!(rows(&s).1, 1, "and the document is still at the earlier state");
}

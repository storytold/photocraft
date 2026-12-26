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

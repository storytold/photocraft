//! History panel › Delete of the selected snapshot (#30344): the snapshot above it becomes current
//! and the document returns to it. Deleting a snapshot that is not the selected one keeps the
//! document as it is (not measured in the reference: today's behaviour).

use serde_json::{Value, json};

use crate::Session;

/// A document with the first snapshot (the document as opened, Background only) and `Snapshot 1`,
/// which holds L2, L1 and Background; `Snapshot 1` was clicked, so it is the selected one.
fn session() -> (Session, u64, u64) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 12, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "L1"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "L2"})).unwrap();
    let first = s.active().unwrap().snapshots().first().expect("the first snapshot").id;
    let snap = s.execute("history.newSnapshot", json!({})).unwrap()["snapshot"].as_u64().unwrap();
    s.execute("history.selectSnapshot", json!({"snapshot": snap})).unwrap();
    (s, first, snap)
}

fn layer_names(s: &Session) -> Vec<String> {
    s.active().unwrap().doc.layers.iter().map(|l| l.name.clone()).collect()
}

fn snapshot_names(s: &Session) -> Vec<String> {
    s.active().unwrap().snapshots().iter().map(|snap| snap.name.clone()).collect()
}

fn states(s: &Session) -> Vec<String> {
    s.active().unwrap().history.entries()
}

#[test]
fn deleting_the_selected_snapshot_returns_to_the_snapshot_above() {
    let (mut s, first, snap) = session();
    let doc_name = s.active().unwrap().doc.name.clone();
    let first_layers = s.active().unwrap().snapshots()[0].doc.layers.iter().map(|l| l.name.clone()).collect::<Vec<_>>();
    assert_eq!(layer_names(&s).len(), 3, "Snapshot 1 shows L2, L1 and Background");
    let before = states(&s);
    let out = s.execute("history.deleteSnapshot", json!({"snapshot": snap, "selected": true})).unwrap();
    assert_eq!(out["selected"], json!(first), "the snapshot above is the current one");
    assert_eq!(layer_names(&s), first_layers, "the document shows the first snapshot's layers");
    assert_eq!(snapshot_names(&s), std::slice::from_ref(&doc_name), "only Snapshot 1 is gone");
    // The states stay; the return to the first snapshot is one state named after it, as a click on it is today.
    let after = states(&s);
    assert_eq!(after[..before.len()], before[..], "the states stay in the list");
    assert_eq!(after.len(), before.len() + 1);
    assert_eq!(after.last(), Some(&doc_name));
}

#[test]
fn the_other_snapshots_stay() {
    let (mut s, _, snap) = session();
    s.execute("layer.new.layer", json!({"name": "L3"})).unwrap();
    let third = s.execute("history.newSnapshot", json!({})).unwrap()["snapshot"].as_u64().unwrap();
    s.execute("history.selectSnapshot", json!({"snapshot": third})).unwrap();
    let out = s.execute("history.deleteSnapshot", json!({"snapshot": third, "selected": true})).unwrap();
    assert_eq!(out["selected"], json!(snap), "the snapshot directly above becomes current");
    assert_eq!(snapshot_names(&s).len(), 2, "the first snapshot and Snapshot 1 stay");
    assert_eq!(layer_names(&s).len(), 3, "the document shows Snapshot 1: L2, L1 and Background");
}

/// Not measured: the topmost snapshot. It is only taken off the list; the document stays.
#[test]
fn deleting_the_selected_topmost_snapshot_keeps_the_document() {
    let (mut s, first, _) = session();
    s.execute("history.selectSnapshot", json!({"snapshot": first})).unwrap();
    let (layers, before) = (layer_names(&s), states(&s));
    let out = s.execute("history.deleteSnapshot", json!({"snapshot": first, "selected": true})).unwrap();
    assert_eq!(out["selected"], Value::Null);
    assert_eq!(layer_names(&s), layers);
    assert_eq!(states(&s), before);
    assert_eq!(snapshot_names(&s), ["Snapshot 1"]);
}

/// Not measured: a snapshot that is not the selected one. Without `selected` the document and
/// its history stay as they are (passes before and after #30344).
#[test]
fn deleting_another_snapshot_keeps_the_document() {
    let (mut s, first, _) = session();
    let (layers, before) = (layer_names(&s), states(&s));
    s.execute("history.deleteSnapshot", json!({"snapshot": first})).unwrap();
    assert_eq!(layer_names(&s), layers);
    assert_eq!(states(&s), before);
    assert_eq!(snapshot_names(&s), ["Snapshot 1"]);
}

/// A `selected` that is no bool is an error, and nothing is deleted.
#[test]
fn a_bad_selected_param_is_refused() {
    let (mut s, _, snap) = session();
    let err = s.execute("history.deleteSnapshot", json!({"snapshot": snap, "selected": "yes"})).unwrap_err();
    assert!(err.to_string().contains("selected"), "{err}");
    assert_eq!(snapshot_names(&s).len(), 2, "nothing was deleted");
}

/// A session that may delete a snapshot but not restore one gets neither effect from a selected delete,
/// while deleting a snapshot that is not selected, which restores nothing, still runs.
#[test]
fn a_session_denied_the_restore_keeps_the_snapshot_and_the_document() {
    let (mut s, first, snap) = session();
    let (layers, before) = (layer_names(&s), states(&s));
    s.authorize = Some(|id, _| if id == "history.selectSnapshot" { Err(crate::EngineError::Other("denied".into())) } else { Ok(()) });
    assert!(s.execute("history.deleteSnapshot", json!({"snapshot": snap, "selected": true})).is_err(), "the restore is denied");
    assert_eq!(snapshot_names(&s).len(), 2, "nothing was deleted");
    assert_eq!(layer_names(&s), layers);
    assert_eq!(states(&s), before);
    s.execute("history.deleteSnapshot", json!({"snapshot": first})).unwrap();
    s.authorize = None;
    assert_eq!(snapshot_names(&s), ["Snapshot 1"], "a delete that restores nothing is not refused");
}

/// Floats a selected square of the active layer and moves it by one pixel.
fn float_a_square(s: &mut Session) {
    s.edit("square", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(0, 0, 12, 12), &[0.5, 0.5, 0.5, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x": 4, "y": 4, "width": 4, "height": 4})).unwrap();
    s.execute("select.float", json!({"dx": 1})).unwrap();
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some());
}

/// A `selected` that is no bool is refused before the floating selection drops: the piece still floats.
#[test]
fn a_bad_selected_param_leaves_a_floating_selection_floating() {
    let (mut s, _, snap) = session();
    float_a_square(&mut s);
    let before = states(&s);
    let selection = s.active().unwrap().doc.selection.clone();
    for bad in [json!("yes"), json!(1)] {
        let err = s.execute("history.deleteSnapshot", json!({"snapshot": snap, "selected": bad})).unwrap_err();
        assert!(err.to_string().contains("selected"), "{err}");
    }
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "the piece still floats");
    assert_eq!(states(&s), before, "nothing was recorded");
    assert!(s.active().unwrap().doc.selection == selection, "the selection stays");
    assert_eq!(snapshot_names(&s).len(), 2, "nothing was deleted");
}

/// The restore is refused before the delete's admission commits anything: a floating selection still floats.
#[test]
fn a_denied_restore_leaves_a_floating_selection_floating() {
    let (mut s, _, snap) = session();
    float_a_square(&mut s);
    let before = states(&s);
    s.authorize = Some(|id, _| if id == "history.selectSnapshot" { Err(crate::EngineError::Other("denied".into())) } else { Ok(()) });
    assert!(s.execute("history.deleteSnapshot", json!({"snapshot": snap, "selected": true})).is_err());
    s.authorize = None;
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "the piece still floats");
    assert_eq!(states(&s), before, "nothing was recorded");
    assert_eq!(snapshot_names(&s).len(), 2);
}

/// At the History States limit the return drops the oldest state, as the click it is does: the delete keeps the
/// same states as that click.
#[test]
fn at_the_state_limit_a_selected_delete_keeps_what_a_click_keeps() {
    let limited = || {
        let (mut s, first, snap) = session();
        let limit = states(&s).len();
        s.active_mut().unwrap().history.max_states = limit;
        (s, first, snap)
    };
    let (mut clicked, first, _) = limited();
    let before = states(&clicked);
    clicked.execute("history.selectSnapshot", json!({"snapshot": first})).unwrap();
    assert_eq!(states(&clicked).len(), before.len(), "the history is at its limit");
    let (mut deleted, _, snap) = limited();
    deleted.execute("history.deleteSnapshot", json!({"snapshot": snap, "selected": true})).unwrap();
    assert_eq!(states(&deleted), states(&clicked));
}

/// While Clear History can be undone, or a later state can be stepped to, no click has left the history where it
/// is, so a `selected` delete returns nowhere: the document and the states that can come back stay.
#[test]
fn a_selected_delete_keeps_what_can_still_be_taken_back() {
    for (step_away, take_back) in [("history.clear", "edit.undo"), ("edit.undo", "edit.redo")] {
        let (mut s, _, snap) = session();
        let all = states(&s);
        s.execute(step_away, json!({})).unwrap();
        let (layers, before) = (layer_names(&s), states(&s));
        let out = s.execute("history.deleteSnapshot", json!({"snapshot": snap, "selected": true})).unwrap();
        assert_eq!(out["selected"], Value::Null, "{step_away}");
        assert_eq!((layer_names(&s), states(&s)), (layers.clone(), before.clone()), "{step_away}");
        assert_eq!(snapshot_names(&s).len(), 1, "{step_away}: the snapshot is deleted");
        // Undo right after the delete brings the snapshot back first (#30343); the states come back with the next step.
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!((layer_names(&s), states(&s)), (layers.clone(), before.clone()), "{step_away}: undoing the delete moves no state");
        assert_eq!(snapshot_names(&s).len(), 2, "{step_away}: the snapshot is back");
        s.execute(take_back, json!({})).unwrap();
        assert_eq!(states(&s), all, "{take_back} after {step_away}");
    }
}

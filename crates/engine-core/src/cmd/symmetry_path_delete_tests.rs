//! #17384: deleting the path that is the active painting symmetry turns the symmetry off, and
//! undo of the delete brings the path and the symmetry back. Deleting another path, or any path
//! while a preset symmetry is active, changes nothing.

use serde_json::{Value, json};

use crate::Session;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    s
}

/// A three-point polyline: two segments, like the issue's measured path.
fn add_path(s: &mut Session, name: &str) {
    s.execute("path.set", json!({"name": name, "path": {"subpaths": [{"knots": [[100, 50], [150, 50], [200, 100]]}]}})).unwrap();
}

fn symmetry(s: &Session) -> Value {
    crate::inspect::document(s.active().unwrap())["symmetry"].clone()
}

fn has_path(s: &Session, name: &str) -> bool {
    s.active().unwrap().doc.paths.iter().any(|p| p.name == name)
}

#[test]
fn deleting_the_symmetry_path_turns_symmetry_off_and_undo_brings_it_back() {
    let mut s = session();
    add_path(&mut s, "Path 1");
    s.execute("paint.symmetryFromPath", json!({"name": "Path 1"})).unwrap();
    assert_eq!(symmetry(&s)["source"], "Path 1");
    let original = symmetry(&s);

    s.execute("path.delete", json!({"name": "Path 1"})).unwrap();
    assert!(symmetry(&s).is_null(), "deleting the source path turns symmetry off");
    assert!(s.active().unwrap().symmetry.is_none(), "nothing is mirrored any more");
    assert!(!has_path(&s, "Path 1"), "the path is gone");

    assert!(s.undo());
    assert!(has_path(&s, "Path 1"), "undo restores the path");
    assert_eq!(symmetry(&s), original, "undo restores the symmetry");

    assert!(s.redo());
    assert!(symmetry(&s).is_null(), "redo deletes the path again, so symmetry is off again");
}

/// The work path answers to "work", "" and "Work Path" in `path.delete`, while symmetry stores
/// it as "work"; every alias must still turn symmetry off.
#[test]
fn deleting_the_work_path_by_an_alias_turns_symmetry_off_too() {
    for alias in ["Work Path", ""] {
        let mut s = session();
        s.execute("path.set", json!({"name": "work", "path": {"subpaths": [{"knots": [[100, 50], [200, 100]]}]}})).unwrap();
        s.execute("paint.symmetryFromPath", json!({"name": "work"})).unwrap();
        s.execute("path.delete", json!({"name": alias})).unwrap();
        assert!(symmetry(&s).is_null(), "{alias:?} deletes the work path, so symmetry is off");
        assert!(s.undo());
        assert_eq!(symmetry(&s)["source"], "work", "{alias:?}: undo brings the symmetry back");
    }
}

/// A played action is one history state (#17580): undoing the action must bring the path and the
/// symmetry back, and redoing it must turn the symmetry off again.
#[test]
fn undoing_a_played_action_that_deleted_the_symmetry_path_brings_it_back() {
    let mut s = session();
    add_path(&mut s, "Path 1");
    s.execute("actions.record", json!({"name": "Cut Path"})).unwrap();
    s.execute("path.delete", json!({"name": "Path 1"})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();

    // A document the action has not run on yet, with the same path under symmetry.
    s.execute("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    add_path(&mut s, "Path 1");
    s.execute("paint.symmetryFromPath", json!({"name": "Path 1"})).unwrap();
    let original = symmetry(&s);

    let played = s.execute("actions.play", json!({"action": "Cut Path"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert!(!has_path(&s, "Path 1"), "the action deleted the path");
    assert!(symmetry(&s).is_null(), "so symmetry is off");

    s.execute("edit.undo", json!({})).unwrap();
    assert!(has_path(&s, "Path 1"), "undo restores the path");
    assert_eq!(symmetry(&s), original, "undo restores the symmetry with it");

    s.execute("edit.redo", json!({})).unwrap();
    assert!(!has_path(&s, "Path 1"));
    assert!(symmetry(&s).is_null(), "redo deletes the path again, so symmetry is off again");
}

/// An intermediate step of the action may add a row of its own before the delete: undoing the
/// group still lands on the state the symmetry was recorded from (#17580).
#[test]
fn undoing_a_played_action_that_added_a_path_before_the_delete_brings_it_back() {
    let mut s = session();
    add_path(&mut s, "Path 1");
    s.execute("actions.record", json!({"name": "Add Guide and Cut"})).unwrap();
    add_path(&mut s, "Guide");
    s.execute("path.delete", json!({"name": "Path 1"})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();

    s.execute("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    add_path(&mut s, "Path 1");
    s.execute("paint.symmetryFromPath", json!({"name": "Path 1"})).unwrap();
    let original = symmetry(&s);

    let played = s.execute("actions.play", json!({"action": "Add Guide and Cut"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert!(has_path(&s, "Guide"));
    assert!(!has_path(&s, "Path 1"), "the action deleted the symmetry path");

    s.execute("edit.undo", json!({})).unwrap();
    assert!(has_path(&s, "Path 1"), "undo restores the path");
    assert_eq!(symmetry(&s), original, "undo restores the symmetry with it");
}

/// An action that makes the symmetry path itself and deletes it again leaves the state its undo
/// lands on without a path: no symmetry comes back, not one mirroring a path that is not there.
#[test]
fn undoing_a_played_action_that_made_the_path_restores_no_ghost_symmetry() {
    let mut s = session();
    s.execute("actions.record", json!({"name": "Make and Cut"})).unwrap();
    add_path(&mut s, "Guide");
    add_path(&mut s, "Path 2");
    s.execute("paint.symmetryFromPath", json!({"name": "Path 2"})).unwrap();
    s.execute("path.delete", json!({"name": "Path 2"})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();

    s.execute("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    let played = s.execute("actions.play", json!({"action": "Make and Cut"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert!(symmetry(&s).is_null());

    s.execute("edit.undo", json!({})).unwrap();
    assert!(!has_path(&s, "Path 2") && !has_path(&s, "Guide"), "both paths only ever existed inside the action");
    assert!(symmetry(&s).is_null(), "nothing mirrors across a path this state lacks");
}

#[test]
fn deleting_the_work_path_turns_symmetry_off_too() {
    let mut s = session();
    s.execute("path.set", json!({"name": "work", "path": {"subpaths": [{"knots": [[100, 50], [200, 100]]}]}})).unwrap();
    s.execute("paint.symmetryFromPath", json!({"name": "work"})).unwrap();
    s.execute("path.delete", json!({})).unwrap();
    assert!(symmetry(&s).is_null());
    assert!(s.undo());
    assert_eq!(symmetry(&s)["source"], "work", "undo puts the work path's symmetry back");
}

#[test]
fn deleting_another_path_or_a_path_beside_a_preset_changes_nothing() {
    let mut s = session();
    add_path(&mut s, "Path 1");
    add_path(&mut s, "Path 2");
    s.execute("paint.symmetryFromPath", json!({"name": "Path 1"})).unwrap();
    let path_symmetry = symmetry(&s);
    s.execute("path.delete", json!({"name": "Path 2"})).unwrap();
    assert_eq!(symmetry(&s), path_symmetry, "another path leaves the path symmetry alone");

    s.execute("paint.setSymmetry", json!({"mode": "vertical"})).unwrap();
    let preset = symmetry(&s);
    s.execute("path.delete", json!({"name": "Path 1"})).unwrap();
    assert_eq!(symmetry(&s), preset, "a preset symmetry survives the path being deleted");
}

<<<<<<< HEAD
/// An action can delete a path it made itself before it deletes the path whose symmetry was in
/// force at its start: undo must bring back the symmetry of the boundary, not stop at the entry
/// of the path the action only made temporarily.
#[test]
fn undoing_a_played_action_that_cut_its_own_path_then_the_symmetry_path_restores_the_boundary_one() {
    let mut s = session();
    add_path(&mut s, "Path 1");
    s.execute("actions.record", json!({"name": "Guide then Cut"})).unwrap();
    add_path(&mut s, "Guide");
    s.execute("paint.symmetryFromPath", json!({"name": "Guide"})).unwrap();
    s.execute("path.delete", json!({"name": "Guide"})).unwrap();
    s.execute("paint.symmetryFromPath", json!({"name": "Path 1"})).unwrap();
    s.execute("path.delete", json!({"name": "Path 1"})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();

    s.execute("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    add_path(&mut s, "Path 1");
    s.execute("paint.symmetryFromPath", json!({"name": "Path 1"})).unwrap();
    let original = symmetry(&s);

    let played = s.execute("actions.play", json!({"action": "Guide then Cut"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert!(!has_path(&s, "Path 1") && !has_path(&s, "Guide"));
    assert!(symmetry(&s).is_null());

    s.execute("edit.undo", json!({})).unwrap();
    assert!(has_path(&s, "Path 1"), "undo restores the path");
    assert!(!has_path(&s, "Guide"), "the guide only ever existed inside the action");
    assert_eq!(symmetry(&s), original, "the symmetry in force at the action's start comes back");
}

/// The same action, but the document already had a `Guide` path before playback: undo brings back
/// both `Guide` and `Path 1`, and the symmetry to restore is still the one in force at the
/// action's start, not the temporary one the action put on `Guide`.
#[test]
fn undo_of_an_action_that_cut_a_guide_it_found_restores_the_starting_symmetry() {
    let mut s = session();
    add_path(&mut s, "Path 1");
    s.execute("actions.record", json!({"name": "Guide then Cut"})).unwrap();
    add_path(&mut s, "Guide");
    s.execute("paint.symmetryFromPath", json!({"name": "Guide"})).unwrap();
    s.execute("path.delete", json!({"name": "Guide"})).unwrap();
    s.execute("paint.symmetryFromPath", json!({"name": "Path 1"})).unwrap();
    s.execute("path.delete", json!({"name": "Path 1"})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();

    s.execute("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    add_path(&mut s, "Path 1");
    add_path(&mut s, "Guide");
    s.execute("paint.symmetryFromPath", json!({"name": "Path 1"})).unwrap();
    let original = symmetry(&s);

    let played = s.execute("actions.play", json!({"action": "Guide then Cut"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert!(!has_path(&s, "Path 1") && !has_path(&s, "Guide"));
    assert!(symmetry(&s).is_null());

    s.execute("edit.undo", json!({})).unwrap();
    assert!(has_path(&s, "Path 1") && has_path(&s, "Guide"), "undo restores both paths");
    assert_eq!(symmetry(&s)["source"], "Path 1", "the symmetry in force at the action's start comes back");
    assert_eq!(symmetry(&s), original);
}

/// An action that deletes the symmetry path and then undoes that delete leaves the path in place:
/// redoing the action must not turn the symmetry off on a path that is still there.
#[test]
fn redoing_a_played_action_that_put_the_symmetry_path_back_keeps_the_symmetry() {
    let mut s = session();
    add_path(&mut s, "Path 1");
    s.execute("actions.record", json!({"name": "Cut and Repent"})).unwrap();
    add_path(&mut s, "Guide");
    s.execute("path.delete", json!({"name": "Path 1"})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();

    s.execute("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    add_path(&mut s, "Path 1");
    s.execute("paint.symmetryFromPath", json!({"name": "Path 1"})).unwrap();
    let original = symmetry(&s);

    let played = s.execute("actions.play", json!({"action": "Cut and Repent"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert!(has_path(&s, "Path 1"), "the action deletes the path and puts it back");
    assert_eq!(symmetry(&s), original, "playing it leaves the symmetry on its path");

    s.execute("edit.undo", json!({})).unwrap();
    s.execute("edit.redo", json!({})).unwrap();
    assert!(has_path(&s, "Path 1"), "the redo puts the path back too");
    assert_eq!(symmetry(&s), original, "so the redo keeps the symmetry rather than clearing it");
}

/// A group can hold a delete of a path it made itself as well as one whose delete it undid: the
/// redo brings the symmetry the action ended with back, and the temporary path's absence must not
/// clear it.
#[test]
fn redoing_a_played_action_with_a_discarded_temporary_path_keeps_the_symmetry() {
    let mut s = session();
    add_path(&mut s, "Path 1");
    s.execute("actions.record", json!({"name": "Temp then Cut and Repent"})).unwrap();
    add_path(&mut s, "Marker");
    add_path(&mut s, "Temp");
    s.execute("paint.symmetryFromPath", json!({"name": "Temp"})).unwrap();
    s.execute("path.delete", json!({"name": "Temp"})).unwrap();
    s.execute("paint.symmetryFromPath", json!({"name": "Path 1"})).unwrap();
    s.execute("path.delete", json!({"name": "Path 1"})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();

    s.execute("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    add_path(&mut s, "Path 1");
    s.execute("paint.symmetryFromPath", json!({"name": "Path 1"})).unwrap();
    let original = symmetry(&s);

    let played = s.execute("actions.play", json!({"action": "Temp then Cut and Repent"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert!(has_path(&s, "Path 1") && !has_path(&s, "Temp"));
    assert_eq!(symmetry(&s), original, "the action leaves the symmetry on Path 1");

    s.execute("edit.undo", json!({})).unwrap();
    s.execute("edit.redo", json!({})).unwrap();
    assert!(has_path(&s, "Path 1"));
    assert_eq!(symmetry(&s), original, "the temporary path's absence must not clear the live symmetry");
}

/// A delete coalesced into the edit it follows shares that step's row (#17580): the undo of that
/// one row lands on the state before both, so it brings the path and the symmetry back.
#[test]
fn undoing_a_coalesced_edit_that_deleted_the_symmetry_path_brings_it_back() {
    let mut s = session();
    add_path(&mut s, "Path 1");
    s.execute("paint.symmetryFromPath", json!({"name": "Path 1"})).unwrap();
    let original = symmetry(&s);

    // One gesture: reshape the path, then delete it, both in the same history step.
    s.execute("path.set", json!({"name": "Path 1", "coalesce": "gesture", "path": {"subpaths": [{"knots": [[100, 50], [160, 50], [200, 120]]}]}})).unwrap();
    s.execute("path.delete", json!({"name": "Path 1", "coalesce": "gesture"})).unwrap();
    assert!(symmetry(&s).is_null(), "the deleted path is gone, so symmetry is off");

    assert!(s.undo());
    assert!(has_path(&s, "Path 1"), "the one step undoes both edits");
    assert_eq!(symmetry(&s), original, "so the symmetry comes back with the path");
}

/// An action longer than a small history budget (#17580): the rows the budget evicts while it
/// plays still say which step the group's undo lands on, so the symmetry comes back with the path.
#[test]
fn undoing_a_played_action_wider_than_the_history_budget_brings_the_symmetry_back() {
    let mut s = session();
    add_path(&mut s, "Path 1");
    s.execute("actions.record", json!({"name": "Cut Then Pad"})).unwrap();
    s.execute("path.delete", json!({"name": "Path 1"})).unwrap();
    for i in 0..6 {
        add_path(&mut s, &format!("Pad {i}"));
    }
    s.execute("actions.stop", json!({})).unwrap();

    s.execute("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    add_path(&mut s, "Path 1");
    s.execute("paint.symmetryFromPath", json!({"name": "Path 1"})).unwrap();
    let original = symmetry(&s);

    // The action records more steps than this budget holds, so the rows of its first step go.
    s.active_mut().unwrap().history.max_states = 3;
    let played = s.execute("actions.play", json!({"action": "Cut Then Pad"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert!(!has_path(&s, "Path 1"));

    assert!(s.undo());
    assert!(has_path(&s, "Path 1"), "undo restores the path");
    assert_eq!(symmetry(&s), original, "so the symmetry comes back with it");
}

/// An action that cuts one symmetry path, outgrows the history budget and then cuts a second one:
/// the second delete must not prune the first entry, whose rows consolidation still remaps.
#[test]
fn undoing_a_played_action_that_cut_two_paths_wider_than_the_budget_brings_the_first_back() {
    let mut s = session();
    add_path(&mut s, "Path 1");
    add_path(&mut s, "Path 2");
    s.execute("actions.record", json!({"name": "Cut Both"})).unwrap();
    s.execute("path.delete", json!({"name": "Path 1"})).unwrap();
    for i in 0..6 {
        add_path(&mut s, &format!("Pad {i}"));
    }
    s.execute("paint.symmetryFromPath", json!({"name": "Path 2"})).unwrap();
    s.execute("path.delete", json!({"name": "Path 2"})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();

    s.execute("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    add_path(&mut s, "Path 1");
    add_path(&mut s, "Path 2");
    s.execute("paint.symmetryFromPath", json!({"name": "Path 1"})).unwrap();
    let original = symmetry(&s);

    s.active_mut().unwrap().history.max_states = 3;
    let played = s.execute("actions.play", json!({"action": "Cut Both"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert!(symmetry(&s).is_null(), "both paths are gone");

    assert!(s.undo());
    assert!(has_path(&s, "Path 1") && has_path(&s, "Path 2"), "undo restores both paths");
    assert_eq!(symmetry(&s), original, "and the symmetry the action cut first");
}

/// An action that edits the document, switches to a symmetry it found and cuts that path leaves no
/// entry for the symmetry it started with: undo must not bring back the one it only switched to.
#[test]
fn undo_of_an_action_that_switched_to_a_guide_and_cut_it_restores_the_starting_symmetry() {
    let mut s = session();
    add_path(&mut s, "Path 1");
    add_path(&mut s, "Guide");
    s.execute("actions.record", json!({"name": "Switch and Cut"})).unwrap();
    s.execute("path.set", json!({"name": "Path 1", "path": {"subpaths": [{"knots": [[100, 50], [150, 50], [200, 101]]}]}})).unwrap();
    s.execute("paint.symmetryFromPath", json!({"name": "Guide"})).unwrap();
    s.execute("path.delete", json!({"name": "Guide"})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();

    s.execute("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    add_path(&mut s, "Path 1");
    add_path(&mut s, "Guide");
    s.execute("paint.symmetryFromPath", json!({"name": "Path 1"})).unwrap();
    let original = symmetry(&s);

    let played = s.execute("actions.play", json!({"action": "Switch and Cut"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert!(!has_path(&s, "Guide"), "the action cut the guide");
    assert!(symmetry(&s).is_null());

    s.execute("edit.undo", json!({})).unwrap();
    assert!(has_path(&s, "Guide"), "undo restores the guide");
    assert_eq!(symmetry(&s), original, "so the symmetry in force at the action's start comes back, not the guide's");
}

/// The same action played on a document with no symmetry at all: its starting state mirrored
/// nothing, so the undo of the group must leave symmetry off rather than bring the guide back.
#[test]
fn undo_of_an_action_that_made_its_own_symmetry_without_one_keeps_symmetry_off() {
    let mut s = session();
    add_path(&mut s, "Guide");
    s.execute("actions.record", json!({"name": "Cut Guide"})).unwrap();
    s.execute("path.set", json!({"name": "Guide", "path": {"subpaths": [{"knots": [[100, 50], [150, 50], [200, 101]]}]}})).unwrap();
    s.execute("paint.symmetryFromPath", json!({"name": "Guide"})).unwrap();
    s.execute("path.delete", json!({"name": "Guide"})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();

    s.execute("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    add_path(&mut s, "Guide");

    let played = s.execute("actions.play", json!({"action": "Cut Guide"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert!(!has_path(&s, "Guide"));
    assert!(symmetry(&s).is_null());

    s.execute("edit.undo", json!({})).unwrap();
    assert!(has_path(&s, "Guide"), "undo restores the guide");
    assert!(symmetry(&s).is_null(), "the action started with no symmetry, so the undo leaves it off");
}

/// An action that steps back into history before deleting records the delete from a row below its
/// start: the group's undo still lands on the start's row, so the entry has to name that row.
#[test]
fn undo_of_an_action_that_stepped_back_before_deleting_restores_the_starting_symmetry() {
    let mut s = session();
    add_path(&mut s, "Path 1");
    add_path(&mut s, "Marker");
    s.execute("actions.record", json!({"name": "Step Back and Cut"})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    s.execute("path.delete", json!({"name": "Path 1"})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();

    s.execute("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    add_path(&mut s, "Path 1");
    add_path(&mut s, "Marker");
    s.execute("paint.symmetryFromPath", json!({"name": "Path 1"})).unwrap();
    let original = symmetry(&s);

    let played = s.execute("actions.play", json!({"action": "Step Back and Cut"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert!(!has_path(&s, "Path 1"), "the action stepped back over the marker and cut the path");
    assert!(symmetry(&s).is_null());

    s.execute("edit.undo", json!({})).unwrap();
    assert!(has_path(&s, "Path 1") && has_path(&s, "Marker"), "undo restores the state the action started from");
    assert_eq!(symmetry(&s), original, "and the symmetry in force there");
=======
/// #21546: deleting a saved path called "layer" leaves the symmetry another path gives alone, even
/// when that path's own name is the key a naive mapping of "layer" would use.
#[test]
fn deleting_a_saved_path_called_layer_leaves_the_symmetry_of_a_path_named_like_it() {
    let mut s = session();
    let lookalike = "saved path \"layer\"";
    s.execute("path.set", json!({"name": "layer", "saved": true, "path": {"subpaths": [{"knots": [[100, 50], [150, 50], [200, 100]]}]}})).unwrap();
    add_path(&mut s, lookalike);
    s.execute("paint.symmetryFromPath", json!({"name": lookalike})).unwrap();
    let before = symmetry(&s);
    assert_eq!(before["source"], lookalike);

    s.execute("path.delete", json!({"name": "layer"})).unwrap();
    assert!(!has_path(&s, "layer"));
    assert_eq!(symmetry(&s), before, "the symmetry of another path stays on");
}

/// #21546: a straight symmetry bound to a saved path that was renamed "layer" ends with that path.
#[test]
fn deleting_the_path_a_preset_symmetry_is_bound_to_turns_it_off_even_when_renamed_layer() {
    let mut s = session();
    s.execute("paint.setSymmetry", json!({"mode": "vertical", "history": true})).unwrap();
    let bound =
        s.active().unwrap().doc.paths.iter().find(|p| p.symmetry.as_ref().is_some_and(|sym| sym.active)).map(|p| p.name.clone()).expect("a symmetry path");
    s.execute("path.rename", json!({"name": bound, "to": "layer"})).unwrap();
    assert!(s.active().unwrap().symmetry.as_ref().is_some_and(|sym| sym.bound_path() == Some("layer")), "the symmetry follows the rename");

    s.execute("path.delete", json!({"name": "layer"})).unwrap();
    assert!(s.active().unwrap().symmetry.is_none(), "its path is gone, so symmetry is off");
    assert!(s.undo());
    assert!(s.active().unwrap().symmetry.is_some(), "undo brings the symmetry back");
>>>>>>> refs/sm/21708
}

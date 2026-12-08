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
}

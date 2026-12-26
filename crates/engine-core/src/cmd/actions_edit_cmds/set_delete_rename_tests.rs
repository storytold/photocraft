//! #26763: an action set can be deleted (its actions go with it; Delete Set, the trash button and
//! a drag to it in the Actions panel) and renamed (Set Options…).

use serde_json::json;

use crate::Session;
use crate::actions_cmds::{Action, ActionStep, ActionsExt};

/// Actions A and B in set "Watermark", C in set "Other", D in no set, and an empty set "Empty".
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    for (name, set) in [("A", Some("Watermark")), ("B", Some("Watermark")), ("C", Some("Other")), ("D", None)] {
        s.actions_mut().list.push(Action::new(name, vec![ActionStep::new("select.all", json!({}))])).unwrap();
        if let Some(set) = set {
            s.execute("actions.assignSet", json!({"action": name, "set": set})).unwrap();
        }
    }
    s.execute("actions.newSet", json!({"name": "Empty"})).unwrap();
    s
}

fn names(s: &Session) -> Vec<String> {
    s.actions().list.actions().iter().map(|a| a.name.clone()).collect()
}

fn sets(s: &Session) -> Vec<String> {
    super::set_names(s)
}

#[test]
fn deleting_a_set_removes_it_and_its_actions() {
    let mut s = session();
    let r = s.execute("actions.deleteSet", json!({"set": "Watermark"})).unwrap();
    assert_eq!(r["deleted"], json!(["Watermark"]));
    assert_eq!(names(&s), ["C", "D"]);
    assert_eq!(sets(&s), ["Other", "Empty"]);
}

#[test]
fn several_sets_go_in_one_call_and_an_empty_set_can_be_deleted() {
    let mut s = session();
    s.execute("actions.deleteSet", json!({"sets": ["Other", "Empty"]})).unwrap();
    assert_eq!(names(&s), ["A", "B", "D"]);
    assert_eq!(sets(&s), ["Watermark"]);
}

#[test]
fn an_unknown_set_is_refused_and_nothing_changes() {
    let mut s = session();
    assert!(s.execute("actions.deleteSet", json!({"sets": ["Other", "Missing"]})).is_err());
    assert_eq!(names(&s), ["A", "B", "C", "D"], "a refused call deletes nothing");
    assert!(s.execute("actions.deleteSet", json!({})).is_err());
}

#[test]
fn deleting_a_set_is_refused_while_recording() {
    let mut s = session();
    s.execute("actions.record", json!({"set": "Other"})).unwrap();
    assert!(s.execute("actions.deleteSet", json!({"set": "Watermark"})).is_err());
}

#[test]
fn renaming_a_set_renames_its_folder_and_members() {
    let mut s = session();
    s.execute("actions.renameSet", json!({"set": "Watermark", "name": " Stamps "})).unwrap();
    assert_eq!(sets(&s), ["Stamps", "Other", "Empty"]);
    let set_of = |s: &Session, name: &str| s.actions().list.actions().iter().find(|a| a.name == name).and_then(|a| a.set.clone());
    assert_eq!(set_of(&s, "A").as_deref(), Some("Stamps"));
    assert_eq!(set_of(&s, "B").as_deref(), Some("Stamps"));
    assert!(s.execute("actions.renameSet", json!({"set": "Stamps", "name": "Other"})).is_err(), "a name another set has");
    assert!(s.execute("actions.renameSet", json!({"set": "Stamps", "name": " "})).is_err(), "an empty name");
    assert!(s.execute("actions.renameSet", json!({"set": "Missing", "name": "X"})).is_err(), "an unknown set");
}

#[test]
fn a_set_named_twice_is_refused_before_anything_goes() {
    let mut s = session();
    assert!(s.execute("actions.deleteSet", json!({"sets": ["Other", "Watermark", "Other"]})).is_err());
    assert_eq!(names(&s), ["A", "B", "C", "D"]);
}

#[test]
fn a_rename_follows_into_the_calls_that_name_the_set() {
    let mut s = session();
    let calls = vec![
        ActionStep::new("actions.play", json!({"action": "A", "set": "Watermark"})),
        ActionStep::new("actions.conditional", json!({"condition": "always", "then": "B", "thenSet": "Watermark", "else": "C", "elseSet": "Other"})),
        ActionStep::new("actions.play", json!({"action": "C", "set": "Other"})),
    ];
    s.actions_mut().list.push(Action::new("Caller", calls)).unwrap();
    s.execute("actions.renameSet", json!({"set": "Watermark", "name": "Stamps"})).unwrap();
    let caller = s.actions().list.actions().iter().find(|a| a.name == "Caller").unwrap().clone();
    assert_eq!(caller.steps[0].params["set"], "Stamps");
    assert_eq!(caller.steps[1].params["thenSet"], "Stamps");
    assert_eq!(caller.steps[1].params["elseSet"], "Other", "a call into another set is left alone");
    assert_eq!(caller.steps[2].params["set"], "Other");
}

#[test]
fn a_rename_follows_into_a_recordings_pending_calls() {
    let mut s = session();
    s.execute("actions.record", json!({"set": "Other"})).unwrap();
    s.journal.push(("actions.play".into(), json!({"action": "A", "set": "Watermark"})));
    s.execute("actions.renameSet", json!({"set": "Watermark", "name": "Stamps"})).unwrap();
    assert_eq!(s.journal.last().unwrap().1["set"], "Stamps");
}

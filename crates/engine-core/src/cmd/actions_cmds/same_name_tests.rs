//! #26172: action names may repeat, in two sets and within one, as the reference application allows. Recording
//! takes a name another action has; a name reference means the first action of the name (in its `set` when the call
//! names one); playback, function keys and recorded calls tell the same-named actions apart.

use super::*;
use crate::actions_cmds::ActionsExt;
use serde_json::json;

/// A session with an open document and the sets `C` and `D`.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    for set in ["C", "D"] {
        s.execute("actions.newSet", json!({"name": set})).unwrap();
    }
    s
}

/// Records an action `name` into `set` that adds a layer named `layer`.
fn record(s: &mut Session, name: &str, set: &str, layer: &str) -> usize {
    let r = s.execute("actions.record", json!({"name": name, "set": set})).unwrap();
    s.execute("layer.new.layer", json!({"name": layer})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    usize::try_from(r["index"].as_u64().unwrap()).unwrap()
}

fn top_layer(s: &Session) -> String {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().name.clone()
}

/// The issue's steps: `Twin` in C, then `Twin` in D records a second action, and a third `Twin` in C too.
#[test]
fn record_takes_a_name_another_set_or_the_same_set_has() {
    let mut s = session();
    let c = record(&mut s, "Twin", "C", "from C");
    let d = record(&mut s, "Twin", "D", "from D");
    let again = record(&mut s, "Twin", "C", "from C again");
    let rows: Vec<(&str, Option<&str>, usize)> = s.actions().list.actions().iter().map(|a| (a.name.as_str(), a.set.as_deref(), a.steps.len())).collect();
    assert_eq!(rows, [("Twin", Some("C"), 1), ("Twin", Some("D"), 1), ("Twin", Some("C"), 1)], "each recording went into its own action");
    assert_eq!((c, d, again), (0, 1, 2));
    // The New Action dialog sends the same command, so the panel path takes the name too.
    assert!(s.execute("actions.rename", json!({"action": 1, "name": "Twin"})).is_ok());
}

/// A name alone reaches the first action of the name; `set` reaches that set's; an index reaches its row. The same
/// holds for the commands that edit an action.
#[test]
fn a_set_qualifies_the_name_in_every_action_command() {
    let mut s = session();
    record(&mut s, "Twin", "C", "from C");
    record(&mut s, "Twin", "D", "from D");
    s.execute("actions.play", json!({"action": "Twin"})).unwrap();
    assert_eq!(top_layer(&s), "from C", "by name alone: the first Twin");
    s.execute("actions.play", json!({"action": "Twin", "set": "D"})).unwrap();
    assert_eq!(top_layer(&s), "from D");
    s.execute("actions.play", json!({"action": 1})).unwrap();
    assert_eq!(top_layer(&s), "from D");

    assert_eq!(s.execute("actions.get", json!({"action": "Twin", "set": "D"})).unwrap()["set"], "D");
    s.execute("actions.setColor", json!({"action": "Twin", "set": "D", "color": "red"})).unwrap();
    s.execute("actions.toggle", json!({"action": "Twin", "set": "D", "step": 0, "enabled": false})).unwrap();
    s.execute("actions.rename", json!({"action": "Twin", "set": "D", "name": "Renamed"})).unwrap();
    let list = s.actions().list.actions();
    assert_eq!((list[0].name.as_str(), list[0].color, list[0].disabled.len()), ("Twin", ActionColor::None, 0), "C's Twin is untouched");
    assert_eq!((list[1].name.as_str(), list[1].color, list[1].disabled.len()), ("Renamed", ActionColor::Red, 1));
    assert!(s.execute("actions.get", json!({"action": "Twin", "set": "Nowhere"})).is_err(), "a set without the name is refused, not passed over");
    s.execute("actions.delete", json!({"action": "Renamed", "set": "D"})).unwrap();
    assert_eq!(s.actions().list.actions().len(), 1);
}

/// One set's `Foo` calling another set's `Foo` is no loop; a call back to the first is.
#[test]
fn a_call_to_another_sets_action_of_the_same_name_plays() {
    let mut s = session();
    s.actions_mut()
        .list
        .push(Action { set: Some("C".into()), ..Action::new("Foo", vec![ActionStep::new("actions.play", json!({"action": "Foo", "set": "D"}))]) })
        .unwrap();
    s.actions_mut()
        .list
        .push(Action { set: Some("D".into()), ..Action::new("Foo", vec![ActionStep::new("layer.new.layer", json!({"name": "D ran"}))]) })
        .unwrap();
    let r = s.execute("actions.play", json!({"action": "Foo", "set": "C"})).unwrap();
    assert!(r.get("failed").is_none_or(Value::is_null), "{r}");
    assert_eq!(top_layer(&s), "D ran");

    s.actions_mut()
        .list
        .push(Action { set: Some("D".into()), ..Action::new("Bar", vec![ActionStep::new("actions.play", json!({"action": "Bar", "set": "D"}))]) })
        .unwrap();
    let r = s.execute("actions.play", json!({"action": "Bar"})).unwrap();
    assert!(r["failed"]["error"].as_str().is_some_and(|e| e.contains("recursive")), "a call to itself is still a loop: {r}");
}

/// Recording a call to an action records its set, so the step keeps reaching that set's action.
#[test]
fn a_recorded_call_names_the_set_of_the_action_it_played() {
    let mut s = session();
    record(&mut s, "Twin", "C", "from C");
    record(&mut s, "Twin", "D", "from D");
    s.execute("actions.record", json!({"name": "Caller"})).unwrap();
    s.execute("actions.play", json!({"action": "Twin", "set": "D"})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    let caller = s.actions().list.actions().iter().find(|a| a.name == "Caller").unwrap();
    assert_eq!(caller.steps, [ActionStep::new("actions.play", json!({"action": "Twin", "set": "D"}))]);
}

/// Each of two same-named actions keeps its own function key through Rename, Move, Duplicate Set and Delete.
#[test]
fn same_named_actions_keep_their_own_function_keys() {
    let mut s = session();
    record(&mut s, "Twin", "C", "from C");
    record(&mut s, "Twin", "D", "from D");
    let id = |s: &Session, row: usize| play_shortcut_id(s.actions().list.actions(), row).unwrap();
    let key_of = |s: &Session, row: usize| s.prefs().shortcuts.get(&id(s, row)).cloned();
    let (first, second) = (id(&s, 0), id(&s, 1));
    assert_ne!(first, second);
    assert_eq!(first, format!("{PLAY_SHORTCUT_PREFIX}Twin"), "the first of a name keeps the id it always had");
    s.edit_prefs(|p| {
        p.shortcuts.insert(first.clone(), "F2".into());
        p.shortcuts.insert(second.clone(), "F3".into());
    });

    s.execute("actions.move", json!({"action": 1, "to": 0})).unwrap();
    assert_eq!((key_of(&s, 0).as_deref(), key_of(&s, 1).as_deref()), (Some("F3"), Some("F2")), "the keys move with their actions");
    assert_eq!(s.actions().list.actions()[0].set.as_deref(), Some("D"));

    s.execute("actions.duplicate", json!({"set": "D"})).unwrap();
    let rows: Vec<(&str, Option<&str>)> = s.actions().list.actions().iter().map(|a| (a.name.as_str(), a.set.as_deref())).collect();
    assert_eq!(rows, [("Twin", Some("D")), ("Twin copy", Some("D copy")), ("Twin", Some("C"))]);
    assert_eq!((key_of(&s, 0).as_deref(), key_of(&s, 1), key_of(&s, 2).as_deref()), (Some("F3"), None, Some("F2")), "the copy has no key");

    s.execute("actions.delete", json!({"action": 0})).unwrap();
    assert_eq!((key_of(&s, 0), key_of(&s, 1).as_deref()), (None, Some("F2")), "the deleted action's key goes; C's Twin keeps F2");
    assert!(!s.prefs().shortcuts.values().any(|key| key == "F3"));

    s.execute("actions.rename", json!({"action": 1, "name": "Single"})).unwrap();
    assert_eq!(s.prefs().shortcuts.get(&format!("{PLAY_SHORTCUT_PREFIX}Single")).map(String::as_str), Some("F2"));
    assert_eq!(key_of(&s, 0), None, "the remaining Twin did not take the renamed one's key");
}

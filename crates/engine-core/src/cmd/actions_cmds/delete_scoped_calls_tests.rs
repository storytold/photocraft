//! #24830: `actions.delete` marks only the calls that reached the deleted action. A Conditional
//! branch qualified with `thenSet`/`elseSet` (or the older shared `set`) and a Play step qualified
//! with `set` name another set's action, so deleting a namesake elsewhere leaves them unmarked,
//! as it already did for Batch and Create Droplet.

use super::*;
use crate::actions_cmds::ActionsExt;
use serde_json::json;

fn in_set(name: &str, set: &str, steps: Vec<ActionStep>) -> Action {
    Action { set: Some(set.into()), ..Action::new(name, steps) }
}

fn layer(name: &str) -> Vec<ActionStep> {
    vec![ActionStep::new("layer.new.layer", json!({"name": name}))]
}

/// Red holds the only `Child`; `Caller` calls a `Child` qualified to Blue, to Red, and by name alone.
fn caller_steps() -> Vec<ActionStep> {
    vec![
        ActionStep::new("actions.conditional", json!({"if": "always", "then": "Child", "thenSet": "Blue"})),
        ActionStep::new("actions.conditional", json!({"if": "never", "then": "Other", "else": "Child", "elseSet": "Blue"})),
        ActionStep::new("actions.conditional", json!({"if": "always", "then": "Child", "set": "Blue"})),
        ActionStep::new("actions.play", json!({"action": "Child", "set": "Blue"})),
        ActionStep::new("actions.conditional", json!({"if": "always", "then": "Child", "thenSet": "Red"})),
        ActionStep::new("actions.play", json!({"action": "Child", "set": "Red"})),
        ActionStep::new("actions.conditional", json!({"if": "always", "then": "Child"})),
        ActionStep::new("actions.play", json!({"action": "Child"})),
    ]
}

fn delete_reds_child() -> Session {
    let mut s = crate::session();
    let list = &mut s.actions_mut().list;
    list.push(in_set("Child", "Red", layer("red"))).unwrap();
    list.push(in_set("Caller", "Red", caller_steps())).unwrap();
    s.execute("actions.delete", json!({"action": "Child"})).unwrap();
    s
}

fn caller(s: &Session) -> Vec<ActionStep> {
    s.actions().list.actions().iter().find(|a| a.name == "Caller").unwrap().steps.clone()
}

#[test]
fn calls_qualified_to_another_set_are_not_marked() {
    let s = delete_reds_child();
    let steps = caller(&s);
    let original = caller_steps();
    for i in 0..4 {
        assert_eq!(steps[i].params, original[i].params, "step {i} names Blue's Child, not the deleted one");
    }
}

#[test]
fn calls_to_the_deleted_set_or_by_name_alone_are_still_marked() {
    let s = delete_reds_child();
    let steps = caller(&s);
    assert_eq!(steps[4].params["thenDeleted"], true);
    assert_eq!(steps[5].params["actionDeleted"], true);
    assert_eq!(steps[6].params["thenDeleted"], true);
    assert_eq!(steps[7].params["actionDeleted"], true);
}

#[test]
fn a_qualified_call_plays_the_other_sets_action_once_it_is_loaded() {
    let mut s = delete_reds_child();
    s.actions_mut().list.push(in_set("Child", "Blue", layer("blue"))).unwrap();
    s.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
    // Step 2's shared `set` is the older stored form, which the command no longer takes directly.
    for i in [0, 1, 3] {
        let step = caller(&s)[i].clone();
        let out = s.execute(&step.command, step.params).unwrap();
        assert!(out.get("failed").is_none(), "step {i}: {out}");
        assert_eq!(s.active().unwrap().doc.layers.last().unwrap().name, "blue", "step {i} played Blue's Child");
    }
    let err = s.execute("actions.conditional", caller(&s)[6].params.clone()).unwrap_err().to_string();
    assert!(err.contains("was deleted"), "an unqualified call stays refused: {err}");
}

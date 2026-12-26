//! #29826: Select > Modify > Feather adds one History step named "Feather", as in the reference, also when it changes
//! nothing. "Feather Selection" is its dialog's title only. Border, Smooth, Expand and Contract keep their names.

use serde_json::{Value, json};

use crate::Session;

/// A 60 × 40 RGB document with a rectangle selected.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 60, "height": 40})).unwrap();
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 30, "height": 20})).unwrap();
    s
}

/// `command` with `params` adds exactly one step, and returns its name.
fn one_step(s: &mut Session, command: &str, params: Value) -> String {
    let past = s.active().unwrap().history.past_len();
    s.execute(command, params.clone()).unwrap_or_else(|e| panic!("{command} {params}: {e}"));
    let history = &s.active().unwrap().history;
    assert_eq!(history.past_len(), past + 1, "{command} {params}: one step");
    history.entries().last().map(|e| e.to_string()).unwrap_or_default()
}

#[test]
fn feather_is_named_feather() {
    let mut s = session();
    assert_eq!(one_step(&mut s, "select.modify.feather", json!({"radius": 3})), "Feather");
}

#[test]
fn feather_is_named_feather_also_when_it_changes_nothing() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 60, "height": 40})).unwrap();
    s.execute("select.all", json!({})).unwrap();
    assert_eq!(one_step(&mut s, "select.modify.feather", json!({"radius": 3, "applyAtCanvasBounds": false})), "Feather");
}

#[test]
fn the_other_modify_commands_keep_their_names() {
    for (command, label) in [
        ("select.modify.border", "Border Selection"),
        ("select.modify.smooth", "Smooth Selection"),
        ("select.modify.expand", "Expand Selection"),
        ("select.modify.contract", "Contract Selection"),
    ] {
        let mut s = session();
        assert_eq!(one_step(&mut s, command, json!({"radius": 2})), label, "{command}");
    }
}

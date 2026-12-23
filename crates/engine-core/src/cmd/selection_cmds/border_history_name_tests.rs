//! #26943: Select › Modify › Border… names its one History step "Border", as the reference application does; "Border
//! Selection" is only the dialog's title. Smooth, Expand, Contract and Feather keep their names.

use serde_json::json;

use crate::Session;

/// 64 x 48 px with a 30 x 20 selection at (10,10).
fn doc() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 30, "height": 20})).unwrap();
    s
}

/// Runs `cmd` and returns how many History steps it added and the newest step's name.
fn run(s: &mut Session, cmd: &str, params: serde_json::Value) -> (usize, Option<String>) {
    let before = s.active().unwrap().history.past_len();
    s.execute(cmd, params).unwrap_or_else(|e| panic!("{cmd}: {e}"));
    let history = &s.active().unwrap().history;
    (history.past_len() - before, history.undo_label().map(String::from))
}

#[test]
fn border_is_one_step_named_border() {
    let mut s = doc();
    assert_eq!(run(&mut s, "select.modify.border", json!({"radius": 4})), (1, Some("Border".to_owned())));
}

#[test]
fn the_other_modify_steps_keep_their_names() {
    for (cmd, params, name) in [
        ("select.modify.smooth", json!({"radius": 2}), "Smooth Selection"),
        ("select.modify.expand", json!({"radius": 2}), "Expand Selection"),
        ("select.modify.contract", json!({"radius": 2}), "Contract Selection"),
        ("select.modify.feather", json!({"radius": 2}), "Feather Selection"),
    ] {
        let mut s = doc();
        assert_eq!(run(&mut s, cmd, params), (1, Some(name.to_owned())), "{cmd}");
    }
}

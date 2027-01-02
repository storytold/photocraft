//! #26037: a row dragged in the Preset Manager, or moved with the list's move shortcut, runs `edit.presets.presetManager`
//! with `action: "move"`, its `to` counted among the presets left once the dragged one is taken out. Measured: in Tools a
//! preset dragged down lands below the one it was dropped under, in Contours a user contour dragged from the first to
//! the fourth place lands there, and neither adds a history state to an open document.

use serde_json::{Value, json};

use crate::Session;

const CMD: &str = "edit.presets.presetManager";

fn names(v: &Value, kind: &str) -> Vec<String> {
    serde_json::from_value(v[kind].clone()).unwrap()
}

fn manager(s: &mut Session, kind: &str) -> Vec<String> {
    names(&s.execute(CMD, json!({"kind": kind})).unwrap(), kind)
}

/// The tool presets as the Tool Presets panel lists them.
fn panel_presets(s: &mut Session) -> Vec<String> {
    let v = s.execute("tool.presets.list", json!({})).unwrap();
    v["presets"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap().to_string()).collect()
}

/// The user contours as the Layer Style contour pickers list them.
fn picker_contours(s: &mut Session) -> Vec<String> {
    let v = s.execute("layer.layerStyle.contours.list", json!({})).unwrap();
    v["contours"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap().to_string()).collect()
}

/// A session with an open document and the user contours `user`.
fn session(user: &[&str]) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
    for name in user {
        s.execute("layer.layerStyle.contours.new", json!({"contour": "Gaussian", "name": name})).unwrap();
    }
    s
}

fn history(s: &Session) -> Vec<String> {
    s.active().unwrap().history.entries()
}

#[test]
fn a_tool_preset_dragged_down_lands_below_the_drop_row_and_adds_no_history_state() {
    let mut s = session(&[]);
    let before = panel_presets(&mut s);
    assert!(before.len() >= 3, "{before:?}");
    let steps = history(&s);
    // The first preset dropped below the third: two presets stay above it once it is taken out.
    let out = s.execute(CMD, json!({"action": "move", "kind": "tools", "index": 0, "to": 2})).unwrap();
    let after = panel_presets(&mut s);
    assert_eq!(after[2], before[0], "the dragged preset is in the third place");
    assert_eq!(after[..2], before[1..3], "the two it passed move up a place");
    assert_eq!(after[3..], before[3..], "the presets below the drop stay");
    assert_eq!(names(&out, "tools"), after, "the answer lists the new order for the dialog");
    assert_eq!(manager(&mut s, "tools"), after, "the manager lists the panel's order");
    assert_eq!(history(&s), steps, "a reorder adds no history state");
}

#[test]
fn a_user_contour_dragged_from_the_first_to_the_fourth_place_lands_there_and_adds_no_history_state() {
    let mut s = session(&["One", "Two", "Three", "Four", "Five"]);
    let standard = manager(&mut s, "contours").len() - picker_contours(&mut s).len();
    let steps = history(&s);
    s.execute(CMD, json!({"action": "move", "kind": "contours", "index": standard, "to": standard + 3})).unwrap();
    assert_eq!(picker_contours(&mut s), ["Two", "Three", "Four", "One", "Five"], "the contour pickers show the new order");
    // Dragged back up, past the others, to the first user place.
    s.execute(CMD, json!({"action": "move", "kind": "contours", "index": standard + 3, "to": standard})).unwrap();
    assert_eq!(picker_contours(&mut s), ["One", "Two", "Three", "Four", "Five"]);
    assert_eq!(history(&s), steps, "a reorder adds no history state");
}

#[test]
fn a_drop_past_the_last_row_puts_the_preset_last() {
    let mut s = session(&[]);
    let before = panel_presets(&mut s);
    s.execute(CMD, json!({"action": "move", "kind": "tools", "index": 1, "to": before.len() + 5})).unwrap();
    let after = panel_presets(&mut s);
    assert_eq!(after.last(), Some(&before[1]), "{after:?}");
    assert_eq!(after.len(), before.len(), "a move keeps every preset");
}

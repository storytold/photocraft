use craft::automation::actions::{Action, ActionStep};
use serde_json::json;

use crate::Session;
use crate::actions_cmds::ActionsExt;

fn with_middle_layer_selected() -> Session {
    let mut session = crate::session();
    session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    for name in ["A", "B", "C", "D", "E"] {
        session.execute("layer.new.layer", json!({"name": name})).unwrap();
    }
    let middle = session.active().unwrap().doc.layers[3].id;
    session.execute("layer.select", json!({"layer": middle.0})).unwrap();
    session
}

fn layer_order(session: &Session) -> Vec<&str> {
    session.active().unwrap().doc.layers.iter().map(|layer| layer.name.as_str()).collect()
}

#[test]
fn each_arrange_command_moves_the_layer_and_records_its_own_name() {
    let cases = [
        ("layer.arrange.bringForward", "Bring Forward", ["Background", "A", "B", "D", "C", "E"]),
        ("layer.arrange.sendBackward", "Send Backward", ["Background", "A", "C", "B", "D", "E"]),
        ("layer.arrange.bringToFront", "Bring To Front", ["Background", "A", "B", "D", "E", "C"]),
        ("layer.arrange.sendToBack", "Send To Back", ["Background", "C", "A", "B", "D", "E"]),
    ];
    let mut labels = Vec::new();
    for (command, _, order) in cases {
        let mut session = with_middle_layer_selected();
        let steps = session.active().unwrap().history.past_len();

        session.execute(command, json!({})).unwrap();

        assert_eq!(layer_order(&session), order, "{command}");
        let history = &session.active().unwrap().history;
        assert_eq!(history.past_len(), steps + 1, "{command}");
        labels.push(history.undo_label().unwrap().to_string());
    }
    assert_eq!(labels, cases.map(|(_, label, _)| label));
}

#[test]
fn action_playback_names_the_moves_and_adds_no_history_at_the_boundaries() {
    let mut session = with_middle_layer_selected();
    session.execute("actions.setHistory", json!({"singleState": false})).unwrap();
    let steps = ["layer.arrange.bringToFront", "layer.arrange.bringForward", "layer.arrange.sendToBack", "layer.arrange.sendBackward"];
    let action = Action::new("Arrange test", steps.iter().map(|command| ActionStep::new(*command, json!({}))).collect());
    session.actions_mut().list.push(action).unwrap();
    let before = session.active().unwrap().history.entries().len();

    let result = session.execute("actions.play", json!({"action": 0})).unwrap();

    assert_eq!(result["ran"], steps.len(), "{result}");
    assert!(result.get("failed").is_none(), "{result}");
    assert_eq!(layer_order(&session), ["Background", "C", "A", "B", "D", "E"]);
    assert_eq!(session.active().unwrap().history.entries()[before..], ["Bring To Front", "Send To Back"]);
}

#[test]
fn action_playback_names_the_reversal_of_the_selection() {
    let mut session = with_middle_layer_selected();
    session.execute("actions.setHistory", json!({"singleState": false})).unwrap();
    session.execute("layer.select", json!({"layer": "E", "mode": "add"})).unwrap();
    let action = Action::new("Arrange test", vec![ActionStep::new("layer.arrange.reverse", json!({}))]);
    session.actions_mut().list.push(action).unwrap();
    let before = session.active().unwrap().history.entries().len();

    session.execute("actions.play", json!({"action": 0})).unwrap();

    assert_eq!(layer_order(&session), ["Background", "A", "B", "E", "D", "C"]);
    assert_eq!(session.active().unwrap().history.entries()[before..], ["Reverse Layers"]);
}

/// The rows above the Background, bottom to top, with a group's layers in brackets after it.
fn rows(session: &Session) -> String {
    fn list(layers: &[photocraft_doc::Layer]) -> String {
        let row = |l: &photocraft_doc::Layer| l.children().map_or_else(|| l.name.clone(), |c| format!("{}({})", l.name, list(c)));
        layers.iter().map(row).collect::<Vec<_>>().join(" ")
    }
    list(&session.active().unwrap().doc.layers[1..])
}

/// Bring to Front and Send to Back take a layer to the end of its group, then one group further
/// out with each use up to the end of the document; a group goes there at once (#27025). Playback
/// runs and skips the same presses.
#[test]
fn front_and_back_leave_the_groups_from_their_ends() {
    let start = "A O(E I(C X D) F) B";
    let (front, back) = ("layer.arrange.bringToFront", "layer.arrange.sendToBack");
    let cases: [(&str, &str, &[&str]); 4] = [
        (front, "X", &["A O(E I(C D X) F) B", "A O(E I(C D) F X) B", "A O(E I(C D) F) B X"]),
        (back, "X", &["A O(E I(X C D) F) B", "A O(X E I(C D) F) B", "X A O(E I(C D) F) B"]),
        (front, "I", &["A O(E F) B I(C X D)"]),
        (back, "I", &["I(C X D) A O(E F) B"]),
    ];
    for (command, moved, presses) in cases {
        let mut session = crate::session();
        session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        session.execute("actions.setHistory", json!({"singleState": false})).unwrap();
        let [_, e, c, x, d, f, _] =
            ["A", "E", "C", "X", "D", "F", "B"].map(|name| session.execute("layer.new.layer", json!({"name": name})).unwrap()["layer"].clone());
        let mut group = |name: &str, layers: serde_json::Value| {
            session.execute("layer.select", json!({"layers": layers})).unwrap();
            let id = session.execute("layer.groupLayers", json!({})).unwrap()["layer"].clone();
            session.execute("layer.setProps", json!({"layer": id, "name": name})).unwrap();
            id
        };
        let i = group("I", json!([c, x, d]));
        group("O", json!([e, i, f]));
        session.execute("layer.select", json!({"layer": if moved == "X" { &x } else { &i }})).unwrap();
        assert_eq!(rows(&session), start);
        session.actions_mut().list.push(Action::new("Press", vec![ActionStep::new(command, json!({}))])).unwrap();
        let states = session.active().unwrap().history.past_len();
        // One press more than there are places to go: it changes nothing.
        for want in presses.iter().chain(presses.last()) {
            let played = session.execute("actions.play", json!({"action": 0})).unwrap();
            assert!(played.get("failed").is_none(), "{played}");
            assert_eq!(rows(&session), *want, "{command} on {moved}");
        }
        assert_eq!(session.execute(command, json!({})).unwrap(), json!({"moved": false}));
        assert_eq!(session.active().unwrap().history.past_len(), states + presses.len(), "{command} on {moved}");
        session.execute("edit.undo", json!({})).unwrap();
        let before_last = presses.iter().rev().nth(1).copied().unwrap_or(start);
        assert_eq!(rows(&session), before_last, "one Undo takes the last press back");
    }
}

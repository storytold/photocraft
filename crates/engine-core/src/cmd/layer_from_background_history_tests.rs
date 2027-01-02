//! Layer › New › Layer from Background adds one History state named "Make Layer", as in the
//! reference application, however it runs (#16760): the menu entry, the double-click on the
//! Background row and its lock icon all run `layer.new.layerFromBackground` with no params, and a
//! recorded action step runs it with the params `atn_cmds` translates a Photoshop `set` into.

use serde_json::json;

use crate::Session;
use crate::actions_cmds::{Action, ActionStep, ActionsExt};

const CMD: &str = "layer.new.layerFromBackground";

fn history(s: &Session) -> Vec<String> {
    s.active().unwrap().history.entries()
}

fn has_background(s: &Session) -> bool {
    s.active().unwrap().doc.background().is_some()
}

fn document_with_background() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 4, "background": "white"})).unwrap();
    assert!(has_background(&s), "the fixture starts with a Background");
    s
}

#[test]
fn every_way_in_adds_one_make_layer_state_that_undo_and_redo_step_over() {
    // `{}`: the menu entry, the double-click and the lock icon; the other is what a recorded `set`
    // on the Background plays as (`atn_cmds::steps_make::background_from`).
    for p in [json!({}), json!({"ifPresent": true, "select": false})] {
        let mut s = document_with_background();
        let before = history(&s);
        s.execute(CMD, p.clone()).unwrap();
        let after = history(&s);
        assert_eq!(after.len(), before.len() + 1, "{p}: one state: {after:?}");
        assert_eq!(after.last().map(String::as_str), Some("Make Layer"), "{p}: {after:?}");
        assert!(!has_background(&s), "{p}: the Background became a layer");

        s.execute("edit.undo", json!({})).unwrap();
        assert!(has_background(&s), "{p}: one undo brings the Background back");
        s.execute("edit.redo", json!({})).unwrap();
        assert!(!has_background(&s), "{p}: redo converts it again");
        assert_eq!(history(&s), after, "{p}: redo keeps the state's name");
    }
}

#[test]
fn a_played_action_step_keeps_the_name_when_each_step_is_its_own_state() {
    let mut s = document_with_background();
    s.execute("actions.setHistory", json!({"singleState": false})).unwrap();
    s.actions_mut().list.push(Action::new("Unlock", vec![ActionStep::new(CMD, json!({}))])).unwrap();
    let r = s.execute("actions.play", json!({"action": "Unlock"})).unwrap();
    assert!(r.get("failed").is_none(), "the step plays: {r}");
    assert!(!has_background(&s), "the step converted the Background");
    assert_eq!(history(&s).last().map(String::as_str), Some("Make Layer"), "{:?}", history(&s));
}

/// The names of the document's variables, and the variables the values of its first data set name.
fn variables(s: &Session) -> (Vec<String>, Vec<String>) {
    let vars = &s.active().unwrap().doc.variables;
    (vars.defs.iter().map(|d| d.name.clone()).collect(), vars.data_sets[0].values.iter().map(|v| v.variable.clone()).collect())
}

/// Convert Background O to a layer, then a normal layer A to the Background: the new Background takes O's id, and
/// the saved ⌥-click solo state that named A follows it (#12621). The Background takes no variable: A's variable
/// goes, with its data set value, in the same step, so Undo brings it back (#26715). B's variable stays, and Define
/// with the variables listed then succeeds.
#[test]
fn background_from_layer_retargets_variables_and_the_saved_solo_state() {
    let mut s = document_with_background();
    s.execute(CMD, json!({})).unwrap();
    let a = s.execute("layer.new.layer", json!({"name": "A"})).unwrap()["layer"].as_u64().unwrap();
    let b = s.execute("layer.new.layer", json!({"name": "B"})).unwrap()["layer"].as_u64().unwrap();
    let defs = [json!({"name": "Shown", "layer": a, "type": "visibility"}), json!({"name": "Other", "layer": b, "type": "visibility"})];
    s.execute("image.variables.define", json!({"defs": defs})).unwrap();
    let values = [json!({"variable": "Shown", "kind": "visibility", "value": false}), json!({"variable": "Other", "kind": "visibility", "value": true})];
    s.execute("image.variables.dataSets", json!({"dataSets": [{"name": "Set 1", "values": values}]})).unwrap();
    let before = variables(&s);
    s.execute("layer.showOnly", json!({"layer": a})).unwrap();
    s.execute("layer.new.backgroundFromLayer", json!({"layer": a})).unwrap();
    let background = s.active().unwrap().doc.background().map(|l| l.id).expect("A became the Background");
    assert_ne!(background.0, a, "the Background took the earlier Background's id");
    let after = (vec!["Other".to_string()], vec!["Other".to_string()]);
    assert_eq!(variables(&s), after, "A's variable and its value go, B's stay");
    let solo = s.active().unwrap().show_only.clone().expect("the solo state is kept");
    assert_eq!(solo.0, background, "the saved solo layer follows the conversion");
    assert!(solo.1.iter().all(|(id, _)| id.0 != a), "no saved row names the removed id");

    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(variables(&s), before, "undo brings the variable and its value back");
    assert!(s.active().unwrap().doc.variables.defs.iter().any(|d| d.name == "Shown" && d.layer.0 == a), "on layer A");
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!(variables(&s), after, "redo drops them again");

    let listed = s.execute("variables.list", json!({})).unwrap()["defs"].clone();
    s.execute("image.variables.define", json!({"defs": listed})).expect("Define with the listed variables succeeds");
}

fn layer_visible(s: &Session, id: u64) -> bool {
    s.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).expect("the layer exists").visible
}

/// The saved ⌥-click solo state is view state outside history, so undo and redo bring back the layer id it named
/// with the conversion that renamed it: undo, then ⌥-click again, still restores the visibilities from before.
#[test]
fn undo_and_redo_of_layer_from_background_keep_the_saved_solo_state_on_the_layer_it_names() {
    let mut s = document_with_background();
    let background = s.active().unwrap().doc.background().map(|l| l.id).unwrap();
    // A visible layer keeps the Background from being alone already; the hidden one tells a restored snapshot from
    // "every layer shown".
    s.execute("layer.new.layer", json!({"name": "Shown"})).unwrap();
    let hidden = s.execute("layer.new.layer", json!({"name": "Hidden"})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.setProps", json!({"layer": hidden, "visible": false})).unwrap();
    s.execute("layer.showOnly", json!({"layer": background.0})).unwrap();
    s.execute(CMD, json!({})).unwrap();
    let converted = s.active().unwrap().show_only.clone().expect("the solo state is kept").0;
    assert_ne!(converted, background, "the solo state follows the converted layer");

    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(s.active().unwrap().show_only.as_ref().map(|(id, _)| *id), Some(background), "undo: the Background is the solo layer again");
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!(s.active().unwrap().show_only.as_ref().map(|(id, _)| *id), Some(converted), "redo: the converted layer is");

    s.execute("edit.undo", json!({})).unwrap();
    s.execute("layer.showOnly", json!({"layer": background.0})).unwrap();
    assert!(!layer_visible(&s, hidden), "⌥-click again restores the layer that was hidden before the solo");
}

/// The same for Background from Layer, whose new Background takes the earlier Background's id.
#[test]
fn undo_and_redo_of_background_from_layer_keep_the_saved_solo_state_on_the_layer_it_names() {
    let mut s = document_with_background();
    s.execute(CMD, json!({})).unwrap();
    let a = s.execute("layer.new.layer", json!({"name": "A"})).unwrap()["layer"].as_u64().unwrap();
    let hidden = s.execute("layer.new.layer", json!({"name": "Hidden"})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.setProps", json!({"layer": hidden, "visible": false})).unwrap();
    s.execute("layer.showOnly", json!({"layer": a})).unwrap();
    s.execute("layer.new.backgroundFromLayer", json!({"layer": a})).unwrap();
    let background = s.active().unwrap().doc.background().map(|l| l.id).expect("A became the Background");
    assert_ne!(background.0, a, "the Background took the earlier Background's id");
    assert_eq!(s.active().unwrap().show_only.as_ref().map(|(id, _)| *id), Some(background));

    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(s.active().unwrap().show_only.as_ref().map(|(id, _)| id.0), Some(a), "undo: layer A is the solo layer again");
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!(s.active().unwrap().show_only.as_ref().map(|(id, _)| *id), Some(background), "redo: the new Background is");

    s.execute("edit.undo", json!({})).unwrap();
    s.execute("layer.showOnly", json!({"layer": a})).unwrap();
    assert!(!layer_visible(&s, hidden), "⌥-click again restores the layer that was hidden before the solo");
}

/// A document with Background O, layers X and Y shown and a hidden layer H, with visibility changes not undoable
/// (so a solo is no history step). Returns the session and the ids of X, Y and H.
fn solo_document_without_visibility_history() -> (Session, u64, u64, u64) {
    let mut s = document_with_background();
    s.execute("history.options", json!({"makeLayerVisibilityChangesUndoable": false})).unwrap();
    let x = s.execute("layer.new.layer", json!({"name": "X"})).unwrap()["layer"].as_u64().unwrap();
    let y = s.execute("layer.new.layer", json!({"name": "Y"})).unwrap()["layer"].as_u64().unwrap();
    let hidden = s.execute("layer.new.layer", json!({"name": "Hidden"})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.setProps", json!({"layer": hidden, "visible": false})).unwrap();
    (s, x, y, hidden)
}

fn solo_layer(s: &Session) -> Option<u64> {
    s.active().unwrap().show_only.as_ref().map(|(id, _)| id.0)
}

/// A solo made after the conversion is not undone with it: undo keeps the current solo layer and its saved
/// visibilities, with the ids they hold made valid for the document the undo brings back.
#[test]
fn undo_of_layer_from_background_keeps_a_later_solo_change() {
    let (mut s, x, y, hidden) = solo_document_without_visibility_history();
    s.execute("layer.showOnly", json!({"layer": x})).unwrap();
    s.execute(CMD, json!({})).unwrap();
    s.execute("layer.showOnly", json!({"layer": y})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(solo_layer(&s), Some(y), "Y is still the solo layer after the undo");
    s.execute("layer.showOnly", json!({"layer": y})).unwrap();
    assert!(!layer_visible(&s, hidden), "⌥-click on Y restores the layer that was hidden before the solo");
}

/// The same for redo: a solo made after the undo is kept.
#[test]
fn redo_of_layer_from_background_keeps_a_later_solo_change() {
    let (mut s, x, y, hidden) = solo_document_without_visibility_history();
    s.execute("layer.showOnly", json!({"layer": x})).unwrap();
    s.execute(CMD, json!({})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    s.execute("layer.showOnly", json!({"layer": y})).unwrap();
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!(solo_layer(&s), Some(y), "Y is still the solo layer after the redo");
    s.execute("layer.showOnly", json!({"layer": y})).unwrap();
    assert!(!layer_visible(&s, hidden), "⌥-click on Y restores the layer that was hidden before the solo");
}

/// No solo while converting, one made after: undo still renames the solo layer back to the Background's id, so
/// ⌥-click on the Background restores the visibilities from before.
#[test]
fn undo_of_layer_from_background_renames_a_solo_made_after_it() {
    let (mut s, _x, _y, hidden) = solo_document_without_visibility_history();
    let background = s.active().unwrap().doc.background().map(|l| l.id.0).unwrap();
    let converted = s.execute(CMD, json!({})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.showOnly", json!({"layer": converted})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(solo_layer(&s), Some(background), "the Background is the solo layer after the undo");
    s.execute("layer.showOnly", json!({"layer": background})).unwrap();
    assert!(!layer_visible(&s, hidden), "⌥-click on the Background restores the layer that was hidden before the solo");
}

/// A hidden Background converted without showing it, then soloed: undo keeps the layer shown, as visibility changes
/// are not undoable, so ⌥-click on it still restores the visibilities from before.
#[test]
fn undo_of_layer_from_background_keeps_a_later_visibility_of_the_converted_layer() {
    let (mut s, x, _y, hidden) = solo_document_without_visibility_history();
    let background = s.active().unwrap().doc.background().map(|l| l.id.0).unwrap();
    s.execute("layer.showOnly", json!({"layer": x})).unwrap();
    let converted = s.execute(CMD, json!({"show": false, "select": false})).unwrap()["layer"].as_u64().unwrap();
    assert!(!layer_visible(&s, converted), "the converted layer keeps the Background's hidden state");
    s.execute("layer.showOnly", json!({"layer": converted})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    assert!(layer_visible(&s, background), "the Background keeps the visibility its layer had");
    s.execute("layer.showOnly", json!({"layer": background})).unwrap();
    assert!(!layer_visible(&s, hidden), "⌥-click on the Background restores the visibilities from before");
}

/// With History States at 1 the state before the step is held out of the list, so the visibility the step started from
/// has to come from there: a hidden Background converted and shown, undone and redone, is shown again (#31119).
#[test]
fn redo_of_layer_from_background_at_limit_one_shows_the_layer_it_showed() {
    for hidden_background in [true, false] {
        let mut s = document_with_background();
        s.execute("history.options", json!({"makeLayerVisibilityChangesUndoable": false})).unwrap();
        let background = s.active().unwrap().doc.background().map(|l| l.id.0).unwrap();
        s.execute("layer.setProps", json!({"layer": background, "visible": !hidden_background})).unwrap();
        s.active_mut().unwrap().history.max_states = 1;
        let converted = s.execute(CMD, json!({"show": true})).unwrap()["layer"].as_u64().unwrap();
        assert!(layer_visible(&s, converted), "hidden {hidden_background}: the step shows the converted layer");
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(layer_visible(&s, background), !hidden_background, "hidden {hidden_background}: undo brings the Background back as it was");
        s.execute("edit.redo", json!({})).unwrap();
        assert!(layer_visible(&s, converted), "hidden {hidden_background}: redo shows the converted layer again");
    }
}

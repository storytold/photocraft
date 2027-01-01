use photocraft_doc::LayerId;
use serde_json::{Value, json};

use crate::jobs::Started;
use crate::{EngineError, Session};

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    s
}

fn new_layer(s: &mut Session, name: &str) -> u64 {
    s.execute("layer.new.layer", json!({"name": name})).unwrap()["layer"].as_u64().unwrap()
}

fn last(s: &Session) -> &(String, Value) {
    s.journal.last().unwrap()
}

fn background(s: &Session) -> u64 {
    s.active().unwrap().doc.layers[0].id.0
}

fn rename_test_names<const N: usize>(s: &Session, ids: [u64; N]) -> [String; N] {
    let doc = &s.active().unwrap().doc;
    ids.map(|id| doc.layer(LayerId(id)).unwrap().name.clone())
}

#[test]
fn recorded_batch_rename_follows_the_other_documents_selection_in_panel_order() {
    let mut s = session();
    let bottom = new_layer(&mut s, "Source bottom");
    let top = new_layer(&mut s, "Source top");
    s.execute("layer.select", json!({"layer": bottom, "mode": "add"})).unwrap();
    s.execute("actions.record", json!({"name": "Number selection"})).unwrap();
    s.execute("layer.renameLayer", json!({"layers": [top, bottom], "name": "Frame", "number": true})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    let action = s.execute("actions.get", json!({"action": "Number selection"})).unwrap();
    assert_eq!(action["steps"][0][1]["layers"], "selected");
    assert_eq!(rename_test_names(&s, [top, bottom]), ["Frame 001", "Frame 002"]);

    s.execute("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    let unrelated = new_layer(&mut s, "Unrelated");
    let bottom = new_layer(&mut s, "Destination bottom");
    let top = new_layer(&mut s, "Destination top");
    s.execute("layer.select", json!({"layer": bottom, "mode": "add"})).unwrap();
    let played = s.execute("actions.play", json!({"action": "Number selection"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert_eq!(rename_test_names(&s, [top, bottom, unrelated]), ["Frame 001", "Frame 002", "Unrelated"]);
}

#[test]
fn recorded_batch_rename_retains_explicit_name_occurrences_and_list_order() {
    let mut s = session();
    let first = new_layer(&mut s, "Copy");
    new_layer(&mut s, "Copy");
    let end = new_layer(&mut s, "End");
    s.execute("actions.record", json!({"name": "Rename named layers"})).unwrap();
    s.execute("layer.renameLayer", json!({"layers": [end, first], "name": "Shot", "number": true})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    let action = s.execute("actions.get", json!({"action": "Rename named layers"})).unwrap();
    assert_eq!(action["steps"][0][1]["layers"], json!(["End", {"name": "Copy", "occurrence": 0}]));

    s.execute("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    let unrelated = new_layer(&mut s, "Unrelated");
    let first = new_layer(&mut s, "Copy");
    let second = new_layer(&mut s, "Copy");
    let end = new_layer(&mut s, "End");
    s.execute("layer.select", json!({"layer": unrelated})).unwrap();
    let played = s.execute("actions.play", json!({"action": "Rename named layers"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert_eq!(rename_test_names(&s, [end, first, second, unrelated]), ["Shot 001", "Shot 002", "Copy", "Unrelated"]);

    s.execute("layer.renameLayer", json!({"layer": end, "name": "End"})).unwrap();
    s.execute("layer.renameLayer", json!({"layer": second, "name": "Other"})).unwrap();
    let before = rename_test_names(&s, [unrelated, first, second, end]);
    let played = s.execute("actions.play", json!({"action": "Rename named layers"})).unwrap();
    assert_eq!(played["failed"]["id"], "layer.renameLayer", "{played}");
    assert_eq!(rename_test_names(&s, [unrelated, first, second, end]), before);
}

#[test]
fn legacy_numeric_batch_rename_fails_in_an_action_and_still_works_as_a_direct_command() {
    use crate::actions_cmds::{Action, ActionStep, ActionsExt};

    let mut s = session();
    let first = new_layer(&mut s, "Unrelated first");
    let second = new_layer(&mut s, "Unrelated second");
    let params = json!({"layers": [first, second], "name": "Old"});
    s.actions_mut().list.push(Action::new("Legacy batch rename", vec![ActionStep::new("layer.renameLayer", params.clone())])).unwrap();
    let played = s.execute("actions.play", json!({"action": "Legacy batch rename"})).unwrap();
    assert!(played["failed"]["error"].as_str().is_some_and(|error| error.contains("re-record")), "{played}");
    assert_eq!(rename_test_names(&s, [first, second]), ["Unrelated first", "Unrelated second"]);
    s.execute("layer.renameLayer", params).unwrap();
    assert_eq!(rename_test_names(&s, [first, second]), ["Old", "Old"]);
}

#[test]
fn the_active_layer_is_implicit() {
    let mut s = session();
    let shade = new_layer(&mut s, "Shade");
    s.execute("layer.setProps", json!({"layer": shade, "opacity": 0.5})).unwrap();
    assert_eq!(last(&s), &("layer.setProps".into(), json!({"opacity": 0.5})), "the active layer's id is dropped");
    assert_eq!(s.active().unwrap().doc.layer(LayerId(shade)).unwrap().opacity, 0.5, "the command still ran on it");
}

#[test]
fn another_layer_is_named() {
    let mut s = session();
    let bg = background(&s);
    new_layer(&mut s, "Shade");
    s.execute("layer.setProps", json!({"layer": bg, "visible": false})).unwrap();
    assert_eq!(last(&s), &("layer.setProps".into(), json!({"layer": "Background", "visible": false})));
}

#[test]
fn a_recorded_default_artboard_name_is_generated_again_on_each_playback() {
    let mut s = session();
    s.execute("actions.record", json!({"name": "Boards"})).unwrap();
    s.execute("layer.new.artboard", json!({"rect": [0, 0, 16, 16]})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();

    let action = s.execute("actions.get", json!({"action": "Boards"})).unwrap();
    assert!(action["steps"][0][1].get("name").is_none(), "the suggested name is not part of the recorded step: {action}");

    s.execute("history.undo", json!({})).unwrap();
    s.execute("actions.play", json!({"action": "Boards"})).unwrap();
    s.execute("actions.play", json!({"action": "Boards"})).unwrap();

    let names: Vec<_> = s.active().unwrap().doc.artboards().into_iter().map(|(_, name, _)| name.to_owned()).collect();
    assert!(names.contains(&"Artboard 1".to_owned()), "first playback keeps the generated name: {names:?}");
    assert!(names.contains(&"Artboard 2".to_owned()), "second playback gets the next name: {names:?}");
}

#[test]
fn a_recorded_explicit_artboard_name_is_kept() {
    let mut s = session();
    s.execute("actions.record", json!({"name": "Named board"})).unwrap();
    s.execute("layer.new.artboard", json!({"name": "Cover", "rect": [0, 0, 16, 16]})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();

    let action = s.execute("actions.get", json!({"action": "Named board"})).unwrap();
    assert_eq!(action["steps"][0][1]["name"], "Cover", "an explicitly entered name remains recorded");
}

#[test]
fn an_explicit_artboard_name_equal_to_the_suggestion_is_kept() {
    let mut s = session();
    s.execute("actions.record", json!({"name": "Explicit board"})).unwrap();
    s.execute("layer.new.artboard", json!({"name": "Artboard 1", "rect": [0, 0, 16, 16]})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    let action = s.execute("actions.get", json!({"action": "Explicit board"})).unwrap();
    assert_eq!(action["steps"][0][1]["name"], "Artboard 1");
}

#[test]
fn a_recorded_visibility_change_follows_the_new_artboard_on_playback() {
    let mut s = session();
    s.execute("actions.record", json!({"name": "Hidden board"})).unwrap();
    s.execute("layer.new.artboard", json!({"rect": [0, 0, 16, 16]})).unwrap();
    s.execute("layer.setProps", json!({"visible": false})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    s.execute("history.undo", json!({})).unwrap();
    let played = s.execute("actions.play", json!({"action": "Hidden board"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    let doc = &s.active().unwrap().doc;
    let new_board = doc.artboards().into_iter().find(|(_, name, _)| *name == "Artboard 2").unwrap().0;
    assert!(!doc.layer(new_board).unwrap().visible, "the new board must be hidden");
}

#[test]
fn a_recorded_reselect_follows_the_new_artboard_when_its_name_changes() {
    let mut s = session();
    let background = s.active().unwrap().active_layer.unwrap().0;
    s.execute("actions.record", json!({"name": "Reselect board"})).unwrap();
    let created = s.execute("layer.new.artboard", json!({"rect": [0, 0, 16, 16]})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.select", json!({"layer": background})).unwrap();
    s.execute("layer.select", json!({"layer": created})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();

    // Remove the recorded board and leave only Artboard 5, so replay creates Artboard 6 instead of Artboard 1.
    s.execute("history.undo", json!({})).unwrap();
    s.execute("layer.new.artboard", json!({"name": "Artboard 5", "rect": [0, 0, 16, 16]})).unwrap();

    let played = s.execute("actions.play", json!({"action": "Reselect board"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    let st = s.active().unwrap();
    let active = st.active_layer.unwrap();
    let name = &st.doc.layer(active).unwrap().name;
    assert_eq!(name, "Artboard 6", "re-selecting must target the newly generated artboard");
}

#[test]
fn a_disabled_earlier_artboard_step_does_not_shift_a_later_reselect() {
    let mut s = session();
    let background = s.active().unwrap().active_layer.unwrap().0;
    s.execute("actions.record", json!({"name": "Two boards"})).unwrap();
    s.execute("layer.new.artboard", json!({"rect": [0, 0, 16, 16]})).unwrap();
    let second = s.execute("layer.new.artboard", json!({"rect": [24, 0, 16, 16]})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.select", json!({"layer": background})).unwrap();
    s.execute("layer.select", json!({"layer": second})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();

    // Disable step 0 (first unnamed artboard). Step 1 (second board) must still match the select step.
    s.execute("actions.toggle", json!({"action": "Two boards", "step": 0, "enabled": false})).unwrap();
    s.execute("history.undo", json!({})).unwrap();
    s.execute("history.undo", json!({})).unwrap();
    s.execute("layer.new.artboard", json!({"name": "Artboard 5", "rect": [60, 0, 16, 16]})).unwrap();

    let played = s.execute("actions.play", json!({"action": "Two boards"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    let st = s.active().unwrap();
    assert_eq!(st.doc.layer(st.active_layer.unwrap()).unwrap().name, "Artboard 6");
}

#[test]
fn appending_a_recording_keeps_artboard_keys_distinct_across_takes() {
    let mut s = session();
    let background = s.active().unwrap().active_layer.unwrap().0;
    s.execute("actions.record", json!({"name": "Appended boards"})).unwrap();
    s.execute("layer.new.artboard", json!({"rect": [0, 0, 16, 16]})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();

    // Resume recording into the same action and create/reselect a second unnamed board.
    s.execute("actions.record", json!({"action": "Appended boards"})).unwrap();
    let second = s.execute("layer.new.artboard", json!({"rect": [24, 0, 16, 16]})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.select", json!({"layer": background})).unwrap();
    s.execute("layer.select", json!({"layer": second})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();

    s.execute("history.undo", json!({})).unwrap();
    s.execute("history.undo", json!({})).unwrap();
    let played = s.execute("actions.play", json!({"action": "Appended boards"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    let st = s.active().unwrap();
    let active_name = &st.doc.layer(st.active_layer.unwrap()).unwrap().name;
    assert_eq!(active_name, "Artboard 2", "second take must reselect board B, not board A: {active_name}");
}

#[test]
fn a_file_script_artboard_does_not_shift_later_recorded_artboard_keys() {
    let mut s = session();
    let background = s.active().unwrap().active_layer.unwrap().0;
    s.execute("actions.record", json!({"name": "Script then board"})).unwrap();
    // Simulate executing an unnamed artboard creation inside an open File > Scripts > Browse run.
    let mark = s.journal.len();
    s.recording.script_files.push((mark, None));
    s.execute("layer.new.artboard", json!({"rect": [0, 0, 16, 16]})).unwrap();
    s.recording.script_files[0].1 = Some(s.journal.len());

    let direct = s.execute("layer.new.artboard", json!({"rect": [24, 0, 16, 16]})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.select", json!({"layer": background})).unwrap();
    s.execute("layer.select", json!({"layer": direct})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();

    let action = s.execute("actions.get", json!({"action": "Script then board"})).unwrap();
    let create_key = action["steps"][0][1]["_artboardKey"].as_u64();
    let select_key = action["steps"][2][1]["_createdArtboard"].as_u64();
    assert_eq!(create_key, Some(0), "script creation must not consume a key: {action}");
    assert_eq!(select_key, Some(0), "select must reference the direct creation's key: {action}");

    s.execute("history.undo", json!({})).unwrap();
    s.execute("history.undo", json!({})).unwrap();
    let played = s.execute("actions.play", json!({"action": "Script then board"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    let st = s.active().unwrap();
    assert_eq!(st.doc.layer(st.active_layer.unwrap()).unwrap().name, "Artboard 1");
}

#[test]
fn batch_tracks_unnamed_artboard_keys_per_input() {
    let mut s = session();
    let background = s.active().unwrap().active_layer.unwrap().0;
    s.execute("actions.record", json!({"name": "Batch board"})).unwrap();
    let created = s.execute("layer.new.artboard", json!({"rect": [0, 0, 16, 16]})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.select", json!({"layer": background})).unwrap();
    s.execute("layer.select", json!({"layer": created})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();

    s.execute("history.undo", json!({})).unwrap();
    let ran = s.execute("file.automate.batch", json!({"source": "open", "action": "Batch board"})).unwrap();
    assert!(ran["errors"].as_array().is_some_and(Vec::is_empty), "{ran}");
    let st = s.active().unwrap();
    assert_eq!(st.doc.layer(st.active_layer.unwrap()).unwrap().name, "Artboard 1");
}

#[test]
fn record_again_keeps_artboard_key_for_later_reselect() {
    let mut s = session();
    let background = s.active().unwrap().active_layer.unwrap().0;
    s.execute("actions.record", json!({"name": "Edited board"})).unwrap();
    let created = s.execute("layer.new.artboard", json!({"rect": [0, 0, 16, 16]})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.select", json!({"layer": background})).unwrap();
    s.execute("layer.select", json!({"layer": created})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();

    s.execute("history.undo", json!({})).unwrap();
    let updated = s.execute("actions.recordAgain", json!({"action": "Edited board", "step": 0, "params": {"rect": [0, 0, 24, 24]}})).unwrap();
    assert!(updated.get("error").is_none(), "{updated}");
    let action = s.execute("actions.get", json!({"action": "Edited board"})).unwrap();
    assert_eq!(action["steps"][0][1]["_artboardKey"], 0, "recordAgain must preserve _artboardKey: {action}");

    s.execute("history.undo", json!({})).unwrap();
    let played = s.execute("actions.play", json!({"action": "Edited board"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    let st = s.active().unwrap();
    assert_eq!(st.doc.layer(st.active_layer.unwrap()).unwrap().name, "Artboard 1");
}

#[test]
fn duplicating_a_keyed_artboard_step_assigns_a_new_key() {
    let mut s = session();
    let background = s.active().unwrap().active_layer.unwrap().0;
    s.execute("actions.record", json!({"name": "Dup board"})).unwrap();
    let created = s.execute("layer.new.artboard", json!({"rect": [0, 0, 16, 16]})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.select", json!({"layer": background})).unwrap();
    s.execute("layer.select", json!({"layer": created})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();

    s.execute("actions.duplicate", json!({"action": "Dup board", "step": 0})).unwrap();
    let action = s.execute("actions.get", json!({"action": "Dup board"})).unwrap();
    assert_eq!(action["steps"][0][1]["_artboardKey"], 0);
    assert_eq!(action["steps"][1][1]["_artboardKey"], 1, "duplicate must get a distinct key: {action}");

    s.execute("history.undo", json!({})).unwrap();
    let played = s.execute("actions.play", json!({"action": "Dup board"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    let st = s.active().unwrap();
    assert_eq!(st.doc.layer(st.active_layer.unwrap()).unwrap().name, "Artboard 1", "original key 0 must stay mapped to the first board");
}

#[test]
fn batch_step_list_preserves_artboard_map_across_nested_play() {
    let mut s = session();
    let background = s.active().unwrap().active_layer.unwrap().0;
    s.execute("actions.record", json!({"name": "Empty child"})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();

    let steps = json!([
        ["layer.new.artboard", {"rect": [0, 0, 16, 16], "_artboardKey": 0}],
        ["actions.play", {"action": "Empty child"}],
        ["layer.select", {"layer": background}],
        ["layer.select", {"_createdArtboard": 0}]
    ]);
    let ran = s.execute("file.automate.batch", json!({"source": "open", "steps": steps})).unwrap();
    assert!(ran["errors"].as_array().is_some_and(Vec::is_empty), "{ran}");
    let st = s.active().unwrap();
    assert_eq!(st.doc.layer(st.active_layer.unwrap()).unwrap().name, "Artboard 1");
}

#[test]
fn duplicating_a_recorded_artboard_step_advances_the_recording_key() {
    let mut s = session();
    s.execute("actions.record", json!({"name": "Dup while recording"})).unwrap();
    s.execute("layer.new.artboard", json!({"rect": [0, 0, 16, 16]})).unwrap();
    s.execute("actions.duplicate", json!({"action": "Dup while recording", "step": 0})).unwrap();
    s.execute("layer.new.artboard", json!({"rect": [24, 0, 16, 16]})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();

    let action = s.execute("actions.get", json!({"action": "Dup while recording"})).unwrap();
    let k0 = action["steps"][0][1]["_artboardKey"].as_u64().unwrap();
    let k1 = action["steps"][1][1]["_artboardKey"].as_u64().unwrap();
    let k2 = action["steps"][2][1]["_artboardKey"].as_u64().unwrap();
    assert_eq!((k0, k1, k2), (0, 1, 2), "keys must remain distinct: {action}");
}

#[test]
fn selecting_a_layer_is_always_by_name() {
    let mut s = session();
    let shade = new_layer(&mut s, "Shade");
    s.execute("layer.select", json!({"layer": shade})).unwrap();
    assert_eq!(last(&s), &("layer.select".into(), json!({"layer": "Shade"})), "even though it was the active layer");
    s.execute("layer.select", json!({"layer": shade, "mode": "toggle"})).unwrap();
    assert_eq!(last(&s).1["mode"], "toggle", "the other params are kept");
}

#[test]
fn an_ambiguous_name_keeps_the_id() {
    let mut s = session();
    let a = new_layer(&mut s, "Copy");
    let b = new_layer(&mut s, "Copy");
    s.execute("layer.setProps", json!({"layer": a, "opacity": 0.5})).unwrap();
    assert_eq!(last(&s), &("layer.setProps".into(), json!({"layer": a, "opacity": 0.5})), "two layers are called Copy");
    s.execute("layer.setProps", json!({"layer": b, "opacity": 0.5})).unwrap();
    assert_eq!(last(&s).1, json!({"opacity": 0.5}), "the active one is still implicit");
}

#[test]
fn one_of_several_selected_layers_stays_named() {
    let mut s = session();
    let bg = background(&s);
    let shade = new_layer(&mut s, "Shade");
    s.execute("layer.select", json!({"layer": bg, "mode": "add"})).unwrap();
    assert_eq!(s.active().unwrap().selected_layers().len(), 2);
    let active = s.active().unwrap().active_layer.unwrap().0;
    let name = if active == shade { "Shade" } else { "Background" };
    s.execute("layer.setProps", json!({"layer": active, "opacity": 0.5})).unwrap();
    assert_eq!(last(&s).1, json!({"layer": name, "opacity": 0.5}), "without the layer, a layer command acts on the whole selection");
}

#[test]
fn a_name_or_no_document_is_left_alone() {
    let mut s = session();
    new_layer(&mut s, "Shade");
    s.execute("layer.setProps", json!({"layer": "Background", "visible": false})).unwrap();
    assert_eq!(last(&s).1, json!({"layer": "Background", "visible": false}));
    let e = s.execute("layer.setProps", json!({"layer": 999, "visible": false})).unwrap_err();
    assert!(matches!(e, EngineError::UnknownLayer { .. }), "{e}");
}

#[test]
fn a_background_job_journals_the_same_way() {
    let mut s = session();
    let shade = new_layer(&mut s, "Shade");
    let id = match s.start("filter.blur.gaussianBlur", json!({"layer": shade, "radius": 2})).unwrap() {
        Started::Job(id) => id,
        Started::Done(v) => panic!("ran inline: {v}"),
    };
    s.wait_job(id).unwrap();
    assert_eq!(last(&s), &("filter.blur.gaussianBlur".into(), json!({"radius": 2})));
}

#[test]
fn named_nonactive_smart_layer_passes_admission_and_converts_to_layers() {
    let mut s = session();
    s.execute("type.create", json!({"x": 2, "y": 20, "text": "I", "size": 12})).unwrap();
    let smart = s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().unwrap();
    let name = s.active().unwrap().doc.layer(LayerId(smart)).unwrap().name.clone();
    let top = new_layer(&mut s, "Top");
    let restored = s.execute("layer.smartObjects.convertToLayers", json!({"layer": name})).unwrap()["layer"].as_u64().unwrap();
    assert!(s.active().unwrap().doc.layer(LayerId(smart)).is_none());
    assert!(s.active().unwrap().doc.layer(LayerId(top)).is_some());
    assert!(s.active().unwrap().doc.layer(LayerId(restored)).is_some(), "the restored layer is present");
    let error = s.execute("layer.smartObjects.convertToLayers", json!({"layer": "Removed smart"})).unwrap_err();
    assert!(error.to_string().contains("Removed smart"), "missing named layer should be identified: {error}");
}

#[test]
fn named_filter_mask_target_uses_the_recorded_smart_layer() {
    let mut s = session();
    s.execute("type.create", json!({"x": 2, "y": 20, "text": "I", "size": 12})).unwrap();
    let smart = s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().unwrap();
    let name = s.active().unwrap().doc.layer(LayerId(smart)).unwrap().name.clone();
    new_layer(&mut s, "Top");
    assert_eq!(crate::channel_cmds::filter_mask_layer(&s, "edit.fill", &json!({"target": "filterMask", "layer": name})), Some(LayerId(smart)));
}

#[test]
fn named_nonactive_layer_is_the_one_converted_to_smart() {
    let mut s = session();
    let target = s.execute("type.create", json!({"x": 2, "y": 20, "text": "I", "size": 12})).unwrap()["layer"].as_u64().unwrap();
    let name = s.active().unwrap().doc.layer(LayerId(target)).unwrap().name.clone();
    new_layer(&mut s, "Top");
    s.execute("actions.record", json!({"name": "Convert source"})).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({"layer": target})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    let steps = s.execute("actions.get", json!({"action": "Convert source"})).unwrap()["steps"].clone();
    assert_eq!(steps[0][1]["layer"], name, "the journal names the explicit source");

    s.execute("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    let replay_target = s.execute("type.create", json!({"x": 2, "y": 20, "text": "I", "size": 12})).unwrap()["layer"].as_u64().unwrap();
    let top = new_layer(&mut s, "Top");
    let played = s.execute("actions.play", json!({"action": "Convert source"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert!(s.active().unwrap().doc.layer(LayerId(replay_target)).is_none(), "replay removes the named source");
    assert!(s.active().unwrap().doc.layer(LayerId(top)).is_some(), "replay keeps the selected top layer");
    assert!(
        s.active().unwrap().doc.walk().iter().any(|(_, _, layer)| matches!(layer.content, photocraft_doc::LayerContent::Smart(_))),
        "replay creates a smart object"
    );
}

#[test]
fn merged_named_layer_keeps_its_id_as_a_selection_source() {
    let mut s = session();
    let source = new_layer(&mut s, "merged");
    new_layer(&mut s, "Top");
    s.execute("select.loadSelection", json!({"channel": "transparency", "layer": source})).unwrap();
    assert_eq!(last(&s).1["layer"], source, "the reserved name must not mean the merged document");
}

#[test]
fn keystrokes_fold_into_the_type_layer_they_made() {
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 2, "y": 20, "text": "", "size": 12})).unwrap()["layer"].as_u64().unwrap();
    let n = s.journal.len();
    for (i, ch) in "Hey".chars().enumerate() {
        s.execute("type.edit", json!({"layer": id, "replace": {"start": i, "end": i, "text": ch.to_string()}, "coalesce": "t1"})).unwrap();
    }
    // Backspace, then more.
    s.execute("type.edit", json!({"layer": id, "replace": {"start": 2, "end": 3, "text": ""}, "coalesce": "t1"})).unwrap();
    s.execute("type.edit", json!({"layer": id, "replace": {"start": 2, "end": 2, "text": "llo"}, "coalesce": "t1"})).unwrap();
    assert_eq!(s.journal.len(), n, "every keystroke folded into Make Type Layer");
    let (cmd, p) = last(&s);
    assert_eq!(cmd, "type.create");
    assert_eq!(p["text"], "Hello");
    assert!(p.get("replace").is_none() && p.get("coalesce").is_none(), "{p}");
}

#[test]
fn keystrokes_in_an_existing_layer_keep_separate_replacements() {
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 2, "y": 20, "text": "Hi", "size": 12})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.setProps", json!({"opacity": 0.9})).unwrap();
    let n = s.journal.len();
    s.execute("type.edit", json!({"layer": id, "replace": {"start": 2, "end": 2, "text": "!"}, "coalesce": "t2"})).unwrap();
    s.execute("type.edit", json!({"layer": id, "replace": {"start": 0, "end": 1, "text": "h"}, "coalesce": "t2"})).unwrap();
    assert_eq!(s.journal.len(), n + 2);
    assert_eq!(s.journal[n].1, json!({"replace": {"start": 2, "end": 2, "text": "!"}, "coalesce": "t2"}));
    assert_eq!(last(&s).1, json!({"replace": {"start": 0, "end": 1, "text": "h"}, "coalesce": "t2"}));
    // A new editing session starts a new step.
    s.execute("type.edit", json!({"layer": id, "replace": {"start": 3, "end": 3, "text": "?"}, "coalesce": "t3"})).unwrap();
    assert_eq!(s.journal.len(), n + 3);
    assert_eq!(last(&s).1, json!({"replace": {"start": 3, "end": 3, "text": "?"}, "coalesce": "t3"}));
}

#[test]
fn action_replay_preserves_styles_between_separate_typing_edits() {
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 2, "y": 20, "text": "a M z", "size": 12})).unwrap()["layer"].as_u64().unwrap();
    s.execute("type.edit", json!({"layer": id, "runs": [{"start": 2, "end": 3, "size": 24}]})).unwrap();
    let replay = s.active().unwrap().doc.as_ref().clone();
    s.execute("actions.record", json!({"name": "Two typed edits"})).unwrap();
    s.execute("type.edit", json!({"layer": id, "replace": {"start": 0, "end": 1, "text": "A"}, "coalesce": "typing"})).unwrap();
    s.execute("type.edit", json!({"layer": id, "replace": {"start": 4, "end": 5, "text": "Z"}, "coalesce": "typing"})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    let original = s.active().unwrap().doc.layer(LayerId(id)).unwrap();
    let photocraft_doc::LayerContent::Text(original) = &original.content else { panic!("type layer") };
    let original = original.clone();
    assert_eq!(original.text, "A M Z");
    s.add_document(replay, None);
    let played = s.execute("actions.play", json!({"action": "Two typed edits"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    let copy = s.active().unwrap().doc.layer(LayerId(id)).unwrap();
    let photocraft_doc::LayerContent::Text(copy) = &copy.content else { panic!("type layer") };
    assert_eq!(copy.text, original.text);
    assert_eq!(copy.char_runs(), original.char_runs(), "the unchanged middle run keeps its style");
}

#[test]
fn recording_does_not_fold_into_a_step_from_before_recording_started() {
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 2, "y": 20, "text": "Hi", "size": 12})).unwrap()["layer"].as_u64().unwrap();
    s.execute("actions.record", json!({"name": "Type more"})).unwrap();
    s.execute("type.edit", json!({"layer": id, "replace": {"start": 2, "end": 2, "text": "!"}, "coalesce": "t2"})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    let steps = s.execute("actions.get", json!({"action": "Type more"})).unwrap()["steps"].clone();
    assert_eq!(steps, json!([["type.edit", {"replace": {"start": 2, "end": 2, "text": "!"}, "coalesce": "t2"}]]));
}

#[test]
fn keystrokes_into_another_layer_do_not_fold() {
    let mut s = session();
    let first = s.execute("type.create", json!({"x": 2, "y": 10, "text": "One", "size": 12})).unwrap()["layer"].as_u64().unwrap();
    let second = s.execute("type.create", json!({"x": 2, "y": 20, "text": "", "size": 12})).unwrap()["layer"].as_u64().unwrap();
    // The Type tool selects a clicked layer without a command.
    s.select_layer(LayerId(first)).unwrap();
    let n = s.journal.len();
    s.execute("type.edit", json!({"layer": first, "replace": {"start": 3, "end": 3, "text": "!"}, "coalesce": "t4"})).unwrap();
    assert_eq!(s.journal.len(), n + 1, "typing into the first layer is its own step");
    assert_eq!(last(&s).1, json!({"replace": {"start": 3, "end": 3, "text": "!"}, "coalesce": "t4"}));
    assert_eq!(s.journal[n - 1].1["text"], "", "the second Make Type Layer keeps its own text");
    // Programmatic edits (no session key) and other edits stand on their own.
    s.execute("type.edit", json!({"layer": second, "replace": {"start": 0, "end": 0, "text": "x"}})).unwrap();
    assert!(last(&s).1["layer"].is_string() && last(&s).1.get("replace").is_some(), "{}", last(&s).1);
}

#[test]
fn keystrokes_in_another_document_do_not_fold_into_the_previous_document() {
    let mut s = session();
    let first = s.execute("type.create", json!({"x": 2, "y": 20, "text": "A", "size": 12})).unwrap()["layer"].as_u64().unwrap();
    let mut copy = s.active().unwrap().doc.as_ref().clone();
    if let Some(layer) = copy.layer_mut(LayerId(first))
        && let photocraft_doc::LayerContent::Text(text) = &mut layer.content
    {
        text.text = "B".into();
    }
    s.add_document(copy, None);
    let second = first;
    let before = s.journal.len();
    s.execute("type.edit", json!({"layer": second, "replace": {"start": 1, "end": 1, "text": "!"}, "coalesce": "typing"})).unwrap();
    assert_eq!(s.journal.len(), before + 1, "typing in a different document needs a new journal step");
    assert_eq!(s.journal[before - 1].1["text"], "A");
    assert_eq!(last(&s).1["replace"], json!({"start": 1, "end": 1, "text": "!"}));
}

#[test]
fn recorded_edit_targets_a_named_nonactive_type_layer_on_another_document() {
    let mut s = session();
    let first = s.execute("type.create", json!({"x": 2, "y": 20, "text": "Old", "size": 12})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.setProps", json!({"layer": first, "name": "Caption"})).unwrap();
    new_layer(&mut s, "Top");
    s.execute("actions.record", json!({"name": "Edit caption"})).unwrap();
    s.execute("type.edit", json!({"layer": first, "text": "New"})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    let steps = s.execute("actions.get", json!({"action": "Edit caption"})).unwrap()["steps"].clone();
    assert_eq!(steps, json!([["type.edit", {"layer": "Caption", "text": "New"}]]));

    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    let second = s.execute("type.create", json!({"x": 2, "y": 20, "text": "Other", "size": 12})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.setProps", json!({"layer": second, "name": "Caption"})).unwrap();
    new_layer(&mut s, "Top");
    assert_ne!(first, second);
    let played = s.execute("actions.play", json!({"action": "Edit caption"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    let layer = s.active().unwrap().doc.layer(LayerId(second)).unwrap();
    let photocraft_doc::LayerContent::Text(text) = &layer.content else { panic!("expected type layer") };
    assert_eq!(text.text, "New");
}

#[test]
fn workspace_filters_on_pixels_record_no_target() {
    let s = session();
    let before = super::Before::capture(&s);
    for (id, params) in [("filter.liquify", json!({"strokes": [{"tool": "forwardWarp"}]})), ("filter.cameraRaw", json!({"exposure": 1.0}))] {
        let on = |target: &str| {
            let mut p = params.clone();
            p["target"] = json!(target);
            p
        };
        assert_eq!(super::portable(&s, id, on("pixels"), &before), params, "{id}: a step on plain pixels follows the panel target at replay");
        assert_eq!(super::portable(&s, id, on("mask"), &before), on("mask"), "{id}: a mask target stays");
    }
    let other = json!({"target": "pixels"});
    assert_eq!(super::portable(&s, "edit.fill", other.clone(), &before), other, "other commands keep theirs");
}

/// A drop on an artboard is recorded without the board, which only its own document has (#22469).
#[test]
fn a_place_recorded_from_an_artboard_plays_in_another_document() {
    let s = crate::session();
    let before = super::Before::capture(&s);
    let step = super::portable(&s, "file.placeEmbedded", json!({"path": "a.png", "frame": false, "artboard": 7, "center": [900.0, 900.0]}), &before);
    assert_eq!(step, json!({"path": "a.png", "frame": false}));
    // A centre given without a board is the caller's own.
    let centred = json!({"path": "a.png", "center": [9.0, 9.0]});
    assert_eq!(super::portable(&s, "file.placeEmbedded", centred.clone(), &before), centred);
}

#[test]
fn content_credentials_switched_on_the_active_document_follow_the_active_document_at_replay() {
    let mut s = session();
    s.execute("actions.record", json!({"name": "Credentials on"})).unwrap();
    s.execute("file.setContentCredentials", json!({"document": 0, "enabled": true})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    s.execute("file.setContentCredentials", json!({"enabled": false})).unwrap();

    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    let played = s.execute("actions.play", json!({"action": "Credentials on"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert_eq!(s.documents().iter().map(|st| st.doc.content_credentials).collect::<Vec<_>>(), [false, true]);

    let other = json!({"document": 0, "enabled": true});
    let before = super::Before::capture(&s);
    assert_eq!(super::portable(&s, "file.setContentCredentials", other.clone(), &before), other, "another document keeps its position");
}

#[test]
fn a_recorded_calculation_follows_the_document_it_replays_on() {
    let mut s = session();
    let background = background(&s);
    new_layer(&mut s, "Top");
    s.execute("actions.record", json!({"name": "Calculate"})).unwrap();
    // The form sends the tab index and the layer id of both sources.
    let source = |channel: &str| json!({"document": 0, "layer": background, "channel": channel, "invert": false});
    let step = json!({"source1": source("Red"), "source2": source("Green"), "blending": "multiply"});
    s.execute("image.calculations", step).unwrap();
    s.execute("actions.stop", json!({})).unwrap();

    s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    new_layer(&mut s, "Top");
    let played = s.execute("actions.play", json!({"action": "Calculate"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert_eq!(s.active().unwrap().doc.channels.len(), 1, "the other document gets the result channel");
}

#[test]
fn a_recorded_calculation_keeps_a_source_in_another_document() {
    let mut s = session();
    let other = background(&s);
    s.execute("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    let own = background(&s);
    let step = json!({"source1": {"document": 0, "layer": other}, "source2": {"document": 1, "layer": own}, "result": "newDocument"});
    s.execute("image.calculations", step).unwrap();
    let recorded = &last(&s).1;
    assert_eq!(recorded["source1"], json!({"document": 0, "layer": {"name": "Background"}}));
    assert_eq!(recorded["source2"], json!({"layer": {"active": true}}), "the active layer of the step's own document");
}

#[test]
fn a_recorded_calculation_on_the_active_layer_replays_without_a_layer_of_that_name() {
    let mut s = session();
    let layer = new_layer(&mut s, "Only here");
    s.execute("actions.record", json!({"name": "Calculate"})).unwrap();
    let source = json!({"document": 0, "layer": layer, "channel": "Red"});
    s.execute("image.calculations", json!({"source1": source, "source2": source, "blending": "normal"})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();

    s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    // Merged is white here: only the empty active layer gives black.
    new_layer(&mut s, "Empty");
    let played = s.execute("actions.play", json!({"action": "Calculate"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    let doc = &s.active().unwrap().doc;
    let plane = doc.channels[0].surface.read_region(doc.bounds());
    assert!(plane.iter().all(|&v| v < 0.01), "reads the layer active at replay");
}

#[test]
fn a_recorded_calculation_mask_follows_the_document_it_replays_on() {
    let half = |s: &mut Session, x: u32| {
        s.execute("select.rect", json!({"x": x, "y": 0, "width": 16, "height": 32})).unwrap();
        s.execute("select.saveSelection", json!({"name": "Half"})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
    };
    for nested in [false, true] {
        let mut s = session();
        half(&mut s, 0);
        s.execute("actions.record", json!({"name": "Calculate"})).unwrap();
        let mut step = json!({"source1": {"channel": "Red", "invert": true}, "source2": {"channel": "Red"}, "blending": "normal"});
        if nested {
            step["mask"] = json!({"document": 0, "layer": "merged", "channel": "Half"});
        } else {
            step["maskDocument"] = json!(0);
            step["maskLayer"] = json!("merged");
            step["maskChannel"] = json!("Half");
        }
        s.execute("image.calculations", step).unwrap();
        s.execute("actions.stop", json!({})).unwrap();

        // Same size as the recording document, with the mask on the other half.
        s.execute("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
        half(&mut s, 16);
        let played = s.execute("actions.play", json!({"action": "Calculate"})).unwrap();
        assert!(played.get("failed").is_none(), "{played}");
        let doc = &s.active().unwrap().doc;
        let plane = doc.channels.last().unwrap().surface.read_region(doc.bounds());
        assert!(plane[4] > plane[24], "nested {nested}: the mask is the replay document's own");
    }
}

#[test]
fn a_recorded_edit_of_several_artboards_finds_them_by_name_on_another_document() {
    let mut s = session();
    let board = |s: &mut Session, name: &str, x: i32| {
        s.execute("layer.new.artboard", json!({"name": name, "rect": [x, 0, 20, 20]})).unwrap()["layer"].as_u64().unwrap()
    };
    // An ordinary layer of a board's name neither keeps the name out of the recording nor is taken for the board.
    new_layer(&mut s, "Left");
    let ids = [board(&mut s, "Left", 0), board(&mut s, "Right", 40)];
    s.execute("actions.record", json!({"name": "Size boards"})).unwrap();
    s.execute("layer.artboard.set", json!({"layers": ids, "width": 30, "resizeLayers": true})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();

    s.execute("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    new_layer(&mut s, "Unrelated");
    new_layer(&mut s, "Another");
    let ids = [board(&mut s, "Left", 0), board(&mut s, "Right", 40)];
    new_layer(&mut s, "Left");
    let played = s.execute("actions.play", json!({"action": "Size boards"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    let doc = &s.active().unwrap().doc;
    for id in ids {
        assert_eq!(doc.layer(LayerId(id)).and_then(photocraft_doc::Layer::artboard).unwrap().rect.width(), 30);
    }
}

#[test]
fn a_recorded_edit_of_artboards_that_share_a_name_finds_the_same_ones_on_another_document() {
    let mut s = session();
    let boards = |s: &mut Session, names: [&str; 3]| {
        let mut x = -40;
        names.map(|name| {
            x += 40;
            s.execute("layer.new.artboard", json!({"name": name, "rect": [x, 0, 20, 20]})).unwrap()["layer"].as_u64().unwrap()
        })
    };
    let [_, middle, top] = boards(&mut s, ["Card", "Card", "Card"]);
    s.execute("actions.record", json!({"name": "Size cards"})).unwrap();
    s.execute("layer.artboard.set", json!({"layers": [top, middle], "width": 30, "resizeLayers": true})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    let widths = |s: &Session| {
        let doc = &s.active().unwrap().doc;
        doc.walk().iter().filter_map(|(_, _, l)| l.artboard()).map(|a| a.rect.width()).collect::<Vec<_>>()
    };

    // The same layers in the same order, so an id would find a board too, but the boards have other names.
    s.execute("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    boards(&mut s, ["Other", "Other", "Other"]);
    let played = s.execute("actions.play", json!({"action": "Size cards"}));
    assert!(!played.is_ok_and(|p| p.get("failed").is_none()), "the step is refused");
    assert_eq!(widths(&s), [20, 20, 20], "no board of that name is there");

    s.execute("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    new_layer(&mut s, "Unrelated");
    boards(&mut s, ["Card", "Card", "Card"]);
    s.execute("actions.play", json!({"action": "Size cards"})).unwrap();
    assert_eq!(widths(&s), [20, 30, 30]);
}

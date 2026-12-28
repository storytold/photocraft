//! #18291: Layer ▸ Smart Objects ▸ Stack Mode ▸ None is greyed while the smart object has no stack
//! mode, enabled once a mode is applied, and disabled again after clearing the mode.

use photocraft_doc::{LayerContent, LayerId, StackMode};
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

const NONE: &str = "layer.smartObjects.stackMode.none";

const MODES: [&str; 11] = ["entropy", "kurtosis", "maximum", "mean", "median", "minimum", "range", "skewness", "standardDeviation", "summation", "variance"];

fn paint_active(s: &mut Session, color: [f32; 4]) {
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 16, 12), &color);
        Ok(())
    })
    .unwrap();
}

/// A document with a one-layer embedded smart object.
fn one_layer_smart() -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 12})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    paint_active(&mut s, [0.8, 0.2, 0.1, 1.0]);
    let id = s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().unwrap();
    (s, LayerId(id))
}

/// A document with a two-layer embedded smart object (red below, green above).
fn two_layer_smart() -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 12})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let bottom = s.active().unwrap().active_layer.unwrap();
    paint_active(&mut s, [1.0, 0.0, 0.0, 1.0]);
    s.execute("layer.new.layer", json!({})).unwrap();
    let top = s.active().unwrap().active_layer.unwrap();
    paint_active(&mut s, [0.0, 1.0, 0.0, 1.0]);
    crate::layer_multi_cmds::set_selection(&mut s, vec![bottom, top], Some(top), None).unwrap();
    let id = s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().unwrap();
    (s, LayerId(id))
}

fn history_len(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

fn stack_mode_of(s: &Session, id: LayerId) -> Option<StackMode> {
    match &s.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Smart(sm) => sm.stack_mode,
        other => panic!("expected smart object, got {}", other.kind_name()),
    }
}

fn center_rgba(s: &Session, id: LayerId) -> [f32; 4] {
    match &s.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Smart(sm) => sm.cache.as_ref().unwrap().rgba(8, 6),
        other => panic!("expected smart object, got {}", other.kind_name()),
    }
}

#[test]
fn none_is_disabled_without_a_stack_mode_while_all_modes_stay_enabled() {
    for (kind, (mut s, id)) in [("one-layer", one_layer_smart()), ("two-layer", two_layer_smart())] {
        assert_eq!(stack_mode_of(&s, id), None, "{kind} starts with no stack mode");
        assert!(!s.is_enabled(NONE), "{kind}: None is greyed without a stack mode");
        let reason = s.disabled_reason(NONE).unwrap_or_default();
        assert!(reason.contains("stack mode"), "{kind}: disabled reason says why: {reason:?}");

        let before = history_len(&s);
        let err = s.execute(NONE, json!({})).unwrap_err().to_string();
        assert!(err.contains("stack mode"), "{kind}: refusal error says why: {err}");
        assert_eq!(history_len(&s), before, "{kind}: refused None adds no history step");

        for mode in MODES {
            let cmd = format!("layer.smartObjects.stackMode.{mode}");
            assert!(s.is_enabled(&cmd), "{kind}: {cmd} stays enabled");
        }
    }
}

#[test]
fn none_is_enabled_with_a_mode_applied_and_restores_the_normal_composite() {
    let (mut s, id) = two_layer_smart();
    let normal_px = center_rgba(&s, id);
    assert!(normal_px[1] > 0.9 && normal_px[0] < 0.1, "normal composite shows the top green layer: {normal_px:?}");

    s.execute("layer.smartObjects.stackMode.mean", json!({})).unwrap();
    assert_eq!(stack_mode_of(&s, id), Some(StackMode::Mean));
    let mean_px = center_rgba(&s, id);
    assert!(mean_px[0] > 0.3 && mean_px[1] > 0.3, "mean blends red and green: {mean_px:?}");
    assert!(s.is_enabled(NONE), "None is enabled while a stack mode is active");

    let before = history_len(&s);
    s.execute(NONE, json!({})).unwrap();
    assert_eq!(stack_mode_of(&s, id), None);
    assert_eq!(history_len(&s), before + 1);
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Stack Mode: None"));
    let restored_px = center_rgba(&s, id);
    assert!((restored_px[0] - normal_px[0]).abs() < 2.0 / 255.0 && (restored_px[1] - normal_px[1]).abs() < 2.0 / 255.0);
    assert!(!s.is_enabled(NONE), "None is greyed again once cleared");

    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(stack_mode_of(&s, id), Some(StackMode::Mean));
    assert!(s.is_enabled(NONE), "undo restores the stack mode and re-enables None");
}

#[test]
fn explicit_layer_param_follows_the_named_smart_objects_stack_mode() {
    let (mut s, a) = one_layer_smart();
    s.execute("layer.smartObjects.newSmartObjectViaCopy", json!({})).unwrap();
    let b = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.smartObjects.stackMode.mean", json!({})).unwrap();
    assert_eq!(stack_mode_of(&s, a), None);
    assert_eq!(stack_mode_of(&s, b), Some(StackMode::Mean));

    // Active layer B has a mode, but targeting A (no mode) is refused.
    let before = history_len(&s);
    assert!(s.execute(NONE, json!({"layer": a.0})).is_err());
    assert_eq!(history_len(&s), before);

    // Active layer A has no mode, so menu None is disabled, yet targeting B clears B's mode.
    crate::layer_multi_cmds::set_selection(&mut s, vec![a], Some(a), None).unwrap();
    assert!(!s.is_enabled(NONE));
    s.execute(NONE, json!({"layer": b.0})).unwrap();
    assert_eq!(stack_mode_of(&s, b), None);
}

#[test]
fn pixel_layer_and_no_document_keep_none_disabled() {
    let mut s = crate::session();
    assert!(!s.is_enabled(NONE), "no document");
    s.execute("file.new", json!({"width": 16, "height": 12})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    assert!(!s.is_enabled(NONE), "pixel layer");
}

/// A saved action with a Stack Mode None step keeps playing on a smart object that has no stack mode, although the menu
/// item is greyed there.
#[test]
fn a_recorded_none_step_plays_on_a_smart_object_without_a_stack_mode() {
    use crate::actions_cmds::{Action, ActionStep, ActionsExt};
    let (mut s, id) = one_layer_smart();
    assert_eq!(stack_mode_of(&s, id), None);
    s.actions_mut()
        .list
        .push(Action::new("None", vec![ActionStep::new(NONE, json!({})), ActionStep::new("layer.new.layer", json!({"name": "After"}))]))
        .unwrap();
    let played = s.execute("actions.play", json!({"action": 0})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert_eq!(played["ran"], 2, "{played}");
    assert!(s.active().unwrap().doc.walk().iter().any(|(_, _, l)| l.name == "After"), "the step after it ran");
}

/// Batch plays the same saved step on its open documents without failing the document, as Play does.
#[test]
fn a_batch_none_step_plays_on_a_smart_object_without_a_stack_mode() {
    let (mut s, id) = one_layer_smart();
    assert_eq!(stack_mode_of(&s, id), None);
    let r = s.execute("file.automate.batch", json!({"source": "open", "steps": [[NONE, {}], ["layer.new.layer", {"name": "After"}]]})).unwrap();
    assert_eq!(r["errors"], json!([]), "{r}");
    assert!(s.active().unwrap().doc.walk().iter().any(|(_, _, l)| l.name == "After"), "the step after it ran: {r}");
    assert_eq!(stack_mode_of(&s, id), None);
}

/// A skipped None step still drops a floating selection, as the step did when it ran: the action does not go on
/// with the piece floating.
#[test]
fn a_skipped_none_step_drops_a_floating_selection() {
    use crate::actions_cmds::{Action, ActionStep, ActionsExt};
    let (mut s, id) = one_layer_smart();
    s.execute("layer.new.layer", json!({})).unwrap();
    paint_active(&mut s, [0.1, 0.2, 0.8, 1.0]);
    // An earlier step of the action floats the piece (playing the action drops one floating before it).
    let steps = vec![
        ActionStep::new("select.rect", json!({"x": 2, "y": 2, "width": 4, "height": 4})),
        ActionStep::new("select.float", json!({"dx": 2})),
        ActionStep::new(NONE, json!({"layer": id.0})),
    ];
    s.actions_mut().list.push(Action::new("None", steps)).unwrap();
    let played = s.execute("actions.play", json!({"action": 0})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_none(), "the skipped step dropped the piece");
}

fn deny_none(id: &str, _: &serde_json::Value) -> crate::Result<()> {
    if id == NONE { Err(crate::EngineError::Other("refused".into())) } else { Ok(()) }
}

/// The session's gate judges a no-op None step before Batch skips it: a refused step fails the document, which then
/// does not go on to the steps after it.
#[test]
fn a_batch_none_step_the_gate_refuses_is_not_skipped() {
    let (mut s, id) = one_layer_smart();
    s.authorize = Some(deny_none);
    let r = s.execute("file.automate.batch", json!({"source": "open", "steps": [[NONE, {}], ["layer.new.layer", {"name": "After"}]]})).unwrap();
    assert_eq!(r["errors"].as_array().map(Vec::len), Some(1), "{r}");
    assert!(r["errors"][0]["error"].as_str().unwrap_or_default().contains("refused"), "{r}");
    assert!(!s.active().unwrap().doc.walk().iter().any(|(_, _, l)| l.name == "After"), "the step after it did not run: {r}");
    assert_eq!(stack_mode_of(&s, id), None);
}

/// A skipped None step on a linked smart object still re-renders it from its file, as running the step did before it was
/// greyed: the object picks up what changed on disk, with the step's History state.
#[test]
fn a_skipped_none_step_rereads_a_linked_smart_objects_file() {
    use crate::actions_cmds::{Action, ActionStep, ActionsExt};
    fn write_picture(path: &str, color: &str) {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8, "background": color})).unwrap();
        crate::file_cmds::save_doc(&s.active().unwrap().doc, path, None).unwrap();
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("linked.png").to_string_lossy().into_owned();
    write_picture(&path, "#ff0000");
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    let id = LayerId(s.execute("file.placeLinked", json!({"path": path})).unwrap()["layer"].as_u64().unwrap());
    assert_eq!(stack_mode_of(&s, id), None);
    let before = match &s.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Smart(sm) => sm.cache.as_ref().unwrap().rgba(4, 4),
        other => panic!("expected smart object, got {}", other.kind_name()),
    };
    write_picture(&path, "#0000ff");
    s.actions_mut().list.push(Action::new("None", vec![ActionStep::new(NONE, json!({"layer": id.0}))])).unwrap();
    let played = s.execute("actions.play", json!({"action": 0})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert_eq!(played["ran"], 1, "{played}");
    let after = match &s.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Smart(sm) => sm.cache.as_ref().unwrap().rgba(4, 4),
        other => panic!("expected smart object, got {}", other.kind_name()),
    };
    assert!(before[0] > 0.9 && after[2] > 0.9 && after[0] < 0.1, "the object shows the changed file: {before:?} -> {after:?}");
    assert_eq!(stack_mode_of(&s, id), None);
}

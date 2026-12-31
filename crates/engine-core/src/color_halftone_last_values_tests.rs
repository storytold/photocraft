//! #27341: `filter.pixelate.colorHalftone` called without some of its values takes them from the session's last Color
//! Halftone run, as the reference application's scripted run does: before any run they are radius 8 and angles 108,
//! 162, 90 and 45. Another filter in between doesn't change them, a call with all five behaves as before, and the
//! reply lists the five values used.

use serde_json::{Value, json};

use crate::Session;

const COMMAND: &str = "filter.pixelate.colorHalftone";

/// A 48 x 32 RGB document whose pixel layer has a horizontal grey ramp, so the dots show the radius and angles.
fn doc() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 48, "height": 32, "mode": "rgb", "depth": 8})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("Ramp", |doc, active| {
        let rect = doc.bounds();
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let format = surface.format();
        let pixels: Vec<f32> = (0..rect.height())
            .flat_map(|_| (0..rect.width()).map(|x| x as f32 / 47.0))
            .flat_map(|v| photocraft_raster::from_rgba(&format, [v, v * 0.5, 1.0 - v, 1.0]))
            .collect();
        surface.write_region(rect, &pixels);
        Ok(())
    })
    .unwrap();
    s
}

/// The values a call used, as its reply lists them.
fn used(reply: &Value) -> Value {
    let filter = &reply["filter"];
    let angles = &filter["angles"];
    json!([filter["maxRadius"], angles[0], angles[1], angles[2], angles[3]])
}

/// The active layer's pixels.
fn pixels(s: &Session) -> Vec<f32> {
    let st = s.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    let surface = layer.surface().unwrap();
    surface.read_region(st.doc.bounds())
}

/// `params` run on a fresh [`doc`] after `before`, the reply and the pixels.
fn after(before: &[Value], params: Value) -> (Value, Vec<f32>) {
    let mut s = doc();
    for p in before {
        s.execute(COMMAND, p.clone()).unwrap();
        s.execute("edit.undo", json!({})).unwrap();
    }
    let reply = s.execute(COMMAND, params).unwrap();
    (reply, pixels(&s))
}

#[test]
fn before_any_run_the_defaults_are_used() {
    let (reply, _) = after(&[], json!({}));
    assert_eq!(used(&reply), json!([8.0, 108.0, 162.0, 90.0, 45.0]), "{reply}");
}

#[test]
fn an_empty_call_repeats_the_last_radius() {
    let (reply, empty) = after(&[json!({"maxRadius": 12})], json!({}));
    assert_eq!(used(&reply)[0], json!(12.0), "{reply}");
    let (_, given) = after(&[], json!({"maxRadius": 12}));
    assert_eq!(empty, given, "the same pixels as {{\"maxRadius\": 12}}");
}

#[test]
fn a_call_with_only_a_radius_keeps_the_last_angles() {
    let angles = json!({"maxRadius": 6, "channel1": 10, "channel2": 20, "channel3": 30, "channel4": 40});
    let (reply, _) = after(&[angles], json!({"maxRadius": 9}));
    assert_eq!(used(&reply), json!([9.0, 10.0, 20.0, 30.0, 40.0]), "{reply}");
}

#[test]
fn the_last_values_carry_over_more_than_one_empty_call() {
    let (reply, _) = after(&[json!({"maxRadius": 12}), json!({})], json!({}));
    assert_eq!(used(&reply)[0], json!(12.0), "{reply}");
}

#[test]
fn another_filter_in_between_keeps_the_last_values() {
    let mut s = doc();
    s.execute(COMMAND, json!({"maxRadius": 12, "channel1": 15})).unwrap();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
    let reply = s.execute(COMMAND, json!({})).unwrap();
    assert_eq!(used(&reply), json!([12.0, 15.0, 162.0, 90.0, 45.0]), "{reply}");
}

#[test]
fn a_call_with_all_five_values_uses_them() {
    let all = json!({"maxRadius": 5, "channel1": 1, "channel2": 2, "channel3": 3, "channel4": 4});
    let (reply, _) = after(&[json!({"maxRadius": 12, "channel1": 50})], all);
    assert_eq!(used(&reply), json!([5.0, 1.0, 2.0, 3.0, 4.0]), "{reply}");
}

/// A played action step that leaves values out keeps the defaults, as before #27341: an action saved before it plays
/// as it did, whatever the session ran last.
#[test]
fn a_played_action_step_keeps_the_defaults() {
    use crate::actions_cmds::{Action, ActionStep, ActionsExt};

    let mut s = doc();
    s.execute(COMMAND, json!({"maxRadius": 12, "channel1": 50})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    s.actions_mut().list.push(Action::new("Saved halftone", vec![ActionStep::new(COMMAND, json!({}))])).unwrap();
    let played = s.execute("actions.play", json!({"action": "Saved halftone"})).unwrap();
    assert!(played.get("failed").is_none_or(Value::is_null), "{played}");
    let defaults = json!({"maxRadius": 8, "channel1": 108, "channel2": 162, "channel3": 90, "channel4": 45});
    let (_, expected) = after(&[], defaults);
    assert_eq!(pixels(&s), expected, "the same pixels as the defaults");
}

/// A Color Halftone run inside a played action is the session's last run, though the journal keeps only the
/// `actions.play` entry: a scripted call after it repeats its radius.
#[test]
fn a_run_inside_a_played_action_becomes_the_last_run() {
    use crate::actions_cmds::{Action, ActionStep, ActionsExt};

    let mut s = doc();
    s.actions_mut().list.push(Action::new("Radius 20", vec![ActionStep::new(COMMAND, json!({"maxRadius": 20, "channel1": 33}))])).unwrap();
    s.execute("actions.play", json!({"action": "Radius 20"})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    let reply = s.execute(COMMAND, json!({})).unwrap();
    assert_eq!(used(&reply), json!([20.0, 33.0, 162.0, 90.0, 45.0]), "{reply}");
}

/// Last Filter repeats the run its journal entry stands for, whatever Color Halftone ran since, even when that run was
/// a first one that left values out.
#[test]
fn last_filter_repeats_a_first_sparse_run_with_its_own_values() {
    use crate::actions_cmds::{Action, ActionStep, ActionsExt};

    let mut s = doc();
    s.execute(COMMAND, json!({"maxRadius": 12})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    s.actions_mut().list.push(Action::new("Other", vec![ActionStep::new(COMMAND, json!({"maxRadius": 20, "channel1": 33}))])).unwrap();
    // A Conditional stands for its branch in the journal, so its run isn't there for Last Filter to pick.
    s.execute("actions.conditional", json!({"if": "always", "then": "Other"})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    let reply = s.execute("filter.lastFilter", json!({})).unwrap();
    assert_eq!(used(&reply)[0], json!(12.0), "{reply}");
    assert_eq!(used(&reply)[1], json!(108.0), "{reply}");
}

/// Record Again runs a step that leaves values out as playback will: with the defaults, not with the session's last
/// run, so the document and the saved step agree.
#[test]
fn record_again_runs_the_step_as_it_will_play() {
    use crate::actions_cmds::{Action, ActionStep, ActionsExt};

    let mut s = doc();
    s.execute(COMMAND, json!({"maxRadius": 12, "channel1": 50})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    s.actions_mut().list.push(Action::new("Again", vec![ActionStep::new(COMMAND, json!({"maxRadius": 6}))])).unwrap();
    s.execute("actions.recordAgain", json!({"action": "Again", "step": 0, "params": {"maxRadius": 9}})).unwrap();
    let recorded = pixels(&s);
    s.execute("edit.undo", json!({})).unwrap();
    let played = s.execute("actions.play", json!({"action": "Again"})).unwrap();
    assert!(played.get("failed").is_none_or(Value::is_null), "{played}");
    assert_eq!(pixels(&s), recorded, "the saved step plays as the run Record Again made");
}

/// autocraft-bot on #27741: a droplet with Destination None plays its saved Color Halftone step in the live session,
/// and that step, like a played one, keeps the defaults for the values it leaves out.
#[test]
fn a_droplet_step_keeps_the_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("ramp.png").to_string_lossy().into_owned();
    crate::file_cmds::save_doc(&doc().active().unwrap().doc, &input, None).unwrap();
    let droplet = dir.path().join("Halftone").to_string_lossy().into_owned();
    let made = crate::session()
        .execute("file.automate.createDroplet", json!({"path": droplet, "steps": [[COMMAND, {}]], "destination": "none", "shim": false}))
        .unwrap();
    let mut s = crate::session();
    use crate::preset_store::PresetStoreExt;
    s.attach_preset_store(crate::preset_store::open(Box::new(crate::preset_store::MemBackend::default())));
    s.execute("file.new", json!({"width": 48, "height": 32})).unwrap();
    s.execute(COMMAND, json!({"maxRadius": 12})).unwrap();
    let ran = s.execute("file.automate.runDroplet", json!({"droplet": made["path"], "input": [&input]})).unwrap();
    assert_eq!(ran["errors"], json!([]), "{ran}");
    // The same droplet in a fresh session, which has no last run: its step takes the defaults.
    let mut t = crate::session();
    t.attach_preset_store(crate::preset_store::open(Box::new(crate::preset_store::MemBackend::default())));
    t.execute("file.automate.runDroplet", json!({"droplet": made["path"], "input": [&input]})).unwrap();
    let defaults = pixels(&t);
    t.execute("edit.undo", json!({})).unwrap();
    t.execute(COMMAND, json!({"maxRadius": 12})).unwrap();
    assert_ne!(pixels(&t), defaults, "radius 12 gives other pixels");
    assert_eq!(pixels(&s), defaults, "the droplet's step uses the defaults, not the session's last radius");
}

/// A policy that accepts a call as asked and refuses a value filled into it refuses before anything changes: a
/// floating selection stays floating, with no History step (coderabbitai on #27741).
#[test]
fn a_refused_filled_value_leaves_a_floating_selection_floating() {
    fn no_radius_12(id: &str, params: &Value) -> crate::Result<()> {
        if id == COMMAND && params["maxRadius"].as_f64() == Some(12.0) {
            return Err(crate::EngineError::Other("radius 12 is not allowed".into()));
        }
        Ok(())
    }

    let mut s = doc();
    s.execute(COMMAND, json!({"maxRadius": 12})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 4, "y": 4, "width": 8, "height": 8})).unwrap();
    s.execute("select.float", json!({"dx": 2})).unwrap();
    let before = (s.active().unwrap().revision, s.journal.len());
    s.authorize = Some(no_radius_12);
    let error = s.execute(COMMAND, json!({})).unwrap_err();
    assert!(error.to_string().contains("radius 12 is not allowed"), "{error}");
    let st = s.active().unwrap();
    assert!(crate::float_cmds::floating(st).is_some(), "the piece still floats");
    assert_eq!((st.revision, s.journal.len()), before, "nothing dropped or recorded");
}

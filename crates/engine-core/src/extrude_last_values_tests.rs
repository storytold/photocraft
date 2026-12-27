//! #29822: Extrude run without some of its settings takes them from its last run, as in the reference application.

use serde_json::{Value, json};

use crate::Session;
use crate::actions_cmds::{Action, ActionStep, ActionsExt};

const EXTRUDE: &str = "filter.stylize.extrude";
const SCRIPTED: &str = r#"{"type":"pyramids","size":16,"depth":20,"depthMode":"levelBased","maskIncompleteBlocks":true}"#;

/// A layer of clouds, on which other blocks give other pixels.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("filter.render.clouds", json!({"seed": 3})).unwrap();
    s
}

fn scripted() -> Value {
    serde_json::from_str(SCRIPTED).unwrap()
}

/// Runs `id` with `params` (Extrude with seed 7 unless they name one), then undoes it: the reply's filter and the
/// pixels.
fn run(s: &mut Session, id: &str, mut params: Value) -> (Value, Vec<f32>) {
    if id == EXTRUDE && params.get("seed").is_none() {
        params["seed"] = json!(7);
    }
    let reply = s.execute(id, params.clone()).unwrap_or_else(|e| panic!("{id} {params}: {e}"));
    let st = s.active().unwrap();
    let pixels = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(st.doc.bounds());
    s.execute("edit.undo", json!({})).unwrap();
    (reply["filter"].clone(), pixels)
}

/// The settings in a reply, without the seed.
fn settings(filter: &Value) -> Value {
    let mut out = filter.clone();
    if let Some(m) = out.as_object_mut() {
        m.remove("seed");
    }
    out
}

fn expected(kind: &str, size: f64, depth: f64, level_based: bool, solid_front: bool, mask_incomplete: bool) -> Value {
    json!({"filter": "extrude", "kind": kind, "size": size, "depth": depth, "levelBased": level_based, "solidFront": solid_front, "maskIncomplete": mask_incomplete})
}

#[test]
fn a_run_without_settings_uses_the_last_ones_and_the_defaults_before_any() {
    let mut s = session();
    assert_eq!(settings(&run(&mut s, EXTRUDE, json!({})).0), expected("blocks", 30.0, 30.0, false, false, false), "no earlier run");
    let (_, scripted_pixels) = run(&mut s, EXTRUDE, scripted());
    let (filter, pixels) = run(&mut s, EXTRUDE, json!({}));
    assert_eq!(settings(&filter), expected("pyramids", 16.0, 20.0, true, false, true));
    assert!(pixels == scripted_pixels, "the run without settings draws as the scripted one");
    assert_eq!(run(&mut s, "filter.lastFilter", json!({})), (filter, scripted_pixels), "Last Filter after the run without settings");
}

#[test]
fn a_run_with_some_values_takes_the_others_from_the_last_run() {
    let mut s = session();
    run(&mut s, EXTRUDE, scripted());
    assert_eq!(settings(&run(&mut s, EXTRUDE, json!({"size": 40})).0), expected("pyramids", 40.0, 20.0, true, false, true));
    assert_eq!(settings(&run(&mut s, EXTRUDE, json!({"solidFrontFaces": true})).0), expected("pyramids", 40.0, 20.0, true, true, true));
}

#[test]
fn another_filter_in_between_does_not_change_the_last_values() {
    let mut s = session();
    run(&mut s, EXTRUDE, scripted());
    assert_eq!(run(&mut s, "filter.stylize.tiles", json!({"seed": 1})).0["count"], json!(10), "Tiles keeps its own default");
    assert_eq!(settings(&run(&mut s, EXTRUDE, json!({})).0), expected("pyramids", 16.0, 20.0, true, false, true));
}

#[test]
fn a_refused_run_and_the_seed_are_not_remembered() {
    let mut s = session();
    let mut seeded = scripted();
    seeded["seed"] = json!(9);
    s.execute(EXTRUDE, seeded).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    s.execute("layer.setProps", json!({"locks": {"pixels": true}})).unwrap();
    s.execute(EXTRUDE, json!({"type": "blocks", "size": 3, "depth": 3})).expect_err("the layer is locked");
    s.execute("layer.setProps", json!({"locks": {"pixels": false}})).unwrap();
    let reply = s.execute(EXTRUDE, json!({})).unwrap();
    assert_eq!(settings(&reply["filter"]), expected("pyramids", 16.0, 20.0, true, false, true));
    assert_eq!(reply["filter"]["seed"], json!(0));
}

/// Not measured, so it stays: a step that holds no settings plays with the defaults.
#[test]
fn a_played_step_without_settings_keeps_the_defaults() {
    let mut s = session();
    let (_, defaults) = run(&mut s, EXTRUDE, json!({"type": "blocks", "size": 30, "depth": 30, "depthMode": "random"}));
    run(&mut s, EXTRUDE, scripted());
    s.actions_mut().list.push(Action::new("Blocks", vec![ActionStep::new(EXTRUDE, json!({"seed": 7}))])).unwrap();
    assert!(run(&mut s, "actions.play", json!({"action": "Blocks"})).1 == defaults);
}

/// Record Again with a step that leaves settings out runs with the last run's values, so the step it saves holds them
/// too, and playing it later draws the same pixels as the Record Again run.
#[test]
fn a_step_recorded_again_without_settings_holds_and_plays_the_values_that_ran() {
    let cases = [
        (EXTRUDE, scripted(), json!({"type": "blocks", "size": 8, "depth": 5, "depthMode": "random", "maskIncompleteBlocks": false})),
        ("filter.stylize.wind", json!({"method": "stagger", "direction": "fromLeft"}), json!({"method": "blast", "direction": "fromRight"})),
    ];
    for (id, last, between) in cases {
        let mut s = session();
        run(&mut s, id, last.clone());
        s.actions_mut().list.push(Action::new("Again", vec![ActionStep::new(id, json!({"seed": 7}))])).unwrap();
        s.execute("actions.recordAgain", json!({"action": "Again", "step": 0, "params": {"seed": 7}})).unwrap();
        let st = s.active().unwrap();
        let recorded = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(st.doc.bounds());
        s.execute("edit.undo", json!({})).unwrap();
        let step = s.actions().list.actions()[0].steps[0].params.clone();
        for key in last.as_object().unwrap().keys() {
            assert_eq!(step.get(key), last.get(key), "{id}: the saved step holds {key}: {step}");
        }
        // Another run in between, with other values, must not change what the step plays: it plays the values it holds,
        // not the ones remembered last.
        run(&mut s, id, between);
        let played = run(&mut s, "actions.play", json!({"action": "Again"})).1;
        assert!(played == recorded, "{id}: the played step draws as the Record Again run");
    }
}

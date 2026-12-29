//! #31661: Pointillize without a cell size runs with the size of its last run, as in the reference application.

use serde_json::{Value, json};

use crate::Session;
use crate::actions_cmds::{Action, ActionStep, ActionsExt};
use crate::tests::controlled_draws;

const POINTILLIZE: &str = "filter.pixelate.pointillize";

/// A layer of clouds, on which cells of another size give other pixels.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("filter.render.clouds", json!({"seed": 3})).unwrap();
    s
}

/// Runs `id` with `params` (Pointillize with seed 7 unless they name one), then undoes it: the reply's filter and the
/// pixels.
fn run(s: &mut Session, id: &str, mut params: Value) -> (Value, Vec<f32>) {
    if id == POINTILLIZE && params.get("seed").is_none() {
        params["seed"] = json!(7);
    }
    let reply = s.execute(id, params.clone()).unwrap_or_else(|e| panic!("{id} {params}: {e}"));
    let st = s.active().unwrap();
    let pixels = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(st.doc.bounds());
    s.execute("edit.undo", json!({})).unwrap();
    (reply["filter"].clone(), pixels)
}

#[test]
fn a_run_without_a_size_uses_the_last_one_and_5_before_any_run() {
    let mut s = session();
    let (first, _) = run(&mut s, POINTILLIZE, json!({}));
    assert_eq!(first["cellSize"], json!(5.0), "no earlier run");
    let (_, at_25) = run(&mut s, POINTILLIZE, json!({"cellSize": 25}));
    let (filter, pixels) = run(&mut s, POINTILLIZE, json!({}));
    assert_eq!(filter["cellSize"], json!(25.0));
    assert!(pixels == at_25, "the run without a size draws as the one with 25");
    // Another filter in between does not change it, and keeps its own default.
    assert_eq!(run(&mut s, "filter.pixelate.crystallize", json!({"seed": 1})).0["cellSize"], json!(10.0));
    assert_eq!(run(&mut s, POINTILLIZE, json!({})).0["cellSize"], json!(25.0), "after another filter");
}

#[test]
fn neither_the_seed_nor_the_background_colour_is_remembered() {
    let _draws = controlled_draws::start(100);
    let mut s = session();
    let (first, _) = run(&mut s, POINTILLIZE, json!({}));
    s.execute(POINTILLIZE, json!({"cellSize": 12, "seed": 9, "background": [1.0, 0.0, 0.0]})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    let reply = s.execute(POINTILLIZE, json!({})).unwrap();
    let filter = &reply["filter"];
    assert_eq!((&filter["cellSize"], &filter["background"]), (&json!(12.0), &first["background"]));
    let seed = filter["seed"].as_u64().expect("the run's seed");
    assert_ne!(seed, 9, "the earlier run's seed is not remembered");
    assert_ne!(seed, 0, "a run without a seed draws a fresh nonzero seed (#31653)");
}

#[test]
fn a_failed_run_is_not_remembered() {
    let mut s = session();
    run(&mut s, POINTILLIZE, json!({"cellSize": 25}));
    s.execute("layer.setProps", json!({"locks": {"pixels": true}})).unwrap();
    s.execute(POINTILLIZE, json!({"cellSize": 40})).expect_err("the layer is locked");
    s.execute("layer.setProps", json!({"locks": {"pixels": false}})).unwrap();
    assert_eq!(run(&mut s, POINTILLIZE, json!({})).0["cellSize"], json!(25.0));
}

/// Not measured, so it stays: a step that holds no size, from an older or an imported action, plays at 5.
#[test]
fn a_played_step_without_a_size_still_runs_at_5() {
    let mut s = session();
    let (_, at_5) = run(&mut s, POINTILLIZE, json!({"cellSize": 5}));
    run(&mut s, POINTILLIZE, json!({"cellSize": 25}));
    s.actions_mut().list.push(Action::new("Dots", vec![ActionStep::new(POINTILLIZE, json!({"seed": 7}))])).unwrap();
    assert!(run(&mut s, "actions.play", json!({"action": "Dots"})).1 == at_5);
}

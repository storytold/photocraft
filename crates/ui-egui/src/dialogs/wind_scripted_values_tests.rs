//! #32465: Wind run without some of its settings takes them from its last run, as in the reference application.
//! Engine half only: the values the dialog opens with are not part of these tests.

use photocraft_engine::Session;
use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};
use serde_json::{Value, json};

const WIND: &str = "filter.stylize.wind";

/// A layer of clouds, on which every method and direction gives other pixels.
fn session() -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("filter.render.clouds", json!({"seed": 3})).unwrap();
    s
}

/// Runs `id` with `params` (Wind with seed 7 unless they name one), then undoes it: the reply's filter and the pixels.
fn run(s: &mut Session, id: &str, mut params: Value) -> (Value, Vec<f32>) {
    if id == WIND && params.get("seed").is_none() {
        params["seed"] = json!(7);
    }
    let reply = s.execute(id, params.clone()).unwrap_or_else(|e| panic!("{id} {params}: {e}"));
    let st = s.active().unwrap();
    let pixels = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(st.doc.bounds());
    s.execute("edit.undo", json!({})).unwrap();
    (reply["filter"].clone(), pixels)
}

fn settings(filter: &Value) -> (Value, Value) {
    (filter["method"].clone(), filter["fromRight"].clone())
}

#[test]
fn a_run_without_settings_uses_the_last_ones_and_wind_from_the_right_before_any() {
    let mut s = session();
    assert_eq!(settings(&run(&mut s, WIND, json!({})).0), (json!("wind"), json!(true)), "no earlier run");
    let (_, stagger_left) = run(&mut s, WIND, json!({"method": "stagger", "direction": "fromLeft"}));
    let (filter, pixels) = run(&mut s, WIND, json!({}));
    assert_eq!(settings(&filter), (json!("stagger"), json!(false)));
    assert!(pixels == stagger_left, "the run without settings draws as the last one");
    // A method alone keeps the stored direction.
    assert_eq!(settings(&run(&mut s, WIND, json!({"method": "blast"})).0), (json!("blast"), json!(false)));
    assert_eq!(settings(&run(&mut s, "filter.lastFilter", json!({})).0), (json!("blast"), json!(false)), "Last Filter");
    // Neither the seed of a run nor another filter in between changes what comes next.
    s.execute(WIND, json!({"method": "stagger", "direction": "fromLeft", "seed": 9})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(run(&mut s, "filter.stylize.tiles", json!({"seed": 1})).0["count"], json!(10), "Tiles keeps its own default");
    let reply = s.execute(WIND, json!({})).unwrap();
    assert_eq!((settings(&reply["filter"]), &reply["filter"]["seed"]), ((json!("stagger"), json!(false)), &json!(0)));
}

#[test]
fn a_refused_run_changes_nothing_and_a_played_step_without_settings_keeps_the_defaults() {
    let mut s = session();
    run(&mut s, WIND, json!({"method": "stagger", "direction": "fromLeft"}));
    s.execute("layer.setProps", json!({"locks": {"pixels": true}})).unwrap();
    s.execute(WIND, json!({"method": "blast", "direction": "fromRight"})).expect_err("the layer is locked");
    s.execute("layer.setProps", json!({"locks": {"pixels": false}})).unwrap();
    assert_eq!(settings(&run(&mut s, WIND, json!({})).0), (json!("stagger"), json!(false)));
    // Not measured, so it stays: a step that holds no settings plays as Wind from the right.
    let (_, defaults) = run(&mut s, WIND, json!({"method": "wind", "direction": "fromRight"}));
    run(&mut s, WIND, json!({"method": "stagger", "direction": "fromLeft"}));
    s.actions_mut().list.push(Action::new("Gust", vec![ActionStep::new(WIND, json!({"seed": 7}))])).unwrap();
    assert!(run(&mut s, "actions.play", json!({"action": "Gust"})).1 == defaults);
}

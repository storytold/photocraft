//! #32176: Tiles run without some of its settings takes them from its last run, as in the reference application.
//! Engine half only: the values the dialog opens with are not part of these tests.

use photocraft_engine::Session;
use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};
use serde_json::{Value, json};

const TILES: &str = "filter.stylize.tiles";

/// A layer of clouds, on which other tiles give other pixels.
fn session() -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("filter.render.clouds", json!({"seed": 3})).unwrap();
    s
}

/// Runs `id` with `params` (Tiles with seed 7 unless they name one), then undoes it: the reply's filter and the pixels.
fn run(s: &mut Session, id: &str, mut params: Value) -> (Value, Vec<f32>) {
    if id == TILES && params.get("seed").is_none() {
        params["seed"] = json!(7);
    }
    let reply = s.execute(id, params.clone()).unwrap_or_else(|e| panic!("{id} {params}: {e}"));
    let st = s.active().unwrap();
    let pixels = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(st.doc.bounds());
    s.execute("edit.undo", json!({})).unwrap();
    (reply["filter"].clone(), pixels)
}

fn settings(filter: &Value) -> (Value, Value, Value) {
    (filter["count"].clone(), filter["maxOffset"].clone(), filter["fill"].clone())
}

#[test]
fn a_run_without_settings_uses_the_last_ones_and_10_10_background_before_any() {
    let mut s = session();
    let (first, _) = run(&mut s, TILES, json!({}));
    assert_eq!(settings(&first), (json!(10), json!(10.0), json!("background")), "no earlier run");
    let (_, scripted) = run(&mut s, TILES, json!({"count": 20, "maxOffset": 50, "fill": "inverse"}));
    let (filter, pixels) = run(&mut s, TILES, json!({}));
    assert_eq!(settings(&filter), (json!(20), json!(50.0), json!("inverse")));
    assert!(pixels == scripted, "the run without settings draws as the last one");
    // Some values alone take the others from the last run.
    assert_eq!(settings(&run(&mut s, TILES, json!({"count": 5})).0), (json!(5), json!(50.0), json!("inverse")));
    assert_eq!(settings(&run(&mut s, "filter.lastFilter", json!({})).0), (json!(5), json!(50.0), json!("inverse")), "Last Filter");
    // The colours and the seed of a run are not remembered: the next run takes the current colours.
    let red_green = json!({"count": 5, "foreground": [1.0, 0.0, 0.0], "background": [0.0, 1.0, 0.0], "seed": 9});
    s.execute(TILES, red_green).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    // Another filter in between keeps its own default and does not change Tiles' last values.
    assert_eq!(run(&mut s, "filter.stylize.wind", json!({"seed": 1})).0["method"], json!("wind"), "Wind keeps its own default");
    let reply = s.execute(TILES, json!({})).unwrap();
    let filter = &reply["filter"];
    assert_eq!(settings(filter), (json!(5), json!(50.0), json!("inverse")));
    assert_eq!((&filter["foreground"], &filter["background"], &filter["seed"]), (&first["foreground"], &first["background"], &json!(0)));
}

#[test]
fn a_refused_run_changes_nothing_and_a_played_step_without_settings_keeps_the_defaults() {
    let mut s = session();
    run(&mut s, TILES, json!({"count": 20, "maxOffset": 50, "fill": "inverse"}));
    s.execute("layer.setProps", json!({"locks": {"pixels": true}})).unwrap();
    s.execute(TILES, json!({"count": 3, "maxOffset": 3, "fill": "unaltered"})).expect_err("the layer is locked");
    s.execute("layer.setProps", json!({"locks": {"pixels": false}})).unwrap();
    assert_eq!(settings(&run(&mut s, TILES, json!({})).0), (json!(20), json!(50.0), json!("inverse")));
    // Not measured, so it stays: a step that holds no settings plays with 10, 10 and the background colour.
    let (_, defaults) = run(&mut s, TILES, json!({"count": 10, "maxOffset": 10, "fill": "background"}));
    run(&mut s, TILES, json!({"count": 20, "maxOffset": 50, "fill": "inverse"}));
    s.actions_mut().list.push(Action::new("Tile", vec![ActionStep::new(TILES, json!({"seed": 7}))])).unwrap();
    assert!(run(&mut s, "actions.play", json!({"action": "Tile"})).1 == defaults);
}

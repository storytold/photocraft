//! #30880: Mezzotint run without a type uses the type of its last run, as in the reference application. Engine half
//! only: the type the dialog opens with is not part of these tests.

use photocraft_engine::Session;
use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};
use serde_json::{Value, json};

const MEZZOTINT: &str = "filter.pixelate.mezzotint";

/// A layer of clouds, on which every type gives other pixels.
fn session() -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("filter.render.clouds", json!({"seed": 3})).unwrap();
    s
}

/// Runs `id` with `params` (Mezzotint with seed 7 unless they name one), then undoes it: the reply's filter and the
/// pixels.
fn run(s: &mut Session, id: &str, mut params: Value) -> (Value, Vec<f32>) {
    if id == MEZZOTINT && params.get("seed").is_none() {
        params["seed"] = json!(7);
    }
    let reply = s.execute(id, params.clone()).unwrap_or_else(|e| panic!("{id} {params}: {e}"));
    let st = s.active().unwrap();
    let pixels = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(st.doc.bounds());
    s.execute("edit.undo", json!({})).unwrap();
    (reply["filter"].clone(), pixels)
}

#[test]
fn a_run_without_a_type_uses_the_last_one_and_fine_dots_before_any() {
    let mut s = session();
    assert_eq!(run(&mut s, MEZZOTINT, json!({})).0["kind"], json!("fineDots"), "nothing used yet");
    // As after OK with Medium Lines: the dialog runs the filter with its type.
    let (_, medium_lines) = run(&mut s, MEZZOTINT, json!({"type": "mediumLines"}));
    let (filter, pixels) = run(&mut s, MEZZOTINT, json!({}));
    assert_eq!(filter["kind"], json!("mediumLines"));
    assert!(pixels == medium_lines, "the run without a type draws as the last one");
    run(&mut s, MEZZOTINT, json!({"type": "coarseDots"}));
    assert_eq!(run(&mut s, MEZZOTINT, json!({})).0["kind"], json!("coarseDots"));
    // The seed is not remembered, and another filter in between keeps its own default.
    s.execute(MEZZOTINT, json!({"type": "longStrokes", "seed": 9})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(run(&mut s, "filter.pixelate.pointillize", json!({"seed": 1})).0["cellSize"], json!(5.0), "Pointillize keeps its own default");
    let reply = s.execute(MEZZOTINT, json!({})).unwrap();
    assert_eq!((&reply["filter"]["kind"], &reply["filter"]["seed"]), (&json!("longStrokes"), &json!(0)));
}

#[test]
fn a_failed_run_stores_nothing_and_a_played_step_without_a_type_keeps_fine_dots() {
    let mut s = session();
    run(&mut s, MEZZOTINT, json!({"type": "coarseDots"}));
    s.execute("layer.setProps", json!({"locks": {"pixels": true}})).unwrap();
    s.execute(MEZZOTINT, json!({"type": "longLines"})).expect_err("the layer is locked");
    s.execute("layer.setProps", json!({"locks": {"pixels": false}})).unwrap();
    assert_eq!(run(&mut s, MEZZOTINT, json!({})).0["kind"], json!("coarseDots"));
    // Not measured, so it stays: a step that holds no type plays as Fine Dots.
    let (_, fine_dots) = run(&mut s, MEZZOTINT, json!({"type": "fineDots"}));
    run(&mut s, MEZZOTINT, json!({"type": "coarseDots"}));
    s.actions_mut().list.push(Action::new("Dots", vec![ActionStep::new(MEZZOTINT, json!({"seed": 7}))])).unwrap();
    assert!(run(&mut s, "actions.play", json!({"action": "Dots"})).1 == fine_dots);
}

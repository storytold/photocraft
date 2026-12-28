//! A scripted Extrude with a value past the dialog's range runs with the closest allowed one, and an action file holds
//! the value it runs with (#29820).

use std::sync::Arc;

use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::actions_cmds::{Action, ActionStep, ActionsExt};
use crate::{EngineError, Session};

const ID: &str = "filter.stylize.extrude";

/// A layer with a sloping tone, so that both size and depth change the result.
fn session(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 48, "height": 36, "depth": depth})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("pattern", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for x in 0..48 {
            let tone = x as f32 / 48.0;
            surface.fill_rect(Rect::new(x, 0, x + 1, 36), &[tone, 1.0 - tone, 0.5, 1.0]);
        }
        Ok(())
    })
    .unwrap();
    s
}

/// The filter the reply says ran, and the layer's pixels after it. The depth follows the tone, not a random number.
fn run(size: i32, depth: i32) -> (Value, Vec<f32>) {
    let mut s = session(8);
    let reply = s.execute(ID, json!({"size": size, "depth": depth, "depthMode": "levelBased"})).unwrap_or_else(|e| panic!("{size}, {depth}: {e}"));
    let st = s.active().unwrap();
    let pixels = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(Rect::new(0, 0, 48, 36));
    (reply["filter"].clone(), pixels)
}

#[test]
fn a_value_out_of_range_runs_as_the_closest_allowed_one() {
    for ((size, depth), (used_size, used_depth)) in [((1, 30), (2, 30)), ((256, 30), (255, 30)), ((8, 0), (8, 1)), ((8, 256), (8, 255)), ((8, 1000), (8, 255))]
    {
        let (given, used) = (run(size, depth), run(used_size, used_depth));
        assert!(!given.0.is_null(), "the reply names the filter");
        assert_eq!(given, used, "size {size}, depth {depth}");
    }
    // The limits themselves differ, so the runs above cannot agree by ignoring the values.
    assert_ne!(run(2, 30).1, run(255, 30).1);
    assert_ne!(run(8, 1).1, run(8, 255).1);
}

#[test]
fn a_value_that_is_not_a_number_is_refused_and_changes_nothing() {
    let mut s = session(8);
    let doc = s.active().unwrap().doc.clone();
    for key in ["size", "depth"] {
        for value in [json!("big"), json!(true), Value::Null, json!([]), json!({})] {
            let error = s.execute(ID, json!({ key: value })).unwrap_err();
            assert!(matches!(error, EngineError::BadParams { .. }) && error.to_string().contains(key), "{key}: {error}");
            assert!(Arc::ptr_eq(&s.active().unwrap().doc, &doc), "{key}");
        }
    }
}

/// The step that action file "A" plays once saved with `params` and loaded again; `None` when it can't be saved.
fn saved_step(params: Value) -> Option<ActionStep> {
    let mut s = crate::session();
    s.actions_mut().list.push(Action::new("A", vec![ActionStep::new(ID, params)])).unwrap();
    let data = s.execute("actions.save", json!({"action": "A"})).ok()?["data"].clone();
    let mut loaded = crate::session();
    loaded.execute("actions.load", json!({ "data": data })).unwrap();
    Some(loaded.actions().list.actions()[0].steps[0].clone())
}

#[test]
fn an_action_file_holds_the_value_the_step_runs_with() {
    for (given, used) in [
        (json!({"size": 1}), json!({"size": 2})),
        (json!({"size": 256}), json!({"size": 255})),
        (json!({"depth": 0}), json!({"depth": 1})),
        (json!({"depth": 1000}), json!({"depth": 255})),
    ] {
        let step = saved_step(given.clone());
        assert!(step.is_some(), "{given} is saved");
        assert_eq!(step, saved_step(used), "{given}");
    }
    for fraction in [json!({"size": 30.5}), json!({"size": 300.5}), json!({"depth": 0.5})] {
        assert!(saved_step(fraction.clone()).is_none(), "{fraction}");
    }
}

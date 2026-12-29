//! A scripted Wave with a value past the dialog's range runs with the closest allowed one, and an action file holds
//! the value it runs with (#32483).

use std::sync::Arc;

use photocraft_doc::LayerContent;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::actions_cmds::{Action, ActionStep, ActionsExt};
use crate::{EngineError, Session};

const ID: &str = "filter.distort.wave";

/// Each value past the range, and the one that is used. The other settings keep their defaults.
const CASES: [(&str, i32, i32); 8] = [
    ("generators", 0, 1),
    ("wavelengthMin", 0, 1),
    ("wavelengthMin", 999, 998),
    ("wavelengthMax", 1, 2),
    ("wavelengthMax", 1000, 999),
    ("amplitudeMin", 0, 1),
    ("amplitudeMin", 999, 998),
    ("amplitudeMax", 1000, 999),
];

/// A layer with a tone that slopes both ways, so that every displacement changes the result.
fn session(smart: bool) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 48, "height": 36})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("pattern", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for y in 0..36 {
            for x in 0..48 {
                surface.fill_rect(Rect::new(x, y, x + 1, y + 1), &[x as f32 / 48.0, y as f32 / 36.0, 0.5, 1.0]);
            }
        }
        Ok(())
    })
    .unwrap();
    if smart {
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    }
    s
}

/// The filter the reply says ran, and the layer's pixels after it. The seed is the same in every run.
fn run(smart: bool, params: Value) -> (Value, Vec<f32>) {
    let mut s = session(smart);
    let mut params = params;
    params["seed"] = json!(7);
    let reply = s.execute(ID, params.clone()).unwrap_or_else(|e| panic!("{params}: {e}"));
    let st = s.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    let surface = match &layer.content {
        LayerContent::Smart(object) => object.cache.as_ref(),
        _ => layer.surface(),
    };
    (reply["filter"].clone(), surface.unwrap().read_region(Rect::new(0, 0, 48, 36)))
}

#[test]
fn a_value_out_of_range_runs_as_the_closest_allowed_one() {
    for smart in [false, true] {
        let defaults = run(smart, json!({})).1;
        for (key, given, used) in CASES {
            let (given_run, used_run) = (run(smart, json!({ key: given })), run(smart, json!({ key: used })));
            assert!(!given_run.0.is_null(), "the reply names the filter");
            assert!(given_run == used_run, "{key} {given} runs as {used}, smart object {smart}: {} and {}", given_run.0, used_run.0);
            // The value changes the pixels, so the runs above cannot agree by ignoring it.
            assert!(used_run.1 != defaults, "{key} {used}, smart object {smart}");
        }
    }
    assert_eq!(run(false, json!({"generators": 1000})).0["generators"], 999);
    // A fraction past the range is limited too.
    assert!(run(false, json!({"wavelengthMin": 0.5})) == run(false, json!({"wavelengthMin": 1})));
}

#[test]
fn a_value_that_is_not_a_number_is_refused_and_changes_nothing() {
    let mut s = session(false);
    let doc = s.active().unwrap().doc.clone();
    for key in ["generators", "wavelengthMin", "wavelengthMax", "amplitudeMin", "amplitudeMax"] {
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
    for (key, given, used) in CASES {
        let step = saved_step(json!({ key: given })).unwrap_or_else(|| panic!("{key} {given} is saved"));
        assert_eq!((&*step.command, &step.params[key]), (ID, &json!(used)), "{key} {given}");
    }
    // Every generator is drawn (#32441), so each count is written, one past the range as the most there are.
    for (given, used) in [(65, 65), (999, 999), (1000, 999)] {
        assert_eq!(saved_step(json!({ "generators": given })).unwrap().params["generators"], used);
    }
    // A fraction can't be written.
    for refused in [json!({"wavelengthMin": 0.5}), json!({"amplitudeMax": 1000.5})] {
        assert!(saved_step(refused.clone()).is_none(), "{refused}");
    }
}

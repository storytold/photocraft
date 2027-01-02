//! A scripted Dust & Scratches with a value past the dialog's range runs with the closest allowed one (#29584).

use std::sync::Arc;

use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::{EngineError, Session};

const ID: &str = "filter.noise.dustAndScratches";

/// A layer with a stripe that only a large radius removes, and specks that a high threshold keeps.
fn session(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 12, "depth": depth})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("pattern", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(Rect::new(0, 0, 16, 12), &[0.2, 0.6, 0.8, 1.0]);
        surface.fill_rect(Rect::new(6, 0, 10, 12), &[0.7, 0.3, 0.1, 1.0]);
        for (x, y) in [(3, 3), (10, 5), (13, 9)] {
            surface.fill_rect(Rect::new(x, y, x + 1, y + 1), &[1.0, 1.0, 1.0, 1.0]);
        }
        Ok(())
    })
    .unwrap();
    s
}

/// The filter the reply says ran, and the layer's pixels after it.
fn run(params: Value) -> (Value, Vec<f32>) {
    let mut s = session(8);
    let reply = s.execute(ID, params.clone()).unwrap_or_else(|e| panic!("{params}: {e}"));
    let st = s.active().unwrap();
    let pixels = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(Rect::new(0, 0, 16, 12));
    (reply["filter"].clone(), pixels)
}

#[test]
fn a_value_out_of_range_runs_as_the_closest_allowed_one() {
    // The upper radius limit is read from the settings: a layer this small looks the same long before it.
    let settings = |radius| crate::filters::params_for(ID, &json!({"radius": radius})).unwrap();
    assert!(settings(600) == settings(500) && settings(500) != settings(499));
    crate::install().unwrap();
    let mut stored = json!({"radius": 600}).as_object().unwrap().clone();
    crate::filters::clamp_to_limits(ID, &mut stored);
    assert_eq!(stored["radius"].as_f64(), Some(500.0), "the reply and a smart filter hold what runs");
    let limits = [
        (json!({"radius": -3}), json!({"radius": 1})),
        (json!({"radius": 2, "threshold": -5}), json!({"radius": 2, "threshold": 0})),
        (json!({"radius": 2, "threshold": 300}), json!({"radius": 2, "threshold": 255})),
    ]
    .map(|(given, used)| {
        let (given_run, used_run) = (run(given.clone()), run(used.clone()));
        assert!(!given_run.0.is_null(), "the reply names the filter");
        assert_eq!(given_run, used_run, "{given} runs as {used}");
        used_run.1
    });
    // The values change the pixels, so the runs above cannot agree by ignoring them.
    assert_ne!(limits[0], run(json!({"radius": 5})).1);
    assert_ne!(limits[1], limits[2]);
}

#[test]
fn a_value_that_is_not_a_number_is_refused_and_changes_nothing() {
    for depth in [8, 16, 32] {
        let mut s = session(depth);
        let doc = s.active().unwrap().doc.clone();
        for key in ["radius", "threshold"] {
            for value in [json!("big"), json!(true), Value::Null, json!([]), json!({})] {
                let error = s.execute(ID, json!({ key: value })).unwrap_err();
                assert!(matches!(error, EngineError::BadParams { .. }) && error.to_string().contains(key), "{key}: {error}");
                assert!(Arc::ptr_eq(&s.active().unwrap().doc, &doc), "{key}");
            }
        }
    }
}

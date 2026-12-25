//! Scripted Smart Sharpen (#32085), Smart Blur (#32002), Shape Blur (#31921), Tiles (#32175), Mosaic (#31135, #31136),
//! Pointillize (#31660) and Radial Blur (#30151): a value past the documented range runs as the closest allowed one, a cell
//! size and Radial Blur's amount as a whole number, and a smart filter stores what was used.

use std::sync::Arc;

use photocraft_doc::LayerContent;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::{EngineError, Session};

const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 16, y1: 12 };
const SHARPEN: &str = "filter.sharpen.smartSharpen";
const SMART_BLUR: &str = "filter.blur.smartBlur";
const SHAPE_BLUR: &str = "filter.blur.shapeBlur";
const TILES: &str = "filter.stylize.tiles";
const MOSAIC: &str = "filter.pixelate.mosaic";
const POINTILLIZE: &str = "filter.pixelate.pointillize";
const RADIAL_BLUR: &str = "filter.blur.radialBlur";

/// Each filter with parameters as given and as they run.
fn runs() -> Vec<(&'static str, Value, Value)> {
    vec![
        (SHARPEN, json!({"amount": 9999}), json!({"amount": 500})),
        (SHARPEN, json!({"amount": 0.5}), json!({"amount": 1})),
        (SHARPEN, json!({"radius": 999}), json!({"radius": 64})),
        (SHARPEN, json!({"radius": -2}), json!({"radius": 0.1})),
        (SHARPEN, json!({"reduceNoise": -5}), json!({"reduceNoise": 0})),
        (SHARPEN, json!({"reduceNoise": 300}), json!({"reduceNoise": 100})),
        (SMART_BLUR, json!({"radius": 0}), json!({"radius": 0.1})),
        (SMART_BLUR, json!({"radius": -3, "threshold": 60}), json!({"radius": 0.1, "threshold": 60})),
        (SMART_BLUR, json!({"radius": 150, "threshold": 250}), json!({"radius": 100, "threshold": 100})),
        (SMART_BLUR, json!({"radius": 3.7125, "threshold": 0}), json!({"radius": 3.7125, "threshold": 0.1})),
        (SHAPE_BLUR, json!({"radius": 4}), json!({"radius": 5})),
        (SHAPE_BLUR, json!({"radius": -3, "shape": "square"}), json!({"radius": 5, "shape": "square"})),
        (SHAPE_BLUR, json!({}), json!({"radius": 5})),
        (SHAPE_BLUR, json!({"radius": 1001}), json!({"radius": 1000})),
        (TILES, json!({"count": 0, "seed": 5}), json!({"count": 1, "seed": 5})),
        (TILES, json!({"count": -5, "seed": 5}), json!({"count": 1, "seed": 5})),
        (TILES, json!({"count": 100, "seed": 5}), json!({"count": 99, "seed": 5})),
        (TILES, json!({"count": 2, "maxOffset": 0, "seed": 5}), json!({"count": 2, "maxOffset": 1, "seed": 5})),
        (TILES, json!({"count": 2, "maxOffset": 100, "seed": 5}), json!({"count": 2, "maxOffset": 99, "seed": 5})),
        (TILES, json!({"count": 2, "maxOffset": 1000, "seed": 5}), json!({"count": 2, "maxOffset": 99, "seed": 5})),
        (MOSAIC, json!({"cellSize": 0}), json!({"cellSize": 2})),
        (MOSAIC, json!({"cellSize": -5}), json!({"cellSize": 2})),
        (MOSAIC, json!({"cellSize": 201}), json!({"cellSize": 200})),
        (MOSAIC, json!({"cellSize": 2.6}), json!({"cellSize": 2})),
        (MOSAIC, json!({"cellSize": 11.5}), json!({"cellSize": 11})),
        (POINTILLIZE, json!({"cellSize": 0, "seed": 5}), json!({"cellSize": 3, "seed": 5})),
        (POINTILLIZE, json!({"cellSize": 301, "seed": 5}), json!({"cellSize": 300, "seed": 5})),
        (POINTILLIZE, json!({"cellSize": 10.6, "seed": 5}), json!({"cellSize": 11, "seed": 5})),
        (RADIAL_BLUR, json!({"amount": 0}), json!({"amount": 1})),
        (RADIAL_BLUR, json!({"amount": -5}), json!({"amount": 1})),
        (RADIAL_BLUR, json!({"amount": 2.4}), json!({"amount": 2})),
        (RADIAL_BLUR, json!({"amount": 2.6, "method": "zoom"}), json!({"amount": 2, "method": "zoom"})),
        (RADIAL_BLUR, json!({"amount": 150}), json!({"amount": 100})),
        (RADIAL_BLUR, json!({"amount": 40, "centerX": -0.5, "centerY": -0.5}), json!({"amount": 40, "centerX": 0, "centerY": 0})),
        (RADIAL_BLUR, json!({"amount": 40, "centerX": 1.5, "centerY": 0.3}), json!({"amount": 40, "centerX": 1, "centerY": 0.3})),
    ]
}

fn session(smart: bool) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 12})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("pattern", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(CANVAS, &[0.2, 0.6, 0.8, 1.0]);
        surface.fill_rect(Rect::new(6, 2, 10, 9), &[0.7, 0.3, 0.1, 1.0]);
        surface.fill_rect(Rect::new(3, 3, 4, 4), &[0.25, 0.65, 0.85, 1.0]);
        Ok(())
    })
    .unwrap();
    if smart {
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    }
    s
}

/// The filter the reply names and the picture after it.
fn run(id: &str, params: &Value) -> (Value, Vec<[f32; 4]>) {
    let mut s = session(false);
    let reply = s.execute(id, params.clone()).unwrap_or_else(|e| panic!("{id} {params}: {e}"));
    (reply["filter"].clone(), photocraft_compose::flatten(&s.active().unwrap().doc).into_px())
}

#[test]
fn a_value_past_the_range_runs_as_the_closest_allowed_one() {
    for (id, given, used) in runs() {
        let (given_run, used_run) = (run(id, &given), run(id, &used));
        assert!(!given_run.0.is_null(), "{id}: the reply names the filter");
        assert!(given_run == used_run, "{id} {given} runs as {used}: {}", given_run.0);
    }
}

#[test]
fn a_new_smart_filter_stores_the_value_that_was_used() {
    for (id, given, used) in runs() {
        let mut s = session(true);
        s.execute(id, given.clone()).unwrap();
        let st = s.active().unwrap();
        let LayerContent::Smart(smart) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("a smart object") };
        let stored = &smart.smart_filters[0].params;
        for (key, value) in used.as_object().unwrap() {
            assert!(same(&stored[key], value), "{id} {given} stores {stored}");
        }
    }
}

/// Equal, or two notations of one number.
fn same(a: &Value, b: &Value) -> bool {
    a == b || a.as_f64().is_some_and(|number| Some(number) == b.as_f64())
}

/// An action holds what ran as well: a value past the range has no place in an actions file.
#[test]
fn a_recorded_step_holds_the_value_that_was_used_and_can_be_saved() {
    for (id, given, used) in [
        (SHARPEN, json!({"amount": 999}), json!({"amount": 500})),
        (SHAPE_BLUR, json!({"radius": 4}), json!({"radius": 5})),
        (TILES, json!({"count": 2, "maxOffset": 100.5, "seed": 5}), json!({"count": 2, "maxOffset": 99, "seed": 5})),
    ] {
        let mut s = session(false);
        s.execute("actions.record", json!({"name": "A"})).unwrap();
        s.execute(id, given.clone()).unwrap();
        s.execute("actions.stop", json!({})).unwrap();
        let step = s.execute("actions.get", json!({"action": "A"})).unwrap()["steps"][0].clone();
        for (key, value) in used.as_object().unwrap() {
            assert!(same(&step[1][key], value), "{id} {given} is recorded as {step}");
        }
        s.execute("actions.save", json!({"action": "A"})).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
}

/// Without a size Mosaic runs with 2 px, also right after a run with 25.
#[test]
fn a_mosaic_without_a_size_takes_the_smallest_cells() {
    let small = run(MOSAIC, &json!({"cellSize": 2}));
    assert!(small.1 != run(MOSAIC, &json!({"cellSize": 10})).1);
    assert_eq!(run(MOSAIC, &json!({})), small);
    let mut s = session(false);
    s.execute(MOSAIC, json!({"cellSize": 25})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    s.execute(MOSAIC, json!({})).unwrap();
    assert_eq!(photocraft_compose::flatten(&s.active().unwrap().doc).into_px(), small.1);
}

#[test]
fn a_value_that_is_not_a_number_is_refused_and_changes_nothing() {
    let keys = [
        (SHARPEN, "amount"),
        (SHARPEN, "radius"),
        (SHARPEN, "reduceNoise"),
        (SMART_BLUR, "radius"),
        (SMART_BLUR, "threshold"),
        (SHAPE_BLUR, "radius"),
        (TILES, "count"),
        (TILES, "maxOffset"),
        (MOSAIC, "cellSize"),
        (POINTILLIZE, "cellSize"),
        (RADIAL_BLUR, "amount"),
        (RADIAL_BLUR, "centerX"),
        (RADIAL_BLUR, "centerY"),
    ];
    let mut s = session(false);
    let (doc, states) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
    for (id, key) in keys {
        for value in [json!("3"), json!(true), Value::Null, json!([3]), json!({"value": 3})] {
            let error = s.execute(id, json!({key: value})).unwrap_err();
            assert!(matches!(&error, EngineError::BadParams { .. }) && error.to_string().contains(key), "{id} {key} {value}: {error}");
        }
    }
    let st = s.active().unwrap();
    assert!(Arc::ptr_eq(&st.doc, &doc) && st.history.past_len() == states);
}

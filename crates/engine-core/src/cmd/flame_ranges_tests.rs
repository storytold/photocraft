//! #30277: Flame opens with the reference defaults (several flames in one direction, Length 100, Width 70, Angle 0,
//! Interval 30, Turbulent 15, Jag 0, Opacity 25, Flame Lines 10, Bottom Alignment 30) and takes the reference ranges
//! (Length 20 to 1000, Width 5 to 1000, Angle 0 to 360, Interval 10 to 200, Flame Lines 2 to 30). A recorded or
//! scripted step with a value the old ranges allowed still plays, with the closest value of the new range; a negative
//! Angle keeps its direction.

use serde_json::{Value, json};

use crate::Session;
use crate::param_schema::DefaultValue;

const ID: &str = "filter.render.flame";

/// A 160 x 120 RGB document with a transparent pixel layer.
fn doc() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 160, "height": 120, "mode": "rgb", "depth": 8})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s
}

/// The active layer's pixels after one run of Flame with `params`, and the reply.
fn run(params: Value) -> (Vec<f32>, Value) {
    let mut s = doc();
    let reply = s.execute(ID, params).unwrap_or_else(|e| panic!("Flame refused: {e}"));
    let st = s.active().unwrap();
    let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    (surface.read_region(st.doc.bounds()), reply)
}

fn pixels(params: Value) -> Vec<f32> {
    run(params).0
}

#[test]
fn the_parameter_text_documents_the_reference_defaults_and_ranges() {
    crate::install().unwrap();
    let spec = crate::commands::find(ID).unwrap();
    let schema = crate::param_schema::of(spec).unwrap();
    let want = [
        ("length", 20.0, 1000.0, 100.0),
        ("width", 5.0, 1000.0, 70.0),
        ("angle", 0.0, 360.0, 0.0),
        ("interval", 10.0, 200.0, 30.0),
        ("turbulent", 0.0, 100.0, 15.0),
        ("jag", 0.0, 100.0, 0.0),
        ("opacity", 0.0, 100.0, 25.0),
        ("flameLines", 2.0, 30.0, 10.0),
        ("flameBottomAlignment", 0.0, 100.0, 30.0),
    ];
    for (key, min, max, default) in want {
        let p = schema.param(key).unwrap_or_else(|| panic!("no `{key}`"));
        assert_eq!(p.range(), Some((min, max)), "{key} range");
        assert_eq!(p.default(), Some(&DefaultValue::Num(default)), "{key} default");
    }
    let kind = schema.param("flameType").unwrap().default();
    assert_eq!(kind, Some(&DefaultValue::Symbol("multipleFlamesOneDirection".into())), "Flame Type default");
}

#[test]
fn a_call_without_values_draws_the_reference_defaults() {
    let explicit = json!({
        "flameType": "multipleFlamesOneDirection", "length": 100, "width": 70, "angle": 0, "interval": 30, "turbulent": 15,
        "jag": 0, "opacity": 25, "flameLines": 10, "flameBottomAlignment": 30,
        "randomizeLength": false, "adjustIntervalForLoops": true, "useCustomColor": false
    });
    assert!(pixels(json!({})) == pixels(explicit));
    // The old defaults draw something else, so the check above can fail.
    let old = json!({"flameType": "oneFlameAlongPath", "length": 150, "width": 40, "interval": 60, "turbulent": 25, "jag": 25,
        "opacity": 75, "flameLines": 20, "flameBottomAlignment": 20});
    assert!(pixels(json!({})) != pixels(old));
}

#[test]
fn a_step_below_a_new_minimum_runs_with_the_closest_value() {
    for (key, old, closest) in [("length", 10, 20), ("width", 1, 5), ("interval", 3, 10), ("flameLines", 1, 2)] {
        let (a, reply) = run(json!({key: old}));
        assert!(reply["primitives"].as_u64().unwrap() > 0, "{key} {old}");
        assert!(a == pixels(json!({key: closest})), "{key} {old} plays as {closest}");
    }
}

#[test]
fn a_step_above_a_new_maximum_runs_with_the_closest_value() {
    for (key, old, closest) in [("interval", 1000, 200), ("interval", 250, 200), ("flameLines", 50, 30), ("flameLines", 100, 30)] {
        assert!(pixels(json!({key: old})) == pixels(json!({key: closest})), "{key} {old} plays as {closest}");
    }
}

#[test]
fn a_negative_angle_keeps_its_direction() {
    for angle in [-180, -90, -45, -1] {
        let one_direction = |a: i32| json!({"flameType": "multipleFlamesOneDirection", "angle": a});
        let recorded = pixels(one_direction(angle));
        assert!(recorded == pixels(one_direction(angle + 360)), "{angle} points as {}", angle + 360);
        assert!(recorded.iter().any(|v| *v > 0.0), "{angle} draws");
    }
    // The angle does change the picture, so the equality above is not trivial.
    let at = |a: i32| pixels(json!({"flameType": "multipleFlamesOneDirection", "angle": a}));
    assert!(at(-90) != at(90));
}

#[test]
fn the_new_ranges_still_refuse_what_they_refused_before() {
    let mut s = doc();
    for (key, value) in [("length", json!("big")), ("width", json!(true)), ("angle", json!("up")), ("interval", Value::Null), ("flameLines", json!([]))] {
        assert!(s.execute(ID, json!({key: value})).is_err(), "{key}");
    }
    // Opacity keeps its own range.
    assert!(s.execute(ID, json!({"opacity": 101})).is_err());
    assert!(s.execute(ID, json!({"length": 20, "width": 5, "angle": 360, "interval": 200, "flameLines": 30})).is_ok());
}

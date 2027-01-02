//! #30279: Flame has an Arrangement field (1 to 100, default 1) that picks a fixed arrangement per
//! value while keeping the legacy `seed` parameter working for recorded steps.

use photocraft_geom::Rect;
use serde_json::{Value, json};

const CMD: &str = "filter.render.flame";

fn render(params: Value) -> Vec<f32> {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 80, "height": 60})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute(CMD, params).unwrap();
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().read_region(Rect::new(0, 0, 80, 60))
}

#[test]
fn different_arrangements_draw_different_pictures_and_same_repeats() {
    let default = render(json!({}));
    let arr1 = render(json!({"arrangement": 1}));
    let arr2 = render(json!({"arrangement": 2}));
    let arr50 = render(json!({"arrangement": 50}));
    let arr100 = render(json!({"arrangement": 100}));

    assert_eq!(arr1, default, "default arrangement (1) matches omitting arrangement");
    assert_eq!(arr50, render(json!({"arrangement": 50})), "same arrangement repeats the same pixels");
    assert_ne!(arr1, arr2, "arrangement 1 and 2 draw different pictures");
    assert_ne!(arr2, arr50, "arrangement 2 and 50 draw different pictures");
    assert_ne!(arr50, arr100, "arrangement 50 and 100 draw different pictures");
}

#[test]
fn legacy_seed_keeps_working_and_takes_precedence_over_arrangement() {
    let seed0 = render(json!({"seed": 0}));
    let seed5 = render(json!({"seed": 5}));
    let arr1 = render(json!({"arrangement": 1}));
    let arr6 = render(json!({"arrangement": 6}));

    assert_eq!(seed0, arr1, "seed 0 matches default arrangement 1");
    assert_eq!(seed5, arr6, "seed 5 matches arrangement 6");
    assert_ne!(seed0, seed5, "seed 5 still changes the picture");
    assert_eq!(render(json!({"arrangement": 10, "seed": 5})), seed5, "explicit seed still wins when both seed and arrangement are given");
}

#[test]
fn arrangement_accepts_floats_and_refuses_out_of_range_or_hostile_values() {
    assert_eq!(render(json!({"arrangement": 4.0})), render(json!({"arrangement": 4})));
    assert_eq!(render(json!({"arrangement": 4.4})), render(json!({"arrangement": 4})));
    assert_eq!(render(json!({"arrangement": 4.6})), render(json!({"arrangement": 5})));

    let mut s = crate::session();
    s.execute("file.new", json!({"width": 80, "height": 60})).unwrap();
    for bad in [json!(0), json!(101), json!(-1), json!(-0.6), json!(5e9), json!(f64::MAX), json!("two"), json!(null)] {
        assert!(s.execute(CMD, json!({"arrangement": bad})).is_err(), "arrangement={bad} should be refused");
    }
}

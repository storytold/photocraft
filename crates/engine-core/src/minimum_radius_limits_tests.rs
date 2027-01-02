//! #30889, #30894: a scripted Minimum runs with the closest radius its Preserve choice allows: 1 to 500 whole pixels for
//! Squareness, 0.2 to 500 for Roundness.

use std::sync::Arc;

use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::{EngineError, Session};

const ID: &str = "filter.other.minimum";

/// A light layer with a few dark pixels, which Minimum spreads.
fn session(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 24, "height": 16, "depth": depth})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("pattern", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(Rect::new(0, 0, 24, 16), &[0.9, 0.8, 0.7, 1.0]);
        for (x, y) in [(6, 7), (17, 3), (18, 12)] {
            surface.write_pixel(x, y, &[0.1, 0.2, 0.3, 1.0]);
        }
        Ok(())
    })
    .unwrap();
    s
}

/// The filter the reply says ran, and the layer's pixels after it.
fn run(smart: bool, preserve: &str, radius: &Value) -> (Value, Vec<f32>) {
    let mut s = session(8);
    if smart {
        s.execute("filter.convertForSmartFilters", json!({})).unwrap();
    }
    let reply = s.execute(ID, json!({"radius": radius, "preserve": preserve})).unwrap_or_else(|e| panic!("{preserve} {radius}: {e}"));
    let st = s.active().unwrap();
    let pixels = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(Rect::new(0, 0, 24, 16));
    (reply["filter"].clone(), pixels)
}

#[test]
fn a_radius_out_of_range_runs_as_the_closest_allowed_one() {
    for (preserve, given, used) in [
        ("roundness", json!(-3), 0.2),
        ("roundness", json!(0.1), 0.2),
        ("squareness", json!(0), 1.0),
        ("squareness", json!(0.4), 1.0),
        ("squareness", json!(600), 500.0),
    ] {
        let given_run = run(false, preserve, &given);
        assert!(given_run.0["radius"].as_f64().is_some_and(|radius| (radius - used).abs() < 1e-3), "the reply names what ran: {}", given_run.0);
        assert_eq!(given_run, run(false, preserve, &json!(used)), "{preserve}: {given} runs as {used}");
    }
    // A round 500 px is slow to run, so its upper limit is read from the settings.
    let round = |radius| crate::filters::params_for(ID, &json!({"radius": radius, "preserve": "roundness"})).unwrap();
    assert!(round(600) == round(500) && round(500) != round(499));
}

#[test]
fn a_new_smart_filter_holds_the_radius_that_runs() {
    for (preserve, given, stored) in [("squareness", json!(600), json!(500.0)), ("squareness", json!(0.4), json!(1.0)), ("roundness", json!(0.4), json!(0.4))] {
        let mut s = session(8);
        s.execute("filter.convertForSmartFilters", json!({})).unwrap();
        s.execute(ID, json!({"radius": given, "preserve": preserve})).unwrap();
        let st = s.active().unwrap();
        let photocraft_doc::LayerContent::Smart(smart) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("a smart object") };
        assert_eq!(smart.smart_filters[0].params["radius"], stored, "{preserve}, {given}");
    }
}

#[test]
fn editing_a_smart_filter_keeps_the_radius_that_runs() {
    let mut s = session(8);
    s.execute("filter.convertForSmartFilters", json!({})).unwrap();
    s.execute(ID, json!({"radius": 3, "preserve": "squareness"})).unwrap();
    let stored = |s: &Session| {
        let st = s.active().unwrap();
        let photocraft_doc::LayerContent::Smart(smart) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("a smart object") };
        smart.smart_filters[0].params["radius"].clone()
    };
    for (params, replace, expected) in [
        (json!({"radius": 0.4}), false, json!(1.0)),
        (json!({"radius": 600}), false, json!(500.0)),
        (json!({"radius": 0.4, "preserve": "roundness"}), false, json!(0.4)),
        (json!({"radius": 0.4, "preserve": "squareness"}), true, json!(1.0)),
        (json!({"radius": 7}), true, json!(7)),
    ] {
        s.execute("layer.smartFilter.setParams", json!({"params": params, "replace": replace})).unwrap();
        assert_eq!(stored(&s), expected, "{params}");
    }
}

#[test]
fn a_filter_layer_holds_the_radius_that_runs() {
    let mut s = session(8);
    s.execute("layer.newFilterLayer.other.minimum", json!({"radius": 0.4, "preserve": "squareness"})).unwrap();
    let stored = |s: &Session| {
        let st = s.active().unwrap();
        let photocraft_doc::LayerContent::Filter(filter) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("a filter layer") };
        filter.params["radius"].clone()
    };
    assert_eq!(stored(&s), json!(1.0));
    for (params, expected) in [
        (json!({"radius": 600}), json!(500.0)),
        (json!({"radius": 0.4, "preserve": "roundness"}), json!(0.4)),
        (json!({"radius": 0.4, "preserve": "squareness"}), json!(1.0)),
    ] {
        s.execute("layer.setFilterLayer", json!({"params": params})).unwrap();
        assert_eq!(stored(&s), expected, "{params}");
    }
}

#[test]
fn squareness_rounds_half_up_and_starts_at_one() {
    let plain = |radius: f64| run(false, "squareness", &json!(radius)).1;
    let whole = [1.0, 2.0, 3.0].map(plain);
    assert!(whole[0] != session_pixels() && whole[0] != whole[1] && whole[1] != whole[2], "the radii differ");
    for (given, used) in [(0.2, 1), (0.4, 1), (0.6, 1), (1.4, 1), (1.5, 2), (1.6, 2), (2.4, 2), (2.49, 2), (2.5, 3)] {
        assert_eq!(plain(given), whole[used - 1], "{given} gives the pixels of {used}");
    }
    assert_eq!(run(true, "squareness", &json!(0.4)).1, run(true, "squareness", &json!(1)).1, "as a smart filter too");
    assert_ne!(run(false, "roundness", &json!(0.4)).0["radius"], json!(1.0), "Roundness keeps its small radii");
}

/// The layer's pixels before any filter.
fn session_pixels() -> Vec<f32> {
    let s = session(8);
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(Rect::new(0, 0, 24, 16))
}

#[test]
fn a_radius_that_is_not_a_number_is_refused_and_changes_nothing() {
    for depth in [8, 16, 32] {
        let mut s = session(depth);
        let doc = s.active().unwrap().doc.clone();
        for value in [json!("big"), json!(true), Value::Null, json!([]), json!({})] {
            let error = s.execute(ID, json!({ "radius": value })).unwrap_err();
            assert!(matches!(error, EngineError::BadParams { .. }) && error.to_string().contains("radius"), "{error}");
            assert!(Arc::ptr_eq(&s.active().unwrap().doc, &doc));
        }
    }
}

use photocraft_algo::{FilterParams, Preserve};
use photocraft_doc::LayerContent;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;
use crate::filters::{params_for, validate_params};

#[test]
fn maximum_clamps_out_of_range_script_radius() {
    crate::install().unwrap();

    for value in [0.0, -3.0, 0.1, 600.0] {
        validate_params("filter.other.maximum", &json!({ "radius": value, "preserve": "roundness" }))
            .expect("scripted out-of-range radius should pass validation");
    }

    assert_eq!(
        params_for("filter.other.maximum", &json!({ "radius": 0.0, "preserve": "roundness" })),
        Some(FilterParams::Maximum { radius: 0.2, preserve: Preserve::Roundness })
    );
    assert_eq!(
        params_for("filter.other.maximum", &json!({ "radius": -3.0, "preserve": "roundness" })),
        Some(FilterParams::Maximum { radius: 0.2, preserve: Preserve::Roundness })
    );
    assert_eq!(
        params_for("filter.other.maximum", &json!({ "radius": 600.0, "preserve": "roundness" })),
        Some(FilterParams::Maximum { radius: 500.0, preserve: Preserve::Roundness })
    );
}

/// A session whose active layer has something for Maximum to spread.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({ "width": 16, "height": 12 })).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("pattern", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(Rect::new(4, 4, 8, 8), &[0.2, 0.6, 0.8, 1.0]);
        Ok(())
    })
    .unwrap();
    s
}

/// The params the active layer stores: its filter layer's, else its first smart filter's.
fn stored(s: &Session) -> &Value {
    let st = s.active().unwrap();
    match &st.doc.layer(st.active_layer.unwrap()).unwrap().content {
        LayerContent::Filter(f) => &f.params,
        LayerContent::Smart(sm) => &sm.smart_filters[0].params,
        _ => panic!("the layer stores no filter"),
    }
}

/// Stores a radius below 1 as an earlier version saved it, which no command writes now.
fn store_old_record(s: &mut Session) {
    s.edit("old record", |doc, active| {
        let params = json!({ "radius": 0.4, "preserve": "squareness" });
        match &mut doc.layer_mut(active.unwrap()).unwrap().content {
            LayerContent::Filter(f) => f.params = params,
            LayerContent::Smart(sm) => sm.smart_filters[0].params = params,
            _ => panic!("the layer stores no filter"),
        }
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_new_squareness_radius_below_1_runs_as_1() {
    for radius in [0.4, 0.0, -3.0] {
        let reply = session().execute("filter.other.maximum", json!({ "radius": radius })).unwrap();
        let used: FilterParams = serde_json::from_value(reply["filter"].clone()).unwrap();
        assert_eq!(Some(used), params_for("filter.other.maximum", &json!({ "radius": 1 })), "{radius}");
    }
}

#[test]
fn a_stored_radius_below_1_stays_until_an_edit_changes_it() {
    let smart = ("layer.smartObjects.convertToSmartObject", "filter.other.maximum", "layer.smartFilter.setParams");
    let layer = ("", "layer.newFilterLayer.other.maximum", "layer.setFilterLayer");
    for (prepare, add, set) in [smart, layer] {
        let mut s = session();
        if !prepare.is_empty() {
            s.execute(prepare, json!({})).unwrap();
        }
        s.execute(add, json!({ "radius": 0.4 })).unwrap();
        assert_eq!(stored(&s)["radius"], json!(1.0), "{add}");

        store_old_record(&mut s);
        // Opening a saved record and confirming it unchanged keeps how it renders.
        s.execute(set, json!({ "params": { "radius": 0.4, "preserve": "squareness" } })).unwrap();
        assert_eq!(params_for("filter.other.maximum", stored(&s)), Some(FilterParams::Maximum { radius: 0.4, preserve: Preserve::Squareness }), "{set}");
        s.execute(set, json!({ "params": { "radius": 0.3, "preserve": "squareness" } })).unwrap();
        assert_eq!(stored(&s)["radius"], json!(1.0), "{set}");
    }
}

#[test]
fn maximum_still_rejects_non_numeric_radius() {
    crate::install().unwrap();

    for bad in [json!("big"), json!(true), Value::Null, json!([]), json!({})] {
        assert!(validate_params("filter.other.maximum", &json!({ "radius": bad })).is_err(), "expected non-numeric radius {bad:?} to be rejected");
    }
}

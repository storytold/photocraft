//! #27337: a scripted Color Halftone runs with the closest whole radius the dialog allows. An exact half, and a radius
//! outside the range on a smart object, were not measured and behave as before.

use photocraft_doc::LayerContent;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;
use crate::actions_cmds::{Action, ActionStep, ActionsExt};

const HALFTONE: &str = "filter.pixelate.colorHalftone";

/// A grey document wide enough for dots of the largest radius to differ from smaller ones.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 40, "background": "white"})).unwrap();
    s.edit("grey", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 300, 40), &[0.4, 0.5, 0.6, 1.0]);
        Ok(())
    })
    .unwrap();
    s
}

/// The pixels after a halftone with `radius`, and the radius the reply says it used.
fn halftone(radius: Value) -> (Vec<f32>, f64) {
    let mut s = session();
    let reply = s.execute(HALFTONE, json!({"maxRadius": radius})).unwrap();
    let st = s.active().unwrap();
    let pixels = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(Rect::new(0, 0, 300, 40));
    let used = reply["filter"]["maxRadius"].as_f64().unwrap();
    (pixels, used)
}

#[test]
fn a_radius_outside_the_range_or_with_a_fraction_runs_as_the_closest_allowed_one() {
    assert_ne!(halftone(json!(4)).0, halftone(json!(9)).0, "the radius shows in the pixels");
    for (given, used) in [(json!(0), 4), (json!(3), 4), (json!(128), 127), (json!(200), 127), (json!(8.7), 9), (json!(8.4999999), 8)] {
        let (pixels, reported) = halftone(given.clone());
        assert_eq!(reported, f64::from(used), "{given}");
        assert!(pixels == halftone(json!(used)).0, "{given} gives the pixels of {used}");
    }
}

#[test]
fn a_radius_that_is_no_number_is_refused_and_changes_nothing() {
    let mut s = session();
    let (doc, steps) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
    for radius in [json!("8"), json!(true), Value::Null, json!([8]), json!({"px": 8})] {
        let error = s.execute(HALFTONE, json!({"maxRadius": radius})).unwrap_err().to_string();
        assert!(error.contains("maxRadius"), "{radius}: {error}");
    }
    assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &doc));
    assert_eq!(s.active().unwrap().history.past_len(), steps);
}

/// A step written by hand keeps the radius as given, and an actions file takes only the ones the dialog allows.
#[test]
fn a_recorded_radius_exports_as_the_one_the_filter_used() {
    for (given, used) in [(200.0, 127), (0.0, 4), (8.4999999, 8)] {
        let mut s = session();
        s.actions_mut().list.push(Action::new("A", vec![ActionStep::new(HALFTONE, json!({"maxRadius": given}))])).unwrap();
        let saved = s.execute("actions.save", json!({"action": "A"})).unwrap();
        let mut loaded = crate::session();
        loaded.execute("actions.load", json!({"data": saved["data"]})).unwrap();
        assert_eq!(loaded.actions().list.actions()[0].steps[0].params["maxRadius"], json!(used), "{given}");
    }
}

/// Neither case was measured, so both behave as they did before the radius was clamped and rounded.
#[test]
fn an_exact_half_and_a_smart_object_radius_outside_the_range_behave_as_before() {
    assert_eq!(halftone(json!(8.5)).1, 8.5);
    let mut s = session();
    for radius in [3.5, 127.5] {
        assert!(s.execute(HALFTONE, json!({"maxRadius": radius})).is_err(), "{radius}");
    }

    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let (doc, steps) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
    for radius in [0, 3, 128, 200] {
        let error = s.execute(HALFTONE, json!({"maxRadius": radius})).unwrap_err().to_string();
        assert!(error.contains("maxRadius"), "{radius}: {error}");
    }
    assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &doc));
    assert_eq!(s.active().unwrap().history.past_len(), steps);
}

/// The refusal comes before the floating piece drops: a Move in the history for a refused call would change the document.
#[test]
fn a_refused_smart_object_radius_leaves_the_floating_piece_and_the_history_alone() {
    let mut s = session();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let smart = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.new.layer", json!({"name": "Pixels"})).unwrap();
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 300, 40), &[0.8, 0.2, 0.1, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x": 8, "y": 8, "width": 6, "height": 6})).unwrap();
    s.execute("select.float", json!({"dx": 1})).unwrap();

    let st = s.active().unwrap();
    assert!(crate::float_cmds::floating(st).is_some(), "a piece floats");
    let (doc, steps, revision) = (st.doc.clone(), st.history.past_len(), st.revision);
    let error = s.execute(HALFTONE, json!({"layer": smart.0, "maxRadius": 200})).unwrap_err().to_string();
    assert!(error.contains("maxRadius"), "{error}");
    let st = s.active().unwrap();
    assert!(crate::float_cmds::floating(st).is_some(), "the piece still floats");
    assert!(std::sync::Arc::ptr_eq(&st.doc, &doc) && (st.history.past_len(), st.revision) == (steps, revision), "nothing changed");
}

#[test]
fn a_radius_clamped_on_pixels_repeats_on_a_smart_object() {
    let mut s = session();
    s.execute(HALFTONE, json!({"maxRadius": 200})).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute("filter.lastFilter", json!({})).unwrap();
}

/// The canvas with the smart object's filters rendered.
fn canvas(s: &Session) -> Vec<[f32; 4]> {
    photocraft_compose::flatten(&s.active().unwrap().doc).px.clone()
}

#[test]
fn a_new_smart_filter_stores_the_radius_used_and_a_stored_fraction_renders_as_stored() {
    let mut s = session();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute(HALFTONE, json!({"maxRadius": 8.7})).unwrap();
    let st = s.active().unwrap();
    let LayerContent::Smart(smart) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("a smart object") };
    assert_eq!(smart.smart_filters[0].params["maxRadius"].as_f64(), Some(9.0));

    // A document saved before the radius was rounded can hold a fraction: it keeps its look.
    let whole = canvas(&s);
    s.execute("layer.smartFilter.setParams", json!({"index": 0, "params": {"maxRadius": 8.7}})).unwrap();
    assert!(canvas(&s) != whole, "8.7 does not render as 9");
}

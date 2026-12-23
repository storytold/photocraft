//! #27337: a scripted Color Halftone runs with the closest whole radius the dialog allows.

use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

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

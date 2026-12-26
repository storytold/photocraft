//! #27242: a recorded or scripted Box Blur with a radius out of range runs with the closest
//! allowed one, as in the reference application, and its reply holds the radius it used.

use std::sync::Arc;

use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::{EngineError, Session};

const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 32, y1: 16 };

/// A layer whose left part is one colour and whose right part is another.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 16})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("pattern", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(CANVAS, &[0.9, 0.1, 0.5, 1.0]);
        surface.fill_rect(Rect::new(0, 0, 11, 16), &[0.2, 0.6, 0.8, 1.0]);
        Ok(())
    })
    .unwrap();
    s
}

/// Runs Box Blur at `radius` on a new document: the reply and the layer's pixels.
fn blurred(radius: Value) -> (Value, Vec<f32>) {
    let mut s = session();
    let reply = s.execute("filter.blur.boxBlur", json!({"radius": radius})).unwrap_or_else(|e| panic!("{radius}: {e}"));
    let state = s.active().unwrap();
    let pixels = state.doc.layer(state.active_layer.unwrap()).unwrap().surface().unwrap().read_region(CANVAS);
    (reply, pixels)
}

#[test]
fn a_radius_below_the_range_blurs_as_1() {
    let (_, one) = blurred(json!(1));
    for radius in [json!(0), json!(-3)] {
        let (reply, pixels) = blurred(radius.clone());
        assert_eq!(pixels, one, "{radius}");
        assert_eq!(reply["filter"]["radius"], json!(1.0), "{radius}: {reply}");
    }
}

#[test]
fn a_radius_above_the_range_blurs_as_2000() {
    let (_, largest) = blurred(json!(2000));
    let (reply, pixels) = blurred(json!(2001));
    assert_eq!(pixels, largest);
    assert_eq!(reply["filter"]["radius"], json!(2000.0), "{reply}");
}

#[test]
fn a_radius_that_is_not_a_number_is_refused_and_changes_nothing() {
    for depth in [8, 16, 32] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 16, "height": 12, "depth": depth})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        for radius in [json!("big"), json!(true), Value::Null, json!([]), json!({})] {
            let doc = s.active().unwrap().doc.clone();
            let history = s.active().unwrap().history.entries();
            let journal = s.journal.clone();
            let active = s.active().unwrap().active_layer;
            let error = s.execute("filter.blur.boxBlur", json!({"radius": radius})).unwrap_err();
            assert!(matches!(error, EngineError::BadParams { .. }), "{radius}: {error}");
            assert!(error.to_string().contains("filter.blur.boxBlur") && error.to_string().contains("radius"), "{error}");
            assert!(Arc::ptr_eq(&s.active().unwrap().doc, &doc), "{radius}");
            assert_eq!(s.active().unwrap().history.entries(), history, "{radius}");
            assert_eq!(s.journal, journal, "{radius}");
            assert_eq!(s.active().unwrap().active_layer, active, "{radius}");
            assert!(s.jobs().is_empty(), "{radius}");
        }
    }
}

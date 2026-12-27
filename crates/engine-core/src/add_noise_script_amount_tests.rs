//! #27299: a recorded or scripted Add Noise with an amount out of range runs with the closest
//! allowed one, as in the reference application, and its reply holds the amount it used.

use std::sync::Arc;

use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::{EngineError, Session};

const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 32, y1: 16 };

fn session(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 16, "depth": depth})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("gray", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(CANVAS, &[0.5, 0.5, 0.5, 1.0]);
        Ok(())
    })
    .unwrap();
    s
}

/// Add Noise at `amount` on a new document, always with the same seed: the amount its reply names
/// and the layer's pixels.
fn noisy(depth: u32, amount: Value) -> (Value, Vec<f32>) {
    let mut s = session(depth);
    let reply = s.execute("filter.noise.addNoise", json!({"amount": amount, "seed": 7})).unwrap_or_else(|e| panic!("{amount}: {e}"));
    let state = s.active().unwrap();
    let pixels = state.doc.layer(state.active_layer.unwrap()).unwrap().surface().unwrap().read_region(CANVAS);
    (reply["filter"]["amount"].clone(), pixels)
}

#[test]
fn an_amount_below_the_range_adds_the_noise_of_a_tenth_of_a_percent() {
    for depth in [8, 16] {
        let (used, smallest) = noisy(depth, json!(0.1));
        assert!((used.as_f64().unwrap() - 0.1).abs() < 1e-6, "{used}");
        for amount in [json!(0), json!(0.05), json!(-5)] {
            assert_eq!(noisy(depth, amount.clone()), (used.clone(), smallest.clone()), "{depth}-bit {amount}");
        }
    }
}

#[test]
fn an_amount_above_the_range_adds_the_noise_of_400_percent() {
    let (used, largest) = noisy(8, json!(400));
    assert_eq!(used, json!(400.0));
    for amount in [json!(500), json!(1000)] {
        assert_eq!(noisy(8, amount.clone()), (used.clone(), largest.clone()), "{amount}");
    }
}

#[test]
fn an_amount_that_is_not_a_number_is_refused_and_changes_nothing() {
    for depth in [8, 16, 32] {
        let mut s = session(depth);
        for amount in [json!("big"), json!(true), Value::Null, json!([]), json!({})] {
            let before = s.active().unwrap();
            let (doc, history, active) = (before.doc.clone(), before.history.entries(), before.active_layer);
            let journal = s.journal.clone();
            let error = s.execute("filter.noise.addNoise", json!({"amount": amount})).unwrap_err();
            assert!(matches!(error, EngineError::BadParams { .. }), "{amount}: {error}");
            assert!(error.to_string().contains("filter.noise.addNoise") && error.to_string().contains("amount"), "{error}");
            let after = s.active().unwrap();
            assert!(Arc::ptr_eq(&after.doc, &doc), "{amount}");
            assert_eq!((after.history.entries(), after.active_layer), (history, active), "{amount}");
            assert_eq!(s.journal, journal, "{amount}");
            assert!(s.jobs().is_empty(), "{amount}");
        }
    }
}

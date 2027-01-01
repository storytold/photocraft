//! #30704: Lens Correction turns the Background into a normal layer with every Edge setting.

use serde_json::{Value, json};

use crate::Session;

const LENS: &str = "filter.lensCorrection";

/// A picture on the Background, or on a normal layer named "Photo" with locked transparent pixels.
fn session(background: bool) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 48, "height": 32, "background": "white"})).unwrap();
    s.execute("filter.render.clouds", json!({"seed": 3})).unwrap();
    if !background {
        s.execute("layer.new.layerFromBackground", json!({"name": "Photo"})).unwrap();
        s.execute("layer.setProps", json!({"locks": {"transparency": true}})).unwrap();
    }
    s
}

/// The name of the only layer, whether it is the Background, and its locks of position and transparency.
fn layer(s: &Session) -> (String, bool, bool, bool) {
    let doc = &s.active().unwrap().doc;
    let layer = &doc.layers[0];
    (layer.name.clone(), doc.background().is_some(), layer.locks.position, layer.locks.transparency)
}

fn pixels(s: &Session) -> Vec<[f32; 4]> {
    photocraft_compose::flatten(&s.active().unwrap().doc).into_px()
}

#[test]
fn the_background_becomes_a_layer_with_every_edge() {
    for edge in ["transparency", "edgeExtension", "black", "white"] {
        for params in [json!({"edge": edge}), json!({"edge": edge, "scale": 80, "angle": 5})] {
            let (mut s, mut normal) = (session(true), session(false));
            let (before, picture, states) = (layer(&s), pixels(&s), s.active().unwrap().history.past_len());
            assert_eq!(before, ("Background".into(), true, true, true));
            s.execute(LENS, params.clone()).unwrap();
            normal.execute(LENS, params.clone()).unwrap();
            assert_eq!(layer(&s), ("Layer 0".into(), false, false, false), "{params}");
            assert!(!s.active().unwrap().doc.layers[0].background, "{params}: the Background mark goes with the Background");
            assert_eq!(layer(&normal), ("Photo".into(), false, false, true), "{params}: another layer stays as it is");
            assert!(pixels(&s) == pixels(&normal), "{params}: the pixels are those of a normal layer");
            assert_eq!(s.active().unwrap().history.past_len(), states + 1, "{params}");
            assert_eq!(s.execute("edit.undo", Value::Null).map(|_| layer(&s)).unwrap(), before, "{params}: undo");
            assert!(pixels(&s) == picture, "{params}: undo");
            assert!(s.active().unwrap().doc.layers[0].background, "{params}: undo brings the mark back");
        }
    }
}

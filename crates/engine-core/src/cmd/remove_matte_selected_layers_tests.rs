//! #30604: Remove Black Matte and Remove White Matte are refused while the Background is among the selected layers.

use std::sync::Arc;

use photocraft_doc::LayerId;
use serde_json::json;

use crate::{EngineError, Session};

const REMOVE: [&str; 2] = ["layer.matting.removeBlackMatte", "layer.matting.removeWhiteMatte"];
const DECONTAMINATE: &str = "layer.matting.colorDecontaminate";

/// A document with its Background and two pixel layers above it.
fn session() -> (Session, LayerId, [LayerId; 2]) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    let background = s.active().unwrap().doc.background().unwrap().id;
    let mut add = || {
        s.execute("layer.new.layer", json!({})).unwrap();
        s.active().unwrap().active_layer.unwrap()
    };
    let layers = [add(), add()];
    (s, background, layers)
}

/// Selects both layers, the second one active.
fn select(s: &mut Session, first: LayerId, active: LayerId) {
    s.execute("layer.select", json!({"layer": first.0, "mode": "replace"})).unwrap();
    s.execute("layer.select", json!({"layer": active.0, "mode": "add"})).unwrap();
    let st = s.active().unwrap();
    assert_eq!((st.selected_layers().len(), st.active_layer), (2, Some(active)));
}

#[test]
fn the_background_in_the_selection_refuses_them_whichever_layer_is_active() {
    let (mut s, background, [ink, _]) = session();
    // Color Decontaminate needs an enabled layer mask (#27198): give `ink` one and target its colours again.
    s.execute("layer.select", json!({"layer": ink.0, "mode": "replace"})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("channel.target.composite", json!({})).unwrap();
    for (first, active) in [(background, ink), (ink, background)] {
        select(&mut s, first, active);
        let (doc, steps) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.entries().len());
        for id in REMOVE {
            assert!(s.disabled_reason(id).is_some_and(|why| why.contains("Background")), "{id}: {:?}", s.disabled_reason(id));
            assert!(matches!(s.execute(id, json!({})), Err(EngineError::Disabled(..))), "{id}");
        }
        assert!(Arc::ptr_eq(&s.active().unwrap().doc, &doc) && s.active().unwrap().history.entries().len() == steps, "nothing changed");
        assert_eq!(s.is_enabled(DECONTAMINATE), active == ink, "Color Decontaminate follows the active layer");
    }
    s.execute("layer.select", json!({"layer": ink.0, "mode": "replace"})).unwrap();
    for id in REMOVE {
        s.execute(id, json!({})).unwrap_or_else(|e| panic!("only the pixel layer: {id}: {e}"));
    }
}

/// Not measured, so as before: several pixel layers without the Background.
#[test]
fn two_pixel_layers_keep_them() {
    let (mut s, _, [a, b]) = session();
    select(&mut s, a, b);
    for id in REMOVE {
        s.execute(id, json!({})).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
}

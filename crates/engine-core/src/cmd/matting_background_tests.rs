//! #30578: the Layer › Matting commands are refused on the Background layer.

use std::sync::Arc;

use serde_json::json;

use crate::{EngineError, Session};

const MATTING: [&str; 4] = ["layer.matting.defringe", "layer.matting.removeBlackMatte", "layer.matting.removeWhiteMatte", "layer.matting.colorDecontaminate"];

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    s
}

fn assert_all_run(s: &mut Session, what: &str) {
    // Color Decontaminate needs an enabled layer mask (#27198). Adding one targets it, so target the colours again.
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("channel.target.composite", json!({})).unwrap();
    for id in MATTING {
        assert!(s.is_enabled(id), "{what}: {id}");
        s.execute(id, json!({})).unwrap_or_else(|e| panic!("{what}: {id}: {e}"));
    }
}

#[test]
fn the_background_refuses_them_until_it_is_a_normal_layer() {
    let mut s = session();
    let (doc, steps) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.entries().len());
    for id in MATTING {
        assert!(s.disabled_reason(id).is_some_and(|why| why.contains("Background")), "{id}: {:?}", s.disabled_reason(id));
        assert!(matches!(s.execute(id, json!({})), Err(EngineError::Disabled(..))), "{id}");
    }
    assert!(Arc::ptr_eq(&s.active().unwrap().doc, &doc) && s.active().unwrap().history.entries().len() == steps, "nothing changed");
    s.execute("layer.new.layerFromBackground", json!({})).unwrap();
    assert_all_run(&mut s, "Layer from Background");
}

#[test]
fn a_pixel_layer_named_background_keeps_them() {
    let mut s = session();
    s.execute("layer.new.layer", json!({"name": "Background"})).unwrap();
    assert_all_run(&mut s, "a layer named Background");
}

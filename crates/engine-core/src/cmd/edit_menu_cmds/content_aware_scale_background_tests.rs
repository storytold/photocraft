//! #30946: `edit.contentAwareScale` needs a selection on the Background, as the Edit menu entry does.

use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

const SCALE: &str = "edit.contentAwareScale";

/// A document with a red block on its Background and a pixel layer above it: (Background, layer). The layer is active.
fn session() -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 20, "background": "white"})).unwrap();
    let background = s.active().unwrap().active_layer.unwrap();
    assert!(s.active().unwrap().doc.is_background(background));
    s.execute("layer.new.layer", json!({})).unwrap();
    let layer = s.active().unwrap().active_layer.unwrap();
    s.edit("paint", |doc, _| {
        for id in [background, layer] {
            let surface = doc.layer_mut(id).unwrap().surface_mut().unwrap();
            surface.fill_rect(Rect::new(4, 4, 12, 16), &[1.0, 0.0, 0.0, 1.0]);
        }
        Ok(())
    })
    .unwrap();
    (s, background, layer)
}

fn select_layer(s: &mut Session, id: LayerId) {
    s.execute("layer.select", json!({"layer": id.0})).unwrap();
}

fn assert_refused(s: &mut Session, params: Value) {
    let before = s.active().unwrap().doc.clone();
    let steps = s.active().unwrap().history.entries();
    let error = s.execute(SCALE, params.clone()).unwrap_err().to_string();
    assert!(error.contains("Background"), "{params}: the reason names the Background: {error}");
    let state = s.active().unwrap();
    assert!(std::sync::Arc::ptr_eq(&state.doc, &before), "{params}: pixels unchanged");
    assert_eq!(state.history.entries(), steps, "{params}: no history step");
}

/// Scales with `params` and says whether the pixels of `id` changed.
fn changes(s: &mut Session, id: LayerId, params: Value) -> bool {
    let canvas = Rect::new(0, 0, 40, 20);
    let pixels = |s: &Session| s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().read_region(canvas);
    let before = pixels(s);
    s.execute(SCALE, params.clone()).unwrap_or_else(|e| panic!("{params}: {e}"));
    pixels(s) != before
}

#[test]
fn the_background_without_a_selection_is_refused() {
    let (mut s, background, _) = session();
    assert_refused(&mut s, json!({"scaleX": 50, "layer": background.0}));
    select_layer(&mut s, background);
    assert_refused(&mut s, json!({"scaleX": 50}));
}

#[test]
fn a_selection_on_the_background_still_scales() {
    for named in [false, true] {
        let (mut s, background, _) = session();
        select_layer(&mut s, background);
        s.execute("select.rect", json!({"x": 2, "y": 2, "width": 20, "height": 16})).unwrap();
        assert!(s.is_enabled(SCALE));
        let params = if named { json!({"scaleX": 50, "layer": background.0}) } else { json!({"scaleX": 50}) };
        assert!(changes(&mut s, background, params), "named: {named}");
    }
}

#[test]
fn another_layer_needs_no_selection() {
    let (mut s, background, layer) = session();
    assert!(changes(&mut s, layer, json!({"scaleX": 50})));
    // Named while the Background is active.
    select_layer(&mut s, background);
    assert!(changes(&mut s, layer, json!({"scaleX": 50, "layer": layer.0})));
}

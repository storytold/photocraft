//! #28315: Edit › Transform's rotations and flips refuse the Background when it is one of several selected layers,
//! as Free Transform does (#11101), rather than turning it into a normal layer.

use std::sync::Arc;

use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;
use crate::transform_cmds::PRESETS;

const A_RECT: Rect = Rect::new(10, 10, 30, 30);

/// A 100 x 70 document on a white Background with a pixel layer A, which is selected.
fn session() -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 70, "background": "white"})).unwrap();
    let background = s.active().unwrap().doc.layers[0].id;
    let a = layer(&mut s, A_RECT);
    assert!(s.active().unwrap().doc.is_background(background));
    (s, background, a)
}

/// A new pixel layer with a red block at `rect`.
fn layer(s: &mut Session, rect: Rect) -> LayerId {
    let id = LayerId(s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap());
    s.edit("fill", |doc, _| {
        let surface = doc.layer_mut(id).unwrap().surface_mut().unwrap();
        let px = photocraft_raster::from_rgba(&surface.format(), [1.0, 0.0, 0.0, 1.0]);
        surface.fill_rect(rect, &px);
        Ok(())
    })
    .unwrap();
    id
}

fn select(s: &mut Session, layers: [LayerId; 2]) {
    s.execute("layer.select", json!({"layer": layers[0].0})).unwrap();
    s.execute("layer.select", json!({"layer": layers[1].0, "mode": "add"})).unwrap();
}

fn bounds(s: &Session, id: LayerId) -> Rect {
    s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().content_bounds()
}

/// Every entry is refused with its own text, and leaves the document, History and the layer selection as they were.
fn all_refused(s: &mut Session, p: &Value) {
    for id in PRESETS {
        let st = s.active().unwrap();
        let (doc, steps, selected) = (Arc::clone(&st.doc), st.history.past_len(), st.selected_layers().to_vec());
        let err = s.execute(id, p.clone()).expect_err(id).to_string();
        let verb = if id.contains("flip") { "flip" } else { "rotate" };
        assert_eq!(err, format!("Could not {verb} because the layer is locked."), "{id}");
        let st = s.active().unwrap();
        assert!(Arc::ptr_eq(&st.doc, &doc), "{id}: the document is unchanged");
        assert_eq!(st.history.past_len(), steps, "{id}: no History step");
        assert_eq!(st.selected_layers(), selected, "{id}: the same layers are selected");
    }
}

#[test]
fn the_background_among_the_selected_layers_is_refused() {
    let (mut s, background, a) = session();
    // Whichever of the two is active.
    for order in [[a, background], [background, a]] {
        select(&mut s, order);
        all_refused(&mut s, &json!({}));
        all_refused(&mut s, &json!({"layer": null}));
    }
    // A selection doesn't lift it.
    s.execute("select.rect", json!({"x": 5, "y": 5, "width": 20, "height": 20})).unwrap();
    all_refused(&mut s, &json!({}));
}

#[test]
fn a_group_and_the_background_are_refused() {
    let (mut s, background, _) = session();
    let group = LayerId(s.execute("layer.groupLayers", json!({})).unwrap()["layer"].as_u64().unwrap());
    select(&mut s, [group, background]);
    all_refused(&mut s, &json!({}));
}

#[test]
fn a_named_layer_still_turns_with_the_background_selected() {
    for id in PRESETS {
        let (mut s, background, a) = session();
        s.execute("select.rect", json!({"x": 10, "y": 10, "width": 40, "height": 20})).unwrap();
        select(&mut s, [a, background]);
        let steps = s.active().unwrap().history.past_len();
        s.execute(id, json!({"layer": a.0})).unwrap_or_else(|e| panic!("{id}: {e}"));
        let st = s.active().unwrap();
        assert_eq!(st.history.past_len(), steps + 1, "{id}: one History step");
        assert!(st.doc.is_background(background), "{id}: the Background stays");
        if id != "edit.transform.flipVertical" {
            assert_ne!(bounds(&s, a), A_RECT, "{id}: A turned about the selection's centre");
        }
    }
}

#[test]
fn several_layers_without_the_background_still_turn_together() {
    for id in PRESETS {
        let (mut s, background, a) = session();
        let b = layer(&mut s, Rect::new(50, 40, 60, 45));
        let before = [bounds(&s, a), bounds(&s, b)];
        select(&mut s, [a, b]);
        s.execute(id, json!({})).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert_ne!([bounds(&s, a), bounds(&s, b)], before, "{id}: both turned about their common centre");
        assert!(s.active().unwrap().doc.is_background(background), "{id}: the Background stays");
    }
}

/// Selected pixels moved but not dropped yet stay so: dropping them would add a History step and move the selection.
#[test]
fn a_refusal_leaves_a_floating_selection_floating() {
    let (mut s, background, a) = session();
    select(&mut s, [background, a]);
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 10, "height": 10})).unwrap();
    s.execute("select.float", json!({"dx": 5})).unwrap();
    let floating = |s: &Session| s.active().is_some_and(|st| crate::float_cmds::floating(st).is_some());
    assert!(floating(&s));
    all_refused(&mut s, &json!({}));
    assert!(floating(&s), "the piece still floats");
}

/// The layer's mask, targeted and unlinked, turns by itself: the Background among the selected layers doesn't matter.
#[test]
fn a_targeted_unlinked_mask_still_turns() {
    for id in PRESETS {
        let (mut s, background, a) = session();
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        s.edit("unlink", |doc, _| {
            doc.layer_mut(a).unwrap().mask.as_mut().unwrap().linked = false;
            Ok(())
        })
        .unwrap();
        select(&mut s, [background, a]);
        s.execute(id, json!({"target": "mask"})).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert!(s.active().unwrap().doc.is_background(background), "{id}: the Background stays");
    }
}

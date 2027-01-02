//! #30554: Layer Via Copy with a selection on a type layer is refused, and changes nothing.

use photocraft_doc::{LayerContent, LayerId};
use serde_json::{Value, json};

use crate::Session;

const COPY: &str = "layer.new.layerViaCopy";

/// A white document with an active type layer.
fn with_type() -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 80, "height": 60, "background": "white"})).unwrap();
    let made = s.execute("type.create", json!({"text": "Hi", "size": 30, "x": 10, "y": 40})).unwrap();
    (s, LayerId(made["layer"].as_u64().unwrap()))
}

fn select_all(s: &mut Session) {
    s.execute("select.all", json!({})).unwrap();
}

/// The layers, the active one, the selection's bounds, the history and the revision.
fn state(s: &Session) -> Value {
    let d = s.active().unwrap();
    let layers: Vec<_> = d.doc.layers.iter().map(|l| (l.id.0, l.name.clone())).collect();
    let selection = d.doc.selection.as_ref().map(|m| format!("{:?}", m.content_bounds()));
    json!([layers, d.active_layer.map(|l| l.0), selection, d.history.entries(), d.revision])
}

#[test]
fn a_selection_on_a_type_layer_is_refused_and_changes_nothing() {
    let (mut s, _) = with_type();
    select_all(&mut s);
    let before = state(&s);
    let error = s.execute(COPY, json!({})).unwrap_err().to_string();
    assert!(error.contains("type layer") && error.contains("rasterize the layer first"), "{error}");
    assert_eq!(state(&s), before);
    assert!(!s.is_enabled("layer.new.layerViaCut"), "the cut stays greyed");
}

/// A floating mask is dropped by a copy that runs, and stays floating when the copy is refused.
#[test]
fn a_refusal_leaves_a_floating_mask() {
    let floating_mask = || {
        let (mut s, _) = with_type();
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        s.execute("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
        s.execute("select.float", json!({"target": "mask", "dx": 5})).unwrap();
        s
    };
    let floats = |s: &Session| crate::float_cmds::floating(s.active().unwrap()).is_some();
    let mut s = floating_mask();
    let (before, doc) = (state(&s), s.active().unwrap().doc.clone());
    let error = s.execute(COPY, json!({})).unwrap_err().to_string();
    assert!(error.contains("rasterize the layer first"), "{error}");
    assert!(floats(&s) && state(&s) == before && *s.active().unwrap().doc == *doc);

    let mut s = floating_mask();
    assert!(floats(&s));
    s.execute(COPY, json!({"pixels": true})).unwrap();
    assert!(!floats(&s));
}

/// The lock is named first, as for the other layers.
#[test]
fn a_locked_type_layer_is_refused_for_its_lock() {
    let (mut s, _) = with_type();
    select_all(&mut s);
    s.execute("layer.lockLayers", json!({"all": true})).unwrap();
    let error = s.execute(COPY, json!({})).unwrap_err().to_string();
    assert!(error.contains("locked"), "{error}");
}

#[test]
fn without_a_selection_the_layer_is_copied_as_type() {
    let (mut s, id) = with_type();
    let name = s.active().unwrap().doc.layer(id).unwrap().name.clone();
    let copy = LayerId(s.execute(COPY, json!({})).unwrap()["layer"].as_u64().unwrap());
    let d = s.active().unwrap();
    let copy = d.doc.layer(copy).unwrap();
    assert!(matches!(copy.content, LayerContent::Text(_)));
    assert_eq!(copy.name, format!("{name} copy"));
    assert_eq!(d.history.entries().last().map(String::as_str), Some("Layer Via Copy"));
}

#[test]
fn after_rasterizing_the_selected_pixels_are_copied() {
    let (mut s, _) = with_type();
    s.execute("layer.rasterize.type", json!({})).unwrap();
    select_all(&mut s);
    let copy = LayerId(s.execute(COPY, json!({})).unwrap()["layer"].as_u64().unwrap());
    assert!(matches!(s.active().unwrap().doc.layer(copy).unwrap().content, LayerContent::Raster(_)));
}

/// Free Transform on a copy asks for the pixels, which was not measured.
#[test]
fn the_pixels_parameter_still_copies_the_text_as_pixels() {
    let (mut s, _) = with_type();
    select_all(&mut s);
    let copy = LayerId(s.execute(COPY, json!({"pixels": true})).unwrap()["layer"].as_u64().unwrap());
    assert!(matches!(s.active().unwrap().doc.layer(copy).unwrap().content, LayerContent::Raster(_)));
}

/// Several selected layers are copied whole (#30549), so neither the refusal nor the active layer's lock stops them.
#[test]
fn a_type_layer_among_several_selected_ones_is_copied_as_type() {
    for locked in [false, true] {
        let (mut s, first) = with_type();
        s.execute("type.create", json!({"text": "Yo", "size": 30, "x": 10, "y": 55})).unwrap();
        s.execute("layer.select", json!({"layer": first.0, "mode": "add"})).unwrap();
        if locked {
            s.execute("layer.lockLayers", json!({"all": true})).unwrap();
        }
        select_all(&mut s);
        assert_eq!(s.active().unwrap().selected_layers().len(), 2);
        s.execute(COPY, json!({})).unwrap();
        let layers = &s.active().unwrap().doc.layers;
        assert_eq!(layers.len(), 5, "locked: {locked}");
        assert!(layers.iter().skip(1).all(|l| matches!(l.content, LayerContent::Text(_))), "locked: {locked}");
    }
}

//! #32107: `style.presets.apply` (a click in the Styles panel) refuses a layer with Lock All, as the Layer Style effect
//! commands do (#25704).

use photocraft_doc::LayerId;
use serde_json::{Value, json};

use crate::Session;

const APPLY: &str = "style.presets.apply";

/// A document with two pixel layers, the second one active, and the name of a library style with effects.
fn session() -> (Session, LayerId, LayerId, String) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    let [first, second] = ["first", "second"].map(|name| {
        s.execute("layer.new.layer", json!({"name": name})).unwrap();
        s.active().unwrap().active_layer.unwrap()
    });
    let library = s.execute("style.presets.list", json!({})).unwrap();
    let mut styles = library["groups"].as_array().unwrap().iter().flat_map(|group| group["presets"].as_array().unwrap());
    let with_effects = styles.find(|style| style["effects"].as_array().is_some_and(|effects| !effects.is_empty())).unwrap();
    let style = with_effects["name"].as_str().unwrap().to_owned();
    (s, first, second, style)
}

fn lock(s: &mut Session, id: LayerId, lock: &str) {
    s.edit("lock", |doc, _| {
        assert!(doc.layer_mut(id).unwrap().locks.set(lock, true));
        Ok(())
    })
    .unwrap();
}

fn styled(s: &Session, id: LayerId) -> bool {
    !s.active().unwrap().doc.layer(id).unwrap().effects.items.is_empty()
}

/// Applying with `params` is refused, naming the lock, and changes neither the document nor the history.
fn assert_refused(s: &mut Session, params: Value) {
    let before = s.active().unwrap().doc.clone();
    let steps = s.active().unwrap().history.entries();
    let error = s.execute(APPLY, params.clone()).unwrap_err().to_string();
    assert!(error.contains("is locked"), "{params}: {error}");
    let state = s.active().unwrap();
    assert!(std::sync::Arc::ptr_eq(&state.doc, &before), "{params}: the document is untouched");
    assert_eq!(state.history.entries(), steps, "{params}: no history step");
}

#[test]
fn a_fully_locked_layer_takes_no_style() {
    let (mut s, first, second, style) = session();
    lock(&mut s, second, "all");
    assert_refused(&mut s, json!({"preset": style}));
    assert_refused(&mut s, json!({"preset": style, "add": true}));
    s.execute("layer.select", json!({"layer": first.0})).unwrap();
    assert_refused(&mut s, json!({"preset": style, "layer": second.0}));
    assert_refused(&mut s, json!({"preset": style, "layers": [second.0]}));
    lock(&mut s, first, "all");
    assert_refused(&mut s, json!({"preset": style, "layers": [first.0, second.0]}));
}

#[test]
fn an_unlocked_layer_can_be_named_while_the_active_one_is_locked() {
    for key in ["layer", "layers"] {
        let (mut s, first, second, style) = session();
        lock(&mut s, second, "all");
        let named = if key == "layer" { json!(first.0) } else { json!([first.0]) };
        s.execute(APPLY, json!({"preset": style, key: named})).unwrap();
        assert!(styled(&s, first) && !styled(&s, second), "{key}");
    }
}

#[test]
fn other_locks_and_a_partly_locked_selection_still_take_it() {
    for partial in ["transparency", "pixels", "position"] {
        let (mut s, _, second, style) = session();
        lock(&mut s, second, partial);
        s.execute(APPLY, json!({"preset": style})).unwrap();
        assert!(styled(&s, second), "{partial}");
    }
    let (mut s, _, second, style) = session();
    s.execute("layer.groupLayers", json!({})).unwrap();
    let group = s.active().unwrap().active_layer.unwrap();
    lock(&mut s, group, "all");
    s.execute(APPLY, json!({"preset": style, "layer": second.0})).unwrap();
    assert!(styled(&s, second), "a lock on the group around it");

    let (mut s, first, second, style) = session();
    lock(&mut s, second, "all");
    s.execute(APPLY, json!({"preset": style, "layers": [first.0, second.0]})).unwrap();
    assert!(styled(&s, first) && styled(&s, second), "only one of two is locked");
}

#[test]
fn a_refused_style_leaves_a_floating_selection_floating() {
    for key in ["layer", "layers"] {
        let (mut s, first, second, style) = session();
        lock(&mut s, first, "all");
        s.edit("paint", |doc, _| {
            let surface = doc.layer_mut(second).unwrap().surface_mut().unwrap();
            surface.fill_rect(photocraft_geom::Rect::new(0, 0, 8, 8), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 4})).unwrap();
        s.execute("select.float", json!({"dx": 3, "dy": 3})).unwrap();
        assert!(s.active().unwrap().floating.is_some());
        let named = if key == "layer" { json!(first.0) } else { json!([first.0]) };
        assert_refused(&mut s, json!({"preset": style, key: named}));
        assert!(s.active().unwrap().floating.is_some(), "{key}: still floating");
    }
}

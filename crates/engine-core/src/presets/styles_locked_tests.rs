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

// #32112: a style dropped on the canvas while a moved selection floats. A call that changes nothing (a malformed point, a
// drop where only the Background is) leaves the piece floating and adds no History step.

/// A 16×16 document with a red 8×8 square on the active layer, the layer's 4×4 corner floating 3 pixels away, and the
/// name of a library style with effects.
fn floating_piece_session() -> (Session, LayerId, String) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    s.execute("layer.new.layer", json!({"name": "square"})).unwrap();
    let layer = s.active().unwrap().active_layer.unwrap();
    s.edit("paint", |doc, _| {
        doc.layer_mut(layer).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(0, 0, 8, 8), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    // Asked before the piece floats: any command but the floating ones drops it.
    let library = s.execute("style.presets.list", json!({})).unwrap();
    let mut styles = library["groups"].as_array().unwrap().iter().flat_map(|group| group["presets"].as_array().unwrap());
    let style = styles.find(|style| style["effects"].as_array().is_some_and(|effects| !effects.is_empty())).unwrap()["name"].as_str().unwrap().to_owned();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 4})).unwrap();
    s.execute("select.float", json!({"dx": 3, "dy": 3})).unwrap();
    assert!(s.active().unwrap().floating.is_some());
    (s, layer, style)
}

#[test]
fn a_malformed_point_leaves_a_floating_selection_floating() {
    for at in [json!([1]), json!([1, 2, 3]), json!("1,2"), json!([1.5, 2]), json!([1, "2"]), json!([1, 5_000_000_000_i64])] {
        let (mut s, layer, style) = floating_piece_session();
        let before = s.active().unwrap().doc.clone();
        let steps = s.active().unwrap().history.entries();
        let error = s.execute(APPLY, json!({"preset": style, "at": at})).unwrap_err().to_string();
        assert!(error.contains("`at`"), "{at}: {error}");
        let state = s.active().unwrap();
        assert!(state.floating.is_some(), "{at}: still floating");
        assert!(std::sync::Arc::ptr_eq(&state.doc, &before), "{at}: the document is untouched");
        assert_eq!(state.history.entries(), steps, "{at}: no history step");
        assert_eq!(state.active_layer, Some(layer), "{at}: the active layer stays");
    }
}

#[test]
fn a_drop_where_only_the_background_is_keeps_a_floating_selection_floating() {
    // Away from the piece, then inside it: the piece is on the Background itself the second time.
    for (on_background, at) in [(false, [15, 15]), (true, [13, 13])] {
        let (mut s, layer, style) = floating_piece_session();
        let background = s.active().unwrap().doc.layers[0].id;
        if on_background {
            s.execute("select.drop", json!({})).unwrap();
            s.execute("layer.select", json!({"layer": background.0})).unwrap();
            // The Background's 4×4 piece at (8, 8) floats to (11, 11), away from the square.
            s.execute("select.rect", json!({"x": 8, "y": 8, "width": 4, "height": 4})).unwrap();
            s.execute("select.float", json!({"dx": 3, "dy": 3})).unwrap();
            assert!(s.active().unwrap().floating.is_some());
        }
        let before = s.active().unwrap().doc.clone();
        let steps = s.active().unwrap().history.entries();
        let reply = s.execute(APPLY, json!({"preset": style, "at": at})).unwrap();
        assert_eq!(reply["layers"], json!([]), "{at:?}");
        let state = s.active().unwrap();
        assert_eq!(state.active_layer, Some(background), "{at:?}: the Background is active");
        assert!(crate::float_cmds::floating(state).is_some(), "{at:?}: still floating ({layer:?} was active)");
        assert!(std::sync::Arc::ptr_eq(&state.doc, &before), "{at:?}: the document is untouched");
        assert_eq!(state.history.entries(), steps, "{at:?}: no history step");
    }
}

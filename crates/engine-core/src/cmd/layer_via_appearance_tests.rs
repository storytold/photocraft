//! Layer Via Copy and Layer Via Cut with a selection keep how the source layer looks (#30544).

use photocraft_color::BlendMode;
use photocraft_doc::Layer;
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];

/// A white Background and a red square at 80 %, Multiply, with a stroke and a layer mask, and the canvas's left half
/// selected.
fn red_square() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 40})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Red"})).unwrap();
    s.execute("layer.layerStyle.stroke", json!({"size": 3})).unwrap();
    s.execute("layer.layerMask.hideAll", json!({})).unwrap();
    s.edit("Paint", |doc, active| {
        let layer = doc.layer_mut(active.unwrap()).unwrap();
        layer.surface_mut().unwrap().fill_rect(Rect::from_xywh(10, 10, 20, 20), &RED);
        (layer.opacity, layer.blend, layer.visible) = (0.8, BlendMode::Multiply, false);
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 20, "height": 40})).unwrap();
    s
}

fn active(s: &Session) -> &Layer {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap()
}

fn check_new_layer(s: &Session) {
    let layer = active(s);
    assert_eq!((layer.opacity, layer.blend), (0.8, BlendMode::Multiply));
    assert_eq!(layer.name, "Layer 1");
    assert!(layer.visible && layer.mask.is_none() && !layer.clipped);
    assert_eq!(layer.surface().unwrap().content_bounds(), Rect::from_xywh(10, 10, 10, 20));
    assert!(s.active().unwrap().doc.selection.is_none());
}

#[test]
fn layer_via_copy_keeps_opacity_blend_mode_and_effects() {
    let mut s = red_square();
    let effects = active(&s).effects.clone();
    assert_eq!(effects.items.len(), 1);
    s.execute("layer.new.layerViaCopy", json!({})).unwrap();
    check_new_layer(&s);
    assert_eq!(active(&s).effects, effects);
}

#[test]
fn layer_via_cut_keeps_opacity_and_blend_mode() {
    let mut s = red_square();
    s.execute("layer.new.layerViaCut", json!({})).unwrap();
    check_new_layer(&s);
}

#[test]
fn layer_via_cut_without_a_selection_still_makes_a_plain_layer() {
    let mut s = red_square();
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("layer.new.layerViaCut", json!({})).unwrap();
    assert_eq!((active(&s).opacity, active(&s).blend), (1.0, BlendMode::Normal));
}

/// The Background has no look of its own to pass on.
#[test]
fn layer_via_copy_of_the_background_is_a_plain_layer() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 40})).unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 20, "height": 40})).unwrap();
    s.execute("layer.new.layerViaCopy", json!({})).unwrap();
    let layer = active(&s);
    assert_eq!((layer.opacity, layer.blend, layer.effects.items.len()), (1.0, BlendMode::Normal, 0));
}

//! #18467: Convert to Layers, as measured in the reference application. Contents with several
//! layers become a group named "<smart object name> - Smart Object Group", blend Normal. Contents
//! with one pixel layer become one pixel layer named after the smart object, also when the smart
//! object has a mask, effects, opacity or fill opacity: those move onto the layer and the composite
//! does not change. Contents whose one layer is a group, type or shape layer were not measured and
//! keep today's behaviour.

use photocraft_color::BlendMode;
use photocraft_doc::{Layer, LayerContent, LayerId};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

const TO_LAYERS: &str = "layer.smartObjects.convertToLayers";

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 48, "height": 40, "background": "white"})).unwrap();
    s
}

/// Adds a pixel layer on top with a block of `rgba` and returns its id.
fn pixel_layer(s: &mut Session, r: Rect, rgba: [f32; 4]) -> u64 {
    let id = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    s.edit("setup", |doc, _| {
        doc.layer_mut(LayerId(id)).unwrap().surface_mut().unwrap().fill_rect(r, &rgba);
        Ok(())
    })
    .unwrap();
    id
}

/// A smart object named "SO-PSD" holding one pixel layer; its id.
fn one_layer_smart_object(s: &mut Session) -> u64 {
    pixel_layer(s, Rect::new(8, 6, 30, 28), [0.9, 0.2, 0.1, 1.0]);
    let id = s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.setProps", json!({"layer": id, "name": "SO-PSD"})).unwrap();
    id
}

/// Reveal Selection on the active layer; the selection is then gone (the mask holds it).
fn mask_from_selection(s: &mut Session) {
    s.execute("layer.layerMask.revealSelection", json!({})).unwrap();
    if s.active().unwrap().doc.selection.is_some() {
        s.execute("select.deselect", json!({})).unwrap();
    }
    assert!(s.active().unwrap().doc.selection.is_none());
}

fn flat(s: &Session) -> Vec<[f32; 4]> {
    photocraft_compose::flatten(&s.active().unwrap().doc).into_px()
}

fn max_diff(a: &[[f32; 4]], b: &[[f32; 4]]) -> f32 {
    a.iter().zip(b).flat_map(|(p, q)| (0..4).map(move |c| (p[c] - q[c]).abs())).fold(0.0, f32::max)
}

fn layer(s: &Session, id: u64) -> Layer {
    s.active().unwrap().doc.layer(LayerId(id)).unwrap().clone()
}

/// Runs Convert to Layers, checks the composite is kept, and returns the result and the new layer.
#[track_caller]
fn convert_keeping_the_look(s: &mut Session, case: &str) -> (Value, Layer) {
    let before = flat(s);
    let r = s.execute(TO_LAYERS, json!({})).unwrap();
    let after = flat(s);
    assert!(max_diff(&after, &before) <= 1.0 / 255.0 + 1e-6, "{case}: the composite changed by {}", max_diff(&after, &before));
    let l = layer(s, r["layer"].as_u64().unwrap());
    (r, l)
}

#[test]
fn several_layers_become_a_group_named_after_the_smart_object() {
    let mut s = session();
    let a = pixel_layer(&mut s, Rect::new(4, 4, 20, 20), [0.9, 0.2, 0.1, 1.0]);
    let b = pixel_layer(&mut s, Rect::new(14, 10, 40, 30), [0.1, 0.3, 0.9, 1.0]);
    s.execute("layer.select", json!({"layer": a})).unwrap();
    s.execute("layer.select", json!({"layer": b, "mode": "add"})).unwrap();
    let id = s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.setProps", json!({"layer": id, "name": "SO-PSD"})).unwrap();
    let (r, g) = convert_keeping_the_look(&mut s, "two layers");
    assert_eq!(r["group"], true);
    assert_eq!(g.name, "SO-PSD - Smart Object Group");
    assert_eq!(g.blend, BlendMode::Normal);
    assert_eq!(g.children().map(<[Layer]>::len), Some(2));
}

#[test]
fn one_pixel_layer_takes_the_smart_objects_mask() {
    let mut s = session();
    one_layer_smart_object(&mut s);
    s.execute("select.rect", json!({"x": 12, "y": 10, "width": 10, "height": 8})).unwrap();
    mask_from_selection(&mut s);
    let (r, l) = convert_keeping_the_look(&mut s, "mask");
    assert_eq!(r["group"], false, "one layer, not a group");
    assert_eq!(l.name, "SO-PSD");
    assert!(matches!(l.content, LayerContent::Raster(_)));
    assert!(l.mask.is_some(), "the mask stays on the layer");
}

#[test]
fn one_pixel_layer_takes_the_smart_objects_effects() {
    let mut s = session();
    one_layer_smart_object(&mut s);
    s.execute("layer.layerStyle.dropShadow", json!({"size": 4, "distance": 3})).unwrap();
    let (r, l) = convert_keeping_the_look(&mut s, "drop shadow");
    assert_eq!(r["group"], false, "one layer, not a group");
    assert_eq!(l.name, "SO-PSD");
    assert!(matches!(l.content, LayerContent::Raster(_)));
    assert!(!l.effects.items.is_empty() && l.effects.enabled, "the effects stay on the layer");
}

#[test]
fn one_pixel_layer_takes_the_smart_objects_opacity_and_fill() {
    let mut s = session();
    let id = one_layer_smart_object(&mut s);
    s.execute("layer.setProps", json!({"layer": id, "opacity": 0.6})).unwrap();
    let (r, l) = convert_keeping_the_look(&mut s, "opacity");
    assert_eq!(r["group"], false);
    assert!((l.opacity - 0.6).abs() < 1e-6, "opacity {}", l.opacity);

    let mut s = session();
    one_layer_smart_object(&mut s);
    s.execute("layer.layerStyle.blendingOptions", json!({"fillOpacity": 50})).unwrap();
    let (r, l) = convert_keeping_the_look(&mut s, "fill opacity");
    assert_eq!(r["group"], false, "one layer, not a group");
    assert_eq!(l.name, "SO-PSD");
    assert!((l.fill_opacity - 0.5).abs() < 1e-6, "fill opacity {}", l.fill_opacity);
}

#[test]
fn one_pixel_layer_takes_all_of_them_at_once() {
    let mut s = session();
    let id = one_layer_smart_object(&mut s);
    s.execute("layer.setProps", json!({"layer": id, "opacity": 0.8})).unwrap();
    s.execute("layer.layerStyle.blendingOptions", json!({"fillOpacity": 70})).unwrap();
    s.execute("layer.layerStyle.dropShadow", json!({"size": 4, "distance": 3})).unwrap();
    s.execute("select.rect", json!({"x": 10, "y": 8, "width": 14, "height": 14})).unwrap();
    mask_from_selection(&mut s);
    let (r, l) = convert_keeping_the_look(&mut s, "mask, effects, opacity and fill");
    assert_eq!(r["group"], false, "one layer, not a group");
    assert_eq!(l.name, "SO-PSD");
    assert!(l.mask.is_some() && !l.effects.items.is_empty());
    assert!((l.opacity - 0.8).abs() < 1e-6 && (l.fill_opacity - 0.7).abs() < 1e-6);
    s.undo();
    assert!(matches!(layer(&s, id).content, LayerContent::Smart(_)), "one undoable step");
}

#[test]
fn a_one_layer_type_contents_keeps_todays_group() {
    let mut s = session();
    s.execute("type.create", json!({"text": "Hi", "size": 14, "x": 4, "y": 20})).unwrap();
    let id = s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.setProps", json!({"layer": id, "name": "SO-PSD"})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    let r = s.execute(TO_LAYERS, json!({})).unwrap();
    assert_eq!(r["group"], true, "not measured: the mask stays on a group, as before");
}

/// A knockout on the smart layer itself: the folded layer would carry none of it, so the layers beneath would show
/// where the smart object punched through them. A smart layer with a knockout keeps its group, which carries the
/// setting, with or without a mask, and the composite is kept; without a knockout the one layer still folds.
#[test]
fn a_knockout_on_the_smart_layer_keeps_the_group() {
    for knockout in ["none", "shallow", "deep"] {
        for masked in [false, true] {
            let case = format!("knockout {knockout}, mask {masked}");
            let mut s = session();
            pixel_layer(&mut s, Rect::new(0, 0, 48, 40), [1.0, 1.0, 0.0, 1.0]);
            let id = one_layer_smart_object(&mut s);
            s.execute("layer.layerStyle.blendingOptions", json!({"layer": id, "knockout": knockout, "fillOpacity": 50})).unwrap();
            assert_eq!(layer(&s, id).advanced.knockout.name(), knockout, "{case}: the smart layer's own knockout");
            if masked {
                s.execute("select.rect", json!({"x": 10, "y": 8, "width": 16, "height": 16})).unwrap();
                mask_from_selection(&mut s);
            }
            let (r, l) = convert_keeping_the_look(&mut s, &case);
            if knockout == "none" {
                assert_eq!(r["group"], false, "{case}: folds into one layer");
                continue;
            }
            assert_eq!(r["group"], true, "{case}: the group keeps the knockout");
            assert_eq!(l.name, "SO-PSD - Smart Object Group", "{case}");
            assert_eq!(l.advanced.knockout.name(), knockout, "{case}: the knockout setting survives on the group");
        }
    }
}

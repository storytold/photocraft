//! #30012: Flatten All Masks also turns masked type layers, smart objects and solid colour fills into
//! pixel layers.

use photocraft_doc::{Layer, LayerContent, LayerId};
use serde_json::{Value, json};

use crate::Session;

const FLATTEN: &str = "file.scripts.flattenAllMasks";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, params).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn document(depth: u32) -> Session {
    let mut s = crate::session();
    run(&mut s, "file.new", json!({"width": 200, "height": 150, "background": "white", "depth": depth}));
    s
}

fn active(s: &Session) -> LayerId {
    s.active().unwrap().active_layer.unwrap()
}

fn layer(s: &Session, id: LayerId) -> &Layer {
    s.active().unwrap().doc.layer(id).unwrap()
}

fn shown(s: &Session) -> Vec<[f32; 4]> {
    let doc = &s.active().unwrap().doc;
    photocraft_compose::render(doc, doc.bounds()).px.clone()
}

/// A new layer of this kind above the active one.
fn add(s: &mut Session, kind: &str) -> LayerId {
    match kind {
        "type" => {
            run(s, "type.create", json!({"text": "Mask", "x": 20, "y": 90, "size": 60, "color": "#aa2200"}));
        }
        "smart" => {
            run(s, "layer.new.layer", json!({}));
            crate::tests::fill_active(s, None, "#2255cc");
            run(s, "layer.smartObjects.convertToSmartObject", json!({}));
        }
        "solid" => {
            run(s, "layer.newFillLayer.solidColor", json!({"color": "#000000"}));
        }
        "gradient" => {
            run(s, "layer.newFillLayer.gradient", json!({"from": "#ff0000", "to": "#0000ff"}));
        }
        "adjustment" => {
            run(s, "layer.newAdjustmentLayer.invert", json!({}));
        }
        other => panic!("{other}"),
    }
    active(s)
}

/// Gives the active layer a mask that hides the right half of the canvas.
fn mask_right_half(s: &mut Session) {
    let id = active(s);
    if layer(s, id).mask.is_some() {
        run(s, "layer.layerMask.delete", json!({}));
    }
    run(s, "select.rect", json!({"x": 0, "y": 0, "width": 100, "height": 150}));
    run(s, "layer.layerMask.revealSelection", json!({}));
}

#[test]
fn each_kind_becomes_pixels_that_look_the_same() {
    for kind in ["type", "smart", "solid"] {
        for grouped in [false, true] {
            let mut s = document(8);
            let id = add(&mut s, kind);
            mask_right_half(&mut s);
            run(&mut s, "layer.setProps", json!({"opacity": 0.2, "blend": "multiply"}));
            if grouped {
                run(&mut s, "layer.groupLayers", json!({}));
                mask_right_half(&mut s);
            }
            let (mut before, old, was_active) = (shown(&s), layer(&s, id).clone(), active(&s));
            if kind == "type" {
                // Type mixes its soft edges in a gamma of its own, which pixels don't: as Rasterize Type leaves them.
                run(&mut s, "layer.rasterize.type", json!({"layer": id.0}));
                before = shown(&s);
                s.undo();
            }
            assert!(!matches!(old.content, LayerContent::Raster(_)), "{kind}");

            let reply = run(&mut s, FLATTEN, json!({}));
            assert_eq!((&reply["flattened"], &reply["skipped"]), (&json!(1), &json!(u32::from(grouped))), "{kind}, in a group: {grouped}");
            let flat = layer(&s, id);
            assert!(flat.mask.is_none() && matches!(flat.content, LayerContent::Raster(_)), "{kind}");
            assert!(flat.opacity == old.opacity && flat.blend == old.blend, "{kind}");
            assert!(flat.surface().unwrap().content_bounds().x1 <= 100, "{kind}: the hidden part is gone");
            assert_eq!(active(&s), was_active, "{kind}");
            if grouped {
                assert!(layer(&s, was_active).mask.is_some(), "a group keeps its own mask");
            }
            let off = shown(&s).iter().zip(&before).flat_map(|(p, q)| (0..4).map(move |c| (p[c] - q[c]).abs())).fold(0.0f32, f32::max);
            assert!(off <= 1.01 / 255.0, "{kind}: the picture changed by {off}");

            s.undo();
            assert!(layer(&s, id).content == old.content && layer(&s, id).mask == old.mask, "{kind}: one step brings it back");
        }
    }
}

/// Adjustment layers keep their mask, and so do the cases that were not measured.
#[test]
fn the_other_cases_are_left() {
    let left = |what: &str, depth: u32, kind: &str, change: fn(&mut Session)| {
        let mut s = document(depth);
        let id = add(&mut s, kind);
        mask_right_half(&mut s);
        change(&mut s);
        let old = layer(&s, id).clone();
        let reply = run(&mut s, FLATTEN, json!({}));
        assert_eq!(reply["flattened"], 0, "{what}");
        assert!(layer(&s, id).content == old.content && layer(&s, id).mask == old.mask, "{what}");
    };
    left("an adjustment layer", 8, "adjustment", |_| {});
    left("a gradient fill", 8, "gradient", |_| {});
    left("a solid fill in 16 bit", 16, "solid", |_| {});
    left("effects", 8, "smart", |s| {
        run(s, "layer.layerStyle.stroke", json!({"size": 3}));
    });
    left("Transparency Shapes Layer off", 8, "solid", |s| {
        run(s, "layer.layerStyle.blendingOptions", json!({"transparencyShapesLayer": false}));
    });
    left("a disabled mask", 8, "smart", |s| {
        run(s, "layer.layerMask.enabled", json!({}));
    });
    left("a smart filter", 8, "smart", |s| {
        run(s, "filter.blur.gaussianBlur", json!({"radius": 2}));
    });
}

/// Blend If hides a layer by its own colours. Baked pixels have the colours of the effects, which must not bring it back.
#[test]
fn flattened_effects_stay_hidden_where_blend_if_hides_the_layer() {
    let mut s = document(8);
    run(&mut s, "layer.new.layer", json!({}));
    crate::tests::fill_active(&mut s, None, "#ff0000");
    run(&mut s, "layer.layerStyle.colorOverlay", json!({"color": "#00ff00"}));
    run(&mut s, "layer.layerStyle.blendingOptions", json!({"blendIf": {"channel": "green", "thisLayer": [128, 128, 255, 255]}}));
    let before = shown(&s);
    assert_eq!(run(&mut s, "file.scripts.flattenAllLayerEffects", json!({}))["flattened"], 1);
    assert_eq!(shown(&s), before);
}

/// The baked pixels leave out what the layer keeps: a channel it excludes and a Blend If range on its own colour apply
/// once, from the layer, not also from the pixels.
#[test]
fn channel_restrictions_and_blend_if_stay_on_the_layer() {
    let settings = [
        ("a channel left out", json!({"channels": [false, true, true]})),
        ("a Blend If ramp", json!({"blendIf": {"channel": "gray", "thisLayer": [0, 0, 60, 120]}})),
    ];
    for (what, options) in settings {
        let mut s = document(8);
        run(&mut s, "layer.newFillLayer.solidColor", json!({"color": "#ff0000"}));
        mask_right_half(&mut s);
        run(&mut s, "layer.layerStyle.blendingOptions", options);
        let id = active(&s);
        let before = shown(&s);
        let reply = run(&mut s, FLATTEN, json!({}));
        assert_eq!(reply["flattened"], 1, "{what}");
        assert!(matches!(layer(&s, id).content, LayerContent::Raster(_)), "{what}");
        let off = |a: &[[f32; 4]], b: &[[f32; 4]]| a.iter().zip(b).flat_map(|(p, q)| (0..4).map(move |c| (p[c] - q[c]).abs())).fold(0.0f32, f32::max);
        assert!(off(&shown(&s), &before) <= 1.01 / 255.0, "{what}: the picture changed");
        if what == "a channel left out" {
            // Letting the channel blend again shows the fill's red, as it would have before the flatten.
            run(&mut s, "layer.layerStyle.blendingOptions", json!({"channels": [true, true, true]}));
            let red = shown(&s)[10];
            assert!(red[0] > 0.9 && red[1] < 0.1, "{what}: {red:?}");
        }
    }
}

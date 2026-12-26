//! #30001: Flatten All Layer Effects keeps the stroke along a mask's edge and applies the mask.

use photocraft_doc::{Layer, LayerContent, LayerId, Path, Subpath, VectorMask};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

const FLATTEN: &str = "file.scripts.flattenAllLayerEffects";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, params).unwrap_or_else(|e| panic!("{id}: {e}"))
}

/// A white document with a red square at 10,10 (30 x 30) and a 3 px black outside stroke.
fn session() -> (Session, LayerId) {
    let mut s = crate::session();
    run(&mut s, "file.new", json!({"width": 60, "height": 50, "background": "white"}));
    run(&mut s, "layer.new.layer", json!({}));
    let id = s.active().unwrap().active_layer.unwrap();
    s.edit("paint", |doc, _| {
        doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(Rect::new(10, 10, 40, 40), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    stroke(&mut s);
    (s, id)
}

fn stroke(s: &mut Session) {
    run(s, "layer.layerStyle.stroke", json!({"size": 3, "position": "outside", "color": "#000000"}));
}

/// A layer mask that reveals x 10 to 24.
fn mask(s: &mut Session) {
    run(s, "select.rect", json!({"x": 0, "y": 0, "width": 25, "height": 50}));
    run(s, "layer.layerMask.revealSelection", json!({}));
}

fn layer(s: &Session, id: LayerId) -> &Layer {
    s.active().unwrap().doc.layer(id).unwrap()
}

fn shown(s: &Session) -> Vec<[f32; 4]> {
    let doc = &s.active().unwrap().doc;
    photocraft_compose::render(doc, doc.bounds()).px.clone()
}

#[track_caller]
fn assert_same(a: &[[f32; 4]], b: &[[f32; 4]]) {
    let off = a.iter().zip(b).flat_map(|(p, q)| (0..4).map(move |c| (p[c] - q[c]).abs())).fold(0.0f32, f32::max);
    assert!(off < 0.01, "the picture changed by {off}");
}

#[test]
fn the_stroke_along_a_layer_mask_stays_and_the_mask_goes() {
    let (mut s, id) = session();
    mask(&mut s);
    let before = shown(&s);
    assert!(before[60 * 20 + 26][0] < 0.01, "the stroke follows the masked edge");
    let with_mask = layer(&s, id).clone();

    assert_eq!(run(&mut s, FLATTEN, json!({}))["flattened"], 1);
    assert_same(&shown(&s), &before);
    let flat = layer(&s, id);
    assert!(flat.mask.is_none() && flat.effects.items.is_empty());
    assert_eq!(flat.surface().unwrap().content_bounds(), Rect::new(7, 7, 28, 43));

    s.undo();
    let back = layer(&s, id);
    assert!(back.mask == with_mask.mask && back.effects == with_mask.effects && back.content == with_mask.content);
}

#[test]
fn a_vector_mask_and_a_mask_on_a_fill_layer_are_applied_too() {
    let (mut s, id) = session();
    s.edit("vector mask", |doc, _| {
        let path = Path::new(vec![Subpath::polygon(&[(12.0, 5.0), (30.0, 5.0), (30.0, 45.0), (12.0, 45.0)])]);
        doc.layer_mut(id).unwrap().vector_mask = Some(VectorMask::new(path));
        Ok(())
    })
    .unwrap();
    let before = shown(&s);
    run(&mut s, FLATTEN, json!({}));
    assert_same(&shown(&s), &before);
    assert!(layer(&s, id).vector_mask.is_none());

    let (mut s, _) = session();
    run(&mut s, "layer.newFillLayer.solidColor", json!({"color": "#00ff00"}));
    let fill = s.active().unwrap().active_layer.unwrap();
    if layer(&s, fill).mask.is_none() {
        run(&mut s, "layer.layerMask.revealAll", json!({}));
    }
    stroke(&mut s);
    let before = shown(&s);
    run(&mut s, FLATTEN, json!({}));
    assert_same(&shown(&s), &before);
    let flat = layer(&s, fill);
    assert!(flat.mask.is_none() && matches!(flat.content, LayerContent::Raster(_)));
}

/// A mask that hides the effects keeps today's path: it stays live on the baked pixels and masks them once.
#[test]
fn a_mask_that_hides_the_effects_stays_and_the_look_is_kept() {
    let (mut s, id) = session();
    mask(&mut s);
    s.edit("hides effects", |doc, _| {
        doc.layer_mut(id).unwrap().advanced.layer_mask_hides_effects = true;
        Ok(())
    })
    .unwrap();
    let (before, kept) = (shown(&s), layer(&s, id).mask.clone());
    assert!(before[60 * 20 + 26][0] > 0.99, "the mask hides the stroke: the white page shows");

    assert_eq!(run(&mut s, FLATTEN, json!({}))["flattened"], 1);
    assert_same(&shown(&s), &before);
    let flat = layer(&s, id);
    assert!(flat.mask == kept && flat.mask.as_ref().is_some_and(|m| m.enabled) && flat.effects.items.is_empty());
}

/// A layer whose bake area is past the compositor's render cap is an error that leaves the document,
/// its effects and its masks as they were, instead of a blank raster without them.
#[test]
fn a_layer_too_large_to_bake_is_an_error_and_keeps_its_masks() {
    let mut s = crate::session();
    run(&mut s, "file.new", json!({"width": 40000, "height": 30000, "background": "transparent"}));
    run(&mut s, "layer.new.layer", json!({}));
    let id = s.active().unwrap().active_layer.unwrap();
    run(&mut s, "layer.layerMask.revealAll", json!({}));
    stroke(&mut s);
    let before = layer(&s, id).clone();
    assert!(before.mask.is_some() && !before.effects.items.is_empty());

    for cmd in [FLATTEN, "file.scripts.flattenAllMasks"] {
        let err = s.execute(cmd, json!({})).unwrap_err().to_string();
        assert!(err.contains("too large"), "{cmd}: {err}");
        let after = layer(&s, id);
        assert!(after.mask == before.mask && after.effects == before.effects && after.content == before.content, "{cmd}: the layer is untouched");
    }
}

#[test]
fn a_disabled_mask_and_the_masks_of_other_layers_stay() {
    let (mut s, id) = session();
    mask(&mut s);
    run(&mut s, "layer.layerMask.enabled", json!({}));
    // A layer without effects, with an enabled mask.
    run(&mut s, "layer.new.layer", json!({}));
    crate::tests::fill_active(&mut s, None, "#0000ff");
    mask(&mut s);
    let plain = s.active().unwrap().active_layer.unwrap();
    let (before, kept) = (shown(&s), layer(&s, plain).mask.clone());
    assert!(kept.is_some());

    assert_eq!(run(&mut s, FLATTEN, json!({}))["flattened"], 1);
    assert_same(&shown(&s), &before);
    assert!(layer(&s, id).mask.as_ref().is_some_and(|m| !m.enabled) && layer(&s, id).effects.items.is_empty());
    assert_eq!(layer(&s, plain).mask, kept);
}

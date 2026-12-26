//! #30021: File › Scripts › Delete All Empty Layers treats a layer without pixels as empty, whatever mask or effects it
//! carries. A layer with any pixel stays, even at 1 % alpha or at layer opacity 0 %.

use photocraft_doc::{Effect, Layer, LayerId, LayerMask};
use serde_json::json;

use crate::Session;

const DELETE_EMPTY: &str = "file.scripts.deleteAllEmptyLayers";

/// A document whose Background has pixels, so deleting every other layer is allowed.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    s
}

/// A new empty layer above the active one; it becomes the active layer.
fn new_layer(s: &mut Session, name: &str) -> LayerId {
    s.execute("layer.new.layer", json!({"name": name})).unwrap();
    s.active().unwrap().active_layer.unwrap()
}

fn edit_layer(s: &mut Session, id: LayerId, f: impl FnOnce(&mut Layer)) {
    s.edit("test setup", |doc, _| {
        f(doc.layer_mut(id).unwrap());
        Ok(())
    })
    .unwrap();
}

fn with_mask(l: &mut Layer) {
    l.mask = Some(LayerMask::reveal_all());
}

fn with_effect(l: &mut Layer) {
    l.effects.items.push(Effect::default_drop_shadow());
}

fn has(s: &Session, id: LayerId) -> bool {
    s.active().unwrap().doc.layer(id).is_some()
}

fn delete_empty(s: &mut Session) -> u64 {
    s.execute(DELETE_EMPTY, json!({})).unwrap()["deleted"].as_u64().unwrap()
}

/// Puts the active layer into a new group, which becomes the active layer.
fn group(s: &mut Session) -> LayerId {
    s.execute("layer.groupLayers", json!({})).unwrap();
    s.active().unwrap().active_layer.unwrap()
}

#[test]
fn an_empty_layer_with_a_mask_or_effects_is_deleted() {
    let mut s = session();
    let masked = new_layer(&mut s, "masked");
    edit_layer(&mut s, masked, with_mask);
    let styled = new_layer(&mut s, "styled");
    edit_layer(&mut s, styled, with_effect);
    let both = new_layer(&mut s, "both");
    edit_layer(&mut s, both, |l| {
        with_mask(l);
        with_effect(l);
    });
    assert_eq!(delete_empty(&mut s), 3);
    assert!([masked, styled, both].iter().all(|id| !has(&s, *id)));
}

#[test]
fn a_group_that_holds_only_masked_or_styled_empty_layers_goes_with_them() {
    let mut s = session();
    let masked = new_layer(&mut s, "masked");
    edit_layer(&mut s, masked, with_mask);
    let grp = group(&mut s);
    // `deleted` counts the group; the layer inside goes with it.
    assert_eq!(delete_empty(&mut s), 1);
    assert!(!has(&s, masked) && !has(&s, grp));
}

#[test]
fn an_empty_group_with_a_mask_or_effects_is_deleted() {
    let mut s = session();
    let inner = new_layer(&mut s, "inner");
    let grp = group(&mut s);
    edit_layer(&mut s, grp, |l| {
        with_mask(l);
        with_effect(l);
    });
    // `deleted` counts the group; the layer inside goes with it.
    assert_eq!(delete_empty(&mut s), 1);
    assert!(!has(&s, inner) && !has(&s, grp));
}

#[test]
fn a_layer_with_pixels_is_kept_at_low_alpha_and_at_zero_opacity() {
    let mut s = session();
    let faint = new_layer(&mut s, "faint");
    edit_layer(&mut s, faint, |l| {
        with_mask(l);
        with_effect(l);
        l.surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(1, 1, 2, 2), &[0.0, 0.0, 0.0, 0.01]);
    });
    let transparent = new_layer(&mut s, "opacity 0");
    edit_layer(&mut s, transparent, |l| {
        with_mask(l);
        l.opacity = 0.0;
        l.surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(1, 1, 2, 2), &[1.0, 0.0, 0.0, 1.0]);
    });
    assert_eq!(delete_empty(&mut s), 0);
    assert!(has(&s, faint) && has(&s, transparent));
}

//! #28546: a selection box picks a masked solid-colour fill layer only where its mask shows it, and
//! a masked pixel layer over all of its pixels.

use serde_json::{Value, json};

use super::*;

/// The mask shows 20,240 to 60,270.
const SHOWN: [i32; 4] = [20, 240, 40, 30];

/// A document with a new layer from `make`, whose mask shows [`SHOWN`]. Returns the layer.
fn session(make: impl Fn(&mut Session)) -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    make(&mut s);
    let id = s.active().unwrap().active_layer.unwrap();
    let mask = s.active().unwrap().doc.layer(id).unwrap().mask.is_some();
    if mask {
        s.execute("layer.layerMask.delete", json!({})).unwrap();
    }
    let [x, y, w, h] = SHOWN;
    s.execute("select.rect", json!({"x": x, "y": y, "width": w, "height": h})).unwrap();
    s.execute("layer.layerMask.revealSelection", json!({})).unwrap();
    (s, id)
}

fn fill_layer(s: &mut Session) {
    s.execute("layer.newFillLayer.solidColor", json!({"color": "#ff0000"})).unwrap();
}

/// Whether a box from `x`,`y` with `w` x `h` px takes the layer.
fn takes(s: &mut Session, id: LayerId, [x, y, w, h]: [i32; 4]) -> bool {
    let hits: Value = s.execute("layer.selectInRect", json!({"x": x, "y": y, "width": w, "height": h})).unwrap();
    hits["layers"].as_array().unwrap().iter().any(|hit| hit.as_u64() == Some(id.0))
}

const BESIDE: [i32; 4] = [200, 230, 100, 30];

#[test]
fn a_masked_solid_fill_is_picked_where_its_mask_shows_it() {
    let (mut s, id) = session(fill_layer);
    assert!(!takes(&mut s, id, BESIDE));
    assert!(!takes(&mut s, id, [60, 240, 20, 30]), "a box that ends where the mask does");
    assert!(takes(&mut s, id, [59, 269, 100, 20]), "one pixel of it");
    assert!(takes(&mut s, id, [0, 0, 400, 300]), "all of it");
    // Every pixel shows a little through a mask at half density.
    s.edit("density", |doc, _| {
        doc.layer_mut(id).unwrap().mask.as_mut().unwrap().density = 0.5;
        Ok(())
    })
    .unwrap();
    assert!(takes(&mut s, id, BESIDE));
}

#[test]
fn a_feathered_mask_shows_as_far_as_it_reaches() {
    let (mut s, id) = session(fill_layer);
    s.edit("feather", |doc, _| {
        doc.layer_mut(id).unwrap().mask.as_mut().unwrap().feather = 8.0;
        Ok(())
    })
    .unwrap();
    assert!(takes(&mut s, id, [62, 245, 4, 10]), "beside the mask's edge");
    assert!(!takes(&mut s, id, BESIDE));
}

#[test]
fn pixel_layers_and_unmeasured_fills_keep_their_bounds() {
    let (mut s, id) = session(|s| {
        s.execute("layer.new.layer", json!({})).unwrap();
        s.execute("edit.fill", json!({"contents": "color", "color": "#00ff00"})).unwrap();
    });
    assert!(takes(&mut s, id, BESIDE), "pixels the mask hides");
    let (mut s, id) = session(|s| drop(s.execute("layer.newFillLayer.gradient", json!({})).unwrap()));
    assert!(takes(&mut s, id, BESIDE), "a gradient fill");
    let (mut s, id) = session(fill_layer);
    s.execute("layer.layerMask.delete", json!({})).unwrap();
    assert!(takes(&mut s, id, BESIDE), "a fill without a mask");
}

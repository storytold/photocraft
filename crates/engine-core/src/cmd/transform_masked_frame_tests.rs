//! #28490: the transform box spans all of a masked layer's pixels, hidden ones included, on the
//! document measured in the reference application: 400×300, pixels at 100,75..300,225 and a layer
//! mask that hides x < 150.

use super::*;
use crate::Session;

const PIXELS: Rect = Rect { x0: 100, y0: 75, x1: 300, y1: 225 };

fn masked_layer() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(PIXELS, &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    mask(&mut s);
    s
}

/// Gives the active layer a linked mask that hides x < 150.
fn mask(s: &mut Session) {
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    set_mask(s, |m| m.surface.fill_rect(Rect::new(0, 0, 150, 300), &[0.0]));
}

fn set_mask(s: &mut Session, f: impl FnOnce(&mut photocraft_doc::LayerMask)) {
    s.edit("mask", |doc, active| {
        f(doc.layer_mut(active.unwrap()).unwrap().mask.get_or_insert_with(photocraft_doc::LayerMask::reveal_all));
        Ok(())
    })
    .unwrap();
}

/// The box of the active layer, and all of its pixels.
fn frame_and_pixels(s: &Session) -> (Rect, Rect) {
    let st = s.active().unwrap();
    let id = st.active_layer.unwrap();
    (transform_frame_of(&st.doc, &[id]), whole_layer_bounds(&st.doc, st.doc.layer(id).unwrap()))
}

#[test]
fn the_box_spans_the_hidden_pixels_whatever_the_state_of_the_mask() {
    type Change = fn(&mut photocraft_doc::LayerMask);
    let states: [(&str, Change); 5] = [
        ("linked", |_| {}),
        ("unlinked", |m| m.linked = false),
        ("feathered", |m| m.feather = 10.0),
        ("half density", |m| m.density = 0.5),
        ("hides everything", |m| m.surface.fill_rect(Rect::new(0, 0, 400, 300), &[0.0])),
    ];
    for (name, change) in states {
        let mut s = masked_layer();
        set_mask(&mut s, change);
        assert_eq!(frame_and_pixels(&s).0, PIXELS, "{name}");
    }
}

#[test]
fn the_box_of_a_masked_shape_spans_its_hidden_part() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    s.execute("shape.create", json!({"kind": "rect", "rect": [100, 75, 200, 150], "fill": "#e07020"})).unwrap();
    let before = frame_and_pixels(&s).0;
    mask(&mut s);
    assert_eq!(frame_and_pixels(&s).0, before, "the mask leaves the box as it was");
}

/// A fill layer has no pixels of its own: its box spans what its mask paints, the shown hole in it
/// included, as measured.
#[test]
fn the_box_of_a_fill_layer_spans_all_its_mask_paints() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    s.execute("layer.newFillLayer.solidColor", json!({"color": "#ff0000"})).unwrap();
    set_mask(&mut s, |m| {
        *m = photocraft_doc::LayerMask::reveal_all();
        m.surface.fill_rect(PIXELS, &[0.0]);
        m.surface.fill_rect(Rect::new(150, 100, 200, 200), &[1.0]);
    });
    assert_eq!(frame_and_pixels(&s).0, PIXELS);
}

#[test]
fn the_box_still_spans_the_hidden_pixels_after_a_crop() {
    for angle in [0.0, 10.0] {
        let mut s = masked_layer();
        s.execute("image.crop", json!({"x": -50, "y": -50, "width": 500, "height": 400, "angle": angle, "deleteCroppedPixels": false})).unwrap();
        let (frame, pixels) = frame_and_pixels(&s);
        assert_eq!(frame, pixels, "turned by {angle}");
        assert!(frame.width() >= PIXELS.width() && frame.height() >= PIXELS.height(), "none of the pixels are left out: {frame:?}");
    }
}

/// Frame from Layers sizes the frame by what the mask shows, as measured, not by the box.
#[test]
fn a_frame_from_a_masked_layer_takes_the_size_of_the_shown_part() {
    let mut s = masked_layer();
    let id = s.active().unwrap().active_layer.unwrap();
    let st = s.active().unwrap();
    assert_eq!(shown_frame(&st.doc, st.doc.layer(id).unwrap()), Rect::new(150, 75, 300, 225));
    let r = s.execute("layer.new.frameFromLayers", json!({})).unwrap();
    let doc = &s.active().unwrap().doc;
    let frame = doc.layer(LayerId(r["layer"].as_u64().unwrap())).unwrap().frame.as_ref().unwrap().bounds();
    assert_eq!(frame, Rect::new(150, 75, 300, 225));
}

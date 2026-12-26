//! Merge Visible keeps layer pixels past the canvas edge, as the other merges do (#5067); a
//! Background result still stops at the canvas.

use photocraft_doc::{Layer, LayerId};
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

fn painted(s: &mut Session, r: Rect) -> LayerId {
    let id = LayerId(s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap());
    s.edit("paint", |doc, _| {
        doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(r, &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    id
}

fn bounds(l: &Layer) -> Rect {
    crate::damage::layer_bounds(l).unwrap()
}

fn layers(s: &Session) -> &[Layer] {
    &s.active().unwrap().doc.layers
}

fn transparent_doc() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 80, "background": "transparent"})).unwrap();
    s
}

#[test]
fn merge_visible_keeps_pixels_past_the_canvas() {
    let mut s = transparent_doc();
    painted(&mut s, Rect::new(-30, 10, 40, 30));
    painted(&mut s, Rect::new(60, 20, 72, 32));
    s.execute("layer.mergeVisible", json!({})).unwrap();
    assert_eq!(layers(&s).len(), 1, "one merged layer");
    let merged = bounds(&layers(&s)[0]);
    assert!(merged.x0 < 0, "Merge Visible cut the pixels past the canvas: {merged:?}");
}

#[test]
fn merge_visible_onto_a_background_stays_inside_the_canvas() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 80})).unwrap();
    painted(&mut s, Rect::new(-30, 10, 40, 30));
    s.execute("layer.mergeVisible", json!({})).unwrap();
    let d = &s.active().unwrap().doc;
    assert!(d.is_background(d.layers[0].id), "the result is still the Background");
    let merged = bounds(&d.layers[0]);
    assert!(d.bounds().contains_rect(&merged), "the Background reaches past the canvas: {merged:?}");
}

#[test]
fn merge_visible_keeps_off_canvas_pixels_beside_a_hidden_layer_and_undoes() {
    let mut s = transparent_doc();
    let hidden = painted(&mut s, Rect::new(0, 0, 10, 10));
    painted(&mut s, Rect::new(-30, 10, 40, 30));
    painted(&mut s, Rect::new(60, 90, 72, 100));
    s.edit("hide", |doc, _| {
        doc.layer_mut(hidden).unwrap().visible = false;
        Ok(())
    })
    .unwrap();
    let before: Vec<LayerId> = layers(&s).iter().map(|l| l.id).collect();
    s.execute("layer.mergeVisible", json!({})).unwrap();
    assert_eq!(layers(&s).len(), 2, "the hidden layer stays beside the merged one");
    assert!(layers(&s).iter().any(|l| l.id == hidden && !l.visible), "the hidden layer is left alone");
    let merged = layers(&s).iter().find(|l| l.id != hidden).map(bounds).unwrap();
    assert!(merged.x0 < 0 && merged.y1 > 80, "Merge Visible cut the pixels past the canvas: {merged:?}");
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(layers(&s).iter().map(|l| l.id).collect::<Vec<_>>(), before, "undo brings the layers back");
    assert!(layers(&s).iter().filter_map(crate::damage::layer_bounds).any(|b| b.x0 < 0), "undo brings back the off-canvas pixels");
}

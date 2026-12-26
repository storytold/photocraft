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

/// A Clarity or a filter layer reads neighbouring pixels. Merging it with a layer that goes past the
/// canvas must leave the picture on the canvas as it was, and still keep the pixels past it.
#[test]
fn merge_visible_keeps_the_picture_at_the_canvas_edge_under_layers_that_read_neighbours() {
    use photocraft_doc::{Adjustment, FilterLayer, LayerContent};
    let clarity = LayerContent::Adjustment(Adjustment::ClarityDehaze { clarity: 100.0, dehaze: 0.0 });
    let blur = LayerContent::Filter(FilterLayer { command: "filter.blur.gaussianBlur".into(), params: json!({"radius": 8.0}) });
    for (name, content) in [("Clarity", clarity), ("Blur", blur)] {
        let mut s = transparent_doc();
        let id = painted(&mut s, Rect::new(-60, -40, 160, 120));
        s.edit("paint", |doc, _| {
            let px = doc.layer_mut(id).unwrap().surface_mut().unwrap();
            px.fill_rect(Rect::new(0, 0, 100, 80), &[0.45, 0.45, 0.45, 1.0]);
            px.fill_rect(Rect::new(20, 0, 50, 80), &[0.6, 0.6, 0.6, 1.0]);
            doc.layers.push(Layer::new(name, content));
            Ok(())
        })
        .unwrap();
        let shown = |s: &Session| {
            let d = &s.active().unwrap().doc;
            photocraft_compose::render(d, d.bounds())
        };
        let before = shown(&s);
        s.execute("layer.mergeVisible", json!({})).unwrap();
        assert_eq!(layers(&s).len(), 1, "{name}: one merged layer");
        assert!(bounds(&layers(&s)[0]).x0 < 0, "{name}: the pixels past the canvas are kept");
        let after = shown(&s);
        let worst = before.px.iter().zip(&after.px).flat_map(|(a, b)| (0..4).map(move |c| (a[c] - b[c]).abs())).fold(0.0f32, f32::max);
        assert!(worst < 0.01, "{name}: the picture changed by up to {worst}");
    }
}

/// Merging sparse artwork under such a layer stores no blank tiles for the transparent canvas.
#[test]
fn merge_visible_under_a_filter_layer_stores_no_blank_tiles() {
    use photocraft_doc::{FilterLayer, LayerContent};
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 1500, "height": 1200, "background": "transparent"})).unwrap();
    painted(&mut s, Rect::new(-40, -40, 60, 60));
    painted(&mut s, Rect::new(1450, 1150, 1540, 1240));
    let blur = LayerContent::Filter(FilterLayer { command: "filter.blur.gaussianBlur".into(), params: json!({"radius": 4.0}) });
    s.edit("blur", |doc, _| {
        doc.layers.push(Layer::new("Blur", blur));
        Ok(())
    })
    .unwrap();
    s.execute("layer.mergeVisible", json!({})).unwrap();
    let merged = layers(&s)[0].surface().unwrap();
    let mut pruned = merged.clone();
    pruned.prune();
    assert!(pruned.tile_count() > 0);
    assert_eq!(merged.tile_count(), pruned.tile_count(), "blank tiles are stored");
}

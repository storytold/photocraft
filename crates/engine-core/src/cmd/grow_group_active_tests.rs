//! #31857: with a layer group active Grow selects the whole canvas, because a group has no pixels of its own.

use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

const WHITE: (i32, i32) = (20, 20);
const GREEN: (i32, i32) = (160, 130);

/// A white canvas of 300 x 200 px with a group, which is active, of one green square of 40 x 40 px.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 200, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("square", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::from_xywh(150, 120, 40, 40), &[0.0, 0.6, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("layer.groupLayers", json!({})).unwrap();
    s
}

/// How many pixels a command selects from a small square at `(x, y)`.
fn selected(command: &str, (x, y): (i32, i32), params: Value) -> usize {
    let mut s = session();
    s.execute("select.rect", json!({"x": x, "y": y, "width": 4, "height": 4})).unwrap();
    s.execute(command, params).unwrap();
    assert!(command != "select.grow" || s.active().unwrap().history.entries().last().is_some_and(|name| name == "Grow"));
    let doc = &s.active().unwrap().doc;
    photocraft_algo::selection::mask_from_surface(doc.selection.as_ref(), doc.bounds()).iter().filter(|v| **v >= 0.5).count()
}

#[test]
fn grow_selects_the_whole_canvas() {
    for start in [WHITE, GREEN] {
        assert_eq!(selected("select.grow", start, json!({"tolerance": 0})), 60_000, "from {start:?}");
    }
}

#[test]
fn a_canvas_too_large_to_sample_is_refused_before_anything_is_read() {
    let mut s = session();
    s.execute("select.rect", json!({"x": 20, "y": 20, "width": 4, "height": 4})).unwrap();
    s.edit("huge", |doc, _| {
        doc.size = photocraft_geom::Size::new(300_000, 300_000);
        Ok(())
    })
    .unwrap();
    let error = s.execute("select.grow", json!({})).unwrap_err().to_string();
    assert!(error.contains("too large"), "{error}");
}

#[test]
fn similar_and_a_grow_over_all_layers_still_read_the_picture() {
    let (green, white) = (40 * 40, 60_000 - 40 * 40);
    for (command, params) in [("select.similar", json!({})), ("select.grow", json!({"sampleAllLayers": true}))] {
        assert_eq!(selected(command, GREEN, params.clone()), green, "{command}");
        assert_eq!(selected(command, WHITE, params), white, "{command}");
    }
}

//! #31855: Grow does not spread between opaque and fully transparent pixels, whatever the tolerance.

use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

/// The layers Shapes, active, and Top above it: `(Shapes, Top)`.
fn session() -> (Session, u64, u64) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 200, "background": "white"})).unwrap();
    let mut layer = |name: &str, squares: &[(Rect, [f32; 4])]| {
        let id = s.execute("layer.new.layer", json!({"name": name})).unwrap()["layer"].as_u64().unwrap();
        s.edit("squares", |doc, active| {
            let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            squares.iter().for_each(|(rect, colour)| surface.fill_rect(*rect, colour));
            Ok(())
        })
        .unwrap();
        id
    };
    let near_red = [235.0 / 255.0, 15.0 / 255.0, 15.0 / 255.0, 1.0];
    let shapes = layer(
        "Shapes",
        &[
            (Rect::from_xywh(20, 20, 60, 60), [1.0, 0.0, 0.0, 1.0]),
            (Rect::from_xywh(80, 20, 40, 60), near_red),
            (Rect::from_xywh(200, 20, 60, 60), [1.0, 0.0, 0.0, 1.0]),
            (Rect::from_xywh(20, 120, 60, 60), [0.0, 0.0, 1.0, 1.0]),
        ],
    );
    let top = layer("Top", &[(Rect::from_xywh(230, 120, 50, 50), [1.0, 1.0, 0.0, 1.0])]);
    (s, shapes, top)
}

/// How many pixels `command` selects on `layer`, from a small square at `(x, y)`.
fn selected(s: &mut Session, layer: u64, (x, y): (i32, i32), command: &str, tolerance: u32) -> usize {
    s.execute("layer.select", json!({"layer": layer})).unwrap();
    s.execute("select.rect", json!({"x": x, "y": y, "width": 4, "height": 4})).unwrap();
    s.execute(command, json!({"tolerance": tolerance})).unwrap();
    let doc = &s.active().unwrap().doc;
    photocraft_algo::selection::mask_from_surface(doc.selection.as_ref(), doc.bounds()).iter().filter(|v| **v >= 0.5).count()
}

#[test]
fn grow_from_a_shape_stays_on_the_opaque_pixels() {
    let (mut s, shapes, _) = session();
    // The red square and the one that touches it, at the highest tolerance; the first one alone at a low one.
    assert_eq!(selected(&mut s, shapes, (40, 40), "select.grow", 255), 60 * 60 + 40 * 60);
    assert_eq!(selected(&mut s, shapes, (40, 40), "select.grow", 5), 60 * 60);
}

#[test]
fn grow_and_similar_from_transparent_pixels_take_all_of_them() {
    let (mut s, _, top) = session();
    for (command, tolerance) in [("select.grow", 0), ("select.grow", 32), ("select.grow", 255), ("select.similar", 0), ("select.similar", 32)] {
        assert_eq!(selected(&mut s, top, (10, 10), command, tolerance), 57_500, "{command} at {tolerance}");
    }
    assert_eq!(selected(&mut s, top, (10, 10), "select.similar", 255), 60_000, "not measured, so as before");
}

#[test]
fn a_faint_pixel_still_matches_at_the_highest_tolerance() {
    let matcher = photocraft_algo::selection::ColorMatcher::new([[1.0, 0.0, 0.0, 1.0]], 1.0).unwrap().apart_from_transparent();
    assert!([8e-6, 1e-7].iter().all(|alpha| matcher.matches([1.0, 0.0, 0.0, *alpha])) && !matcher.matches([0.0; 4]));
}

/// Not measured, so as before: half transparent pixels match both sides.
#[test]
fn partly_transparent_pixels_still_match_at_a_high_tolerance() {
    let (mut s, shapes, _) = session();
    s.edit("soft edge", |doc, _| {
        let layer = doc.layers.iter_mut().find(|l| l.id.0 == shapes).unwrap();
        layer.surface_mut().unwrap().fill_rect(Rect::from_xywh(10, 20, 10, 60), &[1.0, 0.0, 0.0, 0.5]);
        Ok(Value::Null)
    })
    .unwrap();
    assert_eq!(selected(&mut s, shapes, (40, 40), "select.grow", 200), 60 * 60 + 40 * 60 + 10 * 60);
}

//! Stroke layers (#6821): Brush strokes on them stay editable paths with per-point width and
//! opacity; the native format keeps them, PSD gets their pixels, Rasterize Layer turns them into a
//! pixel layer.

use photocraft_doc::{Document, LayerContent, LayerId, StrokeLayer};
use photocraft_engine::Session;
use serde_json::json;

/// A white 100 x 100 document with an empty stroke layer active.
fn doc_with_stroke_layer() -> (Session, LayerId) {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 100, "height": 100, "background": "white"})).unwrap();
    let id = s.execute("layer.new.strokeLayer", json!({})).unwrap()["layer"].as_u64().unwrap();
    (s, LayerId(id))
}

/// A pen stroke from light to full pressure, size following pressure.
fn pen_stroke(s: &mut Session) -> serde_json::Value {
    s.execute(
        "paint.stroke",
        json!({"points": [[10, 50, 0.2], [50, 50, 0.6], [90, 50, 1.0]], "size": 12, "hardness": 1.0, "color": "#ff0000", "brush": {"pressureSize": true}}),
    )
    .unwrap()
}

fn strokes(doc: &Document, id: LayerId) -> &StrokeLayer {
    match &doc.layer(id).expect("the stroke layer").content {
        LayerContent::Strokes(st) => st,
        other => panic!("expected a stroke layer, found a {} layer", other.kind_name()),
    }
}

/// Alpha of the layer's own pixels at `(x, y)`.
fn alpha(doc: &Document, id: LayerId, x: i32, y: i32) -> f32 {
    doc.layer(id).and_then(|l| l.surface()).map_or(0.0, |s| s.pixel(x, y).last().copied().unwrap_or(0.0))
}

/// How many pixels of column `x` the layer covers.
fn thickness(doc: &Document, id: LayerId, x: i32) -> usize {
    (0..100).filter(|y| alpha(doc, id, x, *y) > 0.5).count()
}

#[test]
fn a_brush_stroke_on_a_stroke_layer_is_kept_as_a_path_with_its_pressure() {
    let (mut s, id) = doc_with_stroke_layer();
    pen_stroke(&mut s);
    let doc = &s.active().unwrap().doc;
    let st = strokes(doc, id);
    assert_eq!(st.strokes.len(), 1, "one stroke recorded");
    let points = &st.strokes[0].points;
    assert_eq!(points.len(), 3, "every point of the stroke is kept");
    assert!(points[0].width < points[2].width, "light pressure is thinner than full pressure");
    // The layer shows the stroke, thin where the pen was light, and nothing away from it.
    assert!(alpha(doc, id, 50, 50) > 0.99, "the stroke is drawn");
    assert_eq!(alpha(doc, id, 50, 20), 0.0, "nothing is drawn away from it");
    assert!(thickness(doc, id, 85) > thickness(doc, id, 15), "the full-pressure end is thicker");
    // A second stroke is added on top, and Undo takes back only that one.
    s.execute("paint.stroke", json!({"points": [[50, 10], [50, 90]], "size": 4})).unwrap();
    assert_eq!(strokes(&s.active().unwrap().doc, id).strokes.len(), 2);
    s.execute("edit.undo", json!({})).unwrap();
    let doc = &s.active().unwrap().doc;
    assert_eq!(strokes(doc, id).strokes.len(), 1);
    assert_eq!(alpha(doc, id, 50, 20), 0.0, "Undo clears the second stroke's pixels too");
}

#[test]
fn moving_a_stroke_layer_moves_its_strokes() {
    let (mut s, id) = doc_with_stroke_layer();
    pen_stroke(&mut s);
    let before = strokes(&s.active().unwrap().doc, id).strokes[0].points[0];
    s.execute("layer.translate", json!({"layer": id.0, "dx": 0, "dy": 20})).unwrap();
    let doc = &s.active().unwrap().doc;
    let after = strokes(doc, id).strokes[0].points[0];
    assert!(after.y > before.y && after.x == before.x, "the path moved down with the layer");
    assert!(alpha(doc, id, 50, 70) > 0.99 && alpha(doc, id, 50, 50) == 0.0, "the pixels moved with it");
}

#[test]
fn the_native_format_keeps_the_strokes_and_psd_keeps_their_pixels() {
    let (mut s, id) = doc_with_stroke_layer();
    pen_stroke(&mut s);
    let saved = strokes(&s.active().unwrap().doc, id).strokes.clone();
    let dir = std::env::temp_dir().join(format!("photocraft-stroke-layer-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();

    let native = dir.join("strokes.pcraft");
    s.execute("file.saveACopy", json!({"path": native})).unwrap();
    let reopened = photocraft_io::import("strokes.pcraft", &std::fs::read(&native).unwrap()).unwrap().document;
    let layer = reopened.layers.iter().find(|l| matches!(l.content, LayerContent::Strokes(_))).expect("a stroke layer after reopening");
    let LayerContent::Strokes(st) = &layer.content else { unreachable!() };
    assert_eq!(st.strokes, saved, "every stroke comes back editable");
    assert!(st.cache.pixel(50, 50).last().is_some_and(|a| *a > 0.99), "with its pixels");

    let psd = dir.join("strokes.psd");
    s.execute("file.saveACopy", json!({"path": psd})).unwrap();
    let reopened = photocraft_io::import("strokes.psd", &std::fs::read(&psd).unwrap()).unwrap().document;
    assert!(!reopened.walk().iter().any(|(_, _, l)| matches!(l.content, LayerContent::Strokes(_))), "PSD has no stroke layers");
    let top = reopened.layers.last().expect("the layer above the Background");
    assert!(matches!(top.content, LayerContent::Raster(_)), "the stroke layer is a pixel layer in the PSD");
    assert!(top.surface().is_some_and(|px| px.pixel(50, 50).last().is_some_and(|a| *a > 0.99)), "holding the strokes' pixels");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn rasterize_layer_turns_the_strokes_into_the_same_pixels() {
    let (mut s, id) = doc_with_stroke_layer();
    pen_stroke(&mut s);
    let shown = s.active().unwrap().doc.layer(id).and_then(|l| l.surface()).unwrap().read_region(photocraft_geom::Rect::new(0, 0, 100, 100));
    s.execute("layer.rasterize.layer", json!({"layer": id.0})).unwrap();
    let doc = &s.active().unwrap().doc;
    let LayerContent::Raster(px) = &doc.layer(id).unwrap().content else { panic!("a pixel layer after Rasterize Layer") };
    assert_eq!(px.read_region(photocraft_geom::Rect::new(0, 0, 100, 100)), shown, "the pixels did not change");
    // Now a pixel layer, the Eraser works on it as on any other.
    s.execute("paint.stroke", json!({"points": [[10, 50], [90, 50]], "size": 30, "erase": true})).unwrap();
    assert_eq!(alpha(&s.active().unwrap().doc, id, 50, 50), 0.0);
}

#[test]
fn the_eraser_is_refused_on_a_stroke_layer_rather_than_ignored() {
    let (mut s, id) = doc_with_stroke_layer();
    pen_stroke(&mut s);
    let err = s.execute("paint.stroke", json!({"points": [[10, 50], [90, 50]], "size": 30, "erase": true})).unwrap_err().to_string();
    assert!(err.contains("rasterize"), "the refusal says how to erase: {err}");
    assert_eq!(strokes(&s.active().unwrap().doc, id).strokes.len(), 1, "the stroke is left as it was");
}

#[test]
fn image_size_scales_the_strokes_and_draws_them_again() {
    let (mut s, id) = doc_with_stroke_layer();
    pen_stroke(&mut s);
    let before = strokes(&s.active().unwrap().doc, id).strokes[0].clone();
    s.execute("image.imageSize", json!({"width": 200, "height": 200})).unwrap();
    let doc = &s.active().unwrap().doc;
    let after = &strokes(doc, id).strokes[0];
    assert!(after.points[2].x > before.points[2].x, "the path follows the larger canvas");
    assert!(after.points[2].width > before.points[2].width, "and its width with it");
    // Drawn again at the new size, not stretched pixels: the far end is still there and solid.
    let end = (after.points[2].x as i32 - 2, after.points[2].y as i32);
    assert!(alpha(doc, id, end.0, end.1) > 0.99, "the stroke is drawn where its path now is");
}

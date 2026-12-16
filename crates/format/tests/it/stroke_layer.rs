//! Stroke layers (#6821) in the native format: their strokes come back editable, however long.

use std::sync::Arc;

use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::{Document, Layer, LayerContent, StrokeLayer, StrokePoint, VectorStroke};
use photocraft_format::*;

/// A stroke with more points than the manifest holds items (each point as JSON would be five)
/// saves and reopens with every point: its points are a blob, not manifest items.
#[test]
fn a_stroke_of_a_million_points_saves_and_reopens() {
    let mut doc = Document::new("Strokes", photocraft_geom::Size::new(64, 64), ColorMode::Rgb, SampleType::U8);
    let points: Vec<StrokePoint> =
        (0..1_000_000u32).map(|i| StrokePoint { x: (i % 64) as f32, y: (i / 15_625) as f32, width: 2.0 + (i % 3) as f32, opacity: 0.5 }).collect();
    let stroke = VectorStroke { points: Arc::new(points), color: Color::rgb(1.0, 0.0, 0.0), hardness: 0.5, parts: Arc::default() };
    let strokes = StrokeLayer { strokes: Arc::new(vec![stroke]), ..StrokeLayer::new(doc.pixel_format()) };
    doc.layers.push(Layer::new("Strokes", LayerContent::Strokes(strokes)));
    let bytes = save_to_bytes(&doc, &SaveOptions::default()).unwrap();
    assert_eq!(load_from_bytes(&bytes).unwrap(), doc, "every point comes back");
}

/// Strokes that share their points come back sharing one decoded list: a file naming one point
/// blob from many strokes can't make a load decode it again for each of them. (Each stroke keeps
/// its own parts.)
#[test]
fn strokes_naming_the_same_points_share_them_after_loading() {
    let mut doc = Document::new("Strokes", photocraft_geom::Size::new(64, 64), ColorMode::Rgb, SampleType::U8);
    let points = Arc::new((0..8u8).map(|i| StrokePoint { x: f32::from(i) * 8.0, y: 32.0, width: 4.0, opacity: 1.0 }).collect::<Vec<_>>());
    let stroke = |color| VectorStroke { points: points.clone(), color, hardness: 1.0, parts: Arc::new(vec![4]) };
    let strokes = vec![stroke(Color::rgb(1.0, 0.0, 0.0)), stroke(Color::rgb(0.0, 0.0, 1.0))];
    let layer = StrokeLayer { strokes: Arc::new(strokes), ..StrokeLayer::new(doc.pixel_format()) };
    doc.layers.push(Layer::new("Strokes", LayerContent::Strokes(layer)));
    let loaded = load_from_bytes(&save_to_bytes(&doc, &SaveOptions::default()).unwrap()).unwrap();
    assert_eq!(loaded, doc, "both strokes come back, colours and parts included");
    let st = loaded
        .layers
        .iter()
        .find_map(|l| match &l.content {
            LayerContent::Strokes(st) => Some(st),
            _ => None,
        })
        .expect("a stroke layer after loading");
    assert!(Arc::ptr_eq(&st.strokes[0].points, &st.strokes[1].points), "one decoded list of points for both");
}

/// A stroke layer whose strokes would draw more pixels than the load may hold is refused, so a
/// width of 1e7 in a file can't hang or exhaust memory on a redraw after opening it; strokes that
/// draw less load as before.
#[test]
fn strokes_that_would_draw_past_the_load_budget_are_refused() {
    let doc_with = |width: f32, x0: f32, x1: f32| {
        let mut doc = Document::new("Strokes", photocraft_geom::Size::new(64, 64), ColorMode::Rgb, SampleType::U8);
        let points = vec![StrokePoint { x: x0, y: 10.0, width, opacity: 1.0 }, StrokePoint { x: x1, y: 10.0, width, opacity: 1.0 }];
        let stroke = VectorStroke { points: Arc::new(points), color: Color::BLACK, hardness: 1.0, parts: Arc::default() };
        let layer = StrokeLayer { strokes: Arc::new(vec![stroke]), ..StrokeLayer::new(doc.pixel_format()) };
        doc.layers.push(Layer::new("Strokes", LayerContent::Strokes(layer)));
        save_to_bytes(&doc, &SaveOptions::default()).unwrap()
    };
    let opts = LoadOptions { max_total_bytes: 16 << 20, ..LoadOptions::default() };
    assert!(load_from_bytes_with(&doc_with(4.0, 10.0, 50.0), &opts).is_ok(), "an ordinary stroke loads");
    assert!(load_from_bytes_with(&doc_with(4.0, 10.0, 4000.0), &opts).is_ok(), "a long thin one touches only the tiles along it");
    assert!(load_from_bytes_with(&doc_with(1.0e7, 10.0, 50.0), &opts).is_err(), "a stroke wider than the whole reach is refused");
    assert!(load_from_bytes_with(&doc_with(4.0, 2.0e38, 3.0e38), &opts).is_ok(), "far past the reach it draws nothing, and is not walked");
}

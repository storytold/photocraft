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

/// Strokes that share their points (and the parts of a Symmetry stroke) come back sharing one
/// decoded list: a file naming one point blob from many strokes can't make a load decode it again
/// for each of them.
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

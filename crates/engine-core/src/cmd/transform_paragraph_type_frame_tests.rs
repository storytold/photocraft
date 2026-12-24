//! A horizontal paragraph contributes the text box to Free Transform (#17897).

use super::*;
use photocraft_doc::{TextLayer, vector::Subpath};

fn text_layer(name: &str, shape: TextShape, orientation: Orientation, transform: Affine, ink: Rect) -> Layer {
    // Supply the rendered bounds directly so no test depends on installed fonts or glyph metrics.
    let mut cache = Surface::new(PixelFormat::RGBA8);
    cache.fill_rect(ink, &[0.0, 0.0, 0.0, 1.0]);
    Layer::new(name, LayerContent::Text(TextLayer { shape, orientation, transform, cache: Some(cache), ..TextLayer::default() }))
}

fn setup() -> (Session, [LayerId; 3]) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 1000, "height": 700, "background": "white"})).unwrap();
    let layers = [
        text_layer("Left", TextShape::Point, Orientation::Horizontal, Affine::translate(100.0, 150.0), Rect::new(103, 123, 228, 150)),
        text_layer("Centre", TextShape::Point, Orientation::Horizontal, Affine::translate(500.0, 350.0), Rect::new(431, 323, 560, 350)),
        text_layer(
            "Right",
            TextShape::Box { x: 0.0, y: 0.0, width: 300.0, height: 120.0 },
            Orientation::Horizontal,
            Affine::translate(550.0, 450.0),
            Rect::new(580, 450, 825, 473),
        ),
    ];
    let ids = layers.each_ref().map(|layer| layer.id);
    s.edit("Text frame fixture", |doc, active| {
        doc.layers.extend(layers);
        *active = Some(ids[0]);
        Ok(())
    })
    .unwrap();
    for (index, id) in ids.iter().enumerate() {
        s.execute("layer.select", json!({"layer": id.0, "mode": if index == 0 { "replace" } else { "add" }})).unwrap();
    }
    (s, ids)
}

fn text_origin(s: &Session, id: LayerId) -> Point {
    let layer = s.active().unwrap().doc.layer(id).unwrap();
    let LayerContent::Text(text) = &layer.content else { panic!("the transform keeps editable text") };
    text.transform.apply(Point::new(0.0, 0.0))
}

#[test]
fn paragraph_box_extends_the_three_layer_frame_and_sets_the_command_pivots() {
    let (mut s, ids) = setup();
    let doc = &s.active().unwrap().doc;
    let frame = Rect::new(103, 123, 850, 570);
    assert_eq!(transform_frame_of(doc, &ids), frame);
    assert_eq!(transform_bounds_of(doc, &ids), frame);

    s.execute("edit.transform.flipHorizontal", json!({})).unwrap();
    assert_eq!(text_origin(&s, ids[0]), Point::new(853.0, 150.0));
    assert_eq!(text_origin(&s, ids[2]), Point::new(403.0, 450.0));

    let (mut s, ids) = setup();
    let result = s.execute("edit.transform", json!({"scaleX": 200})).unwrap();
    assert_eq!(result["rect"], json!([103.0, 123.0, 850.0, 570.0]));
    assert_eq!(text_origin(&s, ids[0]), Point::new(-276.5, 150.0));
    assert_eq!(text_origin(&s, ids[2]), Point::new(623.5, 450.0));
}

#[test]
fn only_horizontal_paragraphs_contribute_their_transformed_box() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 240, "height": 240})).unwrap();
    let shape = TextShape::Box { x: 10.0, y: 20.0, width: 30.0, height: 50.0 };
    let path = TextShape::Path { path: Subpath::polyline(&[(0.0, 0.0), (50.0, 0.0)]), start: 0.0, end: None, flip: false, lower_half: false };
    let transform = Affine { m: [0.0, 1.0, -1.0, 0.0, 100.25, 50.5] };
    let ink = Rect::new(40, 65, 70, 75);
    let layers = [
        text_layer("Horizontal", shape.clone(), Orientation::Horizontal, transform, ink),
        text_layer("Vertical", shape, Orientation::Vertical, transform, ink),
        text_layer("Point", TextShape::Point, Orientation::Horizontal, transform, ink),
        text_layer("Path", path, Orientation::Horizontal, transform, ink),
    ];
    let ids = layers.each_ref().map(|layer| layer.id);
    s.edit("Text frame controls", |doc, _| {
        doc.layers.extend(layers);
        Ok(())
    })
    .unwrap();
    let doc = &s.active().unwrap().doc;
    let horizontal = doc.layer(ids[0]).unwrap();
    let transformed = Rect::new(30, 60, 81, 91);
    assert_eq!(transform_frame_of(doc, &ids[..1]), transformed);
    assert_eq!(transform_bounds_of(doc, &ids[..1]), transformed);
    assert_eq!(transform_frame(doc, horizontal), ink, "generic Move and Frame geometry stays on ink");
    assert_eq!(transform_bounds(doc, horizontal), ink, "snap and Warp still use the ordinary bounds");
    for id in &ids[1..] {
        assert_eq!(transform_frame_of(doc, &[*id]), ink);
        assert_eq!(transform_bounds_of(doc, &[*id]), ink);
    }
}

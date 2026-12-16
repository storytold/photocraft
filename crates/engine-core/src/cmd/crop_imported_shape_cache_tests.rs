use photocraft_doc::{Color, Fill, Layer, LayerContent, LayerId, ShapeLayer};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::json;

use crate::Session;

const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const IMPORTED_EDGE: [f32; 4] = [0.0, 0.0, 1.0, 0.5];

fn scene(r: Rect, width: i32, height: i32, imported_cache: bool) -> (Session, LayerId) {
    let mut session = crate::session();
    session.execute("file.new", json!({"width": width, "height": height, "background": "white"})).unwrap();
    let id = session
        .edit("Imported shape fixture", |doc, _| {
            let path = photocraft_vector::shapes::rect(f64::from(r.x0), f64::from(r.y0), f64::from(r.width()), f64::from(r.height()));
            let mut shape = ShapeLayer { path, fill: Some(Fill::Solid(Color::rgb(0.0, 0.0, 1.0))), ..Default::default() };
            if imported_cache {
                let format = doc.pixel_format();
                let mut cache = Surface::new(format);
                cache.fill_rect(r, &photocraft_raster::from_rgba(&format, BLUE));
                cache.fill_rect(Rect::new(r.x0, r.y0, r.x0 + 1, r.y1), &photocraft_raster::from_rgba(&format, IMPORTED_EDGE));
                shape.cache = Some(cache);
            }
            let layer = Layer::new("Imported shape", LayerContent::Shape(shape));
            let id = layer.id;
            doc.layers.push(layer);
            Ok(id)
        })
        .unwrap();
    (session, id)
}

fn shape_alpha(session: &Session, id: LayerId, x: i32, y: i32) -> f32 {
    let doc = &session.active().unwrap().doc;
    let LayerContent::Shape(shape) = &doc.layer(id).unwrap().content else { unreachable!() };
    let cache = shape.cache.as_ref().unwrap();
    photocraft_raster::to_rgba(&cache.format(), &cache.pixel(x, y))[3]
}

#[test]
fn trimming_keeps_imported_shape_edge_coverage() {
    let (mut session, shape) = scene(Rect::new(8, 10, 28, 26), 40, 80, true);
    let before = shape_alpha(&session, shape, 8, 14);
    assert!((before - 128.0 / 255.0).abs() < 0.001);

    session.execute("image.crop", json!({"x": 0, "y": 0, "width": 40, "height": 40})).unwrap();

    assert_eq!(shape_alpha(&session, shape, 8, 14), before);
}

#[test]
fn cropping_a_shape_boundary_keeps_inside_coverage_and_clips_the_old_cache() {
    let (mut session, shape) = scene(Rect::new(8, 10, 28, 26), 40, 80, true);
    let before = shape_alpha(&session, shape, 8, 14);

    session.execute("image.crop", json!({"x": 0, "y": 0, "width": 40, "height": 18})).unwrap();

    assert_eq!(shape_alpha(&session, shape, 8, 14), before);
    assert_eq!(shape_alpha(&session, shape, 8, 20), 0.0, "the cache stays clipped to the cropped canvas");
    let doc = &session.active().unwrap().doc;
    let LayerContent::Shape(cropped) = &doc.layer(shape).unwrap().content else { unreachable!() };
    assert!(doc.bounds().contains_rect(&cropped.cache.as_ref().unwrap().content_bounds()));
}

#[test]
fn shifting_a_crop_keeps_imported_coverage_with_the_shape() {
    let (mut session, shape) = scene(Rect::new(8, 10, 28, 26), 40, 80, true);
    let before = shape_alpha(&session, shape, 8, 14);

    session.execute("image.crop", json!({"x": 4, "y": 5, "width": 36, "height": 60})).unwrap();

    assert_eq!(shape_alpha(&session, shape, 4, 9), before);
}

#[test]
fn an_ordinary_crop_still_populates_a_missing_shape_cache() {
    let (mut session, shape) = scene(Rect::new(8, 10, 28, 26), 40, 80, false);

    session.execute("image.crop", json!({"x": 0, "y": 0, "width": 40, "height": 40})).unwrap();

    assert!(shape_alpha(&session, shape, 15, 15) > 0.99);
}

#[test]
fn extending_a_crop_renders_shape_geometry_past_the_old_canvas() {
    let (mut session, shape) = scene(Rect::new(35, 10, 45, 30), 40, 40, false);

    session.execute("image.crop", json!({"x": 0, "y": 0, "width": 50, "height": 40})).unwrap();

    assert!(shape_alpha(&session, shape, 42, 20) > 0.99);
}

use photocraft_doc::{Color, Fill, Layer, LayerContent, LayerId, Pattern, ShapeLayer};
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

fn shape_alpha(session: &Session, id: LayerId, x: i32, y: i32) -> Option<f32> {
    let doc = &session.active()?.doc;
    let LayerContent::Shape(shape) = &doc.layer(id)?.content else { return None };
    let cache = shape.cache.as_ref()?;
    Some(photocraft_raster::to_rgba(&cache.format(), &cache.pixel(x, y))[3])
}

#[test]
fn trimming_keeps_imported_shape_edge_coverage() {
    let (mut session, shape) = scene(Rect::new(8, 10, 28, 26), 40, 80, true);
    let before = shape_alpha(&session, shape, 8, 14);
    assert!(before.is_some_and(|alpha| (alpha - 128.0 / 255.0).abs() < 0.001), "expected imported shape alpha, got {before:?}");

    session.execute("image.crop", json!({"x": 0, "y": 0, "width": 40, "height": 40})).unwrap();

    assert_eq!(shape_alpha(&session, shape, 8, 14), before);
}

#[test]
fn cropping_a_shape_boundary_keeps_inside_coverage_and_clips_the_old_cache() {
    let (mut session, shape) = scene(Rect::new(8, 10, 28, 26), 40, 80, true);
    let before = shape_alpha(&session, shape, 8, 14);

    session.execute("image.crop", json!({"x": 0, "y": 0, "width": 40, "height": 18})).unwrap();

    assert_eq!(shape_alpha(&session, shape, 8, 14), before);
    assert_eq!(shape_alpha(&session, shape, 8, 20), Some(0.0), "the cache stays clipped to the cropped canvas");
    let doc = &session.active().unwrap().doc;
    let cache_bounds_inside = doc.layer(shape).and_then(|layer| match &layer.content {
        LayerContent::Shape(cropped) => cropped.cache.as_ref().map(|cache| doc.bounds().contains_rect(&cache.content_bounds())),
        _ => None,
    });
    assert_eq!(cache_bounds_inside, Some(true), "shape cache bounds stay inside the cropped canvas");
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

    let alpha = shape_alpha(&session, shape, 15, 15);
    assert!(alpha.is_some_and(|value| value > 0.99), "expected rendered shape cache, got {alpha:?}");
}

#[test]
fn clipping_a_sparse_shape_cache_keeps_only_its_materialized_tiles() {
    let mut session = crate::session();
    session.execute("file.new", json!({"width": 40, "height": 40})).unwrap();
    let format = session.active().unwrap().doc.pixel_format();
    let mut sparse = Surface::new(format);
    let first = [1.0, 0.0, 0.0, 1.0];
    let second = [0.0, 1.0, 0.0, 1.0];
    sparse.fill_rect(Rect::new(0, 0, 1, 1), &photocraft_raster::from_rgba(&format, first));
    sparse.fill_rect(Rect::new(1792, 1792, 1793, 1793), &photocraft_raster::from_rgba(&format, second));
    assert_eq!(sparse.tile_count(), 2);

    let clipped = crate::canvas_geom::crop_shape_cache(&sparse, Rect::new(0, 0, 2048, 2048));

    assert_eq!(clipped.tile_count(), sparse.tile_count());
    assert_eq!(clipped.pixel(0, 0), sparse.pixel(0, 0));
    assert_eq!(clipped.pixel(1792, 1792), sparse.pixel(1792, 1792));
}

#[test]
fn extending_a_crop_renders_shape_geometry_past_the_old_canvas() {
    let (mut session, shape) = scene(Rect::new(35, 10, 45, 30), 40, 40, false);
    session
        .edit("Render the original visible shape", |doc, _| {
            crate::canvas_geom::refresh(doc, crate::canvas_geom::Refresh::Shapes);
            Ok(())
        })
        .unwrap();
    let original_edge = shape_alpha(&session, shape, 37, 20);
    assert!(original_edge.is_some_and(|alpha| alpha > 0.99), "expected an original cached edge, got {original_edge:?}");

    session.execute("image.crop", json!({"x": 0, "y": 0, "width": 50, "height": 40})).unwrap();

    assert_eq!(shape_alpha(&session, shape, 37, 20), original_edge);
    let alpha = shape_alpha(&session, shape, 42, 20);
    assert!(alpha.is_some_and(|value| value > 0.99), "expected extended shape geometry, got {alpha:?}");
}

fn canvas_gradient_scene() -> (Session, LayerId) {
    let (mut session, shape) = scene(Rect::new(4, 4, 32, 32), 40, 40, false);
    session
        .edit("Set a canvas-aligned gradient", |doc, _| {
            let layer = doc.layer_mut(shape).unwrap();
            let LayerContent::Shape(shape) = &mut layer.content else { panic!("expected shape layer") };
            shape.fill = Some(Fill::Gradient {
                stops: vec![(0.0, Color::rgb(1.0, 0.0, 0.0)), (1.0, Color::rgb(0.0, 0.0, 1.0))],
                angle: 0.0,
                scale: 1.0,
                aspect_ratio: 1.0,
                style: photocraft_doc::GradientStyle::Linear,
                reverse: false,
                opacity_stops: vec![],
                midpoints: vec![],
                offset: (0.0, 0.0),
                dither: false,
                align: false,
                interpolation: None,
            });
            crate::canvas_geom::refresh(doc, crate::canvas_geom::Refresh::Shapes);
            Ok(())
        })
        .unwrap();

    (session, shape)
}

#[test]
fn shifted_crop_refreshes_canvas_aligned_shape_gradient_paint() {
    let (mut session, shape) = canvas_gradient_scene();
    session.execute("image.crop", json!({"x": 3, "y": 2, "width": 35, "height": 36})).unwrap();

    let doc = &session.active().unwrap().doc;
    let LayerContent::Shape(shape_layer) = &doc.layer(shape).unwrap().content else { panic!("expected shape layer") };
    let cache = shape_layer.cache.as_ref().unwrap();
    let fresh = photocraft_compose::shape_paint::render_shape(doc, shape_layer, doc.pixel_format(), doc.bounds());
    for (x, y) in [(2, 8), (10, 18), (24, 25)] {
        assert_eq!(cache.pixel(x, y), fresh.pixel(x, y), "cached paint differs from current renderer at ({x}, {y})");
    }
}

#[test]
fn layers_to_files_trim_preserves_cached_canvas_gradient_pixels() {
    let (session, _) = canvas_gradient_scene();
    let original = session.active().unwrap().doc.clone();
    let export = |trim| {
        let mut bytes = None;
        crate::file_cmds::export_layers_with(&session, &json!({"format": "png", "prefix": "crop", "trim": trim}), |name, png| {
            if name.ends_with("_Imported-shape.png") {
                bytes = Some(png.to_vec());
            }
            Ok(())
        })
        .unwrap();
        photocraft_io::import("exported-shape.png", &bytes.expect("the shape is exported")).unwrap().document
    };

    let full = export(false);
    let trimmed = export(true);
    assert_eq!(full.bounds(), Rect::new(0, 0, 40, 40));
    assert_eq!(trimmed.bounds(), Rect::new(0, 0, 28, 28));
    let full = full.layers[0].surface().unwrap();
    let trimmed = trimmed.layers[0].surface().unwrap();
    let rgba = |surface: &Surface, x, y| photocraft_raster::to_rgba(&surface.format(), &surface.pixel(x, y));
    assert_ne!(rgba(full, 4, 16), rgba(full, 31, 16), "the reference export contains a nonuniform gradient");
    for y in 0..28 {
        for x in 0..28 {
            assert_eq!(rgba(trimmed, x, y), rgba(full, x + 4, y + 4), "trimmed pixel ({x}, {y})");
        }
    }
    assert_eq!(session.active().unwrap().doc, original);
}

#[test]
fn shifted_crop_preserves_cached_coverage_when_aligned_paint_frame_is_unchanged() {
    let (mut session, shape) = scene(Rect::new(8, 10, 28, 26), 40, 80, true);
    session
        .edit("Set a layer-aligned gradient", |doc, _| {
            let layer = doc.layer_mut(shape).unwrap();
            let LayerContent::Shape(shape) = &mut layer.content else { panic!("expected shape layer") };
            shape.fill = Some(Fill::Gradient {
                stops: vec![(0.0, Color::rgb(1.0, 0.0, 0.0)), (1.0, Color::rgb(0.0, 0.0, 1.0))],
                angle: 0.0,
                scale: 1.0,
                aspect_ratio: 1.0,
                style: photocraft_doc::GradientStyle::Linear,
                reverse: false,
                opacity_stops: vec![],
                midpoints: vec![],
                offset: (0.0, 0.0),
                dither: false,
                align: true,
                interpolation: None,
            });
            Ok(())
        })
        .unwrap();
    let before = shape_alpha(&session, shape, 8, 14);

    session.execute("image.crop", json!({"x": 4, "y": 5, "width": 36, "height": 60})).unwrap();

    assert_eq!(shape_alpha(&session, shape, 4, 9), before, "crop must retain imported edge coverage when aligned paint placement is invariant");
}

fn patterned_scene(link: bool) -> (Session, LayerId) {
    let (mut session, shape) = scene(Rect::new(8, 8, 32, 32), 40, 40, false);
    session
        .edit("Set a patterned shape", |doc, _| {
            let mut tile = Surface::new(doc.pixel_format());
            tile.fill_rect(Rect::new(0, 0, 1, 2), &photocraft_raster::from_rgba(&doc.pixel_format(), [1.0, 0.0, 0.0, 1.0]));
            tile.fill_rect(Rect::new(1, 0, 2, 2), &photocraft_raster::from_rgba(&doc.pixel_format(), [0.0, 0.0, 1.0, 1.0]));
            let mut pattern = Pattern::new("crop test", tile, 2, 2);
            pattern.id = "crop-test".into();
            doc.patterns.push(pattern);
            let layer = doc.layer_mut(shape).unwrap();
            let LayerContent::Shape(shape) = &mut layer.content else { panic!("expected shape layer") };
            shape.fill = Some(Fill::Pattern { name: "crop test".into(), id: "crop-test".into(), scale: 1.0, angle: 0.0, link, phase: (0.0, 0.0) });
            crate::canvas_geom::refresh(doc, crate::canvas_geom::Refresh::Shapes);
            Ok(())
        })
        .unwrap();
    (session, shape)
}

#[test]
fn shifted_pattern_anchors_refresh_to_the_fresh_renderer() {
    for (link, crop_x) in [(false, 3), (true, 11)] {
        let (mut session, shape) = patterned_scene(link);
        let old_cache = match &session.active().unwrap().doc.layer(shape).unwrap().content {
            LayerContent::Shape(shape) => shape.cache.as_ref().unwrap().clone(),
            _ => panic!("expected shape layer"),
        };
        session.execute("image.crop", json!({"x": crop_x, "y": 0, "width": 40 - crop_x, "height": 40})).unwrap();
        let doc = &session.active().unwrap().doc;
        let LayerContent::Shape(shape_layer) = &doc.layer(shape).unwrap().content else { panic!("expected shape layer") };
        let cache = shape_layer.cache.as_ref().unwrap();
        let fresh = photocraft_compose::shape_paint::render_shape(doc, shape_layer, doc.pixel_format(), doc.bounds());
        assert_eq!(cache.pixel(4, 12), fresh.pixel(4, 12), "link={link}: crop cache must match fresh paint placement");
        if link {
            assert_ne!(cache.pixel(4, 12), old_cache.pixel(4 + crop_x, 12), "linked anchor moved after clipping the shape's left edge");
        }
    }
}

#[test]
fn right_bottom_pattern_clip_keeps_cache_when_linked_anchor_is_unchanged() {
    let (mut session, shape) = patterned_scene(true);
    session
        .edit("Preserve imported coverage beside a linked pattern", |doc, _| {
            let format = doc.pixel_format();
            let LayerContent::Shape(shape) = &mut doc.layer_mut(shape).unwrap().content else { panic!("expected shape layer") };
            shape.cache.as_mut().unwrap().fill_rect(Rect::new(12, 12, 13, 13), &photocraft_raster::from_rgba(&format, IMPORTED_EDGE));
            Ok(())
        })
        .unwrap();
    let before = shape_alpha(&session, shape, 12, 12);
    assert!(before.is_some_and(|alpha| (alpha - 128.0 / 255.0).abs() < 0.001));
    session.execute("image.crop", json!({"x": 0, "y": 0, "width": 30, "height": 30})).unwrap();
    assert_eq!(shape_alpha(&session, shape, 12, 12), before, "a linked pattern's unchanged anchor keeps cached coverage on bottom/right trim");
}

use super::*;
use photocraft_doc::Effect;

fn shadow_layer(distance: f32, size: f32) -> (Layer, Rect) {
    let mut layer = Layer::raster("shadow", photocraft_color::PixelFormat::new(photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8, true));
    let pixels = Rect::new(450, 40, 530, 120);
    layer.surface_mut().unwrap().fill_rect(pixels, &[1.0, 0.0, 0.0, 1.0]);
    layer.effects.enabled = true;
    let mut fx = Effect::default_drop_shadow();
    if let Effect::DropShadow(s) = &mut fx {
        s.use_global_light = false;
        s.angle = 90.0;
        s.distance = distance;
        s.spread = 0.0;
        s.size = size;
    }
    layer.effects.items.push(fx);
    (layer, pixels)
}

#[test]
fn local_shadows_do_not_reach_past_the_compositor_window() {
    for (distance, size) in [(400.0, 250.0), (-100.0, 5.0)] {
        let (layer, pixels) = shadow_layer(distance, size);
        let window = pixels.inflate(photocraft_compose::effects::local_margin(&layer));
        let slice = layer_bounds(&layer);
        assert_eq!(slice.intersect(&window), slice);
        assert_eq!(slice.intersect(&pixels), pixels);
    }
}

#[test]
fn frames_and_shapeless_layers_keep_the_full_margin() {
    use photocraft_doc::vector::{Path, ShapeStroke, Subpath};
    let (mut layer, pixels) = shadow_layer(10.0, 5.0);
    let mut child = layer.clone();
    child.effects.enabled = false;
    let mut frame = Layer::group("Frame", vec![child]);
    frame.frame = Some(Box::new(photocraft_doc::Frame {
        path: Path::new(vec![Subpath::polygon(&[(450.0, 40.0), (530.0, 40.0), (530.0, 120.0), (450.0, 120.0)])]),
        transform: Default::default(),
        stroke: Some(ShapeStroke { width: 8.0, ..Default::default() }),
    }));
    frame.effects = layer.effects.clone();
    layer.advanced.transparency_shapes = false;
    for l in [&frame, &layer] {
        assert_eq!(layer_bounds(l), pixels.inflate(photocraft_compose::effects::margin(l)));
    }
}

#[test]
fn a_contour_that_paints_zero_coverage_keeps_the_whole_map_window() {
    use photocraft_doc::adjust::CurvePoint;
    let mut layer = Layer::raster("shadow", photocraft_color::PixelFormat::new(photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8, true));
    let pixels = Rect::new(450, 40, 530, 120);
    layer.surface_mut().unwrap().fill_rect(pixels, &[1.0, 0.0, 0.0, 1.0]);
    layer.effects.enabled = true;
    let mut fx = Effect::default_drop_shadow();
    if let Effect::DropShadow(s) = &mut fx {
        s.use_global_light = false;
        s.angle = 90.0;
        s.distance = 10.0;
        s.spread = 0.0;
        s.size = 5.0;
        s.contour = photocraft_doc::Contour::Custom {
            name: "Flat".into(),
            points: vec![CurvePoint { input: 0.0, output: 1.0 }, CurvePoint { input: 1.0, output: 1.0 }],
            corners: vec![false, false],
        };
    }
    layer.effects.items.push(fx);
    assert_eq!(layer_bounds(&layer), pixels.inflate(photocraft_compose::effects::margin(&layer)));
    let (child, _) = shadow_layer(10.0, 5.0);
    let source = photocraft_compose::effects::output_bounds(&child, pixels);
    let mut parent = Layer::group("Group", vec![child]);
    parent.effects = layer.effects;
    assert!(layer_bounds(&parent).contains_rect(&source.inflate(photocraft_compose::effects::local_margin(&parent))));
}

#[test]
fn a_shadow_includes_the_last_tap_from_a_fractional_outline() {
    use photocraft_doc::vector::{Path, Subpath};
    use photocraft_doc::{Color, Fill, ShapeLayer};
    let (mut layer, _) = shadow_layer(10.0, 2.0);
    let path = Path::new(vec![Subpath::polygon(&[(5.0, 5.0), (20.75, 5.0), (20.75, 20.75), (5.0, 20.75)])]);
    layer.content = LayerContent::Shape(ShapeLayer { path, fill: Some(Fill::Solid(Color::rgb(1.0, 0.0, 0.0))), ..Default::default() });
    assert!(layer_bounds(&layer).contains(12, 32));
}

#[test]
fn shifted_gaussian_keeps_the_outer_tap_only_where_it_reaches() {
    let mut layer = Layer::raster("shadow", photocraft_color::PixelFormat::new(photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8, true));
    layer.surface_mut().unwrap().fill_rect(Rect::new(450, 40, 530, 120), &[1.0, 0.0, 0.0, 1.0]);
    layer.effects.enabled = true;
    for (size, aa, expected) in
        [(2.0, false, Rect::new(448, 40, 532, 132)), (2.0, true, Rect::new(447, 40, 532, 132)), (5.0, true, Rect::new(445, 40, 535, 135))]
    {
        let mut fx = Effect::default_drop_shadow();
        if let Effect::DropShadow(shadow) = &mut fx {
            shadow.use_global_light = false;
            shadow.angle = 90.0;
            shadow.distance = 10.0;
            shadow.spread = 0.0;
            shadow.size = size;
            shadow.anti_alias = aa;
            shadow.contour = photocraft_doc::Contour::Custom { name: "Gaussian".into(), points: Vec::new(), corners: Vec::new() };
        }
        layer.effects.items = vec![fx];
        assert_eq!(layer_bounds(&layer), expected);
    }
}

#[test]
fn a_slice_follows_the_shadow_without_growing_on_the_opposite_side() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width":600,"height":400})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let pixels = Rect::new(450, 40, 530, 120);
    s.edit("Square", |doc, active| {
        doc.global_light.angle = 90.0;
        let layer = doc.layer_mut(active.unwrap()).unwrap();
        layer.surface_mut().unwrap().fill_rect(pixels, &[1.0, 0.0, 0.0, 1.0]);
        let mut fx = Effect::default_drop_shadow();
        if let Effect::DropShadow(shadow) = &mut fx {
            shadow.use_global_light = true;
            shadow.distance = 10.0;
            shadow.spread = 0.0;
            shadow.size = 5.0;
        }
        layer.effects.enabled = true;
        layer.effects.items.push(fx);
        Ok(())
    })
    .unwrap();
    let created = s.execute("layer.newLayerBasedSlice", json!({})).unwrap();
    assert_eq!(created["rect"], json!([445, 40, 90, 95]));
    let bounds = |s: &Session| s.active().unwrap().doc.slices.list[0].rect;
    assert_eq!(bounds(&s), Rect::new(445, 40, 535, 135));
    for (hidden, remove, expected) in [(false, false, Rect::new(435, 35, 530, 125)), (true, false, pixels), (false, true, pixels)] {
        s.edit("Change shadow", |doc, active| {
            doc.global_light.angle = 0.0;
            let effects = &mut doc.layer_mut(active.unwrap()).unwrap().effects;
            effects.enabled = !hidden;
            if remove {
                effects.items.clear();
            }
            Ok(())
        })
        .unwrap();
        let history = s.active().unwrap().history.past_len();
        s.execute("slice.list", json!({})).unwrap();
        assert_eq!(bounds(&s), expected);
        assert_eq!(s.active().unwrap().history.past_len(), history);
    }
}

#[test]
fn a_group_with_an_ordinary_shadow_keeps_its_fitted_child_edges() {
    let (child, pixels) = shadow_layer(10.0, 5.0);
    let fitted_child = layer_bounds(&child);
    let mut parent = Layer::group("Group", vec![child.clone()]);
    parent.effects = child.effects.clone();
    let bounds = layer_bounds(&parent);
    // Both shadows fall downward: nothing is painted above the pixels.
    assert_eq!(bounds.y0, pixels.y0);
    assert!(bounds.contains_rect(&fitted_child));
    assert!(bounds.y1 > fitted_child.y1);
}

#[test]
fn a_curve_handle_outside_the_pixels_does_not_grow_a_nonzero_spread_slice() {
    use photocraft_doc::vector::{Knot, Path, Subpath};
    use photocraft_doc::{Color, Fill, ShapeLayer};
    let (raster, pixels) = shadow_layer(10.0, 5.0);
    let mut layer = raster.clone();
    let knots = vec![
        Knot::smooth(photocraft_geom::Point::new(450.0, 40.0), photocraft_geom::Point::new(450.0, 40.0), photocraft_geom::Point::new(900.0, -300.0)),
        Knot::corner(530.0, 40.0),
        Knot::corner(530.0, 120.0),
        Knot::corner(450.0, 120.0),
    ];
    let path = Path::new(vec![Subpath { closed: true, knots, op: Default::default() }]);
    layer.content =
        LayerContent::Shape(ShapeLayer { path, fill: Some(Fill::Solid(Color::rgb(1.0, 0.0, 0.0))), cache: raster.surface().cloned(), ..Default::default() });
    if let Effect::DropShadow(s) = &mut layer.effects.items[0] {
        s.spread = 0.5;
    }
    assert_eq!(layer_bounds(&layer), pixels.inflate(photocraft_compose::effects::margin(&layer)));
}

#[test]
fn a_group_shadow_reaches_the_compositor_window_around_fitted_children() {
    // The child's shadow falls downward; the group's falls upward, beyond the child's fitted bounds.
    let (child, pixels) = shadow_layer(100.0, 5.0);
    let mut parent = Layer::group("Group", vec![child.clone()]);
    parent.effects = child.effects.clone();
    if let Effect::DropShadow(s) = &mut parent.effects.items[0] {
        s.angle = 270.0;
        s.distance = 400.0;
        s.size = 250.0;
    }
    let window = photocraft_compose::effects::output_bounds(&child, pixels).inflate(photocraft_compose::effects::local_margin(&parent));
    let bounds = layer_bounds(&parent);
    // Past the 514 px a window around the fitted child alone would allow.
    assert!(bounds.y0 < pixels.y0 - photocraft_compose::effects::local_margin(&parent));
    assert_eq!(bounds.intersect(&window), bounds);
}

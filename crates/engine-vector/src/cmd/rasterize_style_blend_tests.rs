use photocraft_color::BlendMode;
use photocraft_geom::Rect;
use serde_json::json;

#[test]
fn baking_multiply_moves_opacity_into_alpha_and_preserves_exterior_effects() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    s.edit("Paint backdrop and square", |doc, _| {
        let canvas = doc.bounds();
        let fmt = doc.pixel_format();
        let bg = photocraft_raster::from_rgba(&fmt, [200.0 / 255.0, 100.0 / 255.0, 50.0 / 255.0, 1.0]);
        doc.layers[0].surface_mut().unwrap().fill_rect(canvas, &bg);
        doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(Rect::new(20, 12, 44, 36), &[0.0, 1.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("layer.layerStyle.dropShadow", json!({"useGlobalLight": false, "angle": 0, "distance": 10, "size": 0, "color": "#000000"})).unwrap();
    s.execute("layer.layerStyle.stroke", json!({"size": 3, "position": "outside", "color": "#ff0000", "blend": "normal", "add": true})).unwrap();
    s.execute("layer.setProps", json!({"blend": "multiply", "opacity": 0.8, "fill": 0.5})).unwrap();
    let before = s.active().unwrap().doc.clone();
    let original = photocraft_compose::render(&before, before.bounds());

    s.execute("layer.rasterize.layerStyle", json!({})).unwrap();

    let doc = &s.active().unwrap().doc;
    let layer = doc.layer(id).unwrap();
    assert_eq!(layer.blend, BlendMode::Normal);
    assert_eq!((layer.opacity, layer.fill_opacity), (1.0, 1.0));
    assert!(layer.effects.items.is_empty());
    let after = photocraft_compose::render(doc, doc.bounds());
    let tolerance = 1.0 / 255.0 + f32::EPSILON;
    assert!((layer.surface().unwrap().rgba(32, 24)[3] - 0.4).abs() <= tolerance);
    assert!(after.get(32, 24)[1] > original.get(32, 24)[1], "the interior now uses Normal");
    assert!(original.get(45, 24)[0] > original.get(0, 0)[0], "red stroke");
    assert!(original.get(14, 24)[0] < original.get(0, 0)[0], "shadow");
    for x in [45, 14] {
        assert!(after.get(x, 24).iter().zip(original.get(x, 24)).all(|(a, b)| (a - b).abs() <= tolerance), "effect at {x}");
    }
    assert!(s.undo());
    assert_eq!(s.active().unwrap().doc, before);
}

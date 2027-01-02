use super::*;

#[test]
fn uniform_captures_store_one_pixel_and_fill_the_canvas() {
    for depth in [8, 16, 32] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 20, "height": 16, "depth": depth})).unwrap();
        crate::tests::fill_active(&mut s, None, "#ff8000");
        let whole = s.execute("edit.definePattern", json!({"name": "Orange"})).unwrap();
        s.execute("select.rect", json!({"x": 2, "y": 2, "width": 8, "height": 6})).unwrap();
        let selected = s.execute("pattern.presets.new", json!({"name": "Orange"})).unwrap();
        assert_eq!(whole["pattern"], selected["pattern"]);
        let pattern = resolve(&s, whole["pattern"].as_str().unwrap()).unwrap();
        assert_eq!((pattern.width, pattern.height), (1, 1));
        let previous = photocraft_compose::render(&s.active().unwrap().doc, Rect::new(0, 0, 20, 16));
        s.execute("file.new", json!({"width": 20, "height": 16, "depth": depth})).unwrap();
        s.execute("layer.newFillLayer.pattern", json!({"pattern": "Orange"})).unwrap();
        let after = photocraft_compose::render(&s.active().unwrap().doc, Rect::new(0, 0, 20, 16));
        assert_eq!(after.px, previous.px);
    }
}

#[test]
fn one_alpha_difference_in_the_last_band_keeps_the_tile_size() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 6, "background": "transparent"})).unwrap();
    assert!(s.execute("edit.definePattern", json!({})).is_err());
    let area = Rect::new(0, 0, 8, 6);
    s.edit("setup", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surf.fill_rect(area, &[1.0, 0.0, 0.0, 0.5]);
        Ok(())
    })
    .unwrap();
    let uniform = s.execute("edit.definePattern", json!({"name": "Uniform"})).unwrap();
    assert_eq!(uniform["info"]["width"], 1);
    assert_eq!(uniform["info"]["height"], 1);
    s.edit("setup", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surf.write_pixel(7, 5, &[1.0, 0.0, 0.0, 0.25]);
        Ok(())
    })
    .unwrap();
    let doc = &s.active().unwrap().doc;
    assert!(!composite_surface_visibility_in_bands(doc, area, 2).3);
    let mixed = s.execute("edit.definePattern", json!({"name": "Mixed"})).unwrap();
    assert_eq!(mixed["info"]["width"], 8);
    assert_eq!(mixed["info"]["height"], 6);
}

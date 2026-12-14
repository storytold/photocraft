use super::*;

#[test]
fn transparent_exact_index_keeps_background_traits_and_refuses_hiding() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 2, "height": 1, "background": "transparent"})).unwrap();
    s.edit("setup", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        surf.write_region(photocraft_geom::Rect::new(0, 0, 1, 1), &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]));
        Ok(())
    })
    .unwrap();
    s.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": true})).unwrap();
    let doc = &s.active().unwrap().doc;
    assert_eq!(doc.layers.len(), 1);
    let l = &doc.layers[0];
    assert_eq!(l.name, "Index");
    assert_eq!(l.surface().unwrap().rgba(1, 0)[3], 0.0);
    assert_eq!(l.surface().unwrap().rgba(0, 0)[3], 1.0);
    assert!(doc.is_background(l.id), "transparent Exact Index must have Background traits");
    assert!(l.locks.transparency && l.locks.position && l.locks.artboard);
    assert!(!l.locks.pixels && !l.locks.all);
    let id = l.id;
    assert!(s.execute("layer.setProps", json!({"layer": id.0, "visible": false})).is_err());
    assert!(s.active().unwrap().doc.layer(id).unwrap().visible);

    s.execute("image.mode.rgb", json!({})).unwrap();
    let doc = &s.active().unwrap().doc;
    let l = doc.layer(id).unwrap();
    assert!(!doc.is_background(id), "returning to RGB keeps the ordinary transparent layer behavior");
    assert!(!l.locks.any());
    assert_eq!(l.surface().unwrap().rgba(1, 0)[3], 0.0);
    s.execute("layer.setProps", json!({"layer": id.0, "visible": false})).unwrap();
    assert!(!s.active().unwrap().doc.layer(id).unwrap().visible);
}

#[test]
fn index_layer_turned_into_normal_layer_drops_artboard_lock() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 2, "height": 1, "background": "transparent"})).unwrap();
    s.edit("setup", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        surf.write_region(photocraft_geom::Rect::new(0, 0, 1, 1), &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]));
        Ok(())
    })
    .unwrap();
    s.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": true})).unwrap();
    let id = s.active().unwrap().doc.layers[0].id;
    assert!(s.active().unwrap().doc.layer(id).unwrap().locks.artboard);
    s.execute("layer.setProps", json!({"layer": id.0, "opacity": 0.5})).unwrap();
    let doc = &s.active().unwrap().doc;
    assert!(!doc.is_background(id));
    assert!(!doc.layer(id).unwrap().locks.any());
    s.execute("image.mode.rgb", json!({})).unwrap();
    assert!(!s.active().unwrap().doc.layer(id).unwrap().locks.any());
}

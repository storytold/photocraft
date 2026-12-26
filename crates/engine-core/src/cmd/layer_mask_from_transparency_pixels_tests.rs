use photocraft_geom::Rect;
use serde_json::json;

/// #30516: what lies under the new mask is opaque, and white where the layer was fully transparent.
#[test]
fn from_transparency_leaves_white_under_the_mask_where_the_layer_was_transparent() {
    for depth in [8, 16, 32] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 20, "height": 12, "depth": depth, "background": "transparent"})).unwrap();
        s.edit("setup", |doc, active| {
            let fmt = doc.pixel_format();
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            for (x, px) in [(2, [1.0, 0.0, 0.0, 1.0]), (10, [0.0, 0.0, 1.0, 0.5]), (14, [0.0, 1.0, 0.0, 0.0])] {
                surf.fill_rect(Rect::from_xywh(x, 2, 4, 4), &photocraft_raster::from_rgba(&fmt, px));
            }
            Ok(())
        })
        .unwrap();
        let st = s.active().unwrap();
        let (id, before) = (st.active_layer.unwrap(), photocraft_compose::flatten(&st.doc).into_px());
        let format = st.doc.layer(id).unwrap().surface().unwrap().format();

        s.execute("layer.layerMask.fromTransparency", json!({})).unwrap();

        let doc = &s.active().unwrap().doc;
        let surf = doc.layer(id).unwrap().surface().unwrap();
        assert_eq!(surf.format(), format);
        for (at, x, y, want) in [
            ("opaque red", 3, 3, [1.0, 0.0, 0.0, 1.0]),
            ("half transparent blue", 11, 3, [0.0, 0.0, 1.0, 1.0]),
            ("the gap between them", 8, 3, [1.0; 4]),
            ("the canvas outside the content", 18, 10, [1.0; 4]),
            ("a clear pixel that stores a colour", 15, 3, [1.0; 4]),
        ] {
            assert_eq!(surf.rgba(x, y), want, "{at} at {depth} bits");
        }
        for (a, b) in before.iter().zip(&photocraft_compose::flatten(doc).into_px()) {
            assert!((a[3] - b[3]).abs() < 0.005, "alpha changed at {depth} bits: {a:?} -> {b:?}");
            assert!(a[3] == 0.0 || (0..3).all(|c| (a[c] - b[c]).abs() < 0.005), "colour changed at {depth} bits: {a:?} -> {b:?}");
        }
    }
}

/// A flat layer can hold its colour as the surface's default pixel, with no tile stored.
#[test]
fn from_transparency_shows_a_layer_whose_opaque_colour_is_its_default_pixel() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "transparent"})).unwrap();
    let blue = [0.0, 0.0, 1.0, 1.0];
    s.edit("setup", |doc, active| {
        let fmt = doc.pixel_format();
        *doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap() = photocraft_raster::Surface::with_default(fmt, &blue);
        Ok(())
    })
    .unwrap();
    s.execute("layer.layerMask.fromTransparency", json!({})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(photocraft_compose::flatten(&st.doc).into_px()[0], blue);
    let mask = st.doc.layer(st.active_layer.unwrap()).unwrap().mask.as_ref().unwrap();
    assert_eq!(mask.value(500, 500), 1.0, "the layer shows past the canvas too");
}

/// An aligned Gradient Overlay on the layer or its group spans the layer's bounds: the fill must
/// not stretch it.
#[test]
fn from_transparency_keeps_the_look_of_an_aligned_gradient_overlay() {
    for grouped in [false, true] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 40, "height": 8, "background": "transparent"})).unwrap();
        s.edit("setup", |doc, active| {
            let fmt = doc.pixel_format();
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            for x in [4, 12] {
                surf.fill_rect(Rect::from_xywh(x, 2, 4, 4), &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]));
            }
            Ok(())
        })
        .unwrap();
        let id = s.active().unwrap().active_layer.unwrap();
        if grouped {
            s.execute("layer.groupLayers", json!({})).unwrap();
        }
        s.execute("layer.layerStyle.gradientOverlay", json!({"angle": 0.0})).unwrap();
        s.execute("layer.select", json!({"layer": id.0})).unwrap();
        let doc = &s.active().unwrap().doc;
        assert_eq!(doc.layer(id).unwrap().effects.items.is_empty(), grouped, "the overlay is on the group");
        let before = photocraft_compose::flatten(doc).into_px();
        assert_ne!(before[3 * 40 + 5], before[3 * 40 + 14], "the overlay is drawn");
        s.execute("layer.layerMask.fromTransparency", json!({})).unwrap();
        let doc = &s.active().unwrap().doc;
        assert_eq!(photocraft_compose::flatten(doc).into_px(), before, "grouped: {grouped}");
        let layer = doc.layer(id).unwrap();
        assert!(layer.mask.is_some());
        assert_eq!(layer.surface().unwrap().rgba(10, 3), [1.0; 4], "the gap within the bounds is white");
    }
}

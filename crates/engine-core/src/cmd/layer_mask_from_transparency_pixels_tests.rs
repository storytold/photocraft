use photocraft_geom::Rect;
use serde_json::json;

/// #30516: what lies under the new mask is opaque, and white where the layer held nothing.
#[test]
fn from_transparency_leaves_white_under_the_mask_where_the_layer_was_empty() {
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
            ("a colour stored under a clear pixel", 15, 3, [0.0, 1.0, 0.0, 1.0]),
        ] {
            assert_eq!(surf.rgba(x, y), want, "{at} at {depth} bits");
        }
        for (a, b) in before.iter().zip(&photocraft_compose::flatten(doc).into_px()) {
            assert!((a[3] - b[3]).abs() < 0.005, "alpha changed at {depth} bits: {a:?} -> {b:?}");
            assert!(a[3] == 0.0 || (0..3).all(|c| (a[c] - b[c]).abs() < 0.005), "colour changed at {depth} bits: {a:?} -> {b:?}");
        }
    }
}

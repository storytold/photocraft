//! #29076: the Index layer has the Background traits whichever palette gave the colour table its
//! transparent entry, not only after an Exact conversion.

use serde_json::json;

#[test]
fn every_palette_with_a_transparent_entry_gives_a_locked_index_layer() {
    for palette in ["selective", "perceptual", "adaptive", "web", "uniform"] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 2, "height": 1, "background": "transparent"})).unwrap();
        s.edit("setup", |doc, active| {
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            let fmt = surf.format();
            surf.write_region(photocraft_geom::Rect::new(0, 0, 1, 1), &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]));
            Ok(())
        })
        .unwrap();
        s.execute("image.mode.indexedColor", json!({"palette": palette, "colors": 8, "forced": "none", "dither": "none", "transparency": true})).unwrap();

        let doc = &s.active().unwrap().doc;
        assert!(doc.color_table.as_ref().is_some_and(|t| t.transparent.is_some()), "{palette}");
        assert_eq!(doc.layers.len(), 1, "{palette}");
        let layer = &doc.layers[0];
        let id = layer.id;
        assert_eq!(layer.name, "Index", "{palette}");
        assert!(doc.is_background(id), "{palette}");
        assert!(layer.locks.transparency && layer.locks.position && layer.locks.artboard, "{palette}");
        assert_eq!(layer.surface().unwrap().rgba(1, 0)[3], 0.0, "{palette}: the clear pixel stays clear");
        assert!(s.execute("layer.setProps", json!({"layer": id.0, "visible": false})).is_err(), "{palette}");

        s.execute("image.mode.rgb", json!({})).unwrap();
        let doc = &s.active().unwrap().doc;
        assert!(!doc.is_background(id), "{palette}");
        assert!(!doc.layer(id).unwrap().locks.any(), "{palette}");
        assert_eq!(doc.layer(id).unwrap().surface().unwrap().rgba(1, 0)[3], 0.0, "{palette}");
    }
}

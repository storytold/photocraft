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

/// A 2 × 1 transparent document with one red pixel, converted to Indexed Color with `palette`.
fn converted(palette: &str) -> crate::Session {
    converted_with_options(json!({"palette": palette, "colors": 8, "forced": "none", "dither": "none", "transparency": true}))
}

fn converted_with_options(options: serde_json::Value) -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 2, "height": 1, "background": "transparent"})).unwrap();
    s.edit("setup", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        surf.write_region(photocraft_geom::Rect::new(0, 0, 1, 1), &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]));
        Ok(())
    })
    .unwrap();
    s.execute("image.mode.indexedColor", options).unwrap();
    s
}

#[test]
fn a_transparent_canvas_extension_frees_the_index_layers_locks() {
    for palette in ["selective", "perceptual", "adaptive", "web", "uniform", "exact"] {
        let mut s = converted(palette);
        let id = s.active().unwrap().doc.layers[0].id;
        s.execute("image.canvasSize", json!({"width": 4, "height": 1, "extensionColor": "transparent"})).unwrap();
        let doc = &s.active().unwrap().doc;
        assert!(!doc.is_background(id), "{palette}");
        assert!(!doc.layer(id).unwrap().locks.any(), "{palette}: the layer in Indexed Color has no locks");

        s.execute("image.mode.rgb", json!({})).unwrap();
        assert!(!s.active().unwrap().doc.layer(id).unwrap().locks.any(), "{palette}: and none in RGB");
    }
}

/// With an alpha channel in the document, a flat TIFF would composite the clear pixel over white. The layered TIFF
/// is RGB, so the Index layer's Indexed-only locks are not written with it.
#[test]
fn a_tiff_of_the_index_layer_keeps_its_clear_pixel() {
    for palette in ["selective", "exact"] {
        let mut s = converted(palette);
        s.execute("select.all", json!({})).unwrap();
        s.execute("select.saveSelection", json!({"name": "Alpha 1"})).unwrap();
        let doc = &s.active().unwrap().doc;
        assert!(!doc.channels.is_empty(), "{palette}: the document has an alpha channel");
        assert!(photocraft_io::tiff_layers::would_write_layers(doc), "{palette}: the lone layer holds a clear pixel, so it is not a plain Background");

        let opts = photocraft_io::ExportOptions { tiff_layers: true, ..Default::default() };
        let bytes = photocraft_io::export(doc, "x.tif", &opts).unwrap().bytes;
        let back = photocraft_io::import("x.tif", &bytes).unwrap().document;
        let layer = back.layers.first().expect("a layer");
        assert_eq!(layer.surface().expect("a raster layer").rgba(1, 0)[3], 0.0, "{palette}: the clear pixel is still clear after reopening");
        assert!(!layer.locks.any(), "{palette}: the reopened RGB layer has none of the Index layer's locks");
    }
}

#[test]
fn a_layered_psd_or_psb_of_the_index_layer_keeps_its_clear_pixel_without_locks() {
    for (palette, options) in [("default", json!({})), ("exact", json!({"palette": "exact"}))] {
        let mut s = converted_with_options(options);
        s.execute("select.all", json!({})).unwrap();
        s.execute("select.saveSelection", json!({"name": "Alpha 1"})).unwrap();
        let doc = &s.active().unwrap().doc;
        let index = &doc.layers[0];
        assert!(index.locks.transparency && index.locks.position && index.locks.artboard, "{palette}");

        for path in ["x.psd", "x.psb"] {
            let bytes = photocraft_io::export(doc, path, &Default::default()).unwrap().bytes;
            let back = photocraft_io::import(path, &bytes).unwrap().document;
            assert_eq!(back.mode, photocraft_doc::ColorMode::Rgb, "{palette} {path}");
            assert_eq!(back.channels[0].name, "Alpha 1", "{palette} {path}");
            let layer = &back.layers[0];
            assert_eq!(layer.surface().unwrap().rgba(1, 0)[3], 0.0, "{palette} {path}: the clear pixel is still clear");
            assert!(!layer.locks.any(), "{palette} {path}: the reopened RGB layer has none of the Index layer's locks");
        }
        assert!(index.locks.transparency && index.locks.position && index.locks.artboard, "{palette}: exporting leaves the source locked");
    }
}

/// [`converted`], with the Index layer's transparency and position locks freed but not the artboard one, so it
/// no longer has the Background traits.
fn without_background_traits(palette: &str) -> crate::Session {
    let mut s = converted(palette);
    s.edit("free", |doc, _| {
        let layer = doc.layers.first_mut().unwrap();
        layer.locks.transparency = false;
        layer.locks.position = false;
        layer.name = "Layer 0".into();
        assert!(layer.locks.artboard, "{palette}: the artboard lock stays");
        Ok(())
    })
    .unwrap();
    assert!(s.active().unwrap().doc.background().is_none(), "{palette}");
    s
}

#[test]
fn leaving_indexed_color_frees_an_index_layer_that_lost_its_background_traits() {
    for (command, params) in [("image.mode.rgb", json!({})), ("image.mode.grayscale", json!({})), ("edit.convertToProfile", json!({"profile": "srgb"}))] {
        let mut s = without_background_traits("selective");
        s.execute(command, params).unwrap();
        let doc = &s.active().unwrap().doc;
        assert_ne!(doc.mode, photocraft_doc::ColorMode::Indexed, "{command}");
        assert!(!doc.layers[0].locks.any(), "{command}: none of the Index layer's locks stay");
    }
}

/// A layered TIFF drops the Index layer's automatic locks even when its pixels are opaque.
#[test]
fn a_tiff_of_an_index_layer_that_lost_its_background_traits_has_no_locks() {
    for palette in ["selective", "exact"] {
        let mut s = without_background_traits(palette);
        for opaque in [false, true] {
            if opaque {
                fill_clear_pixel(&mut s);
            }
            let doc = &s.active().unwrap().doc;
            assert!(doc.color_table.as_ref().is_some_and(|t| t.transparent.is_some()), "{palette}: the transparent entry stays");
            assert!(doc.layers[0].locks.artboard, "{palette}: the source layer still has its automatic lock");
            assert!(photocraft_io::tiff_layers::would_write_layers(doc), "{palette}, opaque={opaque}");

            let opts = photocraft_io::ExportOptions { tiff_layers: true, ..Default::default() };
            let bytes = photocraft_io::export(doc, "x.tif", &opts).unwrap().bytes;
            let back = photocraft_io::import("x.tif", &bytes).unwrap().document;
            assert_eq!(back.mode, photocraft_doc::ColorMode::Rgb, "{palette}, opaque={opaque}");
            let layer = back.layers.first().expect("a layer");
            let alpha = if opaque { 1.0 } else { 0.0 };
            assert_eq!(layer.surface().expect("a raster layer").rgba(1, 0)[3], alpha, "{palette}, opaque={opaque}");
            assert!(!layer.locks.any(), "{palette}, opaque={opaque}: the reopened RGB layer has none of the Index layer's locks");
        }
    }
}

fn fill_clear_pixel(s: &mut crate::Session) {
    s.edit("opaque", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        surf.write_region(photocraft_geom::Rect::new(1, 0, 2, 1), &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]));
        Ok(())
    })
    .unwrap();
}

/// An Indexed document whose colour table keeps a transparent entry but whose pixels are all opaque is a plain
/// Background: a flat TIFF holds it exactly.
#[test]
fn an_opaque_indexed_background_with_a_transparent_entry_is_not_a_layered_tiff() {
    for palette in ["selective", "exact"] {
        let mut s = converted(palette);
        assert!(photocraft_io::tiff_layers::would_write_layers(&s.active().unwrap().doc), "{palette}: the clear pixel keeps it layered");
        fill_clear_pixel(&mut s);
        let doc = &s.active().unwrap().doc;
        assert!(doc.color_table.as_ref().is_some_and(|t| t.transparent.is_some()), "{palette}: the transparent entry stays");
        assert!(!photocraft_io::tiff_layers::would_write_layers(doc), "{palette}");
    }
}

#[test]
fn an_opaque_indexed_background_with_a_transparent_entry_stays_a_psd_or_psb_background() {
    for palette in ["selective", "exact"] {
        let mut s = converted(palette);
        fill_clear_pixel(&mut s);
        s.execute("select.all", json!({})).unwrap();
        s.execute("select.saveSelection", json!({"name": "Alpha 1"})).unwrap();
        let doc = &s.active().unwrap().doc;
        assert!(doc.color_table.as_ref().is_some_and(|t| t.transparent.is_some()), "{palette}: the transparent entry stays");
        for path in ["x.psd", "x.psb"] {
            let bytes = photocraft_io::export(doc, path, &Default::default()).unwrap().bytes;
            let back = photocraft_io::import(path, &bytes).unwrap().document;
            assert_eq!(back.mode, photocraft_doc::ColorMode::Rgb, "{palette} {path}");
            let background = back.background().expect("an opaque Background");
            assert!(background.locks.artboard, "{palette} {path}: the opaque Background keeps its artboard lock");
            assert_eq!(background.surface().unwrap().rgba(1, 0)[3], 1.0, "{palette} {path}");
        }
    }
}

/// A fully opaque Indexed document is a plain Background: a flat TIFF holds it exactly.
#[test]
fn an_opaque_indexed_background_is_not_a_layered_tiff() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 2, "height": 1, "background": "white"})).unwrap();
    s.execute("image.mode.indexedColor", json!({"palette": "selective", "colors": 8, "forced": "none", "dither": "none"})).unwrap();
    assert!(!photocraft_io::tiff_layers::would_write_layers(&s.active().unwrap().doc));
}

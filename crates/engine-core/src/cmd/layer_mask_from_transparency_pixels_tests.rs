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
        let after = photocraft_compose::flatten(doc).into_px();
        assert_eq!(before.len(), after.len());
        for (a, b) in before.iter().zip(&after) {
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

/// A half transparent default pixel stays half transparent through the mask, and after it is applied.
#[test]
fn from_transparency_then_apply_keeps_a_half_transparent_default_pixel() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "depth": 32, "background": "transparent"})).unwrap();
    s.edit("setup", |doc, active| {
        let fmt = doc.pixel_format();
        let half = photocraft_raster::Surface::with_default(fmt, &[0.0, 0.0, 1.0, 0.5]);
        *doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap() = half;
        Ok(())
    })
    .unwrap();
    let before = photocraft_compose::flatten(&s.active().unwrap().doc).into_px();
    for command in ["layer.layerMask.fromTransparency", "layer.layerMask.apply"] {
        s.execute(command, json!({})).unwrap();
        assert_eq!(photocraft_compose::flatten(&s.active().unwrap().doc).into_px(), before, "after {command}");
        let st = s.active().unwrap();
        let surf = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
        assert_eq!(surf.rgba(500, 500)[3], 0.5, "the default pixel is still half transparent past the canvas after {command}");
    }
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

/// A surface without an alpha channel has no transparency: its last sample is a colour.
#[test]
fn from_transparency_keeps_the_colours_of_a_layer_without_an_alpha_channel() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "transparent"})).unwrap();
    let (yellow, red_blue) = ([1.0, 1.0, 0.0, 1.0], [1.0, 0.0, 0.2, 1.0]);
    s.edit("setup", |doc, active| {
        let fmt = photocraft_color::PixelFormat { alpha: false, ..doc.pixel_format() };
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        *surf = photocraft_raster::Surface::new(fmt);
        surf.fill_rect(Rect::from_xywh(0, 0, 4, 8), &photocraft_raster::from_rgba(&fmt, yellow));
        surf.fill_rect(Rect::from_xywh(4, 0, 4, 8), &photocraft_raster::from_rgba(&fmt, red_blue));
        Ok(())
    })
    .unwrap();
    let before = photocraft_compose::flatten(&s.active().unwrap().doc).into_px();
    s.execute("layer.layerMask.fromTransparency", json!({})).unwrap();
    assert_eq!(photocraft_compose::flatten(&s.active().unwrap().doc).into_px(), before);
}

/// A far pixel makes the area to read huge: the command refuses it and changes nothing.
#[test]
fn from_transparency_refuses_an_area_past_the_memory_budget() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "transparent"})).unwrap();
    s.edit("setup", |doc, active| {
        let fmt = doc.pixel_format();
        let red = photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]);
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surf.fill_rect(Rect::from_xywh(1, 1, 4, 4), &red);
        surf.fill_rect(Rect::from_xywh(1_000_000, 1_000_000, 4, 4), &red);
        Ok(())
    })
    .unwrap();
    s.execute("layer.layerMask.fromTransparency", json!({})).unwrap_err();
    let st = s.active().unwrap();
    assert!(st.doc.layer(st.active_layer.unwrap()).unwrap().mask.is_none());
}

/// On a canvas too large for Apply Layer Mask to bake, the white stays within the layer's bounds, so
/// that the new mask can still be applied.
#[test]
fn from_transparency_keeps_the_layer_one_apply_layer_mask_can_bake() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 14_000, "height": 14_000, "background": "transparent"})).unwrap();
    s.edit("setup", |doc, active| {
        let fmt = doc.pixel_format();
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for x in [10, 20] {
            surf.fill_rect(Rect::from_xywh(x, 10, 4, 4), &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]));
        }
        Ok(())
    })
    .unwrap();
    s.execute("layer.layerMask.fromTransparency", json!({})).unwrap();
    let st = s.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    assert!(layer.mask.is_some());
    assert_eq!(layer.surface().unwrap().rgba(16, 11), [1.0; 4], "white within the layer's bounds");
    assert_eq!(layer.surface().unwrap().rgba(13_000, 13_000)[3], 0.0, "the canvas past them is not filled");
    s.execute("layer.layerMask.apply", json!({})).unwrap();
    let st = s.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    assert!(layer.mask.is_none());
    let surf = layer.surface().unwrap();
    assert_eq!(surf.rgba(11, 11), [1.0, 0.0, 0.0, 1.0], "the red stays opaque red");
    assert_eq!(surf.rgba(16, 11)[3], 0.0, "the gap is transparent again, as the mask hid it");
}

/// A partly transparent default pixel on a canvas too large for Apply Layer Mask to bake: the mask is
/// still added, the default stays under it, and Apply still works.
#[test]
fn from_transparency_adds_a_mask_over_a_partly_transparent_default_on_a_huge_canvas() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 14_000, "height": 14_000, "background": "transparent"})).unwrap();
    s.edit("setup", |doc, active| {
        let fmt = doc.pixel_format();
        *doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap() = photocraft_raster::Surface::with_default(fmt, &[0.0, 0.0, 1.0, 0.5]);
        Ok(())
    })
    .unwrap();
    let alpha = |s: &crate::Session| {
        let st = s.active().unwrap();
        st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(13_000, 13_000)[3]
    };
    let before = alpha(&s);
    s.execute("layer.layerMask.fromTransparency", json!({})).unwrap();
    let st = s.active().unwrap();
    let mask = st.doc.layer(st.active_layer.unwrap()).unwrap().mask.as_ref().unwrap();
    assert_eq!(mask.value(13_000, 13_000), 1.0);
    assert_eq!(alpha(&s), before, "the default pixel is unchanged");
    s.execute("layer.layerMask.apply", json!({})).unwrap();
    assert_eq!(alpha(&s), before);
}

/// Whitening a hole can make it equal the surface's default pixel: Apply Layer Mask must still bake the
/// mask's coverage there, also where no other pixel differs from the default.
#[test]
fn apply_after_from_transparency_keeps_a_hole_in_an_opaque_white_default_transparent() {
    for with_content in [false, true] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 12, "height": 12, "depth": 32, "background": "transparent"})).unwrap();
        s.edit("setup", |doc, active| {
            let fmt = doc.pixel_format();
            let mut surf = photocraft_raster::Surface::with_default(fmt, &[1.0; 4]);
            surf.fill_rect(Rect::from_xywh(2, 2, 3, 3), &photocraft_raster::from_rgba(&fmt, [0.0; 4]));
            surf.fill_rect(Rect::from_xywh(8, 8, 2, 2), &photocraft_raster::from_rgba(&fmt, [1.0, 1.0, 1.0, 0.5]));
            if with_content {
                surf.fill_rect(Rect::from_xywh(9, 1, 2, 2), &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]));
            }
            *doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap() = surf;
            Ok(())
        })
        .unwrap();
        let before = photocraft_compose::flatten(&s.active().unwrap().doc).into_px();
        for command in ["layer.layerMask.fromTransparency", "layer.layerMask.apply"] {
            s.execute(command, json!({})).unwrap();
            let after = photocraft_compose::flatten(&s.active().unwrap().doc).into_px();
            assert_eq!(before.len(), after.len());
            for (a, b) in before.iter().zip(&after) {
                assert!((0..4).all(|c| (a[c] - b[c]).abs() < 0.005), "content: {with_content}, after {command}: {a:?} -> {b:?}");
            }
        }
        let st = s.active().unwrap();
        let surf = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
        assert_eq!(surf.rgba(3, 3)[3], 0.0, "the hole is transparent after Apply");
    }
}

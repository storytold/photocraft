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
    assert!(!l.background, "the ordinary layer no longer carries the Background mark");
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

fn transparent_index_session() -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 4, "background": "transparent"})).unwrap();
    s.edit("setup", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        surf.fill_rect(photocraft_geom::Rect::new(1, 1, 3, 3), &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]));
        Ok(())
    })
    .unwrap();
    s.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": true})).unwrap();
    s
}

#[test]
fn converting_to_a_profile_frees_the_index_layer_locks() {
    let mut s = transparent_index_session();
    let id = s.active().unwrap().doc.layers[0].id;
    s.execute("edit.convertToProfile", json!({"profile": "sRGB"})).unwrap();
    let doc = &s.active().unwrap().doc;
    assert_eq!(doc.mode, photocraft_color::ColorMode::Rgb);
    assert!(!doc.layer(id).unwrap().locks.any(), "the Indexed-only locks are gone");
    assert!(!doc.layer(id).unwrap().background, "and so is the Background mark");
}

#[test]
fn an_rgb_backgrounds_own_artboard_lock_survives_layer_from_background() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
    let id = s.active().unwrap().doc.layers[0].id;
    s.execute("layer.setProps", json!({"layer": id.0, "locks": {"artboard": true}})).unwrap();
    assert!(s.active().unwrap().doc.layer(id).unwrap().locks.artboard);
    s.execute("layer.new.layerFromBackground", json!({})).unwrap();
    let doc = &s.active().unwrap().doc;
    assert!(doc.layers.iter().any(|l| l.locks.artboard), "the lock set on the RGB Background stays");
}

#[test]
fn rotating_a_transparent_index_layer_keeps_clear_pixels_clear() {
    let mut s = transparent_index_session();
    s.execute("image.rotation.arbitrary", json!({"angle": 30})).unwrap();
    let doc = &s.active().unwrap().doc;
    let surf = doc.layers[0].surface().unwrap();
    assert_eq!(surf.rgba(0, 0)[3], 0.0, "the corner outside the turned image is clear, not background colour");
}

/// #26992: Hide Layers refuses the Index layer as its eye does; other documents still hide.
#[test]
fn the_index_layer_cannot_be_hidden_from_the_menu() {
    let mut s = transparent_index_session();
    let id = s.active().unwrap().doc.layers[0].id;
    let steps = s.active().unwrap().history.past_len();
    for (command, params) in [("layer.hideLayers", json!({})), ("layer.hideLayers", json!({"layer": id.0})), ("layer.setProps", json!({"visible": false}))] {
        let error = s.execute(command, params).unwrap_err().to_string();
        assert!(error.contains("the Index layer cannot be hidden"), "{command}: {error}");
        assert!(s.active().unwrap().doc.layer(id).unwrap().visible, "{command}");
    }
    assert_eq!(s.active().unwrap().history.past_len(), steps);

    // Without a transparent entry the layer is an ordinary Background, which hides and shows.
    s.execute("image.mode.rgb", json!({})).unwrap();
    s.execute("layer.hideLayers", json!({})).unwrap();
    assert!(!s.active().unwrap().doc.layers[0].visible);
    s.execute("layer.hideLayers", json!({})).unwrap();
    assert!(s.active().unwrap().doc.layers[0].visible);
}

/// With the Index layer among several targets nothing is hidden.
#[test]
fn hiding_several_layers_with_the_index_layer_hides_none() {
    let mut s = transparent_index_session();
    s.edit("second layer", |doc, _| {
        let copy = photocraft_doc::Layer::new("Above", doc.layers[0].content.clone());
        doc.layers.push(copy);
        Ok(())
    })
    .unwrap();
    let ids: Vec<u64> = s.active().unwrap().doc.layers.iter().map(|l| l.id.0).collect();
    s.execute("layer.select", json!({"layer": ids[0]})).unwrap();
    s.execute("layer.select", json!({"layer": ids[1], "mode": "add"})).unwrap();
    s.execute("layer.hideLayers", json!({})).unwrap_err();
    assert!(s.active().unwrap().doc.layers.iter().all(|l| l.visible));
    s.execute("layer.hideLayers", json!({"layer": ids[1]})).unwrap();
    assert_eq!(s.active().unwrap().doc.layers.iter().map(|l| l.visible).collect::<Vec<_>>(), [true, false]);
}

/// A refused hide leaves moved pixels floating: no drop, no History step.
#[test]
fn a_refused_hide_keeps_the_floating_selection() {
    let mut s = transparent_index_session();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 2, "height": 2})).unwrap();
    s.execute("select.float", json!({"dx": 1, "dy": 0})).unwrap();
    let steps = s.active().unwrap().history.past_len();
    for (command, params) in [("layer.hideLayers", json!({})), ("layer.setProps", json!({"visible": false}))] {
        let error = s.execute(command, params).unwrap_err().to_string();
        assert!(error.contains("the Index layer cannot be hidden"), "{command}: {error}");
        let state = s.active().unwrap();
        assert!(state.floating.is_some(), "{command} keeps the piece floating");
        assert_eq!(state.history.past_len(), steps, "{command} adds no step");
    }
}

/// An Index layer that a file brings in hidden can be shown again: Hide Layers toggles it, as for any layer.
#[test]
fn a_hidden_index_layer_can_be_shown() {
    let mut s = transparent_index_session();
    s.edit("Hidden by the file", |doc, _| {
        doc.layers[0].visible = false;
        Ok(())
    })
    .unwrap();
    s.execute("layer.hideLayers", json!({})).unwrap();
    assert!(s.active().unwrap().doc.layers[0].visible);
}

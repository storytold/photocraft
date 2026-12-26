use super::*;

#[test]
fn filter_settings_respect_lock_all_on_the_object_or_its_group() {
    for grouped in [false, true] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width":16, "height":16, "background":"transparent"})).unwrap();
        s.edit("edge", |doc, active| {
            let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            surface.fill_rect(photocraft_geom::Rect::new(0, 0, 8, 16), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
        s.execute("filter.convertForSmartFilters", json!({})).unwrap();
        s.execute("filter.blur.gaussianBlur", json!({"radius":2})).unwrap();
        let id = s.active().unwrap().active_layer.unwrap();
        if grouped {
            s.execute("layer.groupLayers", json!({})).unwrap();
        }
        s.execute("layer.lockLayers", json!({"all":true})).unwrap();
        let locked = s.active().unwrap().active_layer.unwrap();
        let doc = s.active().unwrap().doc.clone();
        let history = s.active().unwrap().history.entries();
        assert_eq!(doc.layer(id).unwrap().locks.all, !grouped);
        let edit = "layer.smartFilter.setParams";
        let params = json!({"layer":id.0, "index":0, "params":{"radius":5}});
        let error = s.execute(edit, params.clone()).unwrap_err().to_string();
        assert!(error.contains("Lock All"), "{error}");
        assert!(std::sync::Arc::ptr_eq(&doc, &s.active().unwrap().doc));
        assert_eq!(s.active().unwrap().history.entries(), history);

        if !grouped {
            // Refused before a floating piece of another layer drops, which would add a History step.
            s.execute("layer.new.layer", json!({})).unwrap();
            s.edit("fill", |doc, active| {
                let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
                surface.fill_rect(photocraft_geom::Rect::new(0, 0, 16, 16), &[0.0, 0.0, 0.0, 1.0]);
                Ok(())
            })
            .unwrap();
            s.execute("select.rect", json!({"x":2, "y":2, "width":4, "height":4})).unwrap();
            s.execute("select.float", json!({"dx":1})).unwrap();
            let history = s.active().unwrap().history.entries();
            let error = s.execute(edit, params.clone()).unwrap_err().to_string();
            assert!(error.contains("Lock All"), "{error}");
            assert_eq!(s.active().unwrap().history.entries(), history);
            assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "the piece still floats");
            s.execute("select.drop", json!({})).unwrap();
            s.execute("layer.select", json!({"layer":id.0})).unwrap();
        }

        // A refused edit also leaves a floating selection on another, unlocked layer floating.
        s.edit("piece", |doc, active| {
            let mut surface = photocraft_raster::Surface::new(doc.pixel_format());
            surface.fill_rect(photocraft_geom::Rect::new(0, 0, 4, 4), &[0.0, 1.0, 0.0, 1.0]);
            let piece = photocraft_doc::Layer::new("piece", LayerContent::Raster(surface));
            *active = Some(piece.id);
            doc.layers.push(piece);
            Ok(())
        })
        .unwrap();
        s.execute("select.rect", json!({"x":0, "y":0, "width":4, "height":4})).unwrap();
        s.execute("select.float", json!({"dx":2})).unwrap();
        let doc = s.active().unwrap().doc.clone();
        let history = s.active().unwrap().history.entries();
        let error = s.execute(edit, params.clone()).unwrap_err().to_string();
        assert!(error.contains("Lock All"), "{error}");
        assert!(crate::float_cmds::floating(s.active().unwrap()).is_some());
        assert!(std::sync::Arc::ptr_eq(&doc, &s.active().unwrap().doc));
        assert_eq!(s.active().unwrap().history.entries(), history);
        s.execute("select.drop", json!({})).unwrap();

        s.execute("layer.select", json!({"layer":locked.0})).unwrap();
        s.execute("layer.lockLayers", json!({"all":false})).unwrap();
        s.execute("layer.lockLayers", json!({"position":true})).unwrap();
        s.execute(edit, params).unwrap();
        let smart = filters::smart(&s.active().unwrap().doc, id).unwrap();
        assert_eq!(smart.smart_filters[0].params["radius"], 5);
    }
}

/// A call naming its layer is judged on that layer's lock, not the active layer's: availability agrees with the run.
#[test]
fn filter_edit_availability_follows_the_named_layer_lock() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width":16, "height":16, "background":"transparent"})).unwrap();
    let mut ids = Vec::new();
    for _ in 0..2 {
        s.execute("layer.new.layer", json!({})).unwrap();
        s.edit("fill", |doc, active| {
            let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            surface.fill_rect(photocraft_geom::Rect::new(0, 0, 8, 16), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
        s.execute("filter.convertForSmartFilters", json!({})).unwrap();
        s.execute("filter.blur.gaussianBlur", json!({"radius":2})).unwrap();
        ids.push(s.active().unwrap().active_layer.unwrap());
    }
    let edit = "layer.smartFilter.setParams";
    let named = |id: LayerId| json!({"layer":id.0, "index":0, "params":{"radius":5}});
    // The active layer (second) is unlocked, the named one (first) is locked.
    s.execute("layer.select", json!({"layer":ids[0].0})).unwrap();
    s.execute("layer.lockLayers", json!({"all":true})).unwrap();
    s.execute("layer.select", json!({"layer":ids[1].0})).unwrap();
    assert!(s.is_enabled_with(edit, &json!({})));
    assert!(!s.is_enabled_with(edit, &named(ids[0])));
    assert!(s.disabled_reason_with(edit, &named(ids[0])).unwrap().contains("Lock All"));
    assert!(s.execute(edit, named(ids[0])).is_err());
    // The active layer is locked, the named one is not.
    s.execute("layer.lockLayers", json!({"all":true})).unwrap();
    s.execute("layer.select", json!({"layer":ids[0].0})).unwrap();
    s.execute("layer.lockLayers", json!({"all":false})).unwrap();
    s.execute("layer.select", json!({"layer":ids[1].0})).unwrap();
    assert!(!s.is_enabled_with(edit, &json!({})), "no target: the active layer's lock");
    assert!(s.is_enabled_with(edit, &named(ids[0])), "{:?}", s.disabled_reason_with(edit, &named(ids[0])));
    s.execute(edit, named(ids[0])).unwrap();
    // A layer that resolves to nothing is refused with the lookup's reason, whatever the active layer allows.
    s.execute("layer.lockLayers", json!({"all":false})).unwrap();
    for missing in [json!(9_999_999), json!("no such layer"), json!({"name":"no such layer"})] {
        let call = json!({"layer":missing, "index":0, "params":{"radius":5}});
        assert!(!s.is_enabled_with(edit, &call), "{call}");
        assert!(s.disabled_reason_with(edit, &call).is_some_and(|why| !why.contains("Lock All")), "{call}");
        assert!(s.execute(edit, call).is_err());
    }
}

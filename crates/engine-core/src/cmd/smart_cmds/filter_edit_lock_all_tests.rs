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

        s.execute("layer.lockLayers", json!({"all":false})).unwrap();
        s.execute("layer.lockLayers", json!({"position":true})).unwrap();
        s.execute(edit, params).unwrap();
        let smart = filters::smart(&s.active().unwrap().doc, id).unwrap();
        assert_eq!(smart.smart_filters[0].params["radius"], 5);
    }
}

//! #28516: an Eraser press on a group's mask or a smart filter mask says in an alert why a lock or a hidden layer stops
//! it, and paints nothing.

use std::sync::Arc;

use serde_json::json;

use super::brush_refusal_alert_tests::{active, alerts, app, refused, steps, stroke};
use super::*;

/// The Eraser on the mask of a group ("mask") or of a smart object's filter ("filterMask"), inside a parent group.
/// Returns the masked layer and the parent.
fn masked(target: &str) -> (Box<PhotocraftApp>, u64, u64) {
    let mut app = app(Tool::Eraser);
    app.background_jobs = false;
    if target == "mask" {
        app.run("layer.groupLayers", json!({})).unwrap();
        app.run("layer.layerMask.revealAll", json!({})).unwrap();
    } else {
        app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        app.run("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
    }
    let layer = active(&app);
    app.run("layer.groupLayers", json!({})).unwrap();
    let parent = active(&app);
    app.run("layer.select", json!({"layer": layer})).unwrap();
    app.sync_views();
    if target == "mask" {
        app.ui.mask_target = true;
    } else {
        app.ui.filter_mask_target = Some(layer);
    }
    app.run("tools.setColors", json!({"background": "#000000"})).unwrap();
    app.sync_views();
    assert_eq!(crate::canvas::paint_target(&app), json!(target));
    (app, layer, parent)
}

#[test]
fn a_locked_or_hidden_group_or_filter_mask_alerts_and_paints_nothing() {
    for target in ["mask", "filterMask"] {
        let (mut app, layer, parent) = masked(target);
        let set = |app: &mut PhotocraftApp, id: u64, key: &str, value: serde_json::Value| {
            app.run("layer.setProps", json!({"layer": id, (key): value})).unwrap();
        };
        let (locked, free) = (json!({"all": true}), json!({"all": false}));
        for (id, key, blocked, open, why) in [
            (layer, "locks", locked.clone(), free.clone(), "the layer is locked"),
            (layer, "visible", json!(false), json!(true), "the target layer is hidden"),
            (parent, "locks", locked.clone(), free.clone(), "its group is locked"),
        ] {
            set(&mut app, id, key, blocked);
            let doc = Arc::clone(&app.session.active().unwrap().doc);
            refused(&mut app, &format!("Could not use the eraser because {why}."));
            assert!(Arc::ptr_eq(&doc, &app.session.active().unwrap().doc), "{target}, {why}: nothing painted");
            set(&mut app, id, key, open);
        }

        // Not measured: hidden and locked at once keeps the status bar.
        set(&mut app, layer, "visible", json!(false));
        set(&mut app, layer, "locks", locked);
        stroke(&mut app);
        assert!(alerts(&app).is_empty() && app.ui.status_error, "{target}: {:?}", alerts(&app));
        set(&mut app, layer, "visible", json!(true));

        // Lock Position alone doesn't stop the Eraser.
        set(&mut app, layer, "locks", json!({"all": false, "position": true}));
        let before = steps(&app);
        stroke(&mut app);
        assert!(alerts(&app).is_empty(), "{target}: {:?}", alerts(&app));
        assert_eq!(steps(&app), before + 1, "{target}: painted");
    }
}

//! #28136: a selection on a locked pixel layer. Lock image pixels or Lock all greys Free Transform and the
//! transform items, and invoking Warp opens nothing; Lock position keeps them.

use serde_json::{Value, json};

use crate::{PhotocraftApp, Services};

const IDS: [&str; 5] = ["edit.freeTransform", "edit.transform.warp", "edit.transform.scale", "edit.transform.distort", "edit.transform.flipHorizontal"];

fn app_with(selection: bool, lock: Value) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 100, "height": 100, "background": "white"})).unwrap();
    app.sync_views();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 30, "height": 30})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    if !selection {
        app.run("select.deselect", json!({})).unwrap();
    }
    app.run("layer.lockLayers", lock).unwrap();
    app
}

fn enabled(app: &PhotocraftApp, id: &str) -> bool {
    let rows = crate::menus::menu_rows(app);
    crate::menus::items::row(&rows, id).unwrap_or_else(|| panic!("{id} is in the menu")).enabled
}

#[test]
fn a_pixel_lock_with_a_selection_greys_the_transform_items() {
    for lock in [json!({"pixels": true}), json!({"all": true})] {
        let mut app = app_with(true, lock.clone());
        let before = app.session.active().unwrap().doc.clone();
        for id in IDS {
            assert!(!enabled(&app, id), "{id} is greyed with {lock}");
        }
        let ctx = app.ctx().clone();
        assert!(crate::menus::invoke(&mut app, &ctx, "edit.transform.warp", json!({})).is_err());
        assert!(app.ui.transform.is_none(), "no box with {lock}");
        assert!(app.session.active().unwrap().doc == before);
    }
}

#[test]
fn a_position_lock_with_a_selection_keeps_the_items_enabled() {
    let app = app_with(true, json!({"position": true}));
    for id in IDS {
        assert!(enabled(&app, id), "{id} is enabled");
    }
}

#[test]
fn a_pixel_lock_without_a_selection_keeps_the_items_enabled() {
    let app = app_with(false, json!({"pixels": true}));
    for id in IDS {
        assert!(enabled(&app, id), "{id} stays enabled");
    }
}

/// Again repeats a transform on the layer, so the same lock greys it; the reference application greys the whole submenu.
#[test]
fn again_is_greyed_by_the_lock_that_refuses_it() {
    let mut app = app_with(true, json!({"pixels": false}));
    app.run("edit.transform", json!({"matrix": [1, 0, 0, 1, 10, 0]})).unwrap();
    assert!(enabled(&app, "edit.transform.again"), "enabled after a transform");
    app.run("layer.lockLayers", json!({"position": true})).unwrap();
    assert!(enabled(&app, "edit.transform.again"), "Lock position keeps it with a selection");
    app.run("layer.lockLayers", json!({"position": false, "pixels": true})).unwrap();
    assert!(!enabled(&app, "edit.transform.again"), "Lock image pixels greys it with a selection");
    app.run("select.deselect", json!({})).unwrap();
    assert!(enabled(&app, "edit.transform.again"), "and keeps it without one");

    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.run("layer.lockLayers", json!({"pixels": false, "position": true})).unwrap();
    assert!(!enabled(&app, "edit.transform.again"), "a smart object locked in place greys it");
}

/// A selected part of a targeted mask moves by itself, and only Lock all keeps it, linked or not (#27482): the items are
/// greyed exactly when the transform of that target is refused.
#[test]
fn a_targeted_mask_greys_the_items_only_when_its_transform_is_refused() {
    for (linked, lock) in [(true, "position"), (true, "pixels"), (true, "all"), (false, "position"), (false, "pixels"), (false, "all")] {
        let mut app = app_with(true, json!({"pixels": false}));
        app.run("layer.layerMask.revealAll", json!({})).unwrap();
        app.run("layer.layerMask.linked", json!({"linked": linked})).unwrap();
        app.run("layer.lockLayers", json!({ lock: true })).unwrap();
        app.ui.mask_target = true;
        assert_eq!(crate::canvas::paint_target(&app), "mask");
        let states: Vec<bool> = IDS.iter().map(|id| enabled(&app, id)).collect();
        let runs = app.run("edit.transform", json!({"target": "mask", "matrix": [1, 0, 0, 1, 10, 0]})).is_ok();
        assert_eq!(states, [runs; IDS.len()], "linked: {linked}, {lock}");
        assert_eq!(runs, lock != "all", "only Lock all keeps the part: linked {linked}, {lock}");
    }
}

/// One box moves several selected layers, or a layer and its linked ones, so with a selection Lock image pixels on any
/// of them greys the items (measured on the reference application); Lock position keeps them.
#[test]
fn a_pixel_lock_on_one_of_several_layers_greys_the_items_with_a_selection() {
    for linked in [false, true] {
        for (lock, selection, greyed) in [("pixels", true, true), ("position", true, false), ("pixels", false, false)] {
            // The locked layer isn't the active one.
            let mut app = app_with(selection, json!({ lock: true }));
            let locked = app.session.active().unwrap().active_layer.unwrap();
            app.run("layer.duplicate", json!({})).unwrap();
            app.run("layer.lockLayers", json!({ lock: false })).unwrap();
            let active = app.session.active().unwrap().active_layer.unwrap();
            assert_ne!(active, locked);
            app.run("layer.select", json!({"layer": locked.0, "mode": "add"})).unwrap();
            if linked {
                app.run("layer.linkLayers", json!({})).unwrap();
            }
            app.run("layer.select", json!({"layer": active.0})).unwrap();
            if !linked {
                app.run("layer.select", json!({"layer": locked.0, "mode": "add"})).unwrap();
            }
            for id in ["edit.freeTransform", "edit.transform.scale", "edit.transform.distort", "edit.transform.flipHorizontal"] {
                assert_eq!(enabled(&app, id), !greyed, "{id}, linked {linked}, {lock}, selection {selection}");
            }
            let runs = app.run("edit.transform", json!({"matrix": [1, 0, 0, 1, 10, 0]})).is_ok();
            assert_eq!(runs, !greyed, "the command agrees: linked {linked}, {lock}, selection {selection}");
        }
    }
}

/// Rotate and Flip of a targeted vector mask turn its path, not the pixels: only Lock all keeps it, so only that greys them.
#[test]
fn a_targeted_vector_mask_still_flips_unless_lock_all_is_on() {
    for (lock, runs) in [("pixels", true), ("position", true), ("all", false)] {
        let mut app = app_with(true, json!({"pixels": false}));
        app.run("path.set", json!({"path": {"subpaths": [{"knots": [[12, 12], [30, 12], [12, 36]]}]}})).unwrap();
        app.run("layer.vectorMask.currentPath", json!({})).unwrap();
        app.run("layer.lockLayers", json!({ lock: true })).unwrap();
        app.ui.vector_mask_target = true;
        assert!(app.vector_mask_targeted());
        let layer = |app: &PhotocraftApp| {
            let st = app.session.active().unwrap();
            st.doc.layer(st.active_layer.unwrap()).unwrap().clone()
        };
        let before = layer(&app);
        assert_eq!(enabled(&app, "edit.transform.flipHorizontal"), runs, "{lock}");
        assert_eq!(app.run("edit.transform.flipHorizontal", json!({})).is_ok(), runs, "the command agrees: {lock}");
        let after = layer(&app);
        assert_eq!(after.vector_mask != before.vector_mask, runs, "{lock}: the path");
        assert!(after.content == before.content, "{lock}: the pixels stay");
    }
}

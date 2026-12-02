//! #17794: in Quick Mask the Select menu greys Color Range…, Focus Area…, Subject and Sky; the
//! menu-bar and shortcut check and `ui.menu.list` report them unavailable. Out of Quick Mask they
//! stay enabled, and the layer items keep today's state.

use serde_json::json;

use crate::PhotocraftApp;
use crate::control::{ControlRequest, Reply, handle};

const IMAGE_SELECTIONS: [&str; 4] = ["select.colorRange", "select.focusArea", "select.subject", "select.sky"];
const LAYER_ITEMS: [&str; 4] = ["select.allLayers", "select.deselectLayers", "select.findLayers", "select.isolateLayers"];

/// A document with a pixel layer and a selection.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 100, "height": 100, "background": "white"})).unwrap();
    app.sync_views();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 50, "height": 30})).unwrap();
    app
}

/// The Select menu row's state as the menu builds it.
fn enabled(app: &PhotocraftApp, id: &str) -> bool {
    let rows = crate::menus::menu_rows(app);
    let row = crate::menus::items::row(&rows, id).map(|r| (r.path.clone(), r.enabled));
    let (path, enabled) = row.unwrap_or_else(|| panic!("{id} is in the menu"));
    assert_eq!(path, ["Select"], "{id}");
    enabled
}

fn quick_mask(app: &mut PhotocraftApp, on: bool) {
    app.run("select.editInQuickMaskMode", json!({"on": on})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.quick_mask.is_some(), on);
}

#[test]
fn quick_mask_greys_the_image_based_selections() {
    let mut app = app();
    quick_mask(&mut app, true);
    for id in IMAGE_SELECTIONS {
        assert!(!enabled(&app, id), "{id} is greyed in Quick Mask");
        assert!(!crate::menus::is_enabled(&app, id), "{id}: the menu bar and shortcuts see it unavailable too");
    }
    // `ui.menu.list`, what agents read, reports them disabled too.
    let ctx = app.ctx().clone();
    let (req, _rx) = ControlRequest::new("ui.menu.list", json!({}));
    let Reply::Done(listed) = handle(&mut app, &ctx, &req) else { panic!("ui.menu.list answers at once") };
    for id in IMAGE_SELECTIONS {
        let row = listed["result"].as_array().unwrap().iter().find(|it| it["id"] == id).cloned();
        assert_eq!(row.map(|it| it["enabled"].clone()), Some(json!(false)), "{id} in ui.menu.list");
    }
}

#[test]
fn out_of_quick_mask_they_stay_enabled() {
    let mut app = app();
    for id in IMAGE_SELECTIONS {
        assert!(enabled(&app, id), "{id} with a selection");
    }
    quick_mask(&mut app, true);
    quick_mask(&mut app, false);
    for id in IMAGE_SELECTIONS {
        assert!(enabled(&app, id), "{id} after leaving Quick Mask");
    }
}

#[test]
fn the_layer_items_keep_their_state() {
    let mut app = app();
    let outside = LAYER_ITEMS.map(|id| enabled(&app, id));
    quick_mask(&mut app, true);
    assert_eq!(LAYER_ITEMS.map(|id| enabled(&app, id)), outside);
}

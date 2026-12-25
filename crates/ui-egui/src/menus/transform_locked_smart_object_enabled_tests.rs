//! One smart object selected with Lock position or Lock all (#25397): Edit > Free Transform and the transform items
//! are greyed, in the menu and in `enabled` of the menu rows. Lock image pixels alone keeps today's state. A
//! position-locked pixel layer greys them as well (#29740).

use serde_json::json;

use crate::{PhotocraftApp, Services};

const IDS: [&str; 6] =
    ["edit.freeTransform", "edit.transform.scale", "edit.transform.rotate", "edit.transform.skew", "edit.transform.distort", "edit.transform.perspective"];

fn app_with(smart: bool, lock: serde_json::Value) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 100, "height": 100, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 30, "height": 30})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    if smart {
        app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    }
    app.run("layer.lockLayers", lock).unwrap();
    app
}

fn enabled(app: &PhotocraftApp, id: &str) -> bool {
    let rows = crate::menus::menu_rows(app);
    crate::menus::items::row(&rows, id).unwrap_or_else(|| panic!("{id} is in the menu")).enabled
}

#[test]
fn smart_object_locked_in_place_greys_the_transform_items() {
    for lock in [json!({"position": true}), json!({"all": true})] {
        let app = app_with(true, lock.clone());
        for id in IDS {
            assert!(!enabled(&app, id), "{id} is greyed with {lock}");
        }
    }
}

#[test]
fn lock_image_pixels_alone_keeps_the_items_enabled() {
    let app = app_with(true, json!({"pixels": true}));
    for id in IDS {
        assert!(enabled(&app, id), "{id} stays enabled");
    }
}

#[test]
fn an_unlocked_smart_object_keeps_the_items_and_a_position_locked_pixel_layer_greys_them() {
    let app = app_with(true, json!({"pixels": false}));
    assert!(enabled(&app, "edit.freeTransform"));
    let app = app_with(false, json!({"position": true}));
    for id in IDS {
        assert!(!enabled(&app, id), "{id} on a position-locked pixel layer");
    }
}

//! #31617: Picture Frame is a pixel-layer menu item. Scripts can still draw on a new layer.

use photocraft_engine::render_cmds::PICTURE_FRAME;
use serde_json::json;

use crate::PhotocraftApp;
use crate::menus::{invoke, is_enabled};

fn picture() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 96, "height": 96, "background": "white"})).unwrap();
    app
}

#[test]
fn picture_frame_follows_the_smart_object_target_and_allows_a_new_layer() {
    let mut app = picture();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    assert!(!is_enabled(&app, PICTURE_FRAME));
    let before = app.session.active().unwrap().history.past_len();
    let ctx = app.ctx().clone();
    let reason = invoke(&mut app, &ctx, PICTURE_FRAME, json!({})).unwrap_err();
    assert!(reason.contains("Picture Frame") && reason.contains("Smart Object"), "{reason}");
    assert!(!app.dialog_open());
    assert_eq!(app.session.active().unwrap().history.past_len(), before);

    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.run("channel.target", json!({"channel": "mask"})).unwrap();
    assert!(is_enabled(&app, PICTURE_FRAME));
    app.run("channel.target", json!({"channel": "composite"})).unwrap();
    assert!(!is_enabled(&app, PICTURE_FRAME));

    let layers = app.session.active().unwrap().doc.layer_count();
    let result = app.run(PICTURE_FRAME, json!({"newLayer": true})).unwrap();
    assert_eq!(result["newLayer"], true);
    assert_eq!(app.session.active().unwrap().doc.layer_count(), layers + 1);
    assert!(is_enabled(&app, PICTURE_FRAME));
}

#[test]
fn picture_frame_is_greyed_in_indexed_color() {
    let mut app = picture();
    assert!(is_enabled(&app, PICTURE_FRAME));
    app.run("image.mode.indexedColor", json!({})).unwrap();
    assert!(!is_enabled(&app, PICTURE_FRAME));
}

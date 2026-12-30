use crate::PhotocraftApp;
use serde_json::json;

const ID: &str = "layer.maskAllObjects";

fn app(mode: &str) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width":40,"height":30,"mode":mode,"background":"white"})).unwrap();
    app
}

fn check(app: &PhotocraftApp, expected: bool) {
    assert_eq!(crate::menus::is_enabled(app, ID), expected, "Layer menu");
    assert_eq!(app.session.is_enabled(ID), expected, "engine");
}

#[test]
fn mask_all_objects_takes_the_background_but_only_one_layer() {
    let mut app = app("rgb");
    check(&app, true);
    app.run("layer.new.layer", json!({})).unwrap();
    check(&app, true);
    let first = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("layer.select", json!({"layer":first.0,"mode":"add"})).unwrap();
    check(&app, false);
    app.run("layer.groupLayers", json!({})).unwrap();
    check(&app, false);
    app.run("layer.new.artboard", json!({"rect":[0,0,25,25]})).unwrap();
    check(&app, false);
}

#[test]
fn mask_all_objects_keeps_the_grayscale_background_menu_rule() {
    let mut app = app("grayscale");
    assert!(!crate::menus::is_enabled(&app, ID));
    assert!(app.session.is_enabled(ID));
    app.run("layer.new.layer", json!({})).unwrap();
    check(&app, true);
}

#[test]
fn mask_all_objects_stays_unavailable_in_indexed_and_bitmap_documents() {
    for (mode, convert) in [("rgb", "image.mode.indexedColor"), ("grayscale", "image.mode.bitmap")] {
        let mut app = app(mode);
        app.run(convert, json!({})).unwrap();
        check(&app, false);
    }
}

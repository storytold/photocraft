//! #30569: Layer › Hide Layers is greyed in a document with only a visible Background, and its shortcut does nothing
//! there.

use serde_json::{Value, json};

use crate::PhotocraftApp;

const HIDE: &str = "layer.hideLayers";

fn app(new: Value) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", new).unwrap();
    assert!(app.session.active().unwrap().doc.background().is_some(), "the document has a Background");
    app
}

fn background_visible(app: &PhotocraftApp) -> bool {
    app.session.active().unwrap().doc.background().unwrap().visible
}

/// What the entry's shortcut runs.
fn shortcut(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    crate::shortcut_dispatch::dispatch(app, &ctx, HIDE);
}

#[test]
fn a_lone_visible_background_cannot_be_hidden_in_any_flat_document() {
    let rgb = json!({"width": 32, "height": 24, "background": "white"});
    let gray = json!({"width": 32, "height": 24, "mode": "grayscale", "background": "white"});
    let modes = [("RGB", rgb.clone(), None), ("Indexed", rgb, Some("image.mode.indexedColor")), ("Bitmap", gray, Some("image.mode.bitmap"))];
    for (name, new, mode) in modes {
        let mut app = app(new);
        if let Some(mode) = mode {
            app.run(mode, json!({})).unwrap();
        }
        let steps = app.session.active().unwrap().history.entries().len();
        assert!(!crate::menus::is_enabled(&app, HIDE), "{name}");
        shortcut(&mut app);
        assert!(background_visible(&app), "{name}: the shortcut does nothing");
        assert_eq!(app.session.active().unwrap().history.entries().len(), steps, "{name}");
    }
}

#[test]
fn a_background_beside_another_layer_can_still_be_hidden() {
    let mut app = app(json!({"width": 32, "height": 24, "background": "white"}));
    let background = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("layer.select", json!({"layer": background.0, "mode": "replace"})).unwrap();
    assert!(crate::menus::is_enabled(&app, HIDE));
    shortcut(&mut app);
    assert!(!background_visible(&app));
}

/// Not measured, so as before: a lone Background that is hidden already.
#[test]
fn a_hidden_lone_background_can_still_be_shown() {
    let mut app = app(json!({"width": 32, "height": 24, "background": "white"}));
    app.run(HIDE, json!({})).unwrap();
    assert!(!background_visible(&app));
    assert!(crate::menus::is_enabled(&app, HIDE) && crate::menus::is_enabled(&app, "layer.showLayers"));
    app.run("layer.showLayers", json!({})).unwrap();
    assert!(background_visible(&app));
}

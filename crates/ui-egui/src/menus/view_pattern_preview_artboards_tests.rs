//! #32399: View › Pattern Preview is greyed in a document with artboards, and running it there is refused.

use serde_json::{Value, json};

use crate::PhotocraftApp;

const PATTERN_PREVIEW: &str = "view.patternPreview";

fn app(new: Value) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", new).unwrap();
    app.sync_views();
    app
}

fn add_artboard(app: &mut PhotocraftApp) {
    app.run("layer.new.artboard", json!({"rect": [0, 0, 20, 20]})).unwrap();
    assert!(app.session.active().unwrap().doc.has_artboards());
}

/// The entry as the menu shows it.
fn enabled(app: &PhotocraftApp) -> bool {
    crate::menus::row(&crate::menus::menu_rows(app), PATTERN_PREVIEW).expect("in the menu").enabled
}

fn run(app: &mut PhotocraftApp, params: Value) -> Result<Value, String> {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, PATTERN_PREVIEW, params)
}

#[test]
fn artboards_grey_it_and_a_run_is_refused() {
    let mut app = app(json!({"width": 40, "height": 30}));
    assert!(enabled(&app));
    add_artboard(&mut app);
    assert!(!enabled(&app));
    for params in [json!({}), json!({"on": true})] {
        let error = run(&mut app, params.clone()).unwrap_err();
        assert!(error.contains("artboards"), "{params}: the reason names the artboards: {error}");
        assert!(!app.ui.view.pattern_preview, "{params}");
    }
}

#[test]
fn it_stays_available_in_every_colour_mode_without_artboards() {
    for new in [
        json!({"width": 40, "height": 30, "mode": "rgb", "depth": 8}),
        json!({"width": 40, "height": 30, "mode": "rgb", "depth": 32}),
        json!({"width": 40, "height": 30, "mode": "cmyk", "depth": 8}),
        json!({"width": 40, "height": 30, "mode": "grayscale", "depth": 16}),
    ] {
        let mut app = app(new.clone());
        assert!(enabled(&app), "{new}");
        assert_eq!(run(&mut app, json!({})), Ok(json!(true)), "{new}");
    }
    let mut indexed = app(json!({"width": 40, "height": 30}));
    indexed.run("image.mode.indexedColor", json!({})).unwrap();
    assert!(enabled(&indexed));
}

/// Not measured: the preview is on when the document gets its first artboard. It can be turned off, as before.
#[test]
fn a_preview_that_is_already_on_can_be_turned_off() {
    let mut app = app(json!({"width": 40, "height": 30}));
    run(&mut app, json!({})).unwrap();
    add_artboard(&mut app);
    assert!(enabled(&app));
    assert_eq!(run(&mut app, json!({})), Ok(json!(false)));
    assert!(!enabled(&app));
}

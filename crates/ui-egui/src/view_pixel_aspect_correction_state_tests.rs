//! View › Pixel Aspect Ratio Correction is greyed while the pixel aspect ratio has a factor of 1 (#27926).

use serde_json::{Value, json};

use crate::PhotocraftApp;

const CORRECTION: &str = "view.pixelAspectRatioCorrection";

fn run(app: &mut PhotocraftApp, id: &str, params: Value) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, params).unwrap();
}

/// The row's enabled and checked state.
fn state(app: &PhotocraftApp) -> (bool, Option<bool>) {
    let rows = crate::menus::menu_rows(app);
    let row = crate::menus::row(&rows, CORRECTION).expect("the item is in the menu");
    (row.enabled, row.kind.checked())
}

#[test]
fn correction_is_greyed_at_factor_one_and_keeps_its_switch() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.sync_views();
    assert_eq!(state(&app), (false, Some(true)), "Square");

    run(&mut app, "view.pixelAspectRatio.anamorphic2To1", json!({}));
    assert_eq!(state(&app), (true, Some(true)), "factory ratio");
    run(&mut app, "view.pixelAspectRatio.square", json!({}));
    assert_eq!(state(&app), (false, Some(true)), "back to Square");

    run(&mut app, "view.pixelAspectRatio.custom", json!({"name": "Unit", "ratio": 1.0}));
    assert_eq!(state(&app), (false, Some(true)), "saved ratio with factor 1");
    run(&mut app, "view.pixelAspectRatio.custom", json!({"name": "Wide", "ratio": 1.25}));
    assert_eq!(state(&app), (true, Some(true)), "saved ratio");

    // Switched off, it stays off when another factor is applied.
    run(&mut app, CORRECTION, json!({}));
    run(&mut app, "view.pixelAspectRatio.custom", json!({"name": "Narrow", "ratio": 0.8}));
    assert_eq!(state(&app), (true, Some(false)), "switched off");

    // The greyed item shows the stored switch, and the command itself still changes it.
    run(&mut app, "view.pixelAspectRatio.square", json!({}));
    assert_eq!(state(&app), (false, Some(false)), "Square, switched off");
    run(&mut app, CORRECTION, json!({"on": true}));
    assert_eq!(state(&app), (false, Some(true)), "Square, switched on by the command");
}

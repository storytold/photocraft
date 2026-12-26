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

/// The greyed row takes no menu click, but a shortcut assigned to the item and a direct request still switch it.
#[test]
fn a_shortcut_and_a_direct_request_still_switch_correction_at_factor_one() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.session.edit_prefs(|prefs| {
        prefs.shortcuts.insert(CORRECTION.into(), "Alt+Shift+F8".into());
    });
    let mut h = crate::shortcut_dispatch::tests::app_harness(app);
    assert_eq!(state(h.state()), (false, Some(true)), "Square");

    let click = crate::canvas::testing::control(h.state_mut(), "ui.menu.invoke", json!({"command": CORRECTION}));
    assert_eq!(click["errorCode"], "command_disabled", "{click}");
    assert!(click["reason"].as_str().is_some_and(|reason| reason.contains("square")), "the refusal says why: {click}");
    assert_eq!(state(h.state()), (false, Some(true)), "a click on the greyed row");

    let direct = crate::canvas::testing::control(h.state_mut(), "engine.execute", json!({"command": CORRECTION}));
    assert_eq!(direct["ok"], true, "{direct}");
    assert_eq!(state(h.state()), (false, Some(false)), "a direct request");

    let keys = egui::Modifiers { alt: true, shift: true, ..egui::Modifiers::NONE };
    crate::shortcut_dispatch::tests::tap(&mut h, egui::Key::F8, keys);
    assert_eq!(state(h.state()), (false, Some(true)), "one press switches once at Square");

    run(h.state_mut(), "view.pixelAspectRatio.anamorphic2To1", json!({}));
    h.run_steps(2);
    crate::shortcut_dispatch::tests::tap(&mut h, egui::Key::F8, keys);
    assert_eq!(state(h.state()), (true, Some(false)), "one press switches once at another ratio");
}

//! Turning Pixel Aspect Ratio Correction on by hand shows a note that it is only a preview (#27928).

use craft::ui::dialog::StandardPrompt;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::alerts;
use crate::view_pixel_aspect_correction_note::PREF;

const CORRECTION: &str = "view.pixelAspectRatioCorrection";

fn run(app: &mut PhotocraftApp, id: &str, params: Value) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, params).unwrap();
}

fn noted(app: &PhotocraftApp) -> bool {
    alerts::prompt_tagged::<alerts::AlertOnce>(app).is_some()
}

/// Answers the open note with OK, its box ticked or not.
fn ok(app: &mut PhotocraftApp, tick: bool) {
    let ctx = app.ctx().clone();
    let id = alerts::prompt_tagged::<alerts::AlertOnce>(app).expect("the note is open");
    app.framework.dialogs.set_json_field(&ctx, id, "skip", json!(tick)).unwrap();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
    assert!(app.framework.dialogs.get::<StandardPrompt>().is_none(), "OK closes the note");
}

#[test]
fn only_turning_correction_on_by_hand_shows_the_note_until_it_is_silenced() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.sync_views();

    // Applying a ratio shows nothing, with Correction on or off, and neither does turning it off.
    run(&mut app, "view.pixelAspectRatio.anamorphic2To1", json!({}));
    assert!(!noted(&app), "a factory ratio");
    run(&mut app, CORRECTION, json!({}));
    assert!(!noted(&app), "turned off");
    run(&mut app, "view.pixelAspectRatio.custom", json!({"name": "Wide", "ratio": 2.0}));
    assert!(!noted(&app) && !app.ui.view.pixel_aspect_correction, "a custom ratio with Correction off");

    // Both control routes switch it without the note.
    for method in ["ui.menu.invoke", "engine.execute"] {
        let reply = crate::canvas::testing::control(&mut app, method, json!({"command": CORRECTION}));
        assert_eq!(reply["ok"], true, "{reply}");
        assert!(app.ui.view.pixel_aspect_correction && !noted(&app), "{method}");
        run(&mut app, CORRECTION, json!({"on": false}));
    }

    run(&mut app, CORRECTION, json!({}));
    assert!(app.ui.view.pixel_aspect_correction && noted(&app), "turned on by hand");
    ok(&mut app, false);
    run(&mut app, CORRECTION, json!({"on": true}));
    assert!(!noted(&app), "it was on already");

    run(&mut app, CORRECTION, json!({}));
    run(&mut app, CORRECTION, json!({}));
    assert!(noted(&app), "without the tick it comes back");
    ok(&mut app, true);
    run(&mut app, CORRECTION, json!({}));
    run(&mut app, CORRECTION, json!({}));
    assert!(alerts::dismissed(&app, PREF) && !noted(&app), "silenced");

    app.run(photocraft_engine::prefs::RESET_WARNING_DIALOGS, json!({})).unwrap();
    run(&mut app, CORRECTION, json!({}));
    run(&mut app, CORRECTION, json!({}));
    assert!(noted(&app), "Reset All Warning Dialogs brings it back");
}

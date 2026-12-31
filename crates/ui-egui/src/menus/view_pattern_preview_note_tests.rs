//! Only a person turning Pattern Preview on gets its dismissible note (#32400).

use super::PATTERN_PREVIEW_PREF;
use crate::PhotocraftApp;
use crate::control::{ControlRequest, Reply};
use crate::dialogs::alerts::{self, AlertOnce};
use photocraft_engine::prefs::{RESET_WARNING_DIALOGS, WARNING_DIALOG_KEYS};
use serde_json::json;

#[test]
fn the_pattern_preview_note_is_interactive_and_respects_dismissal() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    app.sync_views();
    let ctx = app.ctx().clone();
    let id = "view.patternPreview";
    // A headless invocation before the window starts must not block later control requests.
    let toggle = |app: &mut PhotocraftApp| crate::menus::invoke(app, &ctx, id, json!({})).unwrap();
    assert_eq!(toggle(&mut app), true);
    assert!(app.framework.dialogs.open_dialogs().is_empty());
    assert_eq!(toggle(&mut app), false);

    app.framework_before_input(&ctx);
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        let mut frame = eframe::Frame::_new_kittest();
        app.logic_frame(ui.ctx(), &mut frame);
        app.ui_frame(ui, &mut frame);
    });
    output.textures_delta.clear();
    let (request, _rx) = ControlRequest::new("ui.menu.invoke", json!({"id": id}));
    let Reply::Done(answer) = crate::control::handle(&mut app, &ctx, &request) else { panic!("expected an immediate reply") };
    assert_eq!(answer["ok"], true);
    assert!(app.ui.view.pattern_preview);
    assert!(app.framework.dialogs.open_dialogs().is_empty());

    assert_eq!(toggle(&mut app), false);
    assert!(app.framework.dialogs.open_dialogs().is_empty());
    assert_eq!(toggle(&mut app), true);
    assert_eq!(app.framework.dialogs.open_dialogs().len(), 1);
    // Tick "Don't show again" and choose OK, as a person would.
    let dialog = alerts::prompt_tagged::<AlertOnce>(&app).expect("the note is open");
    app.framework.dialogs.set_json_field(&ctx, dialog, "choice", json!("proceed")).unwrap();
    app.framework.dialogs.set_json_field(&ctx, dialog, "skip", json!(true)).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, dialog).unwrap();
    assert!(app.framework.dialogs.open_dialogs().is_empty());
    assert!(alerts::dismissed(&app, PATTERN_PREVIEW_PREF));
    assert!(WARNING_DIALOG_KEYS.contains(&PATTERN_PREVIEW_PREF), "Reset All Warning Dialogs and the startup move know the preference");
    assert_eq!(toggle(&mut app), false);
    assert_eq!(toggle(&mut app), true);
    assert!(app.framework.dialogs.open_dialogs().is_empty());
    assert_eq!(toggle(&mut app), false);
    app.run(RESET_WARNING_DIALOGS, json!({})).unwrap();
    assert!(!alerts::dismissed(&app, PATTERN_PREVIEW_PREF));
    assert_eq!(toggle(&mut app), true);
    assert_eq!(app.framework.dialogs.open_dialogs().len(), 1);
}

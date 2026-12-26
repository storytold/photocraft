//! Only a person turning Pattern Preview on gets its dismissible note (#32400).

use crate::PhotocraftApp;
use crate::control::{ControlRequest, Reply};
use serde_json::json;

#[test]
fn the_pattern_preview_note_is_interactive_and_respects_dismissal() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    app.sync_views();
    let ctx = app.ctx().clone();
    let id = "view.patternPreview";
    let (request, _rx) = ControlRequest::new("ui.menu.invoke", json!({"id": id}));
    let Reply::Done(answer) = crate::control::handle(&mut app, &ctx, &request) else { panic!("expected an immediate reply") };
    assert_eq!(answer["ok"], true);
    assert!(app.ui.view.pattern_preview);
    assert!(app.framework.dialogs.open_dialogs().is_empty());

    let toggle = |app: &mut PhotocraftApp| crate::menus::invoke(app, &ctx, id, json!({})).unwrap();
    assert_eq!(toggle(&mut app), false);
    assert!(app.framework.dialogs.open_dialogs().is_empty());
    app.session.edit_prefs(|prefs| {
        prefs.dialogs.insert("patternPreviewWarning".into(), json!({"skip":true}));
    });
    assert_eq!(toggle(&mut app), true);
    assert!(app.framework.dialogs.open_dialogs().is_empty());
    assert_eq!(toggle(&mut app), false);
    app.session.edit_prefs(|prefs| prefs.dialogs.remove("patternPreviewWarning"));
    assert_eq!(toggle(&mut app), true);
    assert_eq!(app.framework.dialogs.open_dialogs().len(), 1);
}

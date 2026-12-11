use serde_json::Value;

use craft::ui::dialog::StackDialog;

use crate::PhotocraftApp;

#[test]
fn empty_area_shows_error_alert_with_ok_not_only_status_bar() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", serde_json::json!({"width": 40, "height": 30, "depth": 8, "background": "transparent"})).unwrap();
    let before = app.session.patterns.items.len();

    let dialog = crate::filter_dialog::open(&mut app, "edit.definePattern").unwrap();
    crate::dialogs::testing::show(&mut app);
    crate::dialogs::testing::confirm(&mut app, dialog).unwrap();
    crate::dialogs::testing::show(&mut app);

    let open = crate::dialogs::alerts::alerts(&app);
    assert_eq!(open.len(), 1, "one alert");
    let message = app
        .framework
        .dialogs
        .get::<craft::ui::dialog::HostedAlert>()
        .and_then(|a| a.json_fields())
        .and_then(|f| f.get("message").and_then(Value::as_str).map(str::to_owned));
    assert_eq!(message.as_deref(), Some(photocraft_engine::pattern_cmds::EMPTY_AREA_ERROR));
    assert!(app.ui.status.is_empty(), "error should not be relegated to status bar: {:?}", app.ui.status);
    assert_eq!(app.session.patterns.items.len(), before);
}

use craft::ui::dialog::{HostedAlert, StackDialog};
use serde_json::{Value, json};

use crate::{PhotocraftApp, Services};

#[test]
fn empty_area_shows_error_alert_with_ok_not_only_status_bar() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 40, "height": 30, "depth": 8, "background": "transparent"})).unwrap();
    let before = app.session.patterns.items.len();

    let ctx = app.ctx().clone();
    let reply = crate::menus::invoke(&mut app, &ctx, "edit.definePattern", Value::Null).unwrap();
    let id = reply["dialog"].as_str().unwrap();
    let dialog = app.framework.dialogs.open_dialogs().into_iter().map(|dialog| dialog.id).find(|dialog| dialog.value().to_string() == id).unwrap();
    crate::dialogs::testing::show(&mut app);

    crate::dialogs::testing::confirm(&mut app, dialog).unwrap();
    crate::dialogs::testing::show(&mut app);

    let alert = app.framework.dialogs.get::<HostedAlert>().expect("an empty area opens a modal alert");
    assert_eq!(alert.json_fields().unwrap()["message"], photocraft_engine::pattern_cmds::EMPTY_AREA_ERROR);
    assert!(app.ui.status.is_empty(), "error should not be relegated to status bar: {:?}", app.ui.status);
    assert_eq!(app.session.patterns.items.len(), before);
    let alert_id = alert.id();
    crate::dialogs::testing::confirm(&mut app, alert_id).unwrap();
    assert!(app.framework.dialogs.get::<HostedAlert>().is_none(), "OK dismisses the alert");
}

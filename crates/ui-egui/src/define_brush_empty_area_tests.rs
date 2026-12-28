use craft::ui::dialog::{HostedAlert, StackDialog};
use serde_json::{Value, json};

use crate::{PhotocraftApp, Services};

#[test]
fn confirming_an_empty_brush_preset_from_the_menu_shows_an_alert() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 24, "height": 20, "background": "white"})).unwrap();
    app.run("select.rect", json!({"x": 3, "y": 4, "width": 12, "height": 8})).unwrap();
    // Paint, so the menu's empty-area check (#18229) passes and the name dialog opens; cleared before OK below.
    app.run("edit.fill", json!({"color": "#000000"})).unwrap();
    let preset_count = app.session.tools.presets.len();

    let ctx = app.ctx().clone();
    let reply = crate::menus::invoke(&mut app, &ctx, "edit.defineBrushPreset", Value::Null).unwrap();
    let id = reply["dialog"].as_str().unwrap();
    let dialog = app.framework.dialogs.open_dialogs().into_iter().map(|dialog| dialog.id).find(|dialog| dialog.value().to_string() == id).unwrap();
    crate::dialogs::testing::show(&mut app);
    app.framework.dialogs.set_json_field(&ctx, dialog, "name", json!("Empty tip")).unwrap();
    app.run("edit.fill", json!({"color": "#ffffff"})).unwrap();

    crate::dialogs::testing::confirm(&mut app, dialog).unwrap();
    crate::dialogs::testing::show(&mut app);

    let alert = app.framework.dialogs.get::<HostedAlert>().expect("an empty sampled area opens a modal alert");
    assert_eq!(alert.json_fields().unwrap()["message"], "Could not complete the command because the selected area is empty.");
    assert_eq!(app.session.tools.presets.len(), preset_count);
    let alert_id = alert.id();
    crate::dialogs::testing::confirm(&mut app, alert_id).unwrap();
    assert!(app.framework.dialogs.get::<HostedAlert>().is_none(), "OK dismisses the alert");
}

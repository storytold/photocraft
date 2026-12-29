//! #32429: OK over an emptied Warp Text number shows the invalid-entry alert, puts the old value back and keeps the
//! dialog open.

use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;
use crate::warp_text_dialog_tests::harness;

#[test]
fn ok_over_an_emptied_number_alerts_and_keeps_warp_text_open() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 200})).unwrap();
    app.run("type.create", json!({"x": 20, "y": 120, "text": "Warp", "size": 60})).unwrap();
    app.run("type.warpText", json!({"style": "flag", "bend": -30, "horizontalDistortion": 20, "verticalDistortion": -10})).unwrap();
    let steps = app.session.active().unwrap().history.entries().len();
    let mut h = harness(app);
    let id = super::open(h.state_mut(), "type.warpText").expect("Warp Text opens");
    h.run_steps(4);

    for (label, key, value) in
        [("Bend", "bend", -30.0), ("Horizontal Distortion", "horizontalDistortion", 20.0), ("Vertical Distortion", "verticalDistortion", -10.0)]
    {
        h.get_by_role_and_label(Role::SpinButton, label).click();
        h.run_steps(2);
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.key_press(Key::Backspace);
        h.run_steps(2);
        h.get_by_role_and_label(Role::Button, "OK").click();
        h.run_steps(4);

        let dialogs = &h.state().framework.dialogs;
        let messages: Vec<String> = dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_owned)).collect();
        assert!(
            matches!(&messages[..], [text] if text.starts_with("Invalid numeric entry") && text.contains("-100") && text.contains("Previous value")),
            "{label}: one alert names the limits: {messages:?}"
        );
        let fields = dialogs.get_by_id::<HostedParamDialog>(id).expect("Warp Text stays open").fields();
        assert_eq!(fields.number(key), Some(value), "{label}: the value from before the edit is back");
        h.key_press(Key::Enter);
        h.run_steps(4);
        assert_eq!(h.state().framework.dialogs.open_dialogs().len(), 1, "{label}: Enter closes the alert only");
    }
    assert_eq!(h.state().session.active().unwrap().history.entries().len(), steps, "nothing was applied");
}

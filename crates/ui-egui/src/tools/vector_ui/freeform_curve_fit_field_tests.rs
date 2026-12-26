//! #12828: Curve Fit sits in the Freeform Pen's gear, and a value typed out of range or no number at all opens an alert.

use craft::ui::dialog::{HostedAlert, StackDialog};
use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

/// The hosted alert's message, if one is open.
fn alert(h: &Harness<'_, Box<PhotocraftApp>>) -> Option<String> {
    let shown = h.state().framework.dialogs.get::<HostedAlert>()?;
    Some(shown.json_fields()?["message"].as_str()?.to_owned())
}

#[test]
fn curve_fit_in_the_gear_alerts_on_a_clamped_and_on_an_unreadable_entry() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 80})).unwrap();
    app.ui.tool = Tool::FreeformPen;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(2400.0, 400.0)).build_ui_state(
        |ui, app| {
            crate::panels::options_bar(app, ui);
            crate::dialogs::run(app, ui);
        },
        app,
    );
    h.run_steps(4);
    assert!(h.query_by_label("Curve Fit").is_none(), "not in the bar itself");

    for (typed, fit, message) in [("11", 10.0, "Closest value inserted"), ("abc", 10.0, "Restored last valid value")] {
        // The alert closes the gear's popover, so each entry opens it again.
        h.get_by_label("Path Options").click();
        h.run_steps(3);
        assert!(h.query_by_label("Rubber Band").is_none(), "that one is the Pen's");
        let field = h.get_by_role_and_label(egui::accesskit::Role::SpinButton, "Curve Fit");
        field.click();
        h.run_steps(2);
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.run_steps(2);
        h.event(egui::Event::Text(typed.into()));
        h.run_steps(2);
        h.key_press(Key::Enter);
        h.run_steps(4);
        assert_eq!(h.state().ui.tool_options.curve_fit, fit, "typed {typed}");
        let shown = alert(&h).unwrap_or_else(|| panic!("typed {typed}: an alert"));
        assert!(shown.contains(message) && shown.contains("10"), "typed {typed}: {shown}");
        h.get_by_label("OK").click();
        h.run_steps(4);
        assert_eq!(alert(&h), None, "OK closes it");
    }
}

//! #18640: a value typed into the Gradient tool's Opacity field (Classic gradient) past 1-100 shows
//! the reference's "Closest value inserted" alert with one OK, instead of clamping silently. A value
//! in range, and text with no number at all, show none.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The options bar with the Gradient tool in Classic mode at 50 %, and the dialog host its alerts
/// open on.
fn bar() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 300, "height": 200})).unwrap();
    app.ui.tool = Tool::Gradient;
    app.ui.tool_options.gradient_classic = true;
    app.ui.tool_options.fill_opacity = 50.0;
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1600.0, 300.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            crate::panels::options_bar(app, ui);
            crate::dialogs::run(app, ui);
        },
        app,
    );
    h.run_steps(4);
    h
}

/// The Opacity field.
fn field<'a>(h: &'a H) -> egui_kittest::Node<'a> {
    h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Opacity")).expect("the Opacity field")
}

/// Types `text` into the Opacity field and commits it with Enter.
fn type_into(h: &mut H, text: &str) {
    field(h).click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    if text.is_empty() {
        h.key_press(egui::Key::Backspace);
    } else {
        h.event(egui::Event::Text(text.into()));
    }
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
}

/// The messages of the open framework alerts.
fn alerts(h: &H) -> Vec<String> {
    h.state().framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_string)).collect()
}

/// The reference's alert for the field's range, in the app's unit spelling (a space before the
/// unit, as every unit-bearing range alert reads).
const RANGE_ALERT: &str = "An integer between 1 % and 100 % is required. Closest value inserted.";

#[test]
fn a_value_above_the_range_alerts_once_and_leaves_100() {
    let mut h = bar();
    type_into(&mut h, "150");
    assert_eq!(h.state().ui.tool_options.fill_opacity, 100.0);
    assert_eq!(alerts(&h), vec![RANGE_ALERT.to_string()], "one alert");
}

#[test]
fn a_value_below_the_range_alerts_once_and_leaves_1() {
    for typed in ["0", "-5"] {
        let mut h = bar();
        type_into(&mut h, typed);
        assert_eq!(h.state().ui.tool_options.fill_opacity, 1.0, "{typed}");
        assert_eq!(alerts(&h), vec![RANGE_ALERT.to_string()], "{typed}: one alert");
    }
}

/// An empty field keeps the value and still alerts: the reference states the range for a blank
/// commit, while text without any number is ignored.
#[test]
fn an_empty_field_alerts_and_keeps_the_value() {
    let mut h = bar();
    type_into(&mut h, "");
    assert_eq!(h.state().ui.tool_options.fill_opacity, 50.0, "an empty field keeps the value");
    assert_eq!(alerts(&h), vec![RANGE_ALERT.to_string()], "the reference alerts for an empty field too");
}

#[test]
fn text_without_a_number_keeps_the_value_without_an_alert() {
    let mut h = bar();
    type_into(&mut h, "abc");
    assert_eq!(h.state().ui.tool_options.fill_opacity, 50.0);
    assert!(alerts(&h).is_empty(), "{:?}", alerts(&h));
}

#[test]
fn a_value_in_range_applies_without_an_alert() {
    let mut h = bar();
    type_into(&mut h, "37");
    assert_eq!(h.state().ui.tool_options.fill_opacity, 37.0);
    assert!(alerts(&h).is_empty(), "{:?}", alerts(&h));
}

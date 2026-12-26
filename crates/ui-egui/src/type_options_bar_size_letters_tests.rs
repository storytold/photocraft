//! #28396: Enter over text that is no number ("abc", "a7b") in the Type options bar's size field opens the invalid-entry
//! alert once and the field shows the old size again. Each case sets its own region, so the machine's locale does not
//! matter. Letters left by a click elsewhere, or entered with a Type unit other than points, open no alert. The other
//! decimal mark ("12.5" under a decimal comma) is in `options_bar_strict_field_invalid_entry_tests`.

use egui::accesskit::Role;
use egui::{Key, Modifiers, PointerButton, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The Type options bar at 50 pt with the app's dialogs, writing and reading numbers as `region` does.
fn bar(region: &str) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.ui.tool_options.type_size = 50.0;
    app.sync_views();
    app.ui.tool = Tool::Type;
    app.framework.use_number_region(region);
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder().with_size(vec2(2400.0, 700.0)).with_step_dt(1.0 / 60.0).build_app(
        |ui, app: &mut PhotocraftApp| {
            crate::panels::options_bar(app, ui);
            crate::dialogs::run(app, ui);
        },
        app,
    );
    h.run_steps(4);
    h
}

/// What the size field shows.
fn field_text(h: &H) -> String {
    let field = h
        .query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Set font size"))
        .expect("the size field");
    field.accesskit_node().value().unwrap_or_default()
}

/// Selects the size field's text and types `text` over it.
fn type_over(h: &mut H, text: &str) {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Set font size"))
        .expect("the size field")
        .click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
}

/// Types `text` over the size and commits it with Enter.
fn enter(h: &mut H, text: &str) {
    type_over(h, text);
    h.key_press(Key::Enter);
    h.run_steps(4);
}

/// The messages of the open dialogs.
fn messages(h: &H) -> Vec<String> {
    h.state().framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_owned)).collect()
}

#[test]
fn letters_in_the_type_size_open_the_invalid_entry_alert_once_and_bring_the_size_back() {
    for (region, low) in [("en-US", "0.01"), ("de-DE", "0,01")] {
        for typed in ["abc", "a7b"] {
            let mut h = bar(region);
            let before = field_text(&h);
            enter(&mut h, typed);
            let shown = messages(&h);
            assert_eq!(shown.len(), 1, "{region} {typed}: one alert, {shown:?}");
            assert!(shown[0].starts_with("Invalid numeric entry.") && shown[0].contains(low), "{region} {typed}: names the field's range, {shown:?}");
            assert_eq!(field_text(&h), before, "{region} {typed}: the field shows the old size");
            let open = crate::dialogs::alerts::alerts(h.state());
            crate::dialogs::testing::confirm(h.state_mut(), open[0]).unwrap();
            h.run_steps(4);
            assert!(messages(&h).is_empty(), "{region} {typed}: OK closes the alert and none follows");
            assert_eq!(h.state().ui.tool_options.type_size, 50.0, "{region} {typed}: the size is kept");
            assert_eq!(field_text(&h), before, "{region} {typed}: the field still shows the old size");
        }
    }
}

#[test]
fn letters_left_by_a_click_or_entered_in_another_type_unit_open_no_alert() {
    let mut h = bar("en-US");
    let before = field_text(&h);
    type_over(&mut h, "abc");
    assert_ne!(field_text(&h), before, "the field holds the typed letters");
    let empty = pos2(1200.0, 600.0);
    h.event(egui::Event::PointerMoved(empty));
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: empty, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(2);
    }
    assert!(messages(&h).is_empty(), "a click elsewhere: {:?}", messages(&h));
    assert_eq!(field_text(&h), before, "a click elsewhere brings the old size back");

    for unit in ["pixels", "millimeters"] {
        let mut h = bar("en-US");
        h.state_mut().run("prefs.set", json!({"path": "unitsAndRulers.typeUnits", "value": unit})).unwrap();
        h.run_steps(4);
        enter(&mut h, "abc");
        assert!(messages(&h).is_empty(), "{unit}: {:?}", messages(&h));
        assert_eq!(h.state().ui.tool_options.type_size, 50.0, "{unit}: the size is kept");
    }
}

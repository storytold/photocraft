//! #25818: a Scale typed past 1..1000 or with a fraction, or an Angle typed past -360..360, in the Pattern Fill dialog
//! inserts the closest value and opens one "Closest value inserted" alert titled "Pattern Fill", as the reference's is.
//! Enter or Escape closes the alert and leaves the dialog open on the closest value; automation keeps its silent clamp.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

use super::*;

type H = Harness<'static, Box<PhotocraftApp>>;

/// A new document and a new Pattern Fill dialog over it, shown through `dialogs::run`. The menu opens the New Layer
/// step first; it is confirmed here, so Pattern Fill is the only open dialog.
fn dialog() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, cmds::CREATE, json!({})).unwrap();
    let new_layer = crate::new_layer_ui::testing::top(&app);
    crate::dialogs::confirm(&mut app, &ctx, new_layer).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1200.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    assert!(h.state().framework.dialogs.get::<PatternFillDialog>().is_some(), "the Pattern Fill dialog is open");
    h
}

/// Types `text` into the number field named `name`, then presses `key` (Tab leaves the field, Enter commits it).
fn type_into(h: &mut H, name: &str, text: &str, key: egui::Key) {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().as_deref().is_some_and(|l| l.trim_end_matches(':') == name))
        .unwrap_or_else(|| panic!("the {name} field"))
        .click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(key);
    h.run_steps(4);
}

/// The values the open dialog holds.
fn current(h: &H) -> PatternFillOptions {
    h.state().framework.dialogs.get::<PatternFillDialog>().expect("the Pattern Fill dialog is open").current().clone()
}

/// The titles of the alerts on screen.
fn alert_titles(h: &H) -> Vec<String> {
    h.query_all_by_role(Role::AlertDialog).filter_map(|n| n.accesskit_node().label()).collect()
}

/// The messages of the open dialogs that carry one: the alerts.
fn messages(h: &H) -> Vec<String> {
    h.state().framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_owned)).collect()
}

/// `typed` with the decimal mark the fields read.
fn with_mark(typed: &str) -> String {
    let mark = craft::i18n::Region::system().decimal.filter(|c| *c == ',').unwrap_or('.');
    typed.replace('.', &mark.to_string())
}

#[test]
fn a_scale_typed_past_the_range_or_with_a_fraction_alerts_once_and_inserts_the_closest_value() {
    for (typed, closest) in [("0", 1.0), ("2000", 1000.0), ("50.5", 51.0)] {
        let typed = with_mark(typed);
        let mut h = dialog();
        type_into(&mut h, "Scale", &typed, egui::Key::Tab);
        assert_eq!(current(&h).scale, closest, "{typed}: the closest value is inserted");
        assert_eq!(alert_titles(&h), ["Pattern Fill"], "{typed}: one alert, titled as the dialog");
        assert!(
            messages(&h).iter().any(|m| m == "An integer between 1 and 1000 is required. Closest value inserted."),
            "{typed}: the scale's range as a whole number, without a percent sign: {:?}",
            messages(&h)
        );
        h.run_steps(4);
        assert_eq!(alert_titles(&h).len(), 1, "{typed}: one alert, not one per frame");
        h.get_by_role(Role::AlertDialog).get_by_label("OK").click();
        h.run_steps(4);
        assert!(alert_titles(&h).is_empty(), "{typed}: OK closes the alert");
        assert_eq!(current(&h).scale, closest, "{typed}: the closest value stays, with Pattern Fill still open");
        type_into(&mut h, "Scale", "250", egui::Key::Tab);
        assert!(alert_titles(&h).is_empty(), "{typed}, then 250: a scale in range raises no alert");
        assert_eq!(current(&h).scale, 250.0);
    }
}

#[test]
fn an_angle_typed_past_the_range_alerts_and_its_enter_leaves_the_dialog_open() {
    let mut h = dialog();
    type_into(&mut h, "Angle", "400", egui::Key::Enter);
    assert!(h.state().framework.dialogs.get::<PatternFillDialog>().is_some(), "the Enter that inserted the closest value does not confirm");
    assert_eq!(current(&h).angle, 360.0, "the closest angle is inserted");
    assert_eq!(alert_titles(&h), ["Pattern Fill"], "one alert, titled as the dialog");
    let message = messages(&h).into_iter().find(|m| m.contains("Closest value inserted")).expect("the range alert's message");
    assert!(message.starts_with("A number between -360") && message.ends_with("is required. Closest value inserted."), "{message}");
    assert!(message.contains("00 and 360") && message.contains("00 is required"), "both ends are written with two decimals: {message}");
}

#[test]
fn enter_or_escape_closes_the_alert_and_leaves_pattern_fill_open() {
    for key in [egui::Key::Enter, egui::Key::Escape] {
        let mut h = dialog();
        type_into(&mut h, "Scale", "2000", egui::Key::Tab);
        assert_eq!(alert_titles(&h).len(), 1, "{key:?}: the alert is open");
        h.key_press(key);
        h.run_steps(4);
        assert!(alert_titles(&h).is_empty(), "{key:?} closes the alert");
        assert!(h.state().framework.dialogs.get::<PatternFillDialog>().is_some(), "{key:?} on the alert leaves Pattern Fill open");
        assert_eq!(current(&h).scale, 1000.0, "{key:?}: the closest value stays");
    }
}

#[test]
fn automation_holds_values_to_their_ranges_without_an_alert() {
    let mut h = dialog();
    let ctx = h.ctx.clone();
    let id = h.state().framework.dialogs.open_dialogs()[0].id;
    for (field, value) in [("scale", 2000.0), ("angle", 400.0)] {
        h.state_mut().framework.dialogs.set_json_field(&ctx, id, field, json!(value)).unwrap();
    }
    h.run_steps(4);
    assert_eq!((current(&h).scale, current(&h).angle), (1000.0, 360.0), "automation clamps as before");
    assert!(alert_titles(&h).is_empty() && messages(&h).is_empty(), "automation raises no alert: {:?}", messages(&h));
}

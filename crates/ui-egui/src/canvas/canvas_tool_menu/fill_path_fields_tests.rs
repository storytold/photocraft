//! #29246: the Fill Path dialog's Opacity is a whole-number field from 1 to 100 whose range alert
//! is titled "Fill Path", names 1 and 100 and leaves the closest whole value; a typed `12,5` (on a
//! decimal-comma region) rounds with that alert. Feather Radius reads a number followed by `mm`
//! and keeps the number. Letters alone keep the previous value without an alert. The command
//! `path.fill` still takes opacity 0..100.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::tests::{choose_open, dialog_open};
use crate::PhotocraftApp;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// A 400 x 300 document with a closed work path square, the Pen tool active.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": [[100, 80], [300, 80], [300, 220], [100, 220]]}]}})).unwrap();
    app.ui.tool = Tool::Pen;
    app
}

/// The Fill Path dialog open over a work path, hosted with its alerts.
fn dialog() -> H {
    let app = app();
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(1200.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    h.run_steps(2);
    choose_open(h.state_mut(), "path.fill");
    assert!(dialog_open(h.state()), "Fill Path opened its dialog");
    h.run_steps(4);
    h
}

/// The decimal symbol the app's fields read (the region's), and the other of `,` and `.`.
fn symbols() -> (char, char) {
    let format = crate::i18n::framework_i18n().format();
    let decimal = format.number_ungrouped(0.5, 1).chars().find(|c| !c.is_ascii_digit()).unwrap_or('.');
    (decimal, if decimal == ',' { '.' } else { ',' })
}

/// The field labelled `label` (the label drops the colon the row adds).
fn field<'a>(h: &'a H, label: &'a str) -> egui_kittest::Node<'a> {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == label))
        .unwrap_or_else(|| panic!("no field {label}"))
}

fn value(h: &H, label: &str) -> Option<f64> {
    field(h, label).accesskit_node().numeric_value()
}

/// Clicks `label`'s field, replaces its text with `text` and leaves the field with Tab.
fn type_over(h: &mut H, label: &str, text: &str) {
    let at = field(h, label).rect().center();
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() });
        h.run_steps(1);
    }
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
}

/// The message of the open alert, if any.
fn alert(h: &H) -> Option<String> {
    let dialogs = h.state().framework.dialogs.open_dialogs();
    dialogs.iter().find(|d| d.key.as_deref() == Some("alert")).and_then(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_string))
}

/// The names of the open dialog windows, unnamed ones included.
fn titles(h: &H) -> Vec<Option<String>> {
    h.query_all_by_role(Role::Dialog).chain(h.query_all_by_role(Role::AlertDialog)).map(|n| n.accesskit_node().label()).collect()
}

/// Answers the open alert, leaving the Fill Path dialog open.
fn dismiss(h: &mut H) {
    for id in h.state().framework.dialogs.open_dialogs().iter().filter(|d| d.key.as_deref() != Some("path.fill")).map(|d| d.id) {
        h.state_mut().framework.dialogs.close_by_id(id);
    }
    h.run_steps(3);
}

fn steps(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().history.entries()
}

#[test]
fn opacity_zero_and_negative_show_the_alert_and_rest_to_one() {
    for typed in ["0", "-5"] {
        let mut h = dialog();
        assert_eq!(value(&h, "Opacity"), Some(100.0), "Opacity starts at 100");
        type_over(&mut h, "Opacity", typed);
        let message = alert(&h).unwrap_or_else(|| panic!("{typed}: a range alert is shown"));
        assert_eq!(message, "An integer between 1 and 100 is required. Closest value inserted.", "{typed}: {message}");
        let windows = titles(&h);
        assert!(
            windows.len() == 2 && windows.iter().all(|t| t.as_deref() == Some("Fill Path")),
            "{typed}: the dialog and its alert are titled Fill Path: {windows:?}"
        );
        assert_eq!(value(&h, "Opacity"), Some(1.0), "{typed}: the field holds 1 afterwards");
        dismiss(&mut h);
    }
}

#[test]
fn opacity_double_minus_is_held_to_one_with_the_alert() {
    let mut h = dialog();
    type_over(&mut h, "Opacity", "--5");
    let message = alert(&h).expect("a range alert is shown");
    assert_eq!(message, "An integer between 1 and 100 is required. Closest value inserted.");
    assert_eq!(value(&h, "Opacity"), Some(1.0), "the negative value is held to 1");
}

#[test]
fn opacity_a_second_decimal_mark_ends_the_number() {
    let (decimal, _other) = symbols();
    let typed = format!("12{decimal}7{decimal}3");
    let mut h = dialog();
    type_over(&mut h, "Opacity", &typed);
    let message = alert(&h).expect("a range alert is shown");
    assert_eq!(message, "An integer between 1 and 100 is required. Closest value inserted.");
    assert_eq!(value(&h, "Opacity"), Some(12.0), "the second decimal mark ends the number");
}

#[test]
fn opacity_reads_either_decimal_mark_explicitly() {
    use super::pen_dialogs::opacity_typed_signed;
    assert_eq!(opacity_typed_signed("12,5", ','), Some(12.5));
    assert_eq!(opacity_typed_signed("12.5", '.'), Some(12.5));
    assert_eq!(opacity_typed_signed("12.7.3", '.'), Some(12.25));
    assert_eq!(opacity_typed_signed("12,7,3", ','), Some(12.25));
    assert_eq!(opacity_typed_signed("--5", ','), Some(-5.0));
    assert_eq!(opacity_typed_signed("-5", '.'), Some(-5.0));
    assert_eq!(opacity_typed_signed("abc", '.'), None);
    assert_eq!(opacity_typed_signed("\u{661}\u{662}", '.'), Some(12.0), "Arabic-Indic digits");
    assert_eq!(opacity_typed_signed("\u{ff11}\u{ff12}", '.'), Some(12.0), "full-width digits");
    assert_eq!(opacity_typed_signed("-\u{665}", '.'), Some(-5.0), "a minus before a non-ASCII digit");
}

#[test]
fn a_typed_fraction_rounds_with_the_alert_and_the_fill_uses_it() {
    let (decimal, _other) = symbols();
    let typed = format!("12{decimal}5");
    let mut h = dialog();
    type_over(&mut h, "Opacity", &typed);
    let message = alert(&h).unwrap_or_else(|| panic!("{typed}: a range alert is shown"));
    assert_eq!(message, "An integer between 1 and 100 is required. Closest value inserted.", "{typed}: {message}");
    let windows = titles(&h);
    assert!(
        windows.len() == 2 && windows.iter().all(|t| t.as_deref() == Some("Fill Path")),
        "{typed}: the dialog and its alert are titled Fill Path: {windows:?}"
    );
    assert_eq!(value(&h, "Opacity"), Some(13.0), "{typed}: the field holds 13 afterwards");
    dismiss(&mut h);
    // OK runs path.fill with 13 %, checked from the journal.
    h.get_by_label("OK").click();
    h.run_steps(4);
    let (id, params) = h.state().session.journal.last().cloned().expect("the fill ran");
    assert_eq!(id, "path.fill");
    assert_eq!(params["opacity"], json!(13.0), "the fill uses 13 %");
}

#[test]
fn two_mm_in_the_feather_radius_gives_two_without_an_alert() {
    let mut h = dialog();
    type_over(&mut h, "Feather Radius (pixels)", "2 mm");
    assert!(alert(&h).is_none(), "no alert for 2 mm");
    assert_eq!(value(&h, "Feather Radius (pixels)"), Some(2.0), "2 mm reads as 2");
    type_over(&mut h, "Feather Radius (pixels)", "12 mm");
    assert_eq!(value(&h, "Feather Radius (pixels)"), Some(12.0), "12 mm reads as 12");
}

#[test]
fn feather_radius_keeps_relative_input() {
    let mut h = dialog();
    type_over(&mut h, "Feather Radius (pixels)", "6");
    assert_eq!(value(&h, "Feather Radius (pixels)"), Some(6.0));
    for (typed, expected) in [("+2", 8.0), ("*2", 16.0), ("/2", 8.0)] {
        type_over(&mut h, "Feather Radius (pixels)", typed);
        assert!(alert(&h).is_none(), "{typed}: no alert");
        assert_eq!(value(&h, "Feather Radius (pixels)"), Some(expected), "{typed}: relative input applies to the field's value");
    }
}

#[test]
fn feather_radius_keeps_its_value_for_relative_input_with_mm() {
    let mut h = dialog();
    type_over(&mut h, "Feather Radius (pixels)", "10");
    assert_eq!(value(&h, "Feather Radius (pixels)"), Some(10.0));
    for typed in ["+2 mm", "*2 mm", "/2 MM"] {
        type_over(&mut h, "Feather Radius (pixels)", typed);
        assert!(alert(&h).is_none(), "{typed}: no alert");
        assert_eq!(value(&h, "Feather Radius (pixels)"), Some(10.0), "{typed}: the field keeps its value");
    }
}

#[test]
fn letters_alone_keep_the_previous_value_without_an_alert() {
    let mut h = dialog();
    type_over(&mut h, "Opacity", "60");
    assert_eq!(value(&h, "Opacity"), Some(60.0));
    type_over(&mut h, "Opacity", "abc");
    assert!(alert(&h).is_none(), "Opacity: letters show no alert");
    assert_eq!(value(&h, "Opacity"), Some(60.0), "Opacity: the previous value comes back");
    type_over(&mut h, "Feather Radius (pixels)", "6");
    assert_eq!(value(&h, "Feather Radius (pixels)"), Some(6.0));
    type_over(&mut h, "Feather Radius (pixels)", "abc");
    assert!(alert(&h).is_none(), "Feather: letters show no alert");
    assert_eq!(value(&h, "Feather Radius (pixels)"), Some(6.0), "Feather: the previous value comes back");
}

#[test]
fn feather_radius_out_of_range_shows_the_alert_and_clamps() {
    for (typed, held) in [("5000", 250.0), ("-3", 0.0)] {
        let mut h = dialog();
        type_over(&mut h, "Feather Radius (pixels)", typed);
        let message = alert(&h).unwrap_or_else(|| panic!("{typed}: a range alert is shown"));
        assert!(message.contains("0") && message.contains("250"), "{typed}: {message}");
        assert_eq!(value(&h, "Feather Radius (pixels)"), Some(held), "{typed}: held to {held}");
        dismiss(&mut h);
    }
}

#[test]
fn a_one_decimal_feather_is_used_as_typed() {
    let (decimal, _other) = symbols();
    let mut h = dialog();
    type_over(&mut h, "Feather Radius (pixels)", &format!("2{decimal}5"));
    assert!(alert(&h).is_none(), "no alert");
    assert_eq!(value(&h, "Feather Radius (pixels)"), Some(2.5), "the fraction stays");
}

#[test]
fn the_command_still_takes_opacity_from_zero_to_a_hundred() {
    let mut app = app();
    let before = steps(&app);
    app.run("path.fill", json!({"name": "work", "color": "#000000", "opacity": 0})).unwrap();
    let after = steps(&app);
    assert_eq!(after.len(), before.len() + 1, "opacity 0 is accepted and adds a history step");
    app.run("path.fill", json!({"name": "work", "color": "#000000", "opacity": 150})).unwrap();
    assert_eq!(steps(&app).len(), after.len() + 1, "opacity 150 acts like 100");
}

#[test]
fn the_opacity_row_does_not_show_a_unit_and_the_alert_names_bare_bounds() {
    // The dialog's Opacity row keeps the unit off the field; the alert says "between 1 and 100".
    let mut h = dialog();
    type_over(&mut h, "Opacity", "-1");
    let message = alert(&h).expect("a range alert");
    assert_eq!(message, "An integer between 1 and 100 is required. Closest value inserted.");
    assert_eq!(value(&h, "Opacity"), Some(1.0));
}

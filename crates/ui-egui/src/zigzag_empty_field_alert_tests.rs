//! #32479: clearing a ZigZag number field and pressing Tab shows an alert titled "ZigZag" with plain bounds
//! before restoring the previous value, while out-of-range numbers still clamp with their own range alert.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

type App = Harness<'static, Box<PhotocraftApp>>;

const COMMAND: &str = "filter.distort.zigZag";

fn open_zigzag() -> (App, DialogId, usize) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 64, "height": 48, "background": "#808080"})).unwrap();
    let steps = app.session.active().unwrap().history.entries().len();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);
    let id = crate::filter_dialog::open(h.state_mut(), COMMAND).expect("ZigZag opens");
    h.run_steps(4);
    (h, id, steps)
}

fn alerts(h: &App) -> Vec<(String, String)> {
    let dialogs = h.state().framework.dialogs.open_dialogs();
    let messages = dialogs.iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_string));
    h.query_all_by_role(Role::AlertDialog).map(|n| n.accesskit_node().label().unwrap_or_default()).zip(messages).collect()
}

fn field_value(h: &App, id: DialogId, key: &str) -> Option<f64> {
    h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("ZigZag stays open").fields().number(key)
}

/// The numbers a message names, each as a whole token, so a limit such as `0` is not found inside `20`.
fn number_tokens(message: &str) -> Vec<&str> {
    message.split(|c: char| !c.is_ascii_digit() && c != '-').filter(|token| token.chars().any(|c| c.is_ascii_digit())).collect()
}

fn set_field(h: &mut App, id: DialogId, key: &str, value: i32) {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, json!(value)).unwrap();
    h.run_steps(2);
}

#[test]
fn clearing_amount_or_ridges_and_tabbing_alerts_and_restores_previous_value() {
    let (mut h, id, steps) = open_zigzag();
    set_field(&mut h, id, "amount", 35);
    set_field(&mut h, id, "ridges", 9);

    for (label, key, previous, low, high) in [("Amount", "amount", 35.0, "-100", "100"), ("Ridges", "ridges", 9.0, "0", "20")] {
        h.get_by_role_and_label(Role::SpinButton, label).click();
        h.run_steps(2);
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.key_press(Key::Backspace);
        h.run_steps(2);
        h.key_press(Key::Tab);
        h.run_steps(4);

        let open_alerts = alerts(&h);
        assert_eq!(open_alerts.len(), 1, "{label}: one alert opens: {open_alerts:?}");
        let (title, message) = &open_alerts[0];
        assert_eq!(title, "ZigZag", "{label}: alert title");
        let numbers = number_tokens(message);
        assert!(
            numbers.contains(&low) && numbers.contains(&high) && !message.contains('%'),
            "{label}: alert names {low} and {high} as whole numbers without a unit: {message:?}"
        );
        assert_eq!(field_value(&h, id, key), Some(previous), "{label}: previous value is restored");

        h.key_press(Key::Enter);
        h.run_steps(4);
        assert!(alerts(&h).is_empty(), "{label}: Enter dismisses the alert");
        assert_eq!(h.state().framework.dialogs.open_dialogs().len(), 1, "{label}: ZigZag stays open");
    }

    assert_eq!(h.state().session.active().unwrap().history.entries().len(), steps, "nothing was applied");
}

#[test]
fn scripted_fractions_reach_amount_and_ridges_as_the_whole_numbers_the_rows_show() {
    let (mut h, id, _steps) = open_zigzag();
    let ctx = h.ctx.clone();
    for (key, value, shown) in [("amount", json!(-12.6), -13.0), ("ridges", json!(2.4), 2.0)] {
        h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value).unwrap();
        h.run_steps(3);
        assert_eq!(field_value(&h, id, key), Some(shown), "{key}: the stored value is the one the row shows");
    }
}

#[test]
fn recorded_values_are_normalized_before_the_rows_are_first_drawn() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48, "background": "#808080"})).unwrap();
    let ctx = app.ctx().clone();
    for (recorded, amount, ridges) in [
        (json!({"amount": 150, "ridges": 2.5}), 100.0, 3.0),
        (json!({"amount": -12.6, "ridges": -4}), -13.0, 0.0),
        (json!({"amount": "abc", "ridges": null}), 10.0, 5.0),
    ] {
        let id = crate::filter_dialog::open_smart_edit(&mut app, COMMAND, recorded.as_object().unwrap(), serde_json::Value::Null).unwrap();
        let fields = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("ZigZag opens").fields();
        let sent = crate::filter_dialog::command_params(COMMAND, fields);
        assert_eq!((sent["amount"].as_f64(), sent["ridges"].as_f64()), (Some(amount), Some(ridges)), "{recorded}");
        crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    }
}

#[test]
fn out_of_range_amount_or_ridges_still_clamps_with_range_alert() {
    let (mut h, id, steps) = open_zigzag();

    for (label, key, typed, clamped) in [("Amount", "amount", "200", 100.0), ("Ridges", "ridges", "30", 20.0)] {
        h.get_by_role_and_label(Role::SpinButton, label).click();
        h.run_steps(2);
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.event(Event::Text(typed.into()));
        h.run_steps(2);
        h.key_press(Key::Tab);
        h.run_steps(4);

        let open_alerts = alerts(&h);
        assert_eq!(open_alerts.len(), 1, "{label}: one range alert opens: {open_alerts:?}");
        let (_, message) = &open_alerts[0];
        assert!(message.contains("Closest value"), "{label}: range alert wording: {message:?}");
        assert_eq!(field_value(&h, id, key), Some(clamped), "{label}: clamped to closest end");

        h.key_press(Key::Enter);
        h.run_steps(4);
        assert!(alerts(&h).is_empty(), "{label}: Enter dismisses the range alert");
    }

    assert_eq!(h.state().session.active().unwrap().history.entries().len(), steps, "nothing was applied");
}

#[test]
fn other_dialogs_still_restore_emptied_fields_silently_on_tab() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 64, "height": 48, "background": "#808080"})).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);
    let _id = crate::filter_dialog::open(h.state_mut(), "filter.distort.pinch").expect("Pinch opens");
    h.run_steps(4);

    h.get_by_role_and_label(Role::SpinButton, "Amount").click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.key_press(Key::Backspace);
    h.run_steps(2);
    h.key_press(Key::Tab);
    h.run_steps(4);

    assert!(alerts(&h).is_empty(), "Pinch raises no alert when Amount is cleared and Tab is pressed");
}

#[test]
fn zigzag_empty_field_alert_title_is_translated() {
    let (mut h, _id, _steps) = open_zigzag();
    crate::i18n::with_language(crate::i18n::fixture_lang("de", "\tZigZag\tZickzack\n"), || {
        h.get_by_role_and_label(Role::SpinButton, "Amount").click();
        h.run_steps(2);
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.key_press(Key::Backspace);
        h.run_steps(2);
        h.key_press(Key::Tab);
        h.run_steps(4);

        let open_alerts = alerts(&h);
        assert_eq!(open_alerts.len(), 1, "one alert opens: {open_alerts:?}");
        assert_eq!(open_alerts[0].0, "Zickzack", "alert title goes through translation");
    });
}

#[test]
fn clicking_ok_over_an_emptied_field_alerts_without_applying() {
    let (mut h, id, steps) = open_zigzag();
    set_field(&mut h, id, "amount", 42);

    h.get_by_role_and_label(Role::SpinButton, "Amount").click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.key_press(Key::Backspace);
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(4);

    let open_alerts = alerts(&h);
    assert_eq!(open_alerts.len(), 1, "one alert opens on OK over empty Amount: {open_alerts:?}");
    assert_eq!(open_alerts[0].0, "ZigZag");
    assert_eq!(field_value(&h, id, "amount"), Some(42.0), "previous value is restored");
    assert_eq!(h.state().session.active().unwrap().history.entries().len(), steps, "nothing was applied");
}

#[test]
fn cancelling_after_emptying_a_field_leaves_no_phantom_alert_on_reopen() {
    let (mut h, _id, steps) = open_zigzag();

    h.get_by_role_and_label(Role::SpinButton, "Amount").click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.key_press(Key::Backspace);
    h.run_steps(2);
    // First Escape cancels the text edit; second Escape cancels and closes ZigZag.
    h.key_press(Key::Escape);
    h.run_steps(2);
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(alerts(&h).is_empty(), "no alert after cancelling");
    assert!(h.state().framework.dialogs.is_empty(), "ZigZag closed on Cancel");

    let _reopened = crate::filter_dialog::open(h.state_mut(), COMMAND).expect("ZigZag reopens");
    h.run_steps(4);
    assert!(alerts(&h).is_empty(), "reopening ZigZag shows no phantom alert");
    assert_eq!(h.state().session.active().unwrap().history.entries().len(), steps, "nothing was applied");
}

#[test]
fn dialog_undo_starts_amount_and_ridges_text_afresh() {
    for (label, key, first_digit, second_digit, typed, other_label, other_key, other_typed) in
        [("Amount", "amount", "4", "5", 45.0, "Ridges", "ridges", "12"), ("Ridges", "ridges", "1", "2", 12.0, "Amount", "amount", "45")]
    {
        let (mut h, id, _steps) = open_zigzag();
        let initial = field_value(&h, id, key).expect("initial value");
        let other_initial = field_value(&h, id, other_key).expect("other initial value");

        // Two groups in the field's own text history: a pause seals the first.
        h.get_by_role_and_label(Role::SpinButton, label).click();
        h.run_steps(2);
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.event(Event::Text(first_digit.into()));
        h.run_steps(150);
        h.event(Event::Text(second_digit.into()));
        h.run_steps(150);
        h.key_press(Key::Tab);
        h.run_steps(4);
        assert_eq!(field_value(&h, id, key), Some(typed), "{label}: committed typed value");

        // Change the other row, then step back with dialog Undo.
        h.get_by_role_and_label(Role::SpinButton, other_label).click();
        h.run_steps(2);
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.event(Event::Text(other_typed.into()));
        h.run_steps(2);
        h.key_press(Key::Tab);
        h.run_steps(4);
        assert_ne!(field_value(&h, id, other_key), Some(other_initial), "{other_label}: changed");

        h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        h.run_steps(4);
        assert_eq!(
            (field_value(&h, id, other_key), field_value(&h, id, key)),
            (Some(other_initial), Some(typed)),
            "{label}: dialog Undo reverted {other_label}"
        );

        // Focusing the first field and pressing Undo steps dialog history back to its opening value,
        // rather than replaying stale text typed before the dialog Undo.
        h.get_by_role_and_label(Role::SpinButton, label).click();
        h.run_steps(2);
        h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        h.run_steps(4);
        assert_eq!(field_value(&h, id, key), Some(initial), "{label}: dialog Undo took {label} back to opening value");
    }
}

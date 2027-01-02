//! #25870: Place Scale Marker's Length takes 0 to the image width in logical units, rounded down; a number past it
//! gets the closest end and text that is no number the previous value, each with the reference's alert, and the
//! dialog stays open.

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use serde_json::{Value, json};

use crate::app::framework::BuildApp;
use crate::{PhotocraftApp, Services};

const COMMAND: &str = "image.analysis.placeScaleMarker";
type H = Harness<'static, Box<PhotocraftApp>>;

/// The dialog open on a 400 x 300 px document, after `setup` ran on the session.
fn open_with(setup: impl FnOnce(&mut PhotocraftApp)) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    setup(&mut app);
    let mut h = Harness::builder().with_size(egui::vec2(1000.0, 700.0)).build_app(|ui, app| crate::dialogs::run(app, ui), app);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, COMMAND, json!({})).unwrap();
    h.run_steps(6);
    h
}

fn open() -> H {
    open_with(|_| {})
}

/// Types `text` over Length (it opens focused with its value selected) and presses `key`.
fn type_and(h: &mut H, text: &str, key: egui::Key) {
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    if text.is_empty() {
        h.key_press(egui::Key::Backspace);
    } else {
        h.event(egui::Event::Text(text.into()));
    }
    h.run_steps(2);
    h.key_press(key);
    h.run_steps(6);
}

fn alerts(h: &H) -> Vec<String> {
    h.state()
        .framework
        .dialogs
        .open_dialogs()
        .into_iter()
        .filter(|d| d.key.as_deref() == Some("alert"))
        .filter_map(|d| d.fields.as_ref()?.get("message").and_then(Value::as_str).map(str::to_owned))
        .collect()
}

fn length(h: &H) -> Option<f64> {
    let dialogs = h.state().framework.dialogs.open_dialogs();
    dialogs.into_iter().find(|d| d.key.as_deref() == Some(COMMAND)).and_then(|d| d.fields?.get("length")?.as_f64())
}

fn marker_open(h: &H) -> bool {
    h.state().framework.dialogs.open_dialogs().iter().any(|d| d.key.as_deref() == Some(COMMAND))
}

fn marker_groups(h: &H) -> usize {
    photocraft_engine::analysis_cmds::scale_marker_groups(&h.state().session.active().unwrap().doc).len()
}

#[test]
fn a_length_past_the_image_width_takes_the_closest_end_with_the_alert_on_tab_and_enter() {
    for key in [egui::Key::Tab, egui::Key::Enter] {
        let mut h = open();
        type_and(&mut h, "500", key);
        assert_eq!(alerts(&h), ["A value between 0 and 400 is required. Closest value inserted."], "{key:?}");
        assert!(marker_open(&h), "{key:?}: the dialog stays open");
        assert_eq!(length(&h), Some(400.0), "{key:?}: the closest value is inserted");
        assert_eq!(marker_groups(&h), 0, "{key:?}: nothing is placed");
    }
}

#[test]
fn the_top_of_the_range_follows_the_measurement_scale() {
    let mut h = open_with(|app| {
        app.run("image.analysis.setMeasurementScale", json!({"preset": "custom", "pixelLength": 50, "logicalLength": 2, "units": "mm"})).unwrap();
    });
    type_and(&mut h, "20", egui::Key::Tab);
    assert_eq!(alerts(&h), ["A value between 0 and 8 is required. Closest value inserted."]);
    assert_eq!(length(&h), Some(8.0));
}

#[test]
fn the_top_of_the_range_follows_a_scale_change_under_the_open_dialog() {
    // A script or control client changes the scale while the dialog is open; nothing in the dialog does.
    let scale = |pixels: u32| json!({"preset": "custom", "pixelLength": pixels, "logicalLength": 2, "units": "mm"});
    // The top grows: a length the new scale allows is taken as typed.
    let mut h = open_with(|app| {
        app.run("image.analysis.setMeasurementScale", scale(50)).unwrap();
    });
    h.state_mut().run("image.analysis.setMeasurementScale", scale(10)).unwrap();
    h.run_steps(4);
    type_and(&mut h, "30", egui::Key::Tab);
    assert!(alerts(&h).is_empty(), "30 steps are inside 400 px at 10 px = 2 mm: {:?}", alerts(&h));
    assert_eq!(length(&h), Some(30.0));
    // The top shrinks: a length the opening scale allowed is past the range now.
    let mut h = open();
    h.state_mut().run("image.analysis.setMeasurementScale", scale(50)).unwrap();
    h.run_steps(4);
    type_and(&mut h, "300", egui::Key::Tab);
    assert_eq!(alerts(&h).len(), 1, "300 steps are past 400 px at 50 px = 2 mm: {:?}", alerts(&h));
    assert!(length(&h).is_some_and(|length| length < 300.0), "{:?}", length(&h));
}

#[test]
fn text_that_is_no_number_puts_the_previous_value_back_with_the_alert() {
    for typed in ["abc", ""] {
        let mut h = open();
        let before = length(&h);
        type_and(&mut h, typed, egui::Key::Tab);
        assert_eq!(alerts(&h), ["Invalid numeric entry. A value between 0 and 400 is required. Previous value inserted."], "{typed:?}");
        assert!(marker_open(&h), "{typed:?}: the dialog stays open");
        assert_eq!(length(&h), before, "{typed:?}: the previous value is back");
    }
}

#[test]
fn a_comma_a_point_and_an_exponent_are_numbers() {
    for (typed, value) in [("2.5", 2.5), ("2,5", 2.5), ("1e2", 100.0)] {
        let mut h = open();
        type_and(&mut h, typed, egui::Key::Tab);
        assert!(alerts(&h).is_empty(), "{typed}: {:?}", alerts(&h));
        assert_eq!(length(&h), Some(value), "{typed}");
    }
}

#[test]
fn length_zero_passes_the_field_and_ok_shows_an_error_without_placing_or_remembering_it() {
    let mut h = open();
    let suggested = length(&h);
    let layers = h.state().session.active().unwrap().doc.walk().len();
    type_and(&mut h, "0", egui::Key::Tab);
    assert!(alerts(&h).is_empty(), "0 is in range: {:?}", alerts(&h));
    assert_eq!(length(&h), Some(0.0));
    // The Tab moved the keyboard on to the Font row, where Enter opens its list; OK is pressed as the user does.
    h.get_by_role_and_label(egui::accesskit::Role::Button, "OK").click();
    h.run_steps(6);
    assert!(h.state().ui.status_error, "the user sees an error");
    assert_eq!(h.state().session.active().unwrap().doc.walk().len(), layers, "no new layers");
    assert_eq!(marker_groups(&h), 0);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, COMMAND, json!({})).unwrap();
    h.run_steps(6);
    assert_eq!(length(&h), suggested, "0 is not the next default");
}

#[test]
fn a_width_in_units_past_ten_million_is_still_the_top() {
    let mut h = open_with(|app| {
        app.run("image.analysis.setMeasurementScale", json!({"preset": "custom", "pixelLength": 0.00001, "logicalLength": 1, "units": "mm"})).unwrap();
    });
    type_and(&mut h, "20000000", egui::Key::Tab);
    assert!(alerts(&h).is_empty(), "20000000 steps are half the image width: {:?}", alerts(&h));
    assert_eq!(length(&h), Some(20_000_000.0));
}

#[test]
fn a_key_in_the_pass_the_text_arrives_still_alerts() {
    for key in [egui::Key::Enter, egui::Key::Tab] {
        let mut h = open();
        let before = length(&h);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.run_steps(4);
        // Queued events get a pass each; these two go into the input of one pass.
        let press = egui::Event::Key { key, pressed: true, modifiers: egui::Modifiers::default(), repeat: false, physical_key: None };
        h.input_mut().events.extend([egui::Event::Text("abc".into()), press]);
        h.run_steps(6);
        assert_eq!(alerts(&h).len(), 1, "{key:?}: {:?}", alerts(&h));
        assert!(marker_open(&h), "{key:?}: the dialog stays open");
        assert_eq!(length(&h), before, "{key:?}");
    }
}

#[test]
fn the_previous_value_is_the_one_from_before_the_edit() {
    // A number typed on the way to text that is no number is not the previous value.
    let mut h = open();
    let before = length(&h);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    for typed in ["1", "2"] {
        h.event(egui::Event::Text(typed.into()));
        h.run_steps(2);
    }
    assert_ne!(length(&h), before, "the typed number applies while it is one");
    for typed in ["a", "b"] {
        h.event(egui::Event::Text(typed.into()));
        h.run_steps(2);
    }
    h.key_press(egui::Key::Tab);
    h.run_steps(6);
    assert_eq!(alerts(&h).len(), 1, "{:?}", alerts(&h));
    assert_eq!(length(&h), before, "12 was only on the way to 12ab");

    let mut h = open();
    let before = length(&h);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("7".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Backspace);
    h.run_steps(2);
    h.key_press(egui::Key::Tab);
    h.run_steps(6);
    assert_eq!(alerts(&h).len(), 1, "{:?}", alerts(&h));
    assert_eq!(length(&h), before, "7 was typed and deleted again");
}

/// Writes `text` and Enter into the input of the next pass, over Length's selected value.
fn type_and_enter_in_one_pass(h: &mut H, text: &str) {
    let press = egui::Event::Key { key: egui::Key::Enter, pressed: true, modifiers: egui::Modifiers::default(), repeat: false, physical_key: None };
    h.input_mut().events.extend([egui::Event::Text(text.into()), press]);
    h.run_steps(6);
}

#[test]
fn the_first_pass_after_a_scale_change_checks_against_the_new_top() {
    let scale = |pixels: u32| json!({"preset": "custom", "pixelLength": pixels, "logicalLength": 2, "units": "mm"});
    // No pass runs between the scale change and the one that takes the text and Enter.
    let mut h = open_with(|app| {
        app.run("image.analysis.setMeasurementScale", scale(50)).unwrap();
    });
    h.state_mut().run("image.analysis.setMeasurementScale", scale(10)).unwrap();
    type_and_enter_in_one_pass(&mut h, "30");
    assert!(alerts(&h).is_empty(), "30 steps are inside 400 px at 10 px = 2 mm: {:?}", alerts(&h));
    assert_eq!(marker_groups(&h), 1, "Enter places the 30 step marker");
    let mut h = open();
    h.state_mut().run("image.analysis.setMeasurementScale", scale(50)).unwrap();
    type_and_enter_in_one_pass(&mut h, "300");
    assert_eq!(alerts(&h).len(), 1, "300 steps are past 400 px at 50 px = 2 mm: {:?}", alerts(&h));
    assert!(marker_open(&h), "the dialog stays open under the alert");
    assert!(length(&h).is_some_and(|length| length < 300.0), "{:?}", length(&h));
}

#[test]
fn confirming_while_a_length_past_the_range_is_still_typed_places_nothing() {
    // A control client types and confirms without leaving the field (`ui.type`, then `ui.dialog.confirm`).
    let confirm = |h: &mut H| {
        let id = h.state().framework.dialogs.open_dialogs().into_iter().find(|d| d.key.as_deref() == Some(COMMAND)).unwrap().id;
        let ctx = h.ctx.clone();
        let answer = crate::dialogs::confirm(h.state_mut(), &ctx, id);
        h.run_steps(6);
        answer
    };
    let mut h = open();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("500".into()));
    h.run_steps(2);
    assert!(confirm(&mut h).is_err(), "the client is told its 500 was not taken");
    assert!(marker_open(&h), "the dialog stays open");
    assert_eq!(marker_groups(&h), 0, "500 does not fit and 400 was not asked for");
    // Back inside the range, the same confirm places the marker.
    h.key_press(egui::Key::Backspace);
    h.run_steps(2);
    assert_eq!(length(&h), Some(50.0));
    assert!(confirm(&mut h).is_ok());
    assert_eq!(marker_groups(&h), 1);
}

#[test]
fn a_length_set_from_outside_after_one_past_the_range_was_typed_confirms_without_a_pass() {
    // A control client types 500, then sends `ui.dialog.set` and `ui.dialog.confirm` in one drain of its requests.
    let mut h = open();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("500".into()));
    h.run_steps(2);
    let id = h.state().framework.dialogs.open_dialogs().into_iter().find(|d| d.key.as_deref() == Some(COMMAND)).unwrap().id;
    let ctx = h.ctx.clone();
    assert!(crate::dialogs::confirm(h.state_mut(), &ctx, id).is_err(), "the typed 500 is refused");
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "length", json!(50)).unwrap();
    assert_eq!(crate::dialogs::confirm(h.state_mut(), &ctx, id), Ok(()), "the form holds the 50 the client set");
    h.run_steps(6);
    assert_eq!(marker_groups(&h), 1);
    assert!(!marker_open(&h));
}

/// Types `text` over Length's selected value, one character per pass, without leaving the field.
fn type_digits(h: &mut H, text: &str) {
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    for digit in text.chars() {
        h.event(egui::Event::Text(digit.to_string()));
        h.run_steps(2);
    }
}

fn confirm_marker(h: &mut H) -> Result<(), String> {
    let id = h.state().framework.dialogs.open_dialogs().into_iter().find(|d| d.key.as_deref() == Some(COMMAND)).unwrap().id;
    let ctx = h.ctx.clone();
    let answer = crate::dialogs::confirm(h.state_mut(), &ctx, id);
    h.run_steps(6);
    answer
}

#[test]
fn a_number_that_passes_through_the_exact_top_while_typed_is_refused_on_confirm() {
    // 4, 0, 0, 0 one pass each: the field passes 400 on the way to 4000.
    let mut h = open();
    type_digits(&mut h, "4000");
    assert!(confirm_marker(&mut h).is_err(), "the field reads 4000");
    assert!(marker_open(&h), "the dialog stays open");
    assert_eq!(marker_groups(&h), 0, "no 400 marker is placed");
}

#[test]
fn a_length_set_from_outside_after_one_past_the_range_was_typed_confirms_after_passes_too() {
    let mut h = open();
    type_digits(&mut h, "500");
    let id = h.state().framework.dialogs.open_dialogs().into_iter().find(|d| d.key.as_deref() == Some(COMMAND)).unwrap().id;
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "length", json!(50)).unwrap();
    h.run_steps(6);
    assert_eq!(confirm_marker(&mut h), Ok(()), "the form holds the 50 the client set");
    assert_eq!(marker_groups(&h), 1);
}

#[test]
fn a_typed_zero_over_a_past_range_entry_is_in_range() {
    let mut h = open();
    type_digits(&mut h, "500");
    h.key_press(egui::Key::Backspace);
    h.key_press(egui::Key::Backspace);
    h.key_press(egui::Key::Backspace);
    h.event(egui::Event::Text("0".into()));
    h.run_steps(4);
    assert_eq!(length(&h), Some(0.0));
    h.key_press(egui::Key::Tab);
    h.run_steps(6);
    assert!(alerts(&h).is_empty(), "0 is in range: {:?}", alerts(&h));
}

#[test]
fn an_arrow_step_stops_at_the_top() {
    let mut h = open();
    type_digits(&mut h, "400");
    for _ in 0..3 {
        h.key_press(egui::Key::ArrowUp);
        h.run_steps(3);
    }
    assert_eq!(length(&h), Some(400.0));
    assert!(alerts(&h).is_empty(), "{:?}", alerts(&h));
}

#[test]
fn text_corrected_and_committed_in_one_pass_shows_no_alert() {
    for key in [egui::Key::Enter, egui::Key::Tab] {
        let mut h = open();
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.event(egui::Event::Text("1e".into()));
        h.run_steps(4);
        let press = egui::Event::Key { key, pressed: true, modifiers: egui::Modifiers::default(), repeat: false, physical_key: None };
        h.input_mut().events.extend([egui::Event::Text("2".into()), press]);
        h.run_steps(6);
        assert!(alerts(&h).is_empty(), "{key:?}: {:?}", alerts(&h));
        if key == egui::Key::Tab {
            assert_eq!(length(&h), Some(100.0));
        } else {
            // Enter commits the 100 and OK places it.
            assert_eq!(marker_groups(&h), 1);
        }
    }
}

#[test]
fn a_length_set_from_outside_while_the_field_is_being_edited_is_not_an_entry() {
    // Type 100, then a control client sets a Length past the top under the edit: nobody typed it, so it is no
    // alert and no closest end; the confirm refuses it as it does without the edit.
    let mut h = open();
    type_digits(&mut h, "100");
    let id = h.state().framework.dialogs.open_dialogs().into_iter().find(|d| d.key.as_deref() == Some(COMMAND)).unwrap().id;
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "length", json!(500)).unwrap();
    h.run_steps(6);
    assert!(alerts(&h).is_empty(), "{:?}", alerts(&h));
    assert_eq!(length(&h), Some(500.0), "the value the client set is kept");
    assert!(confirm_marker(&mut h).is_err(), "500 does not fit");
    assert_eq!(marker_groups(&h), 0);
}

#[test]
fn a_negative_number_still_being_typed_is_refused_on_confirm() {
    let mut h = open();
    type_digits(&mut h, "-5");
    assert!(confirm_marker(&mut h).is_err(), "the field reads -5");
    assert!(marker_open(&h), "the dialog stays open");
    assert_eq!(marker_groups(&h), 0);
    h.key_press(egui::Key::Tab);
    h.run_steps(6);
    assert_eq!(alerts(&h), ["A value between 0 and 400 is required. Closest value inserted."]);
    assert_eq!(length(&h), Some(0.0));
}

#[test]
fn a_number_just_past_the_top_is_not_rounded_into_the_range() {
    let mut h = open();
    type_and(&mut h, "400.00001", egui::Key::Tab);
    assert_eq!(alerts(&h), ["A value between 0 and 400 is required. Closest value inserted."]);
    assert_eq!(length(&h), Some(400.0));
    // Inside the range the number ends at the decimals the field shows.
    let mut h = open();
    type_and(&mut h, "2.123456", egui::Key::Tab);
    assert!(alerts(&h).is_empty(), "{:?}", alerts(&h));
    assert_eq!(length(&h), Some(2.1235));
}

#[test]
fn a_signed_exponent_is_no_number_so_the_field_cannot_hide_it_behind_the_top() {
    // "400e+1" would read as 4000 on commit while the form still held the 400 before it.
    let mut h = open();
    type_digits(&mut h, "400");
    for typed in ["e", "+", "1"] {
        h.event(egui::Event::Text(typed.into()));
        h.run_steps(2);
    }
    assert!(confirm_marker(&mut h).is_err(), "the field reads 400e+1");
    assert_eq!(marker_groups(&h), 0, "no 400 marker is placed");
}

#[test]
fn the_wheel_stops_at_the_top_without_an_alert() {
    let mut h = open();
    type_digits(&mut h, "400");
    let field = h.get_by_role_and_label(egui::accesskit::Role::SpinButton, "Length").rect().center();
    h.hover_at(field);
    h.run_steps(1);
    h.event(egui::Event::MouseWheel {
        source: egui::MouseWheelSource::Unknown,
        unit: egui::MouseWheelUnit::Line,
        delta: egui::vec2(0.0, 1.0),
        modifiers: egui::Modifiers::NONE,
        phase: egui::TouchPhase::Move,
    });
    h.run_steps(10);
    assert_eq!(length(&h), Some(400.0));
    assert!(alerts(&h).is_empty(), "{:?}", alerts(&h));
}

//! Numeric fields in Filter > Lens Correction (#30707).

use std::sync::Arc;

use craft::ui::runtime::env::RootEnv;
use craft::ui::runtime::frame::{FrameInput, set_input};
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::NodeT;
use photocraft_engine::lens_cmds::LENS;

use super::*;

type H = Harness<'static, Box<PhotocraftApp>>;

fn lens(region: &str) -> (H, DialogId) {
    let mut app = new_app();
    app.framework.use_number_region(region);
    set_input(app.ctx(), FrameInput::new(RootEnv::default()).host(Arc::clone(app.framework.host())));
    app.run("file.new", json!({"width": 16, "height": 12, "background": "white"})).unwrap();
    let id = open(&mut app, LENS).unwrap();
    let mut h = harness(app, egui::vec2(1200.0, 1000.0));
    h.run_steps(4);
    (h, id)
}

fn enter(h: &mut H, label: &str, text: &str) {
    h.get_by_role_and_label(Role::SpinButton, label).click();
    h.run_steps(1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(Key::Tab);
    h.run_steps(3);
}

fn check(h: &H, label: &str, expected: f64) {
    let value = h.get_by_role_and_label(Role::SpinButton, label).accesskit_node().numeric_value().unwrap();
    assert!((value - expected).abs() < 0.00001, "{label}: {value} instead of {expected}");
}

#[test]
fn typed_hundredths_reach_the_command_and_other_rows_stay_whole() {
    let (mut h, id) = lens("en-US");
    for (label, key, text, expected) in [
        ("Remove Distortion", "distortion", "12.345", 12.35),
        ("Fix Red/Cyan Fringe", "redCyan", "7.777", 7.78),
        ("Fix Blue/Yellow Fringe", "blueYellow", "-2.128", -2.13),
        ("Angle", "angle", "45.678", 45.68),
        ("Vignette Amount", "vignetteAmount", "3.6", 4.0),
        ("Vignette Midpoint", "vignetteMidpoint", "42.6", 43.0),
        ("Vertical Perspective", "vertical", "12.7", 13.0),
        ("Horizontal Perspective", "horizontal", "3.1", 3.0),
        ("Scale", "scale", "99.5", 100.0),
    ] {
        enter(&mut h, label, text);
        check(&h, label, expected);
        let values = command_params(LENS, &fields_of(h.state(), id));
        assert_eq!(values[key].as_f64(), Some(expected), "{key}");
    }
    let before = history(h.state());
    assert!(ok(h.state_mut(), id));
    assert_eq!(history(h.state()), before + 1);
}

#[test]
fn a_comma_and_the_two_arrow_steps() {
    let (mut h, _) = lens("de-DE");
    for (label, step) in [("Remove Distortion", 0.1), ("Angle", 0.01), ("Fix Red/Cyan Fringe", 1.0)] {
        enter(&mut h, label, "1,23");
        check(&h, label, 1.23);
        enter(&mut h, label, "0");
        h.get_by_role_and_label(Role::SpinButton, label).click();
        h.run_steps(1);
        h.key_press(Key::ArrowUp);
        h.run_steps(2);
        check(&h, label, step);
        h.key_press(Key::ArrowDown);
        h.run_steps(2);
        check(&h, label, 0.0);
        h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowUp);
        h.run_steps(2);
        check(&h, label, 10.0 * step);
    }
}

#[test]
fn a_typed_hundredth_survives_until_an_arrow_moves_to_the_next_tenth() {
    let (mut h, _) = lens("de-DE");
    enter(&mut h, "Remove Distortion", "1,23");
    check(&h, "Remove Distortion", 1.23);
    h.get_by_role_and_label(Role::SpinButton, "Remove Distortion").click();
    h.run_steps(1);
    h.key_press(Key::ArrowUp);
    h.run_steps(2);
    check(&h, "Remove Distortion", 1.3);
}

#[test]
fn one_alert_names_the_filter_and_the_rows_limits() {
    for (label, limits, high) in [
        ("Remove Distortion", "-100 and 100", 100.0),
        ("Angle", "-180 and 180", 180.0),
        ("Vignette Midpoint", "0 and 100", 100.0),
        ("Scale", "50 and 150", 150.0),
    ] {
        let (mut h, _) = lens("en-US");
        enter(&mut h, label, "500");
        h.get_by_role_and_label(Role::AlertDialog, "Lens Correction");
        let dialogs = h.state().framework.dialogs.open_dialogs();
        let messages: Vec<_> = dialogs.iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str()).collect();
        assert_eq!(messages, [format!("A value between {limits} is required. Closest value inserted.")]);
        check(&h, label, high);
    }
}

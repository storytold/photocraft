//! Keyboard input for the Scale Effects field (#14995).

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use super::{SCALE_EFFECTS, dialog, scale};
use crate::PhotocraftApp;

#[test]
fn scale_effects_arrows_step_one_or_ten_with_shift() {
    let mut h = dialog(SCALE_EFFECTS);
    h.get_by_role_and_label(Role::SpinButton, "Scale").click();
    h.run();
    for (key, modifiers, delta) in [
        (Key::ArrowUp, Modifiers::NONE, 1.0),
        (Key::ArrowDown, Modifiers::NONE, -1.0),
        (Key::ArrowUp, Modifiers::SHIFT, 10.0),
        (Key::ArrowDown, Modifiers::SHIFT, -10.0),
    ] {
        let before = scale(&h);
        h.key_press_modifiers(modifiers, key);
        h.run();
        assert_eq!(scale(&h) - before, delta, "{key:?} with {modifiers:?}");
    }
}

/// Selects the Scale field's text and types `text` over it.
fn type_scale(h: &mut Harness<'_, Box<PhotocraftApp>>, text: &str) {
    h.get_by_role_and_label(Role::SpinButton, "Scale").click();
    h.run_steps(1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
}

#[test]
fn scale_effects_enter_past_the_range_alerts_and_keeps_the_dialog_open() {
    let mut h = dialog(SCALE_EFFECTS);
    type_scale(&mut h, "1001");
    h.key_press(Key::Enter);
    h.run_steps(3);
    h.get_by_role_and_label(Role::AlertDialog, "Scale Layer Effects").get_by_label("OK").click();
    h.run_steps(3);
    assert!(h.query_by_role_and_label(Role::Dialog, "Scale Layer Effects").is_some(), "Enter went to the alert only");
    assert_eq!(scale(&h), 1000.0);
    h.get_by_label("OK").click();
    h.run_steps(3);
    assert!(h.query_by_role_and_label(Role::Dialog, "Scale Layer Effects").is_none(), "OK works after the alert");
}

#[test]
fn scale_effects_ignores_a_typed_decimal_point() {
    let mut h = dialog(SCALE_EFFECTS);
    type_scale(&mut h, "33.6");
    h.key_press(Key::Tab);
    h.run_steps(3);
    assert_eq!(scale(&h), 336.0);
}

#[test]
fn scale_effects_rounds_a_pasted_fraction_with_the_range_alert() {
    let mut h = dialog(SCALE_EFFECTS);
    h.get_by_role_and_label(Role::SpinButton, "Scale").click();
    h.run_steps(1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(egui::Event::Paste("33.6".into()));
    h.run_steps(1);
    h.key_press(Key::Tab);
    h.run_steps(3);
    h.get_by_role_and_label(Role::AlertDialog, "Scale Layer Effects").get_by_label("OK").click();
    h.run();
    assert_eq!(scale(&h), 34.0, "a fraction rounds to the closest whole number");
}

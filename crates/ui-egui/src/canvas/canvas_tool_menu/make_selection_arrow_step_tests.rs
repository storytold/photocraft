//! Make Selection's Feather Radius arrow keys step by 0.1, and by 1 with Shift.

use egui::{Modifiers, accesskit::Role};
use egui_kittest::{Harness, kittest::{NodeT, Queryable}};
use serde_json::json;

use super::tests::{app, choose_open, dialog_open, work_path};
use crate::{PhotocraftApp, app::framework::BuildApp, state::Tool};

fn dialog() -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = app();
    work_path(&mut app);
    app.ui.tool = Tool::Pen;
    // The dialog opens at the last feather used.
    app.run("path.toSelection", json!({"feather": 5})).unwrap();
    choose_open(&mut app, "path.toSelection");
    assert!(dialog_open(&app), "Make Selection opened its dialog");
    let mut h = Harness::builder().with_size(egui::vec2(900.0, 700.0)).build_app(|ui, app| crate::dialogs::run(app, ui), app);
    h.run_steps(4);
    h
}

fn shown(h: &Harness<'_, Box<PhotocraftApp>>) -> f64 {
    h.get_by_role(Role::SpinButton).accesskit_node().numeric_value().expect("Feather Radius shows a number")
}

fn assert_shown(h: &Harness<'_, Box<PhotocraftApp>>, want: f64) {
    let got = shown(h);
    assert!((got - want).abs() < 1e-9, "Feather Radius shows {got}, wanted {want}");
}

fn press(h: &mut Harness<'_, Box<PhotocraftApp>>, key: egui::Key, modifiers: Modifiers) {
    h.key_press_modifiers(modifiers, key);
    h.run_steps(2);
}

#[test]
fn feather_arrow_keys_step_by_a_tenth_and_shift_by_one() {
    let mut h = dialog();
    h.get_by_role(Role::SpinButton).click();
    h.run_steps(2);
    assert_shown(&h, 5.0);
    press(&mut h, egui::Key::ArrowUp, Modifiers::NONE);
    assert_shown(&h, 5.1);
    press(&mut h, egui::Key::ArrowUp, Modifiers::SHIFT);
    assert_shown(&h, 6.1);
    press(&mut h, egui::Key::ArrowDown, Modifiers::SHIFT);
    assert_shown(&h, 5.1);
    press(&mut h, egui::Key::ArrowUp, Modifiers::SHIFT);
    assert_shown(&h, 6.1);
    press(&mut h, egui::Key::ArrowDown, Modifiers::NONE);
    assert_shown(&h, 6.0);
    h.get_by_label("OK").click();
    h.run_steps(3);
    let (_, params) = h.state().session.journal.last().unwrap().clone();
    assert_eq!(params.get("feather").and_then(serde_json::Value::as_f64), Some(6.0));
}

#[test]
fn feather_arrow_keys_stop_at_zero_and_250_and_ok_commits_the_shown_value() {
    let mut h = dialog();
    h.get_by_role(Role::SpinButton).click();
    h.run_steps(2);
    for _ in 0..6 {
        press(&mut h, egui::Key::ArrowDown, Modifiers::SHIFT);
    }
    assert_shown(&h, 0.0);
    press(&mut h, egui::Key::ArrowDown, Modifiers::SHIFT);
    assert_shown(&h, 0.0);
    for _ in 0..260 {
        press(&mut h, egui::Key::ArrowUp, Modifiers::SHIFT);
    }
    assert_shown(&h, 250.0);
    press(&mut h, egui::Key::ArrowUp, Modifiers::SHIFT);
    assert_shown(&h, 250.0);
    press(&mut h, egui::Key::ArrowDown, Modifiers::SHIFT);
    assert_shown(&h, 249.0);
    // Return to the sequence end and commit it.
    press(&mut h, egui::Key::ArrowDown, Modifiers::NONE);
    assert_shown(&h, 248.9);
    h.get_by_label("OK").click();
    h.run_steps(3);
    let (_, params) = h.state().session.journal.last().unwrap().clone();
    assert_eq!(params.get("feather").and_then(serde_json::Value::as_f64), Some(248.9));
}

//! #19645: Escape in the New Layer dialog's open Opacity slider, as measured in the reference application: it closes
//! the slider and undoes only its last gesture, one drag or one arrow step (41, drag to 60, drag to 88, Escape gives
//! 60; 60, drag to 69, Right to 70, Escape gives 69; 27, drag to 87, Escape gives 27). The dialog stays open. Escape
//! with the slider closed cancels the dialog.

use craft::ui::dialog::DialogId;
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::COMMAND;
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// A document with the New Layer dialog open over it and its Opacity field set to `start`.
fn dialog(start: f64) -> (H, DialogId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    let ctx = app.ctx().clone();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1280.0, 800.0))
        .with_max_steps(64)
        .with_context(ctx.clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);
    crate::menus::invoke(h.state_mut(), &ctx, COMMAND, json!({})).unwrap();
    let id = super::testing::top(h.state());
    h.run_steps(4);
    super::testing::set(h.state_mut(), id, "opacity", json!(start)).unwrap();
    h.run_steps(2);
    assert_eq!(opacity(&h), start, "the field starts at {start}");
    (h, id)
}

fn opacity(h: &H) -> f64 {
    h.get_by_role_and_label(Role::SpinButton, "Opacity").accesskit_node().numeric_value().expect("the Opacity field has a number")
}

fn slider_open(h: &H) -> bool {
    h.query_all_by_role(Role::Slider).count() > 0
}

fn open_slider(h: &mut H) {
    h.get_by_role_and_label(Role::Button, "Slider").click();
    h.run_steps(4);
    assert!(slider_open(h), "the arrow opens the slider");
}

/// The point `fraction` of the way along the open slider's track, at its middle height.
fn on_track(h: &H, fraction: f32) -> egui::Pos2 {
    let track = h.get_by_role(Role::Slider).rect();
    egui::pos2(track.left() + track.width() * fraction, track.center().y)
}

/// One drag on the open slider's track from `from` to `to` (fractions of its width); the field's value after it.
fn drag(h: &mut H, from: f32, to: f32) -> f64 {
    let (start, end) = (on_track(h, from), on_track(h, to));
    h.hover_at(start);
    h.drag_at(start);
    h.run_steps(2);
    h.hover_at(end);
    h.run_steps(2);
    h.drop_at(end);
    h.run_steps(2);
    assert!(slider_open(h), "the slider stays open after a drag");
    opacity(h)
}

fn press(h: &mut H, key: Key) {
    h.key_press_modifiers(Modifiers::NONE, key);
    h.run_steps(4);
}

/// Escape in the open slider: it closes and the dialog stays open. The field's value after it.
fn escape_slider(h: &mut H, id: DialogId) -> f64 {
    press(h, Key::Escape);
    assert!(!slider_open(h), "Escape closes the slider");
    assert_eq!(h.state().framework.dialogs.stack().top(), Some(id), "the dialog stays open");
    opacity(h)
}

#[test]
fn escape_after_two_drags_puts_back_the_value_after_the_first() {
    let (mut h, id) = dialog(41.0);
    open_slider(&mut h);
    let first = drag(&mut h, 0.3, 0.6);
    let second = drag(&mut h, 0.6, 0.9);
    assert!(first != 41.0 && second != first, "both drags moved the value: 41, {first}, {second}");
    assert_eq!(escape_slider(&mut h, id), first, "Escape undoes only the second drag");
}

#[test]
fn escape_after_one_drag_puts_back_the_value_from_before_it() {
    let (mut h, id) = dialog(27.0);
    open_slider(&mut h);
    let dragged = drag(&mut h, 0.3, 0.9);
    assert_ne!(dragged, 27.0, "the drag moved the value");
    assert_eq!(escape_slider(&mut h, id), 27.0, "Escape undoes the one drag");
}

#[test]
fn escape_after_a_drag_and_an_arrow_step_undoes_only_the_step() {
    let (mut h, id) = dialog(60.0);
    open_slider(&mut h);
    let dragged = drag(&mut h, 0.5, 0.7);
    assert_ne!(dragged, 60.0, "the drag moved the value");
    press(&mut h, Key::ArrowRight);
    assert_eq!(opacity(&h), dragged + 1.0, "Right steps the slider by one");
    assert_eq!(escape_slider(&mut h, id), dragged, "Escape undoes only the arrow step");
}

#[test]
fn escape_with_no_gesture_keeps_the_value() {
    let (mut h, id) = dialog(41.0);
    open_slider(&mut h);
    assert_eq!(escape_slider(&mut h, id), 41.0, "Escape with no step since the slider opened keeps the value");
}

#[test]
fn escape_with_the_slider_closed_cancels_the_dialog() {
    let (mut h, id) = dialog(41.0);
    h.get_by_role_and_label(Role::SpinButton, "Opacity").click();
    h.run_steps(2);
    let layers = h.state().session.active().unwrap().doc.layers.len();
    press(&mut h, Key::Escape);
    assert_ne!(h.state().framework.dialogs.stack().top(), Some(id), "Escape cancels the dialog");
    assert_eq!(h.state().session.active().unwrap().doc.layers.len(), layers, "no layer is made");
}

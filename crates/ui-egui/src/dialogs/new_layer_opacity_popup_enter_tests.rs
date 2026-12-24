//! #19644: Enter in the New Layer dialog's open Opacity slider, as measured in the reference application: it closes the
//! slider and keeps its value, the dialog stays open with the Opacity field focused and its text selected, and the
//! next Enter makes the layer. Enter with the slider closed makes the layer at once.

use craft::ui::dialog::DialogId;
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::COMMAND;
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// A document with the New Layer dialog open over it, its Opacity field set to `start` and focused.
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
    h.get_by_role_and_label(Role::SpinButton, "Opacity").click();
    h.run_steps(2);
    (h, id)
}

fn opacity(h: &H) -> f64 {
    h.get_by_role_and_label(Role::SpinButton, "Opacity").accesskit_node().numeric_value().expect("the Opacity field has a number")
}

fn press(h: &mut H, key: Key) {
    h.key_press_modifiers(Modifiers::NONE, key);
    h.run_steps(4);
}

fn slider_open(h: &H) -> bool {
    h.query_all_by_role(Role::Slider).count() > 0
}

/// The layer count and the history length of the active document.
fn made(h: &H) -> (usize, usize) {
    let state = h.state().session.active().unwrap();
    (state.doc.layers.len(), state.history.past_len())
}

/// The selected text of the Opacity field, empty for a caret; `None` when it reports neither.
fn selected_text(h: &H) -> Option<String> {
    let field = h.get_by_role_and_label(Role::SpinButton, "Opacity");
    field.accesskit_node().text_selection().map(|range| if range.is_degenerate() { String::new() } else { range.text() })
}

#[test]
fn enter_in_the_open_slider_closes_it_and_the_second_enter_makes_the_layer_at_its_value() {
    let (mut h, id) = dialog(41.0);
    h.get_by_role_and_label(Role::Button, "Slider").click();
    h.run_steps(4);
    h.get_by_role(Role::Slider).click();
    h.run_steps(2);
    press(&mut h, Key::ArrowUp);
    let chosen = opacity(&h);
    assert_ne!(chosen, 41.0, "the slider's arrow key changed the value");
    let before = made(&h);

    press(&mut h, Key::Enter);
    assert!(!slider_open(&h), "the first Enter closes the slider");
    assert_eq!(h.state().framework.dialogs.stack().top(), Some(id), "the dialog stays open");
    assert_eq!(made(&h), before, "the first Enter makes no layer");
    assert_eq!(opacity(&h), chosen, "the field keeps the slider's value");
    assert!(h.get_by_role_and_label(Role::SpinButton, "Opacity").is_focused(), "the Opacity field has the focus again");
    assert_eq!(selected_text(&h), Some(format!("{chosen}")), "the field's whole number is selected");

    press(&mut h, Key::Enter);
    assert_ne!(h.state().framework.dialogs.stack().top(), Some(id), "the second Enter closes the dialog");
    let (layers, steps) = made(&h);
    assert_eq!((layers, steps), (before.0 + 1, before.1 + 1), "the second Enter makes one layer in one history step");
    let layer = h.state().session.active().unwrap().doc.layers.last().unwrap().opacity;
    assert!((f64::from(layer) * 100.0 - chosen).abs() < 1e-3, "the layer has the slider's {chosen} %, got {layer}");
}

#[test]
fn enter_with_the_slider_closed_makes_the_layer() {
    let (mut h, id) = dialog(41.0);
    let before = made(&h);
    press(&mut h, Key::Enter);
    assert_ne!(h.state().framework.dialogs.stack().top(), Some(id), "Enter in the field confirms the dialog");
    assert_eq!(made(&h).0, before.0 + 1, "Enter makes the layer");
    let layer = h.state().session.active().unwrap().doc.layers.last().unwrap().opacity;
    assert!((f64::from(layer) * 100.0 - 41.0).abs() < 1e-3, "the layer has the field's 41 %, got {layer}");
}

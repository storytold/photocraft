//! Classic gradient Opacity has the arrow that opens a 1–100 % slider (#18643).

use egui::accesskit::Role;
use egui::{Key, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

fn bar() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.ui.tool = Tool::Gradient;
    app.ui.tool_options.gradient_classic = true;
    app.ui.tool_options.fill_opacity = 100.0;
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder()
        .with_size(vec2(3200.0, 300.0))
        .with_max_steps(64)
        .with_step_dt(1.0 / 60.0)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::panels::options_bar(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

fn opacity(h: &H) -> f64 {
    h.get_by_role_and_label(Role::SpinButton, "Opacity").accesskit_node().numeric_value().expect("Opacity has a number")
}

fn on_track(h: &H, fraction: f32) -> egui::Pos2 {
    let track = h.get_by_role(Role::Slider).rect();
    egui::pos2(track.left() + track.width() * fraction, track.center().y)
}

/// Drags along the open track to `fraction` and releases, leaving the popup open.
fn drag_track_to(h: &mut H, fraction: f32) {
    let start = on_track(h, 0.9);
    let end = on_track(h, fraction);
    h.hover_at(start);
    h.drag_at(start);
    h.run_steps(2);
    h.hover_at(end);
    h.run_steps(2);
    h.drop_at(end);
    h.run_steps(2);
}

#[test]
fn classic_opacity_arrow_opens_a_1_to_100_slider() {
    let mut h = bar();
    assert_eq!(h.query_all_by_role(Role::Slider).count(), 0, "no slider until the arrow is clicked");
    let arrow = h.get_by_role_and_label(Role::Button, "Slider");
    assert_eq!(arrow.accesskit_node().label().as_deref(), Some("Slider"), "chevron accessible name is Slider");
    arrow.click();
    h.run();
    assert_eq!(h.query_all_by_role(Role::Slider).count(), 1);
    let track_name = h.get_by_role(Role::Slider).accesskit_node().label().unwrap_or_default();
    assert!(track_name.starts_with("Opacity"), "open slider accessible name starts with Opacity, got {track_name:?}");

    drag_track_to(&mut h, 0.0);
    assert_eq!(opacity(&h), 1.0, "far left is 1 %, never 0");
    assert_eq!(h.query_all_by_role(Role::Slider).count(), 1, "popup stays open after a track drag");

    drag_track_to(&mut h, 1.0);
    assert_eq!(opacity(&h), 100.0, "far right is 100 %");
}

#[test]
fn escape_restores_opacity_from_before_the_popup() {
    let mut h = bar();
    assert_eq!(opacity(&h), 100.0);
    h.get_by_role_and_label(Role::Button, "Slider").click();
    h.run();
    assert_eq!(h.query_all_by_role(Role::Slider).count(), 1, "arrow opens the slider");

    drag_track_to(&mut h, 0.4);
    let while_open = opacity(&h);
    assert!(while_open < 100.0, "drag updates live: {while_open}");
    assert_eq!(h.query_all_by_role(Role::Slider).count(), 1, "popup stays open after the drag");

    h.key_press(Key::Escape);
    h.run_steps(4);
    assert_eq!(h.query_all_by_role(Role::Slider).count(), 0);
    assert_eq!(h.state().ui.tool_options.fill_opacity, 100.0, "Escape restores fill_opacity from before opening");
    assert_eq!(opacity(&h), 100.0, "Escape restores the field from before opening");
}

#[test]
fn escape_restores_the_value_at_open_not_the_value_before_typing() {
    let mut h = bar();
    let field = h.get_by_role_and_label(Role::SpinButton, "Opacity");
    field.click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.run_steps(2);
    h.get_by_role_and_label(Role::SpinButton, "Opacity").type_text("50");
    h.key_press(Key::Enter);
    h.run_steps(4);
    let typed = opacity(&h);
    assert!(typed < 100.0, "typing changed the opacity: {typed}");

    h.get_by_role_and_label(Role::Button, "Slider").click();
    h.run();
    assert_eq!(h.query_all_by_role(Role::Slider).count(), 1, "arrow opens the slider");
    drag_track_to(&mut h, 0.8);
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert_eq!(h.query_all_by_role(Role::Slider).count(), 0);
    assert_eq!(opacity(&h), typed, "Escape returns to the value when the popup opened");
}

#[test]
fn enter_keeps_the_slider_value() {
    let mut h = bar();
    h.get_by_role_and_label(Role::Button, "Slider").click();
    h.run();
    drag_track_to(&mut h, 0.4);
    let dragged = opacity(&h);
    assert!(dragged < 100.0, "drag moved the value: {dragged}");

    h.key_press(Key::Enter);
    h.run_steps(4);
    assert_eq!(opacity(&h), dragged, "Enter keeps the dragged value");
}

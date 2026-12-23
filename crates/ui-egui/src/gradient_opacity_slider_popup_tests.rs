//! Classic gradient Opacity has the arrow that opens a 1–100 % slider (#18643).

use egui::accesskit::Role;
use egui::{Key, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The arrow's accessible name starts with the field's.
const ARROW: &str = "Opacity slider";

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
    let arrow = h.get_by_role_and_label(Role::Button, ARROW);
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
    h.get_by_role_and_label(Role::Button, ARROW).click();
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

    h.get_by_role_and_label(Role::Button, ARROW).click();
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
    h.get_by_role_and_label(Role::Button, ARROW).click();
    h.run();
    drag_track_to(&mut h, 0.4);
    let dragged = opacity(&h);
    assert!(dragged < 100.0, "drag moved the value: {dragged}");

    h.key_press(Key::Enter);
    h.run_steps(4);
    assert_eq!(opacity(&h), dragged, "Enter keeps the dragged value");
}

/// A click away keeps the slider value; only Escape restores (#18643 review). The press is taken out of egui's input
/// and the popup closes a pass later, with the release frames after that.
#[test]
fn a_click_away_keeps_the_slider_value() {
    let mut h = bar();
    h.get_by_role_and_label(Role::Button, ARROW).click();
    h.run();
    assert_eq!(h.query_all_by_role(Role::Slider).count(), 1, "arrow opens the slider");
    drag_track_to(&mut h, 0.4);
    let dragged = opacity(&h);
    assert!(dragged < 100.0, "drag moved the value: {dragged}");

    let away = egui::pos2(3190.0, 290.0);
    h.hover_at(away);
    h.drag_at(away);
    h.run_steps(5);
    h.drop_at(away);
    h.run_steps(4);
    assert_eq!(h.query_all_by_role(Role::Slider).count(), 0, "the click away closed the popup");
    assert_eq!(opacity(&h), dragged, "the click away keeps the dragged value");
    assert!((f64::from(h.state().ui.tool_options.fill_opacity) - dragged).abs() < 0.01, "and so does the stored opacity");
}

/// Enter closes the popup and keeps the slider value, so the next popup restores to that value on Escape (#18643).
#[test]
fn escape_after_enter_restores_the_value_entered_not_an_older_one() {
    let mut h = bar();
    let at_open = opacity(&h);
    h.get_by_role_and_label(Role::Button, ARROW).click();
    h.run();
    drag_track_to(&mut h, 0.4);
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert_eq!(h.query_all_by_role(Role::Slider).count(), 0, "Enter closes the popup");
    let accepted = opacity(&h);
    assert_ne!(accepted, at_open, "and keeps the dragged value");

    h.get_by_role_and_label(Role::Button, ARROW).click();
    h.run();
    drag_track_to(&mut h, 0.7);
    assert_ne!(opacity(&h), accepted, "the second drag moved the value");
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert_eq!(h.query_all_by_role(Role::Slider).count(), 0);
    assert_eq!(opacity(&h), accepted, "Escape restores the value this popup opened with");
}

/// Escape pressed while a drag on the track is still held closes the popup and restores the value from before it
/// opened, not only the value from before that drag (#18643 review).
#[test]
fn escape_during_a_held_track_drag_restores_the_value_at_open() {
    let mut h = bar();
    let at_open = opacity(&h);
    h.get_by_role_and_label(Role::Button, ARROW).click();
    h.run();
    drag_track_to(&mut h, 0.4);
    assert_ne!(opacity(&h), at_open, "the first drag moved the value");

    let (start, end) = (on_track(&h, 0.4), on_track(&h, 0.2));
    h.hover_at(start);
    h.drag_at(start);
    h.run_steps(2);
    h.hover_at(end);
    h.run_steps(2);
    h.key_press(Key::Escape);
    h.run_steps(4);
    h.drop_at(end);
    h.run_steps(4);
    assert_eq!(h.query_all_by_role(Role::Slider).count(), 0, "Escape closed the popup");
    assert_eq!(opacity(&h), at_open, "Escape restores the value at popup open");
    assert_eq!(f64::from(h.state().ui.tool_options.fill_opacity), at_open, "and so does the stored opacity");
}

/// Pressing the arrow and dragging is one gesture with the slider: its release closes the popup and keeps the value.
#[test]
fn a_drag_from_the_arrow_keeps_the_value_on_release() {
    let mut h = bar();
    let arrow = h.get_by_role_and_label(Role::Button, ARROW).rect().center();
    h.hover_at(arrow);
    h.drag_at(arrow);
    h.run_steps(2);
    for step in 1..=6 {
        h.hover_at(arrow - vec2(10.0 * step as f32, 0.0));
        h.run_steps(1);
    }
    let dragged = opacity(&h);
    assert!(dragged < 100.0, "the drag moved the value: {dragged}");
    h.drop_at(arrow - vec2(60.0, 0.0));
    h.run_steps(5);
    assert_eq!(h.query_all_by_role(Role::Slider).count(), 0, "the release closed the popup");
    assert!((opacity(&h) - dragged).abs() < 0.01, "the release keeps the dragged value: {} vs {dragged}", opacity(&h));
}

/// A close that is not Escape (a command that closes the open popups, as a key command or a modal does) keeps the
/// slider value (#18643 review).
#[test]
fn a_close_by_command_keeps_the_slider_value() {
    let mut h = bar();
    h.get_by_role_and_label(Role::Button, ARROW).click();
    h.run();
    drag_track_to(&mut h, 0.4);
    let dragged = opacity(&h);
    assert!(dragged < 100.0, "drag moved the value: {dragged}");

    craft::ui::runtime::overlay::close_popups(&h.ctx);
    h.run_steps(4);
    assert_eq!(h.query_all_by_role(Role::Slider).count(), 0, "the command closed the popup");
    assert_eq!(opacity(&h), dragged, "a close by command keeps the dragged value");
    assert!((f64::from(h.state().ui.tool_options.fill_opacity) - dragged).abs() < 0.01, "and so does the stored opacity");
}

/// A popup that closes while the Gradient bar is not drawn leaves nothing behind: an opacity set meanwhile stays when
/// the bar is drawn again (#18643 review).
#[test]
fn an_opacity_set_while_the_bar_was_away_is_not_overwritten() {
    let mut h = bar();
    h.get_by_role_and_label(Role::Button, ARROW).click();
    h.run();
    drag_track_to(&mut h, 0.4);

    h.state_mut().ui.tool = Tool::PaintBucket;
    h.run_steps(4);
    craft::ui::runtime::overlay::close_popups(&h.ctx);
    h.run_steps(4);
    h.state_mut().ui.tool_options.fill_opacity = 70.0;
    h.state_mut().ui.tool = Tool::Gradient;
    h.run_steps(4);
    assert_eq!(h.state().ui.tool_options.fill_opacity, 70.0, "the opacity set while away stays");
}

/// The arrow is reachable by keyboard: Tab from the Opacity field lands on it and Enter opens the slider (#18643).
#[test]
fn tab_from_opacity_reaches_the_arrow_and_enter_opens_the_slider() {
    let mut h = bar();
    h.get_by_role_and_label(Role::SpinButton, "Opacity").click();
    h.run();
    h.key_press(Key::Tab);
    h.run();
    assert!(h.get_by_role_and_label(Role::Button, ARROW).accesskit_node().is_focused(), "Tab from Opacity focuses its arrow");
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(h.query_all_by_role(Role::Slider).count(), 1, "Enter on the arrow opens the slider");
}

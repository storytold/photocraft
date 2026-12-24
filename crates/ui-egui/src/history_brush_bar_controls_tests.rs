//! #12848: the History Brush's options bar carries, in order, Opacity, Pressure for Opacity, Flow, Airbrush,
//! Angle and Pressure for Size, with the reference application's tooltips, all off / 0° by default and on the
//! History Brush's own brush. Reset Tool restores Airbrush off and Angle 0° and keeps the two pressure toggles
//! (#17825's measurement, which supersedes this item's reset line for them).

use egui::accesskit::Role;
use egui::{Modifiers, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The options bar with `tool` active, and the dialog host its alerts open on.
fn bar(tool: Tool) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 80})).unwrap();
    app.ui.tool = tool;
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1800.0, 300.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            crate::panels::options_bar(app, ui);
            crate::dialogs::run(app, ui);
        },
        app,
    );
    h.run_steps(4);
    h
}

const PRESSURE_OPACITY: &str = "Always use pressure for opacity";
const AIRBRUSH: &str = "Enable airbrush-style build-up effects";
const PRESSURE_SIZE: &str = "Always use pressure for size";

fn rect(h: &H, label: &str) -> Rect {
    h.get_by_label(label).rect()
}

/// The field named `label` ("Opacity", "Flow", "Angle"), with or without its caption's colon.
fn field<'a>(h: &'a H, label: &str) -> Option<egui_kittest::Node<'a>> {
    h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == label))
}

fn angle_field<'a>(h: &'a H) -> Option<egui_kittest::Node<'a>> {
    field(h, "Angle")
}

fn type_angle(h: &mut H, text: &str) {
    angle_field(h).expect("the Angle field").click();
    h.run_steps(1);
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(2);
}

/// The live brush's Pressure for Opacity, Airbrush, angle and Pressure for Size.
fn controls(app: &PhotocraftApp) -> (bool, bool, f32, bool) {
    let b = &app.session.tools.brush;
    (b.pressure_opacity, b.build_up, b.angle, b.pressure_size)
}

fn switch(h: &mut H, tool: Tool) {
    h.state_mut().ui.tool = tool;
    h.run_steps(3);
}

#[test]
fn the_controls_follow_opacity_and_flow_in_order() {
    let h = bar(Tool::HistoryBrush);
    let opacity = field(&h, "Opacity").expect("the Opacity field").rect();
    let pressure_opacity = rect(&h, PRESSURE_OPACITY);
    let flow = field(&h, "Flow").expect("the Flow field").rect();
    let airbrush = rect(&h, AIRBRUSH);
    let angle = angle_field(&h).expect("the Angle field").rect();
    let pressure_size = rect(&h, PRESSURE_SIZE);
    assert!(opacity.right() <= pressure_opacity.left() && pressure_opacity.right() <= flow.left(), "Opacity, Pressure for Opacity, Flow");
    assert!(
        flow.right() <= airbrush.left() && airbrush.right() <= angle.left() && angle.right() <= pressure_size.left(),
        "Flow, Airbrush, Angle, Pressure for Size"
    );
}

#[test]
fn the_controls_carry_the_reference_tooltips() {
    let h = bar(Tool::HistoryBrush);
    let tip = |label: &str| h.get_by_label(label).accesskit_node().description().map(|d| d.to_string());
    assert_eq!(tip(PRESSURE_OPACITY).as_deref(), Some("Always use Pressure for Opacity. When off, Brush Preset controls pressure"));
    // The Airbrush toggle's tooltip is its own name, so it is not repeated as a description.
    assert_eq!(tip(AIRBRUSH), None, "the Airbrush name already carries its tooltip text");
    assert_eq!(tip(PRESSURE_SIZE).as_deref(), Some("Always use Pressure for Size. When off, Brush Preset controls pressure"));
    let angle = angle_field(&h).expect("the Angle field");
    assert_eq!(angle.accesskit_node().description().as_deref(), Some("Set the brush angle"));
    assert!(angle.accesskit_node().numeric_value() == Some(0.0), "Angle starts at 0°");
}

#[test]
fn reset_tool_turns_airbrush_off_and_angle_to_zero_and_keeps_the_pressure_toggles() {
    let mut h = bar(Tool::HistoryBrush);
    assert_eq!(controls(h.state()), (false, false, 0.0, false));
    h.get_by_label(PRESSURE_OPACITY).click();
    h.run_steps(2);
    h.get_by_label(AIRBRUSH).click();
    h.run_steps(2);
    h.get_by_label(PRESSURE_SIZE).click();
    h.run_steps(2);
    type_angle(&mut h, "45");
    assert_eq!(controls(h.state()), (true, true, 45.0, true));
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "tool.reset", json!({})).unwrap();
    h.run_steps(3);
    // #17825 measured that Reset Tool leaves the pressure toggles as they were.
    assert_eq!(controls(h.state()), (true, false, 0.0, true));
}

#[test]
fn they_edit_the_history_brush_only() {
    let mut h = bar(Tool::Brush);
    // Each tool keeps its own brush from its first use on.
    switch(&mut h, Tool::HistoryBrush);
    switch(&mut h, Tool::CloneStamp);
    switch(&mut h, Tool::HistoryBrush);
    h.get_by_label(PRESSURE_OPACITY).click();
    h.run_steps(2);
    h.get_by_label(AIRBRUSH).click();
    h.run_steps(2);
    h.get_by_label(PRESSURE_SIZE).click();
    h.run_steps(2);
    type_angle(&mut h, "-30");
    assert_eq!(controls(h.state()), (true, true, -30.0, true));
    for other in [Tool::CloneStamp, Tool::Brush] {
        switch(&mut h, other);
        assert_eq!(controls(h.state()), (false, false, 0.0, false), "{other:?} keeps its own brush");
    }
    switch(&mut h, Tool::HistoryBrush);
    assert_eq!(controls(h.state()), (true, true, -30.0, true), "the History Brush keeps its settings");
}

#[test]
fn a_first_use_starts_off_and_at_0_whatever_the_outgoing_brush_has() {
    let mut h = bar(Tool::Brush);
    {
        let b = &mut h.state_mut().session.tools.brush;
        (b.pressure_opacity, b.build_up, b.angle, b.pressure_size) = (true, true, 45.0, true);
    }
    switch(&mut h, Tool::HistoryBrush);
    assert_eq!(controls(h.state()), (false, false, 0.0, false), "the first History Brush starts at its defaults");
    switch(&mut h, Tool::Brush);
    assert_eq!(controls(h.state()), (true, true, 45.0, true), "the Brush keeps its own settings");
}

//! #27194: a drag on an options bar field's label leaves the field focused with its whole text selected, so the wheel,
//! the arrow keys and typing go on from the dragged value. Wheel notches with the button still held add to the drag,
//! and Escape after the drag keeps the dragged value.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

type Bar = Harness<'static, Box<PhotocraftApp>>;

/// The Brush options bar of a new document, Opacity at `percent`.
fn brush_bar(percent: f32) -> Bar {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.ui.tool = Tool::Brush;
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.session.tools.brush.opacity = percent / 100.0;
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(2400.0, 300.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            crate::panels::options_bar(app, ui);
        },
        app,
    );
    h.run_steps(4);
    h
}

fn field(h: &Bar) -> egui_kittest::Node<'_> {
    h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Opacity")).expect("the Opacity field")
}

fn opacity(h: &Bar) -> f32 {
    (h.state().session.tools.brush.opacity * 100.0).round()
}

fn label(h: &Bar) -> Pos2 {
    h.query_all(egui_kittest::kittest::by().include_labels())
        .find(|n| n.accesskit_node().role() == Role::Label && n.accesskit_node().label().is_some_and(|l| l.starts_with("Opacity")))
        .map(|n| n.rect().center())
        .expect("the Opacity label")
}

fn button(h: &mut Bar, pos: Pos2, pressed: bool) {
    h.event(Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    h.run_steps(2);
}

/// Presses on the Opacity label and drags it `by` points in steps of one; returns where the pointer is, still down.
fn drag_label(h: &mut Bar, by: i32) -> Pos2 {
    let from = label(h);
    h.hover_at(from);
    h.run_steps(1);
    button(h, from, true);
    for i in 1..=by.abs() {
        h.hover_at(from + vec2((i * by.signum()) as f32, 0.0));
        h.run_steps(1);
    }
    from + vec2(by as f32, 0.0)
}

/// One wheel notch where the pointer is: up when positive.
fn notch(h: &mut Bar, lines: f32) {
    h.event(Event::MouseWheel {
        source: egui::MouseWheelSource::Unknown,
        unit: egui::MouseWheelUnit::Line,
        delta: vec2(0.0, lines),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
    });
    h.run_steps(2);
}

fn press(h: &mut Bar, key: Key) {
    h.key_press(key);
    h.run_steps(3);
}

/// The Brush bar after a finished drag of the Opacity label.
fn dragged(from: f32, by: i32) -> Bar {
    let mut h = brush_bar(from);
    let at = drag_label(&mut h, by);
    button(&mut h, at, false);
    h
}

#[test]
fn a_label_drag_leaves_the_field_focused_with_its_text_selected() {
    let mut h = dragged(20.0, 5);
    assert_eq!(opacity(&h), 25.0);
    assert!(field(&h).is_focused(), "the drag focuses the field");
    h.event(Event::Text("7".into()));
    h.run_steps(2);
    assert_eq!(opacity(&h), 7.0, "typing replaces the whole text");
}

#[test]
fn the_wheel_and_the_arrows_step_the_field_right_after_the_drag() {
    let mut h = dragged(20.0, 5);
    let over = field(&h).rect().center();
    h.hover_at(over);
    h.run_steps(1);
    notch(&mut h, 1.0);
    assert_eq!(opacity(&h), 26.0, "a notch up, without a click");
    press(&mut h, Key::ArrowUp);
    assert_eq!(opacity(&h), 27.0);
    press(&mut h, Key::ArrowDown);
    assert_eq!(opacity(&h), 26.0);
}

#[test]
fn wheel_notches_during_the_drag_add_to_it() {
    let mut h = brush_bar(20.0);
    let at = drag_label(&mut h, 5);
    notch(&mut h, 1.0);
    notch(&mut h, 1.0);
    button(&mut h, at, false);
    assert_eq!(opacity(&h), 27.0, "20, +5 points, two notches up, release");
}

#[test]
fn escape_after_the_drag_keeps_the_value_and_leaves_the_field() {
    let mut h = dragged(26.0, 5);
    press(&mut h, Key::Escape);
    assert_eq!(opacity(&h), 31.0);
    assert!(!field(&h).is_focused());
}

#[test]
fn a_tool_letter_or_an_operator_after_a_feather_drag_works_from_the_dragged_value() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    let mut h = crate::input::shortcut_dispatch::tests::app_harness(app);
    let dragged = |h: &mut Bar, from: f32, by: i32| {
        h.state_mut().ui.tool = Tool::RectMarquee;
        h.state_mut().ui.tool_options.set_feather(Tool::RectMarquee, from);
        // Later than a double click after the drag before.
        h.run_steps(20);
        let at = h
            .query_all(egui_kittest::kittest::by().include_labels())
            .find(|n| n.accesskit_node().role() == Role::Label && n.accesskit_node().label().is_some_and(|l| l.starts_with("Feather")))
            .map(|n| n.rect().center())
            .expect("the Feather label");
        h.hover_at(at);
        h.run_steps(1);
        button(h, at, true);
        for i in 1..=by.abs() {
            h.hover_at(at + vec2((i * by.signum()) as f32, 0.0));
            h.run_steps(1);
        }
        button(h, at + vec2(by as f32, 0.0), false);
        let feather = h.state().ui.tool_options.feather(Tool::RectMarquee);
        assert!((feather - from).abs() > 1.0, "the drag moved Feather well past its first step");
        feather
    };
    for (key, letter, tool, from, by) in [(Key::A, "a", Tool::PathSelection, 2.0, 30), (Key::V, "v", Tool::Move, 0.0, 50)] {
        let feather = dragged(&mut h, from, by);
        h.key_press(key);
        h.event(Event::Text(letter.into()));
        h.run_steps(6);
        assert_eq!(h.state().ui.tool, tool, "the letter is its tool's key");
        assert_eq!(h.state().ui.tool_options.feather(Tool::RectMarquee), feather, "and keeps the dragged value");
    }

    // `*2` is read by the field's codec, `*1,000` (a grouped thousand) by Feather's own reading of the other mark.
    for (typed, factor, from, by) in [("*2", 2.0, 2.0, 30), ("*1,000", 1000.0, 3.2, -30)] {
        let feather = dragged(&mut h, from, by);
        h.event(Event::Text(typed.into()));
        h.run_steps(2);
        press(&mut h, Key::Enter);
        let got = h.state().ui.tool_options.feather(Tool::RectMarquee);
        assert!((got - feather * factor).abs() < 0.06, "{typed} starts from the dragged value: {feather} gave {got}");
    }
}

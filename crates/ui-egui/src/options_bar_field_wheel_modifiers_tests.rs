//! #19749: in a focused options bar number field, Alt and Ctrl with the wheel step a whole-step field (Opacity) like a
//! plain notch and leave a tenths field (Feather) alone; Shift, with or without Ctrl, steps ten. Part of a wheel notch
//! steps nothing, and the parts of several events do not add up.

use egui::accesskit::Role;
use egui::{Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// Ctrl as the wheel event carries it off macOS: the command key too.
const CTRL: Modifiers = Modifiers { alt: false, ctrl: true, shift: false, mac_cmd: false, command: true };

/// The whole app with a new document, `tool` active and its options set by `prepare`.
fn app_with(tool: Tool, prepare: impl FnOnce(&mut PhotocraftApp) + 'static) -> H {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
        app.ui.tool = tool;
        prepare(&mut app);
        app
    });
    h.run_steps(8);
    h
}

/// The options bar field named `label`, with or without its caption's colon.
fn field<'a>(h: &'a H, label: &str) -> egui_kittest::Node<'a> {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == label))
        .unwrap_or_else(|| panic!("the {label} field"))
}

fn value(h: &H, label: &str) -> f64 {
    field(h, label).accesskit_node().numeric_value().unwrap_or_else(|| panic!("the {label} field's value"))
}

/// Clicks into the field so it takes the wheel.
fn focus(h: &mut H, label: &str) {
    field(h, label).click();
    h.run_steps(4);
    assert!(field(h, label).is_focused(), "the click focused {label}");
}

/// One wheel event of `lines` lines (up when positive) with `modifiers`, over the field, in passes of its own.
fn wheel(h: &mut H, label: &str, lines: f32, modifiers: Modifiers) {
    let at = field(h, label).rect().center();
    h.hover_at(at);
    h.run_steps(1);
    h.event_modifiers(
        egui::Event::MouseWheel {
            source: egui::MouseWheelSource::Wheel,
            unit: egui::MouseWheelUnit::Line,
            delta: vec2(0.0, lines),
            phase: egui::TouchPhase::Move,
            modifiers,
        },
        modifiers,
    );
    h.run_steps(4);
}

fn opacity_50(app: &mut PhotocraftApp) {
    app.session.tools.brush.opacity = 0.5;
}

#[test]
fn alt_and_ctrl_step_opacity_like_a_plain_notch_and_ctrl_shift_steps_ten() {
    let mut h = app_with(Tool::Brush, opacity_50);
    focus(&mut h, "Opacity");
    let start = value(&h, "Opacity");
    assert_eq!(start, 50.0, "the brush starts at 50 %");
    wheel(&mut h, "Opacity", 1.0, Modifiers::ALT);
    let alt = value(&h, "Opacity");
    assert_eq!(alt, start + 1.0, "Alt + 1 notch steps one whole percent, as a plain notch: {start} -> {alt}");
    wheel(&mut h, "Opacity", 1.0, CTRL);
    let ctrl = value(&h, "Opacity");
    assert_eq!(ctrl, alt + 1.0, "Ctrl + 1 notch steps one percent: {alt} -> {ctrl}");
    wheel(&mut h, "Opacity", 1.0, CTRL | Modifiers::SHIFT);
    let ctrl_shift = value(&h, "Opacity");
    assert_eq!(ctrl_shift, ctrl + 10.0, "Ctrl+Shift + 1 notch steps ten percent: {ctrl} -> {ctrl_shift}");
    for (what, at) in [("Alt", alt), ("Ctrl", ctrl), ("Ctrl+Shift", ctrl_shift)] {
        assert_eq!(at.fract(), 0.0, "{what}: the wheel never gives Opacity a fraction ({at})");
    }
}

#[test]
fn alt_and_ctrl_leave_feather_and_plain_and_shift_step_a_tenth_and_one() {
    let mut h = app_with(Tool::RectMarquee, |app| app.ui.tool_options.set_feather(Tool::RectMarquee, 0.5));
    focus(&mut h, "Feather");
    let start = value(&h, "Feather");
    assert!((start - 0.5).abs() < 1e-6, "Feather starts at 0.5 px: {start}");
    for lines in [1.0, 10.0] {
        wheel(&mut h, "Feather", lines, Modifiers::ALT);
        assert_eq!(value(&h, "Feather"), start, "Alt + {lines} notches leave Feather");
        wheel(&mut h, "Feather", lines, CTRL);
        assert_eq!(value(&h, "Feather"), start, "Ctrl + {lines} notches leave Feather");
    }
    wheel(&mut h, "Feather", 1.0, Modifiers::NONE);
    let plain = value(&h, "Feather");
    assert!((plain - (start + 0.1)).abs() < 1e-6, "a plain notch steps a tenth: {start} -> {plain}");
    wheel(&mut h, "Feather", 1.0, Modifiers::SHIFT);
    let shift = value(&h, "Feather");
    assert!((shift - (plain + 1.0)).abs() < 1e-6, "Shift steps one: {plain} -> {shift}");
}

#[test]
fn part_notches_do_not_add_up_and_a_two_notch_event_steps_two() {
    let mut h = app_with(Tool::Brush, opacity_50);
    focus(&mut h, "Opacity");
    let start = value(&h, "Opacity");
    for _ in 0..3 {
        wheel(&mut h, "Opacity", 1.0 / 3.0, Modifiers::NONE);
    }
    assert_eq!(value(&h, "Opacity"), start, "three thirds of a notch, each in its own event, leave Opacity");
    wheel(&mut h, "Opacity", 2.0, Modifiers::NONE);
    assert_eq!(value(&h, "Opacity"), start + 2.0, "one event of two notches steps two");
}

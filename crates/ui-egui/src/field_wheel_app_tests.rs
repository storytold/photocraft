//! #5473 in the app: while a value field is focused, the plain wheel over the canvas neither pans
//! nor zooms it (since #19747 it does not step an options bar field there either).

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::document_display::active_view;
use crate::state::Tool;

fn harness(step_dt: f32) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).with_step_dt(step_dt).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
        app.ui.tool = Tool::Brush;
        app
    });
    h.run_steps(8);
    h
}

/// The value field showing `value`, unit included: the options bar's Smoothing is the brush's only one at 10 %.
fn field<'a>(h: &'a Harness<'_, Box<PhotocraftApp>>, value: &str) -> egui_kittest::Node<'a> {
    h.query_all_by_role(Role::SpinButton).find(|n| n.value().as_deref() == Some(value)).unwrap()
}

fn wheel(h: &mut Harness<'_, Box<PhotocraftApp>>, at: egui::Pos2, lines: f32, modifiers: egui::Modifiers) {
    h.hover_at(at);
    h.run_steps(1);
    h.event(egui::Event::MouseWheel {
        source: egui::MouseWheelSource::Unknown,
        unit: egui::MouseWheelUnit::Line,
        delta: vec2(0.0, lines),
        phase: egui::TouchPhase::Move,
        modifiers,
    });
    h.run_steps(6);
}

/// (zoom, centre) of the document's view.
fn view(h: &Harness<'_, Box<PhotocraftApp>>) -> (f32, [f32; 2]) {
    let v = &h.state().ui.views[0];
    (v.zoom, v.center)
}

/// Since #19747 an options bar field takes the wheel only once clicked into (the unfocused case is in
/// `options_bar_field_wheel_focus_tests`).
#[test]
fn the_wheel_over_a_clicked_field_steps_it() {
    let mut h = harness(0.25);
    let before = view(&h);
    field(&h, "10 %").click();
    h.run();
    let at = field(&h, "10 %").rect().center();
    wheel(&mut h, at, 1.0, egui::Modifiers::NONE);
    assert!(h.query_all_by_role(Role::SpinButton).any(|n| n.value().as_deref() == Some("11 %")), "Smoothing stepped from 10 to 11");
    wheel(&mut h, at, 1.0, egui::Modifiers::SHIFT);
    assert!(h.query_all_by_role(Role::SpinButton).any(|n| n.value().as_deref() == Some("21 %")), "Shift: ten a notch");
    assert!(field(&h, "21 %").is_focused(), "the field keeps the focus");
    assert_eq!(view(&h), before, "the canvas didn't move");
}

/// Find the same control by name, even if a regression changes its value.
fn smoothing<'a>(h: &'a Harness<'_, Box<PhotocraftApp>>) -> egui_kittest::Node<'a> {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|label| label.trim_end_matches(':') == "Smoothing"))
        .expect("Brush Smoothing field")
}

type View = (f32, [f32; 2]);

/// Observe the host camera after the event frame and again after idle frames.
fn canvas_wheel(focused: bool, delta: egui::Vec2, modifiers: egui::Modifiers) -> (View, View) {
    let mut h = harness(1.0 / 60.0);
    if focused {
        smoothing(&h).click();
        h.run();
    }
    let canvas = active_view(h.state()).expect("the document canvas is shown").rect.center();
    h.hover_at(canvas);
    h.run_steps(1);

    let initial_value = smoothing(&h).value();
    assert!(initial_value.is_some(), "Smoothing exposes its value");
    let check_field = |h: &Harness<'_, Box<PhotocraftApp>>| {
        let node = smoothing(h);
        assert_eq!(node.is_focused(), focused, "{delta:?} {modifiers:?}: keyboard focus under the canvas pointer");
        assert_eq!(node.value(), initial_value, "{delta:?} {modifiers:?}: the canvas wheel did not step Smoothing");
    };
    check_field(&h);

    let before = view(&h);
    let relative = |h: &Harness<'_, Box<PhotocraftApp>>| {
        let after = view(h);
        (after.0 / before.0, [after.1[0] - before.1[0], after.1[1] - before.1[1]])
    };
    h.event(egui::Event::MouseWheel {
        source: egui::MouseWheelSource::Unknown,
        unit: egui::MouseWheelUnit::Line,
        delta,
        phase: egui::TouchPhase::Move,
        modifiers,
    });
    h.run_steps(1);
    check_field(&h);
    let first = relative(&h);
    // Verify the host retains the camera after frames with no further wheel input.
    for _ in 0..4 {
        h.run_steps(1);
        check_field(&h);
    }
    (first, relative(&h))
}

fn close(a: View, b: View) -> bool {
    (a.0 - b.0).abs() < 1e-3 && (0..2).all(|k| (a.1[k] - b.1[k]).abs() < 0.5)
}

/// A focused options-bar field leaves modified wheel and sideways pan to the canvas.
/// Craft's canvas handles these line gestures immediately; the app must also persist the new view.
#[test]
fn the_view_keeps_its_whole_wheel_while_a_field_is_focused() {
    for (delta, m) in [(vec2(0.0, -1.0), egui::Modifiers::COMMAND), (vec2(0.0, -1.0), egui::Modifiers::CTRL), (vec2(-1.0, 0.0), egui::Modifiers::NONE)] {
        let (free_first, free_idle) = canvas_wheel(false, delta, m);
        assert!(!close(free_first, (1.0, [0.0, 0.0])), "{delta:?} {m:?}: the wheel moves the view on its event frame");
        if m == egui::Modifiers::NONE {
            assert!(free_first.1[0].abs() > 0.5, "sideways wheel pans horizontally: {free_first:?}");
        }
        let (focused_first, focused_idle) = canvas_wheel(true, delta, m);
        assert!(close(focused_first, free_first), "{delta:?} {m:?}: event frame {focused_first:?} with a field focused, {free_first:?} without");
        assert!(close(focused_idle, free_idle), "{delta:?} {m:?}: idle frames {focused_idle:?} with a field focused, {free_idle:?} without");
        assert!(!close(focused_idle, (1.0, [0.0, 0.0])), "{delta:?} {m:?}: the focused canvas keeps the wheel movement");
    }
}

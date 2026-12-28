//! When a haptic mouse pulses, counted where the pulse would go to the device.

use std::cell::Cell;

use egui::{Event, Modifiers, PointerButton, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_engine::Session;
use serde_json::json;

use super::*;
use crate::state::Tool;

thread_local! {
    pub(super) static PULSES: Cell<usize> = const { Cell::new(0) };
}

/// The pulses since the last call.
fn pulses() -> usize {
    PULSES.with(|pulses| pulses.replace(0))
}

type H = Harness<'static, Box<PhotocraftApp>>;

/// The whole window over a 400 x 300 document with a filled layer, `tool` in hand.
fn harness(tool: Tool) -> H {
    let mut h = Harness::builder().with_step_dt(1.0 / 60.0).with_size(egui::vec2(1200.0, 1100.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), Session::new(), Default::default());
        app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("select.rect", json!({"x": 150, "y": 120, "width": 100, "height": 60})).unwrap();
        app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        app.ui.tool = tool;
        app
    });
    h.run_steps(6);
    h
}

fn button(h: &mut H, pos: Pos2, button: PointerButton, pressed: bool, modifiers: Modifiers) {
    h.event(Event::PointerButton { pos, button, pressed, modifiers });
    h.run_steps(1);
}

/// Drags a quarter turn or so around the document's centre with `mods` held, and counts the pulses.
fn turn(h: &mut H, mods: Modifiers) -> usize {
    let view = crate::canvas::testing::view(h.state()).expect("the canvas shows the document");
    let centre = view.to_screen(Point::new(200.0, 150.0));
    // Clear of the box, whose half width is 50, and inside the document.
    let radius = 90.0 * view.zoom as f32;
    let around = |degrees: f32| centre + egui::Vec2::angled(degrees.to_radians()) * radius;
    h.event(Event::ModifiersChanged(mods));
    h.event(Event::PointerMoved(around(0.0)));
    h.run_steps(1);
    button(h, around(0.0), PointerButton::Primary, true, mods);
    pulses();
    for degrees in (5..=80).step_by(5) {
        h.event(Event::PointerMoved(around(degrees as f32)));
        h.run_steps(1);
    }
    // At rest on a step nothing new snaps.
    h.run_steps(3);
    let count = pulses();
    button(h, around(80.0), PointerButton::Primary, false, mods);
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(2);
    count
}

#[test]
fn turning_the_view_pulses_at_each_snapped_angle_only() {
    let mut h = harness(Tool::RotateView);
    assert_eq!(turn(&mut h, Modifiers::NONE), 0, "a free turn is silent");
    let before = crate::canvas::testing::view(h.state()).unwrap().rotation;
    let count = turn(&mut h, Modifiers::SHIFT);
    let turned = crate::canvas::testing::view(h.state()).unwrap().rotation - before;
    assert!(turned.abs() > 1.0, "the drag turned the view");
    assert!(count > 1 && count < 16, "one pulse a step, not one a pass: {count}");
}

#[test]
fn turning_a_transform_box_pulses_at_each_snapped_angle_only() {
    let mut h = harness(Tool::Move);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(4);
    let angle = |h: &H| box_angle(h.state().ui.transform.as_ref().expect("the box is open").session.quad());
    let start = angle(&h);
    assert_eq!(turn(&mut h, Modifiers::NONE), 0, "a free turn is silent");
    let free = angle(&h);
    assert!((free - start).abs() > 1.0, "the drag turned the box");
    let count = turn(&mut h, Modifiers::SHIFT);
    assert!((angle(&h) - free).abs() > 1.0, "the Shift drag turned the box");
    assert!(count > 1 && count < 16, "one pulse a step, not one a pass: {count}");
}

#[test]
fn a_tool_flyout_pulses_as_it_opens() {
    let mut h = harness(Tool::PaintBucket);
    // The clicks below open the flyout, not the pointer (#28430).
    h.state_mut().run("prefs.set", json!({"path": "tools.showToolGroupsOnHoverInToolbar", "value": false})).unwrap();
    let at = h.query_all_by_label("Paint Bucket Tool").rfind(|node| node.rect().width() >= 16.0).expect("the tool's button").rect().center();
    h.event(Event::PointerMoved(at));
    h.run_steps(1);
    pulses();
    for _ in 0..2 {
        button(&mut h, at, PointerButton::Secondary, true, Modifiers::NONE);
        button(&mut h, at, PointerButton::Secondary, false, Modifiers::NONE);
        h.run_steps(8);
        assert_eq!(pulses(), 1, "once, however long it stays open");
        h.key_press(egui::Key::Escape);
        h.run_steps(8);
        assert_eq!(pulses(), 0, "closing is silent");
    }
}

#[test]
fn a_dragged_layer_pulses_at_each_new_position() {
    use crate::layers_panel_nodes::{harness, name_point, painted_layer, row};
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    let mut h = harness(s);
    for name in ["Low", "Middle", "Top"] {
        painted_layer(h.state_mut(), name);
    }
    h.run_steps(4);
    let from = name_point(&h, "Top");
    let below = |h: &H, name: &str| Pos2::new(from.x, row(h, name).bottom() - 2.0);
    h.event(Event::PointerMoved(from));
    h.step();
    button(&mut h, from, PointerButton::Primary, true, Modifiers::NONE);
    pulses();
    for name in ["Middle", "Low"] {
        let at = below(&h, name);
        h.event(Event::PointerMoved(at));
        h.run_steps(4);
        assert_eq!(pulses(), 1, "below {name}: one pulse while the drag rests there");
    }
    button(&mut h, from, PointerButton::Primary, false, Modifiers::NONE);
}

#[test]
fn a_progress_bar_pulses_as_it_appears_and_as_it_goes() {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    pulses();
    for (showing, expected) in [(false, 0), (true, 1), (true, 0), (false, 1), (false, 0)] {
        on_progress(&mut app, showing);
        assert_eq!(pulses(), expected);
    }
}

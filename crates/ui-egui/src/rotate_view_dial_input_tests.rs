//! #19013: a click on the Rotate View options-bar dial sets the view angle to the pointer's direction from the dial's
//! centre, clockwise from up, in whole degrees; a drag follows the pointer also outside the dial; Shift does not snap
//! there, and no history state is added. Driven through native pointer events in the whole app.

use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, Pos2, Vec2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::canvas::testing;
use crate::{PhotocraftApp, Tool};

type H = Harness<'static, Box<PhotocraftApp>>;

fn harness() -> H {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
        app.ui.tool = Tool::RotateView;
        app
    });
    h.run_steps(8);
    h
}

/// The centre of the options bar's angle dial, which the bar shows whole: a round face, as tall as it is wide.
fn dial(h: &H) -> Pos2 {
    let rect = h
        .query_all_by_role(Role::Slider)
        .find(|n| n.accesskit_node().label().as_deref() == Some("Rotation Angle"))
        .expect("the Rotate View options bar shows its angle dial")
        .rect();
    assert!((rect.width() - rect.height()).abs() < 0.5, "the options bar does not clip the dial: {rect:?}");
    rect.center()
}

fn rotation(h: &H) -> f64 {
    testing::view(h.state()).expect("the canvas shows a view").rotation
}

fn history(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

fn button(h: &mut H, pos: Pos2, pressed: bool, modifiers: Modifiers) {
    h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers });
    h.run_steps(1);
}

fn move_to(h: &mut H, pos: Pos2) {
    h.event(Event::PointerMoved(pos));
    h.run_steps(1);
}

fn click(h: &mut H, offset: Vec2, modifiers: Modifiers) {
    let at = dial(h) + offset;
    h.event(Event::ModifiersChanged(modifiers));
    move_to(h, at);
    button(h, at, true, modifiers);
    button(h, at, false, modifiers);
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(3);
}

/// The app with its view turned to `angle` degrees.
fn turned(angle: f32) -> H {
    let mut h = harness();
    h.state_mut().ui.views[0].rotation = angle;
    h.run_steps(3);
    assert_eq!(rotation(&h), f64::from(angle));
    h
}

#[test]
fn a_click_sets_the_angle_to_the_pointers_direction_without_a_history_state() {
    // Each case starts at 30 degrees: the click is absolute, not added to it.
    for (offset, angle) in [
        (Vec2::new(-12.0, 0.0), -90.0),
        (Vec2::new(12.0, 0.0), 90.0),
        (Vec2::new(0.0, -12.0), 0.0),
        (Vec2::new(0.0, 12.0), 180.0),
        // atan(10 / 3) = 73.30 degrees, clockwise from up: whole degrees.
        (Vec2::new(10.0, -3.0), 73.0),
    ] {
        let mut h = turned(30.0);
        let states = history(&h);
        click(&mut h, offset, Modifiers::NONE);
        assert_eq!(rotation(&h), angle, "a click at {offset:?} from the dial's centre");
        assert_eq!(history(&h), states, "turning the view adds no history state");
    }
}

#[test]
fn shift_does_not_snap_a_click_on_the_dial() {
    let mut h = turned(0.0);
    // atan(8.66 / 5) = 60 degrees, which a 45-degree snap would make 45.
    click(&mut h, Vec2::new(8.66, -5.0), Modifiers::SHIFT);
    assert_eq!(rotation(&h), 60.0);
}

#[test]
fn a_drag_follows_the_pointer_outside_the_dial() {
    let mut h = turned(0.0);
    let states = history(&h);
    let center = dial(&h);
    let from = center + Vec2::new(-10.0, 0.0);
    move_to(&mut h, from);
    button(&mut h, from, true, Modifiers::NONE);
    // Straight right of the centre and far past the dial's edge: +90.
    for step in 1..=4 {
        move_to(&mut h, center + Vec2::new(-10.0 + 30.0 * step as f32, 0.0));
    }
    h.run_steps(2);
    assert_eq!(rotation(&h), 90.0, "the held drag follows the pointer outside the dial");
    // 52 right and 30 down: 90 + atan(30 / 52) = 119.98 degrees.
    let end = center + Vec2::new(52.0, 30.0);
    move_to(&mut h, end);
    button(&mut h, end, false, Modifiers::NONE);
    h.run_steps(3);
    assert_eq!(rotation(&h), 120.0);
    assert_eq!(history(&h), states, "the drag adds no history state");
}

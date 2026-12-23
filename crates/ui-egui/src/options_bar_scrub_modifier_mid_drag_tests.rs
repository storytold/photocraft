//! #19750: Shift (ten times) or Alt (a tenth) pressed or released in the middle of a drag on an options bar field's
//! label scales only the travel made while it is down; the travel before keeps the value it gave, so the value never
//! jumps when a key changes, and a fraction Alt leaves at the release is dropped, not rounded up. Ctrl does nothing.

use egui::accesskit::Role;
use egui::{Modifiers, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

type Bar = Harness<'static, Box<PhotocraftApp>>;

/// The Brush options bar of a new document, Opacity at 20 %.
fn brush_bar() -> Bar {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.ui.tool = Tool::Brush;
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.session.tools.brush.opacity = 0.2;
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(2400.0, 300.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            crate::panels::options_bar(app, ui);
        },
        app,
    );
    h.run_steps(4);
    assert_eq!(opacity(&h), 20.0, "the bar starts at 20 %");
    h
}

fn opacity(h: &Bar) -> f64 {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Opacity"))
        .and_then(|n| n.accesskit_node().numeric_value())
        .expect("the Opacity field's value")
}

/// The centre of the Opacity field's caption, the part that scrubs.
fn opacity_label(h: &Bar) -> Pos2 {
    h.query_all(egui_kittest::kittest::by().include_labels())
        .find(|n| n.accesskit_node().role() == Role::Label && n.accesskit_node().label().is_some_and(|l| l.starts_with("Opacity")))
        .map(|n| n.rect().center())
        .expect("the Opacity label")
}

/// One step of a scripted drag.
#[derive(Clone, Copy)]
enum Step {
    /// The pointer moves by this many points to the right (left when negative) from where it is.
    Move(f32),
    /// The held keys become these, the pointer still.
    Keys(Modifiers),
}
use Step::{Keys, Move};

/// Presses on the Opacity label with `held` down, plays `steps` and releases; the Opacity the bar shows after.
fn scrub(held: Modifiers, steps: &[Step]) -> f64 {
    let mut h = brush_bar();
    let mut at = opacity_label(&h);
    let mut keys = held;
    h.event(egui::Event::ModifiersChanged(keys));
    h.hover_at(at);
    h.run_steps(1);
    let button = |pos, pressed, modifiers| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers };
    h.event(button(at, true, keys));
    h.run_steps(1);
    for step in steps {
        match *step {
            Move(by) => {
                // In whole points, so each pass sees the pointer at a point of its own.
                let n = by.abs().ceil().max(1.0) as usize;
                for i in 1..=n {
                    h.hover_at(Pos2::new(at.x + by * i as f32 / n as f32, at.y));
                    h.run_steps(1);
                }
                at.x += by;
            }
            Keys(next) => {
                keys = next;
                h.event(egui::Event::ModifiersChanged(keys));
                h.run_steps(2);
            }
        }
    }
    h.event(button(at, false, keys));
    h.run_steps(2);
    h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(2);
    opacity(&h)
}

const NONE: Modifiers = Modifiers::NONE;
const SHIFT: Modifiers = Modifiers::SHIFT;
const ALT: Modifiers = Modifiers::ALT;
const CTRL: Modifiers = Modifiers { alt: false, ctrl: true, shift: false, mac_cmd: false, command: true };

#[test]
fn the_drag_runs_at_one_percent_per_point() {
    // The reference figures below assume one step per point of plain travel.
    assert_eq!(scrub(NONE, &[Move(5.0)]), 25.0, "plain +5 points from 20");
}

#[test]
fn shift_pressed_mid_drag_speeds_up_only_the_travel_after_it() {
    assert_eq!(scrub(NONE, &[Move(5.0), Keys(SHIFT), Move(2.0), Keys(NONE)]), 45.0, "plain +5, Shift +2, Shift up");
    assert_eq!(scrub(NONE, &[Move(5.0), Keys(SHIFT), Move(2.0)]), 45.0, "plain +5, Shift +2, released with Shift held");
    assert_eq!(scrub(SHIFT, &[Move(2.0), Keys(NONE), Move(5.0)]), 45.0, "Shift from the press +2, Shift up, +5");
    assert_eq!(scrub(NONE, &[Move(10.0), Keys(SHIFT), Move(-2.0), Keys(NONE)]), 10.0, "plain +10, Shift -2");
}

#[test]
fn alt_pressed_mid_drag_slows_only_the_travel_after_it() {
    assert_eq!(scrub(NONE, &[Move(10.0), Keys(ALT), Move(20.0), Keys(NONE)]), 32.0, "plain +10, Alt +20, Alt up");
    assert_eq!(scrub(ALT, &[Move(20.0), Keys(NONE), Move(5.0)]), 27.0, "Alt from the press +20, Alt up, +5");
    assert_eq!(scrub(SHIFT, &[Move(5.0), Keys(NONE), Keys(ALT), Move(20.0), Keys(NONE)]), 72.0, "Shift +5, Alt +20: 20 + 50 + 2");
}

#[test]
fn a_key_pressed_without_moving_makes_no_jump_and_ctrl_does_nothing() {
    assert_eq!(scrub(NONE, &[Move(5.0), Keys(SHIFT), Keys(NONE)]), 25.0, "plain +5, Shift down and up without moving");
    assert_eq!(scrub(NONE, &[Move(5.0), Keys(CTRL), Move(5.0), Keys(NONE)]), 30.0, "plain +5, Ctrl +5: Ctrl has no effect");
}

#[test]
fn a_fraction_alt_leaves_is_dropped_at_the_release() {
    assert_eq!(scrub(ALT, &[Move(5.0)]), 20.0, "Alt +5 points from 20: half a step is dropped");
    assert_eq!(scrub(ALT, &[Move(4.0)]), 20.0, "Alt +4 points from 20");
    assert_eq!(scrub(ALT, &[Move(15.0), Keys(NONE), Move(1.0)]), 22.0, "Alt +15, Alt up, plain +1");
}

#[test]
fn one_modifier_held_the_whole_drag_keeps_its_rate() {
    // Past the press's slop (3 points): a release within it is a click, not a drag.
    assert_eq!(scrub(SHIFT, &[Move(6.0)]), 80.0, "Shift +6 points from 20");
    assert_eq!(scrub(ALT, &[Move(30.0)]), 23.0, "Alt +30 points from 20");
}

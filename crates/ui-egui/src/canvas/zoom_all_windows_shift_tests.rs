//! #28538: Shift with the Hand's Ctrl or Alt zooms every document along, as Zoom All Windows does. Real pointer and key
//! input through the application window; the zooms are the ones measured in the reference application.

use egui::{Event, Modifiers, PointerButton, Vec2, vec2};

use super::zoom_all_windows_drag_tests::{Window, command, drag, hold, shown, window};
use crate::state::Tool;

fn zooms(window: &Window) -> [f32; 2] {
    let views = &window.state().ui.views;
    [views[0].zoom, views[1].zoom]
}

fn near(zoom: f32, percent: f32) -> bool {
    (zoom * 100.0 / percent - 1.0).abs() < 1e-3
}

#[test]
fn shift_with_the_hands_ctrl_or_alt_zooms_every_document() {
    let gestures = [
        (command(), Vec2::ZERO, 200.0),
        (Modifiers::ALT, Vec2::ZERO, 66.667),
        (command(), vec2(100.0, 0.0), 300.0),
        (Modifiers::ALT, vec2(-100.0, 0.0), 33.333),
    ];
    for tiled in [true, false] {
        for all in [false, true] {
            for (mods, by, percent) in gestures {
                let mut window = window(Tool::Hand, tiled, |options| options.zoom_all_windows = all);
                drag(&mut window, mods | Modifiers::SHIFT, by);
                let got = zooms(&window);
                assert!(got.iter().all(|zoom| near(*zoom, percent)), "tiled {tiled}, option {all}, {mods:?}, {by}: {got:?} is not {percent} %");
                assert_eq!(window.state().ui.tool_options.zoom_all_windows, all, "Shift leaves the option as it is");
            }
        }
    }
}

#[test]
fn a_shift_rectangle_fills_every_document_with_or_without_the_option() {
    for all in [false, true] {
        let mut window = window(Tool::Hand, true, |options| (options.zoom_all_windows, options.zoom_scrubby) = (all, false));
        drag(&mut window, command() | Modifiers::SHIFT, vec2(100.0, 50.0));
        // The rectangle is 100 × 50 of 3000 × 2000, so 66.7 × 37.5 of 2000 × 1500.
        for (doc, part) in [(0, [100.0, 50.0]), (1, [200.0 / 3.0, 37.5])] {
            let room = shown(&window, doc).rect.size();
            let want = (room.x / part[0]).max(room.y / part[1]);
            let got = zooms(&window)[doc];
            assert!((got / want - 1.0).abs() < 1e-3, "option {all}, document {doc}: {got} is not {want}");
        }
    }
}

#[test]
fn shift_at_the_press_decides_for_the_whole_drag() {
    for shift in [true, false] {
        let (at_press, later) = if shift { (command() | Modifiers::SHIFT, command()) } else { (command(), command() | Modifiers::SHIFT) };
        let mut window = window(Tool::Hand, true, |options| options.zoom_all_windows = false);
        hold(&mut window, at_press, vec2(60.0, 0.0), |_| {});
        let pos = shown(&window, 0).rect.center() + vec2(-77.0 + 100.0, -53.0);
        window.event(Event::ModifiersChanged(later));
        window.event_modifiers(Event::PointerMoved(pos), later);
        window.step();
        window.event_modifiers(Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, modifiers: later }, later);
        window.run_steps(3);
        let [pressed, other] = zooms(&window);
        assert!(pressed > 1.0, "the pressed view zooms: {pressed}");
        let want = if shift { pressed } else { 1.0 };
        assert!((other / want - 1.0).abs() < 1e-3, "Shift at the press {shift}: the other view is at {other}, the pressed one at {pressed}");
    }
}

#[test]
fn shift_with_the_zoom_tool_zooms_only_the_pressed_view() {
    for by in [Vec2::ZERO, vec2(100.0, 0.0)] {
        let mut window = window(Tool::Zoom, true, |options| options.zoom_all_windows = false);
        drag(&mut window, Modifiers::SHIFT, by);
        let [pressed, other] = zooms(&window);
        assert!(pressed > 1.0 && other == 1.0, "{by}: {pressed} and {other}");
    }
}

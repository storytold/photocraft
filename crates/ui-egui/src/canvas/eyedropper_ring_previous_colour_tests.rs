//! #27098: while the Eyedropper's button is held, the lower half of the sampling ring keeps the colour from before the
//! press (the foreground, or the background for an Alt press) and the upper half shows the sampled one.

use craft::color_ui::ui::SampleSource;
use egui::{Color32, Modifiers};
use serde_json::json;

use super::ring_drawn_tests::{BLUE, GREEN, RED, app, ring_parts};
use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, testing, tool_event};
use crate::state::Tool;

const NONE: Modifiers = Modifiers::NONE;
const YELLOW: Color32 = Color32::from_rgb(255, 255, 0);
const CYAN: Color32 = Color32::from_rgb(0, 255, 255);
/// Document points on the red and on the green half of the test document.
const ON_RED: [f64; 2] = [100.0, 100.0];
const ON_GREEN: [f64; 2] = [300.0, 120.0];

fn press(app: &mut PhotocraftApp, at: [f64; 2], mods: Modifiers) {
    tool_event(app, ToolEvent::Down { x: at[0], y: at[1], pressure: 1.0 }, mods);
}

fn drag(app: &mut PhotocraftApp, at: [f64; 2], mods: Modifiers) {
    tool_event(app, ToolEvent::Move { x: at[0], y: at[1], pressure: 1.0 }, mods);
}

fn release(app: &mut PhotocraftApp, at: [f64; 2], mods: Modifiers) {
    tool_event(app, ToolEvent::Up { x: at[0], y: at[1] }, mods);
}

/// Checks the colours of the ring's upper and lower half round document point `at`, over several passes with no new
/// pointer input.
#[track_caller]
fn assert_halves(app: &mut PhotocraftApp, at: [f64; 2], upper: Color32, lower: Color32, what: &str) {
    let on_screen = testing::to_screen(app, at);
    for pass in 0..3 {
        let parts = ring_parts(app, on_screen);
        // A half of the colour band is about twice as wide as high, and lies on its side of the pointer.
        let half = |color: Color32, above: bool| {
            parts.iter().any(|p| p.colors.contains(&color) && p.bounds.height() < p.bounds.width() * 0.75 && (p.bounds.center().y < on_screen.y) == above)
        };
        assert!(half(upper, true), "{what}, pass {pass}: the upper half is {upper:?}: {parts:?}");
        assert!(half(lower, false), "{what}, pass {pass}: the lower half is {lower:?}: {parts:?}");
    }
}

#[test]
fn the_lower_half_keeps_the_foreground_from_before_the_press() {
    let mut app = app(Tool::Eyedropper);
    app.run("tools.setColors", json!({"foreground": [1.0, 1.0, 0.0, 1.0]})).unwrap();
    press(&mut app, ON_RED, NONE);
    assert_halves(&mut app, ON_RED, RED, YELLOW, "press");
    assert_eq!(app.session.tools.foreground, [1.0, 0.0, 0.0, 1.0], "the foreground changes live");
    drag(&mut app, ON_GREEN, NONE);
    assert_halves(&mut app, ON_GREEN, GREEN, YELLOW, "drag");
    release(&mut app, ON_GREEN, NONE);

    press(&mut app, ON_RED, NONE);
    assert_halves(&mut app, ON_RED, RED, GREEN, "the next press starts from the last pick");
    release(&mut app, ON_RED, NONE);
}

#[test]
fn an_alt_press_keeps_the_background_from_before_the_press() {
    let mut app = app(Tool::Eyedropper);
    app.run("tools.setColors", json!({"background": [0.0, 1.0, 1.0, 1.0]})).unwrap();
    press(&mut app, ON_RED, Modifiers::ALT);
    assert_halves(&mut app, ON_RED, RED, CYAN, "Alt press");
    drag(&mut app, ON_GREEN, Modifiers::ALT);
    assert_halves(&mut app, ON_GREEN, GREEN, CYAN, "Alt drag");
    release(&mut app, ON_GREEN, Modifiers::ALT);
    assert_eq!(app.session.tools.foreground, [0.0, 0.0, 1.0, 1.0], "the foreground stays");
}

/// #32940: Alt counts as it was at the press. Alt held or let go during the drag changes neither the swatch nor the ring's
/// lower half.
#[test]
fn a_drag_keeps_to_the_swatch_of_its_press_when_alt_changes() {
    for (at_press, later, lower, picked) in [(NONE, Modifiers::ALT, BLUE, (GREEN, CYAN)), (Modifiers::ALT, NONE, CYAN, (BLUE, GREEN))] {
        let mut app = app(Tool::Eyedropper);
        app.run("tools.setColors", json!({"background": [0.0, 1.0, 1.0, 1.0]})).unwrap();
        press(&mut app, ON_RED, at_press);
        drag(&mut app, ON_GREEN, later);
        assert_halves(&mut app, ON_GREEN, GREEN, lower, "Alt changed");
        release(&mut app, ON_GREEN, later);
        let swatch = |c: [f32; 4]| Color32::from(egui::Rgba::from_rgb(c[0], c[1], c[2]));
        assert_eq!((swatch(app.session.tools.foreground), swatch(app.session.tools.background)), picked, "Alt at the press: {}", at_press.alt);
    }
}

#[test]
fn the_brush_alt_eyedropper_keeps_the_foreground_from_before_the_press() {
    let mut app = app(Tool::Brush);
    press(&mut app, ON_RED, Modifiers::ALT);
    assert_halves(&mut app, ON_RED, RED, BLUE, "Brush, Alt press");
    drag(&mut app, ON_GREEN, Modifiers::ALT);
    assert_halves(&mut app, ON_GREEN, GREEN, BLUE, "Brush, Alt drag");
    release(&mut app, ON_GREEN, Modifiers::ALT);
}

#[test]
fn a_press_with_nothing_to_sample_shows_the_previous_colour_in_both_halves() {
    // The green layer is active and clear over the red one.
    for (mods, previous) in [(NONE, BLUE), (Modifiers::ALT, CYAN)] {
        let mut app = app(Tool::Eyedropper);
        app.run("tools.setColors", json!({"background": [0.0, 1.0, 1.0, 1.0]})).unwrap();
        app.ui.tool_options.eyedropper.source = SampleSource::Current;
        press(&mut app, ON_RED, mods);
        assert_halves(&mut app, ON_RED, previous, previous, "clear pixel");
        release(&mut app, ON_RED, mods);
    }
}

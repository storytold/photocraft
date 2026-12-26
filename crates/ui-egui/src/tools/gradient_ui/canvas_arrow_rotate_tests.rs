//! #18678: Left and Right on a live gradient turn it about its start, 1 degree (15 with Shift), Right clockwise on the
//! screen, as one "Change gradient angle" History state; Up and Down do nothing. Measured in the reference application:
//! a Linear gradient from (100, 300) to (700, 300) (angle 0, scale 75); Right gives angle -1.00 and scale 74.99.

use egui::{Key, Modifiers};
use serde_json::json;

use super::canvas_testing::{assert_line, click, document, get, label, number, states};
use crate::canvas::testing::key;

#[test]
fn left_and_right_turn_the_gradient_about_its_start_and_up_and_down_do_nothing() {
    let (mut app, _) = document("linear", [100.0, 300.0], [700.0, 300.0], json!([[0, "#000000"], [1, "#ffffff"]]));
    // A click on the line gives the overlay the keys and selects nothing.
    click(&mut app, [310.0, 300.0]);
    // Each press turns on from the one before, to `degrees` clockwise on the screen.
    let turns = [
        (Key::ArrowRight, Modifiers::NONE, 1.0_f64),
        (Key::ArrowRight, Modifiers::SHIFT, 16.0),
        (Key::ArrowLeft, Modifiers::SHIFT, 1.0),
        (Key::ArrowRight, Modifiers::ALT, 2.0),
        (Key::ArrowLeft, Modifiers::NONE, 1.0),
    ];
    for (arrow, mods, degrees) in turns {
        let (what, count) = (format!("{arrow:?} with {mods:?}"), states(&app));
        key(&mut app, arrow, mods);
        let after = get(&mut app);
        assert!((number(&after, "angle") + degrees).abs() < 0.01, "{what}: {after}");
        let (sin, cos) = degrees.to_radians().sin_cos();
        assert_line(&after, [100.0, 300.0], [100.0 + 600.0 * cos, 300.0 + 600.0 * sin], &what);
        assert_eq!(states(&app), count + 1, "{what}: one History state");
        assert_eq!(label(&app).as_deref(), Some("Change gradient angle"), "{what}");
    }
    let (turned, count) = (get(&mut app), states(&app));
    assert!((number(&turned, "scale") - 74.99).abs() < 0.01, "the scale follows the turned line: {turned}");
    for (arrow, mods) in [(Key::ArrowUp, Modifiers::NONE), (Key::ArrowDown, Modifiers::SHIFT)] {
        key(&mut app, arrow, mods);
    }
    assert_eq!(get(&mut app), turned, "Up and Down change nothing");
    assert_eq!(states(&app), count, "and record nothing");
}

//! #18677: an Angle live gradient lays its controls round its circle, the end handle 50 px beyond it on the ray, as
//! measured in the reference application at 100 % zoom. Where the stops and midpoints sit and what they do is
//! craft-libs' `gradient_overlay`; here is what the app adds: the style, and each handle's drag on the pixel centres.

use egui::Modifiers;
use serde_json::json;

use super::canvas_testing::{assert_line, document, drag, get, label, number, states};

#[test]
fn an_angle_gradients_handles_put_the_end_50_px_short_of_the_pointer_and_the_start_on_it() {
    let (mut app, _) = document("angle", [400.0, 300.0], [600.0, 300.0], json!([[0, "#000000"], [1, "#ffffff"]]));
    let count = states(&app);
    // From the end handle (650, 300) to (650, 200): 269.26 px from the centre at 21.80 degrees.
    drag(&mut app, [650.0, 300.0], [650.0, 200.0], Modifiers::NONE);
    let after = get(&mut app);
    let run = |i: usize| after["to"][i].as_f64().unwrap() - after["from"][i].as_f64().unwrap();
    let radius = run(0).hypot(run(1));
    assert!((radius - 219.26).abs() < 0.6, "the radius is the pointer's distance less 50 px: {radius} ({after})");
    assert!((number(&after, "angle") - 21.80).abs() < 0.01, "{after}");
    assert_eq!(states(&app), count + 1, "one History state");
    assert_eq!(label(&app).as_deref(), Some("Move endpoint"));

    app.run("edit.undo", json!({})).unwrap();
    drag(&mut app, [400.0, 300.0], [450.0, 350.0], Modifiers::NONE);
    assert_line(&get(&mut app), [450.0, 350.0], [600.0, 300.0], "the start moves alone");
}

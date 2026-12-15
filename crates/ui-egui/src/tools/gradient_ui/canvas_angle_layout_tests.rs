//! #18677: an Angle live gradient lays its stops round its circle, as the reference application does. Measured in its
//! test document at 100 % zoom: 800 × 600, an Angle gradient drawn from (400, 300) to (600, 300). The stops run clockwise
//! on the screen from the ray through the end (0 % on the ray, 25 % at the bottom, 50 % on the left, 75 % at the top),
//! the 100 % stop and end handle is a disc 50 px beyond the circle on the ray, and the midpoints are diamonds 20 px
//! inside the circle. Each place is read from what a press there does to the gradient, through the real canvas.

use egui::Modifiers;
use serde_json::{Value, json};

use super::live_overlay::shared_selection;
use crate::PhotocraftApp;
use crate::canvas::testing::{frame, move_to, press, release, window};
use crate::state::Tool;
use craft::color_ui::ui::gradient::StopRef;
use photocraft_doc::LayerId;
use photocraft_engine::gradient_fill_cmds as cmds;

/// The reference's document at 100 % zoom with a `style` Gradient Fill layer from (400, 300) to (600, 300).
fn document(style: &str) -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    window(&mut app, egui::vec2(1600.0, 1100.0));
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.run("view.actualPixels", json!({})).unwrap();
    app.run(cmds::CREATE, json!({"from": [400.0, 300.0], "to": [600.0, 300.0], "style": style, "dither": false})).unwrap();
    app.ui.tool = Tool::Gradient;
    let layer = app.session.active().unwrap().active_layer.expect("the fill layer is active");
    past_double_click(&mut app);
    (app, layer)
}

fn past_double_click(app: &mut PhotocraftApp) {
    for _ in 0..60 {
        frame(app);
    }
}

fn click(app: &mut PhotocraftApp, at: [f64; 2]) {
    press(app, at, Modifiers::NONE);
    release(app, at, Modifiers::NONE);
    past_double_click(app);
}

/// A drag from `from` to `to` through a point between.
fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2]) {
    press(app, from, Modifiers::NONE);
    move_to(app, [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0], Modifiers::NONE);
    move_to(app, to, Modifiers::NONE);
    release(app, to, Modifiers::NONE);
    past_double_click(app);
}

fn get(app: &mut PhotocraftApp) -> Value {
    app.run(cmds::GET, json!({})).unwrap()
}

fn number(g: &Value, key: &str) -> f64 {
    g[key].as_f64().unwrap_or_else(|| panic!("`{key}` in {g}"))
}

fn point(g: &Value, key: &str) -> [f64; 2] {
    [g[key][0].as_f64().unwrap(), g[key][1].as_f64().unwrap()]
}

/// The colour stops as (location, colour) pairs.
fn stops(app: &mut PhotocraftApp) -> Vec<(f64, String)> {
    let g = get(app);
    g["stops"].as_array().unwrap().iter().map(|s| (s[0].as_f64().unwrap(), s[1].as_str().unwrap_or_default().to_lowercase())).collect()
}

fn states(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn label(app: &PhotocraftApp) -> Option<String> {
    app.session.active().unwrap().history.undo_label().map(str::to_string)
}

fn near(a: [f64; 2], b: [f64; 2], what: &str) {
    assert!((a[0] - b[0]).abs() < 0.6 && (a[1] - b[1]).abs() < 0.6, "{what}: {a:?} != {b:?}");
}

#[test]
fn the_end_handle_sits_fifty_px_beyond_the_circle_and_selects_the_last_stop() {
    let (mut app, layer) = document("angle");
    let (before, count) = (get(&mut app), states(&app));
    click(&mut app, [650.0, 300.0]);
    let last = stops(&mut app).len() - 1;
    assert_eq!(shared_selection(layer), Some(StopRef::Color(last)), "a click on the outer disc selects the 100 % stop");
    assert_eq!(get(&mut app), before, "the click changes nothing");
    assert_eq!(states(&app), count, "and records nothing");
}

#[test]
fn a_drag_of_the_end_handle_sets_angle_and_radius_fifty_px_short_of_the_pointer() {
    let (mut app, _) = document("angle");
    let count = states(&app);
    // From the end handle (650, 300) to (650, 200): 269.26 px from the centre at 21.80 degrees.
    drag(&mut app, [650.0, 300.0], [650.0, 200.0]);
    let after = get(&mut app);
    near(point(&after, "from"), [400.0, 300.0], "the centre stays");
    let (dx, dy) = (point(&after, "to")[0] - 400.0, point(&after, "to")[1] - 300.0);
    let radius = dx.hypot(dy);
    assert!((radius - 219.26).abs() < 0.6, "the radius is the pointer's distance less 50 px: {radius} ({after})");
    assert!((number(&after, "angle") - 21.80).abs() < 0.01, "{after}");
    assert!((number(&after, "scale") - 50.89).abs() < 0.01, "{after}");
    assert_eq!(states(&app), count + 1, "one History state");
    assert_eq!(label(&app).as_deref(), Some("Move endpoint"));
}

#[test]
fn a_click_at_the_bottom_or_top_of_the_circle_adds_a_stop_at_25_or_75_percent() {
    // Just inside the circle at the bottom, just outside it at the top.
    for (at, location) in [([400.0, 490.0], 0.25), ([400.0, 88.0], 0.75)] {
        let (mut app, layer) = document("angle");
        app.session.tools.foreground = [1.0, 0.0, 0.0, 1.0];
        let count = states(&app);
        click(&mut app, at);
        let after = stops(&mut app);
        assert_eq!(after.len(), 3, "{at:?}: the click added a stop: {after:?}");
        let added = after.iter().position(|(t, _)| (t - location).abs() < 1e-3).unwrap_or_else(|| panic!("a stop at {location}: {after:?}"));
        assert_eq!(after[added].1, "#ff0000", "{at:?}: in the foreground colour: {after:?}");
        assert_eq!(shared_selection(layer), Some(StopRef::Color(added)), "{at:?}: the new stop is selected");
        assert_eq!(states(&app), count + 1, "{at:?}: one History state");
        assert_eq!(label(&app).as_deref(), Some("New color stop"), "{at:?}");
    }
}

#[test]
fn a_stop_sits_on_the_circle_at_its_location_clockwise_from_the_ray() {
    let (mut app, _) = document("angle");
    click(&mut app, [400.0, 490.0]);
    let at = stops(&mut app).iter().position(|(t, _)| (t - 0.25).abs() < 1e-3).expect("a stop at 25 %");
    // The stop at 25 % is drawn at the bottom of the circle: a drag from there to its top moves it to 75 %.
    drag(&mut app, [400.0, 500.0], [400.0, 100.0]);
    let after = stops(&mut app);
    assert_eq!(after.len(), 3, "the stop moved, none was added or removed: {after:?}");
    assert!(after.iter().any(|(t, _)| (t - 0.75).abs() < 1e-3), "the stop went to 75 %: {after:?}");
    assert!(!after.iter().any(|(t, _)| (t - 0.25).abs() < 1e-3), "and left 25 % (it was stop {at}): {after:?}");
    assert_eq!(label(&app).as_deref(), Some("Move color stop"));
}

#[test]
fn a_midpoint_sits_twenty_px_inside_the_circle_at_its_location() {
    let (mut app, _) = document("angle");
    let before = get(&mut app);
    // The midpoint of the two stops is at 50 %: on the left, 20 px inside the 200 px circle.
    drag(&mut app, [220.0, 300.0], [400.0, 480.0]);
    let after = get(&mut app);
    assert_eq!(after["from"], before["from"], "the gradient did not move");
    assert_eq!(after["to"], before["to"], "the gradient did not move");
    let midpoint = after["midpoints"][0].as_f64().unwrap_or_else(|| panic!("a midpoint in {after}"));
    assert!((midpoint - 0.25).abs() < 0.01, "the midpoint followed the pointer round to 25 %: {after}");
    assert_eq!(label(&app).as_deref(), Some("Change gradient color spread"));
}

#[test]
fn the_other_styles_keep_the_end_handle_on_the_end_point() {
    for style in ["linear", "radial", "reflected", "diamond"] {
        let (mut app, _) = document(style);
        drag(&mut app, [600.0, 300.0], [620.0, 250.0]);
        let after = get(&mut app);
        near(point(&after, "from"), [400.0, 300.0], style);
        near(point(&after, "to"), [620.0, 250.0], style);
        assert_eq!(label(&app).as_deref(), Some("Move endpoint"), "{style}");
    }
}

//! #18678: Left and Right on a live gradient turn it about its start, 1 degree (15 with Shift), Right clockwise on the
//! screen, as one "Change gradient angle" History state, with a stop selected or none; Up and Down do nothing.
//! Measured in the reference application's test document at 100 % zoom: 800 × 600, a Linear gradient drawn from
//! (100, 300) to (700, 300) (angle 0, scale 75); Right gives angle -1.00 and scale 74.99, the start staying put.

use egui::{Key, Modifiers};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::testing::{frame, key, press, release, window};
use crate::state::Tool;
use photocraft_engine::gradient_fill_cmds as cmds;

/// The reference's document at 100 % zoom with its Gradient Fill layer drawn from (100, 300) to (700, 300).
fn reference_document() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    window(&mut app, egui::vec2(1600.0, 1100.0));
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.run("view.actualPixels", json!({})).unwrap();
    app.ui.tool = Tool::Gradient;
    press(&mut app, [100.0, 300.0], Modifiers::NONE);
    release(&mut app, [700.0, 300.0], Modifiers::NONE);
    past_double_click(&mut app);
    app
}

fn past_double_click(app: &mut PhotocraftApp) {
    for _ in 0..60 {
        frame(app);
    }
}

/// A click at `at`, which gives the overlay the keys.
fn click(app: &mut PhotocraftApp, at: [f64; 2]) {
    press(app, at, Modifiers::NONE);
    release(app, at, Modifiers::NONE);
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

fn states(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn label(app: &PhotocraftApp) -> Option<String> {
    app.session.active().unwrap().history.undo_label().map(str::to_string)
}

fn near(a: [f64; 2], b: [f64; 2], what: &str) {
    assert!((a[0] - b[0]).abs() < 0.6 && (a[1] - b[1]).abs() < 0.6, "{what}: {a:?} != {b:?}");
}

/// The end of the 600 px line from (100, 300) turned `degrees` clockwise on the screen (the document's y runs down).
fn turned_end(degrees: f64) -> [f64; 2] {
    let (sin, cos) = degrees.to_radians().sin_cos();
    [100.0 + 600.0 * cos, 300.0 + 600.0 * sin]
}

#[test]
fn right_turns_the_gradient_one_degree_clockwise_about_its_start_as_one_state() {
    // A stop selected (the start handle's), and none (a click on the line itself selects nothing).
    for (what, at) in [("the start stop selected", [100.0, 300.0]), ("nothing selected", [400.0, 300.0])] {
        let mut app = reference_document();
        click(&mut app, at);
        let (before, count) = (get(&mut app), states(&app));
        assert!(number(&before, "angle").abs() < 0.01, "{what}: the drawn gradient is level: {before}");
        key(&mut app, Key::ArrowRight, Modifiers::NONE);
        let after = get(&mut app);
        assert!((number(&after, "angle") + 1.0).abs() < 0.01, "{what}: Right turns to -1.00 degrees: {after}");
        assert!((number(&after, "scale") - 74.99).abs() < 0.01, "{what}: the scale follows the turned line: {after}");
        near(point(&after, "from"), [100.0, 300.0], what);
        near(point(&after, "to"), turned_end(1.0), what);
        assert_eq!(states(&app), count + 1, "{what}: one History state");
        assert_eq!(label(&app).as_deref(), Some("Change gradient angle"), "{what}");

        app.run("edit.undo", json!({})).unwrap();
        let undone = get(&mut app);
        assert_eq!(undone["angle"], before["angle"], "{what}: undo restores the angle");
        assert_eq!(undone["to"], before["to"], "{what}: and the end");
    }
}

#[test]
fn left_turns_counter_clockwise_and_shift_turns_fifteen_degrees() {
    let cases = [
        (Key::ArrowLeft, Modifiers::NONE, -1.0),
        (Key::ArrowRight, Modifiers::SHIFT, 15.0),
        (Key::ArrowLeft, Modifiers::SHIFT, -15.0),
        (Key::ArrowRight, Modifiers::ALT, 1.0),
    ];
    for (arrow, mods, clockwise) in cases {
        let what = format!("{arrow:?} with {mods:?}");
        let mut app = reference_document();
        click(&mut app, [400.0, 300.0]);
        let count = states(&app);
        key(&mut app, arrow, mods);
        let after = get(&mut app);
        // The angle runs counter-clockwise on the screen: a clockwise turn lowers it.
        assert!((number(&after, "angle") + clockwise).abs() < 0.01, "{what}: {after}");
        near(point(&after, "from"), [100.0, 300.0], &what);
        near(point(&after, "to"), turned_end(clockwise), &what);
        assert_eq!(states(&app), count + 1, "{what}: one History state");
        assert_eq!(label(&app).as_deref(), Some("Change gradient angle"), "{what}");
    }
}

#[test]
fn up_and_down_change_nothing_and_record_nothing() {
    for (what, at) in [("the start stop selected", [100.0, 300.0]), ("nothing selected", [400.0, 300.0])] {
        let mut app = reference_document();
        click(&mut app, at);
        let (before, count) = (get(&mut app), states(&app));
        for arrow in [Key::ArrowUp, Key::ArrowDown] {
            for mods in [Modifiers::NONE, Modifiers::SHIFT] {
                key(&mut app, arrow, mods);
            }
        }
        assert_eq!(get(&mut app), before, "{what}: the gradient is as it was");
        assert_eq!(states(&app), count, "{what}: no History state");
    }
}

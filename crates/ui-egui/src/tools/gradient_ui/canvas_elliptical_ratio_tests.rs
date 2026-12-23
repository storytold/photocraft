//! #18676: a live Radial or Diamond gradient has a handle on its outline, 90° counter-clockwise from the end point,
//! that squashes it into an ellipse: the radius along the end point stays and the perpendicular radius is the handle's
//! distance from the centre, stored as their ratio (1 to 20). Each drag records one Change elliptical ratio state and
//! deselects the selected stop. Driven through the real canvas.

use craft::color_ui::ui::gradient::StopRef;
use egui::Modifiers;
use serde_json::{Value, json};

use super::selected_stop;
use crate::PhotocraftApp;
use crate::canvas::testing::{frame, move_to, press, release};
use crate::state::Tool;
use photocraft_doc::LayerId;
use photocraft_engine::gradient_fill_cmds as cmds;

/// An 800×600 document with a live `style` Gradient Fill layer centred at (400, 300) with its end at (600, 300), the
/// Gradient tool selected.
fn fill(style: &str) -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.run(cmds::CREATE, json!({"from": [400.0, 300.0], "to": [600.0, 300.0], "style": style, "dither": false})).unwrap();
    app.ui.tool = Tool::Gradient;
    settle(&mut app);
    let layer = app.session.active().unwrap().active_layer.expect("the fill layer is active");
    (app, layer)
}

fn settle(app: &mut PhotocraftApp) {
    for _ in 0..60 {
        frame(app);
    }
}

fn get(app: &mut PhotocraftApp) -> Value {
    app.run(cmds::GET, json!({})).unwrap()
}

fn ratio(app: &mut PhotocraftApp) -> f64 {
    get(app)["aspectRatio"].as_f64().expect("gradient.fill.get reports the ratio")
}

fn states(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn label(app: &PhotocraftApp) -> Option<String> {
    app.session.active().unwrap().history.undo_label().map(str::to_string)
}

/// A drag on the canvas from `from` to `to`, in document pixels, through a point between.
fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2]) {
    press(app, from, Modifiers::NONE);
    move_to(app, [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0], Modifiers::NONE);
    move_to(app, to, Modifiers::NONE);
    release(app, to, Modifiers::NONE);
    settle(app);
}

/// The handle of a fresh gradient: on the circle, 90° counter-clockwise from the end point (the top for a
/// left-to-right line).
const HANDLE: [f64; 2] = [400.0, 100.0];

#[test]
fn a_fresh_radial_or_diamond_gradient_is_a_circle() {
    for style in ["radial", "diamond"] {
        let (mut app, _) = fill(style);
        assert_eq!(ratio(&mut app), 1.0, "{style}");
    }
}

#[test]
fn the_handle_drag_sets_the_measured_ratio_in_one_state_that_undo_takes_back() {
    // The reference's drags: to (400, 149) gives 200 / 151, to (400, 295) stops at 20.
    for style in ["radial", "diamond"] {
        for (to, want) in [([400.0, 149.0], 200.0 / 151.0), ([400.0, 295.0], 20.0)] {
            let (mut app, _) = fill(style);
            let (before, count) = (get(&mut app), states(&app));
            drag(&mut app, HANDLE, to);
            let after = get(&mut app);
            let got = after["aspectRatio"].as_f64().unwrap();
            assert!((got - want).abs() < 0.002, "{style} to {to:?}: ratio {got}, want {want}");
            assert_eq!(after["from"], before["from"], "{style}: the centre stays");
            assert_eq!(after["to"], before["to"], "{style}: the radius along the end point stays");
            assert_eq!(after["stops"], before["stops"], "{style}: the stops stay");
            assert_eq!(states(&app), count + 1, "{style} to {to:?}: one History state");
            assert_eq!(label(&app).as_deref(), Some("Change elliptical ratio"), "{style}");
            app.run("history.undo", json!({})).unwrap();
            assert_eq!(get(&mut app), before, "{style}: undo restores the circle");
        }
    }
}

#[test]
fn an_outward_drag_stays_a_circle_and_still_records_its_state() {
    let (mut app, _) = fill("radial");
    let count = states(&app);
    drag(&mut app, HANDLE, [400.0, 40.0]);
    assert_eq!(ratio(&mut app), 1.0, "past the radius the gradient stays a circle");
    assert_eq!(states(&app), count + 1, "the drag still records one state");
    assert_eq!(label(&app).as_deref(), Some("Change elliptical ratio"));
}

#[test]
fn the_handle_follows_the_ratio_and_its_drag_deselects_the_stop() {
    let (mut app, layer) = fill("radial");
    drag(&mut app, HANDLE, [400.0, 200.0]);
    assert!((ratio(&mut app) - 2.0).abs() < 0.002, "the handle at half the radius makes ratio 2");
    // A click on the end selects its colour stop (#17499); the handle, now at (400, 200), takes the next drag.
    press(&mut app, [600.0, 300.0], Modifiers::NONE);
    release(&mut app, [600.0, 300.0], Modifiers::NONE);
    settle(&mut app);
    assert!(matches!(selected_stop(&app, layer), Some(StopRef::Color(_))), "the end's stop is selected");
    drag(&mut app, [400.0, 200.0], [400.0, 149.0]);
    assert!((ratio(&mut app) - 200.0 / 151.0).abs() < 0.002, "the moved handle took the drag");
    assert_eq!(selected_stop(&app, layer), None, "the ratio drag deselects the stop");
}

#[test]
fn linear_angle_and_reflected_have_no_handle() {
    for style in ["linear", "angle", "reflected"] {
        let (mut app, _) = fill(style);
        let count = states(&app);
        drag(&mut app, HANDLE, [400.0, 149.0]);
        assert_eq!(ratio(&mut app), 1.0, "{style}: no ratio handle");
        assert_ne!(label(&app).as_deref(), Some("Change elliptical ratio"), "{style}: {count} states before");
    }
}

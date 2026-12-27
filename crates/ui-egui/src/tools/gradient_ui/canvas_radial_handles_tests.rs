//! #17502: on a Radial live gradient the centre moves the whole gradient and the circle sets the radius, as the end
//! point does. Linear and Angle keep their start handle, which moves the start alone.

use egui::Modifiers;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::testing::{frame, move_to, press, release};
use crate::state::Tool;
use photocraft_engine::gradient_fill_cmds as cmds;

/// An 800×600 document with a live `style` Gradient Fill layer from `from` to `to`, the Gradient tool selected.
fn fill(style: &str, from: [f64; 2], to: [f64; 2]) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.run(cmds::CREATE, json!({"from": from, "to": to, "style": style, "dither": false})).unwrap();
    app.ui.tool = Tool::Gradient;
    frame(&mut app);
    app
}

fn get(app: &mut PhotocraftApp) -> Value {
    app.run(cmds::GET, json!({})).unwrap()
}

fn point(value: &Value, key: &str) -> [f64; 2] {
    [value[key][0].as_f64().unwrap(), value[key][1].as_f64().unwrap()]
}

fn near(a: [f64; 2], b: [f64; 2], what: &str) {
    assert!((a[0] - b[0]).abs() < 0.6 && (a[1] - b[1]).abs() < 0.6, "{what}: {a:?} != {b:?}");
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
}

#[test]
fn a_radial_centre_drag_moves_the_whole_gradient_in_one_state() {
    let mut app = fill("radial", [400.0, 300.0], [600.0, 300.0]);
    let (before, count) = (get(&mut app), states(&app));
    drag(&mut app, [400.0, 300.0], [450.0, 350.0]);
    let after = get(&mut app);
    near(point(&after, "from"), [450.0, 350.0], "the centre follows the pointer");
    near(point(&after, "to"), [650.0, 350.0], "the end point moves with it");
    assert_eq!(after["angle"], before["angle"], "the angle stays");
    assert_eq!(after["scale"], before["scale"], "the radius stays");
    assert_eq!(states(&app), count + 1, "one History state");
    assert_eq!(label(&app).as_deref(), Some("Move gradient"));
}

#[test]
fn a_drag_on_the_radial_circle_sets_the_radius_as_the_end_point_does() {
    // The circle's left and bottom points, and the end point itself, each dragged 50 px away from the centre.
    let cases =
        [("end point", [600.0, 300.0], [650.0, 300.0]), ("circle left", [200.0, 300.0], [150.0, 300.0]), ("circle bottom", [400.0, 500.0], [400.0, 550.0])];
    let mut scales = Vec::new();
    for (name, from, to) in cases {
        let mut app = fill("radial", [400.0, 300.0], [600.0, 300.0]);
        let (before, count) = (get(&mut app), states(&app));
        drag(&mut app, from, to);
        let after = get(&mut app);
        near(point(&after, "from"), [400.0, 300.0], name);
        // The radius grows from 200 to 250 px along the line's own direction: the angle stays.
        near(point(&after, "to"), [650.0, 300.0], name);
        let (old, new) = (before["scale"].as_f64().unwrap(), after["scale"].as_f64().unwrap());
        assert!((new / old - 1.25).abs() < 0.01, "{name}: the scale grows with the radius, {old} to {new}");
        assert_eq!(states(&app), count + 1, "{name}: one History state");
        assert_eq!(label(&app).as_deref(), Some("Move endpoint"), "{name}");
        scales.push(new);
    }
    assert!(scales.windows(2).all(|pair| (pair[0] - pair[1]).abs() < 0.01), "the circle sets the radius the end point sets: {scales:?}");
}

#[test]
fn linear_and_angle_start_handles_move_the_start_alone() {
    for style in ["linear", "angle"] {
        let mut app = fill(style, [400.0, 300.0], [600.0, 300.0]);
        drag(&mut app, [400.0, 300.0], [450.0, 350.0]);
        let after = get(&mut app);
        near(point(&after, "from"), [450.0, 350.0], style);
        near(point(&after, "to"), [600.0, 300.0], style);
        assert_eq!(label(&app).as_deref(), Some("Move endpoint"), "{style}");
    }
}

#[test]
fn a_drag_beside_a_linear_line_is_no_circle() {
    // The point the Radial circle passes through: on a Linear gradient it is away from every control, so a drag there
    // draws a new gradient instead of setting a radius.
    let mut app = fill("linear", [400.0, 300.0], [600.0, 300.0]);
    drag(&mut app, [400.0, 500.0], [400.0, 550.0]);
    let after = get(&mut app);
    near(point(&after, "from"), [400.0, 500.0], "the drag draws from its press");
    near(point(&after, "to"), [400.0, 550.0], "to its release");
}

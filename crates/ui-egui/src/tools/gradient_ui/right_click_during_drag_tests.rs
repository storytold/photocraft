//! #18703: a right press while a Gradient drag runs ends the drag there, as in the reference application. The gradient
//! (classic pixels, or a new Gradient Fill layer) is made at once from the press to the right press, as one History
//! step and with no menu; moving on and releasing the left button afterwards changes nothing. A drag still too short
//! makes nothing, and with a modifier held (not measured) the right press keeps today's behaviour.

use egui::Modifiers;
use photocraft_doc::{Layer, LayerId};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{move_to, press, press_both, release, secondary_click, secondary_press, secondary_release};
use crate::state::Tool;

const A: [f64; 2] = [40.0, 60.0];
const B: [f64; 2] = [160.0, 100.0];
/// Where the left button goes after the right press, away from B.
const C: [f64; 2] = [180.0, 30.0];

/// A 200×150 document with the Gradient tool in classic or Gradient (fill layer) mode.
fn app(classic: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 200, "height": 150})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Gradient;
    app.ui.tool_options.gradient_classic = classic;
    app.ui.extras.snap = false;
    app
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn newest(app: &PhotocraftApp) -> Option<String> {
    app.session.active().unwrap().history.entries().pop()
}

/// The document's layers, top to bottom, with their ids left out: ids are numbered across the process, so two
/// documents made the same way get different ones.
fn layers(app: &PhotocraftApp) -> Vec<Layer> {
    let mut layers: Vec<Layer> = app.session.active().unwrap().doc.layers.iter().cloned().collect();
    for layer in &mut layers {
        layer.id = LayerId(0);
    }
    layers
}

/// The left button down at A and dragged to B, still held.
fn drag_to_b(app: &mut PhotocraftApp) {
    press(app, A, Modifiers::NONE);
    move_to(app, [100.0, 80.0], Modifiers::NONE);
    move_to(app, B, Modifiers::NONE);
}

/// The layers and newest step of a plain drag from A released at B.
fn released_at_b(classic: bool) -> (Vec<Layer>, Option<String>) {
    let mut app = app(classic);
    drag_to_b(&mut app);
    release(&mut app, B, Modifiers::NONE);
    (layers(&app), newest(&app))
}

#[test]
fn a_right_press_mid_drag_makes_the_gradient_there_and_the_release_adds_nothing() {
    for classic in [true, false] {
        let mut app = app(classic);
        let before = steps(&app);
        drag_to_b(&mut app);
        secondary_click(&mut app, B, Modifiers::NONE);
        assert_eq!(steps(&app), before + 1, "the right press makes the gradient as one step (classic: {classic})");
        assert!(app.ui.canvas_tool_menu.is_none(), "no menu opens (classic: {classic})");
        let made = layers(&app);
        let (reference, step) = released_at_b(classic);
        assert_eq!(newest(&app), step, "the step a release at B makes (classic: {classic})");
        assert!(made == reference, "the gradient a release at B makes (classic: {classic})");

        move_to(&mut app, C, Modifiers::NONE);
        release(&mut app, C, Modifiers::NONE);
        assert_eq!(steps(&app), before + 1, "the left release adds no step (classic: {classic})");
        assert!(layers(&app) == made, "nor moves the end point (classic: {classic})");
    }
}

#[test]
fn holding_the_secondary_button_commits_at_its_press_before_either_release() {
    for classic in [true, false] {
        let mut app = app(classic);
        let before = steps(&app);
        press(&mut app, A, Modifiers::NONE);
        move_to(&mut app, [100.0, 80.0], Modifiers::NONE);
        secondary_press(&mut app, B);

        let (reference, step) = released_at_b(classic);
        assert_eq!(steps(&app), before + 1, "the gradient commits while both buttons are held");
        assert_eq!(newest(&app), step);
        assert!(layers(&app) == reference, "the secondary press point sets the endpoint");

        move_to(&mut app, C, Modifiers::NONE);
        release(&mut app, C, Modifiers::NONE);
        secondary_release(&mut app, C);
        assert_eq!(steps(&app), before + 1);
        assert!(layers(&app) == reference);
        assert!(app.ui.canvas_tool_menu.is_none(), "the consumed secondary release opens no menu");
    }
}

#[test]
fn a_secondary_press_in_the_frame_of_the_primary_press_ends_the_drag_there() {
    for classic in [true, false] {
        let mut app = app(classic);
        let before = steps(&app);
        press_both(&mut app, A, B);

        let (reference, step) = released_at_b(classic);
        assert_eq!(steps(&app), before + 1, "the gradient commits while both buttons are held");
        assert_eq!(newest(&app), step);
        assert!(layers(&app) == reference, "the secondary press point sets the endpoint");

        move_to(&mut app, C, Modifiers::NONE);
        release(&mut app, C, Modifiers::NONE);
        secondary_release(&mut app, C);
        assert_eq!(steps(&app), before + 1);
        assert!(layers(&app) == reference);
        assert!(app.ui.canvas_tool_menu.is_none(), "the consumed secondary release opens no menu");
    }
}

#[test]
fn a_right_press_before_the_drag_is_long_enough_makes_nothing() {
    let mut app = app(true);
    let (before, shown) = (steps(&app), layers(&app));
    press(&mut app, A, Modifiers::NONE);
    secondary_click(&mut app, A, Modifiers::NONE);
    move_to(&mut app, B, Modifiers::NONE);
    release(&mut app, B, Modifiers::NONE);
    assert_eq!(steps(&app), before, "no step");
    assert!(layers(&app) == shown, "the document is unchanged");
    assert!(app.ui.canvas_tool_menu.is_none(), "no menu opens");
}

/// Not measured with a modifier held: the drag goes on and its release makes the gradient, as before.
#[test]
fn with_a_modifier_held_the_right_press_leaves_the_drag_going() {
    let mut app = app(true);
    let before = steps(&app);
    drag_to_b(&mut app);
    secondary_click(&mut app, B, Modifiers::SHIFT);
    assert_eq!(steps(&app), before, "the right press makes nothing yet");
    release(&mut app, B, Modifiers::NONE);
    assert_eq!(steps(&app), before + 1, "the release makes the gradient");
}

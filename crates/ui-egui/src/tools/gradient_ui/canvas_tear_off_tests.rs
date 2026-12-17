//! #17498: a colour stop of a live gradient dragged off its line is kept at 99 px and removed at 100 px; dragged before
//! the start or past the end it clamps to 0 % or 100 % and is kept up to 95 px past the end, removed at 100 px. Either
//! way the drag is one "Move color stop" History state, and a gradient with two stops never loses one. Measured in the
//! reference application's test document at 100 % zoom: 800 × 600, the line drawn from (100, 300) to (700, 300).

use egui::Modifiers;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::testing::{frame, move_to, press, release, window};
use crate::state::Tool;
use photocraft_doc::LayerId;
use photocraft_engine::gradient_fill_cmds as cmds;

/// The reference's document at 100 % zoom with its Gradient Fill layer drawn from (100, 300) to (700, 300), its colour
/// stops at `stops` (locations 0..=1).
fn reference_document(stops: &[f64]) -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    window(&mut app, egui::vec2(1600.0, 1100.0));
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.run("view.actualPixels", json!({})).unwrap();
    app.ui.tool = Tool::Gradient;
    press(&mut app, [100.0, 300.0], Modifiers::NONE);
    release(&mut app, [700.0, 300.0], Modifiers::NONE);
    let layer = app.session.active().unwrap().active_layer.expect("the fill layer is active");
    let stops: Vec<Value> = stops.iter().map(|t| json!([t, [0.0, 0.0, 0.0, 1.0]])).collect();
    app.run(cmds::SET, json!({"layer": layer.0, "stops": stops})).unwrap();
    past_double_click(&mut app);
    (app, layer)
}

/// The colour stops' locations.
fn locations(app: &mut PhotocraftApp) -> Vec<f64> {
    let g = app.run(cmds::GET, json!({})).unwrap();
    g["stops"].as_array().unwrap().iter().map(|s| s[0].as_f64().unwrap()).collect()
}

fn states(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn label(app: &PhotocraftApp) -> Option<String> {
    app.session.active().unwrap().history.undo_label().map(str::to_string)
}

fn past_double_click(app: &mut PhotocraftApp) {
    for _ in 0..60 {
        frame(app);
    }
}

/// Drags the stop at 50 % (x 400 on the line) to `to`, through a point on the way so the drag starts.
fn drag_middle_stop(app: &mut PhotocraftApp, to: [f64; 2]) {
    press(app, [400.0, 300.0], Modifiers::NONE);
    move_to(app, [(400.0 + to[0]) / 2.0, (300.0 + to[1]) / 2.0], Modifiers::NONE);
    move_to(app, to, Modifiers::NONE);
    release(app, to, Modifiers::NONE);
    past_double_click(app);
}

#[test]
fn a_stop_dragged_off_the_line_is_kept_at_99_px_and_removed_at_100_px() {
    for (to, kept) in [([400.0, 399.0], true), ([400.0, 201.0], true), ([400.0, 400.0], false), ([400.0, 200.0], false)] {
        let (mut app, _) = reference_document(&[0.0, 0.5, 1.0]);
        let count = states(&app);
        drag_middle_stop(&mut app, to);
        let after = locations(&mut app);
        if kept {
            assert_eq!(after, vec![0.0, 0.5, 1.0], "dragged to {to:?}: the stop stays where it was on the line");
        } else {
            assert_eq!(after, vec![0.0, 1.0], "dragged to {to:?}: the stop is removed");
        }
        assert_eq!(states(&app), count + 1, "dragged to {to:?}: one History state");
        assert_eq!(label(&app).as_deref(), Some("Move color stop"), "dragged to {to:?}");
    }
}

#[test]
fn a_stop_dragged_past_an_end_clamps_there_up_to_95_px_and_is_removed_at_100_px() {
    for (to, kept) in [([795.0, 300.0], Some(1.0)), ([5.0, 300.0], Some(0.0)), ([800.0, 300.0], None), ([0.0, 300.0], None)] {
        let (mut app, _) = reference_document(&[0.0, 0.5, 1.0]);
        let count = states(&app);
        drag_middle_stop(&mut app, to);
        let after = locations(&mut app);
        match kept {
            Some(at) => {
                assert_eq!(after.len(), 3, "dragged to {to:?}: the stop is kept: {after:?}");
                assert_eq!(after.iter().filter(|t| **t == at).count(), 2, "dragged to {to:?}: it clamps to the end: {after:?}");
            }
            None => assert_eq!(after, vec![0.0, 1.0], "dragged to {to:?}: the stop is removed"),
        }
        assert_eq!(states(&app), count + 1, "dragged to {to:?}: one History state");
        assert_eq!(label(&app).as_deref(), Some("Move color stop"), "dragged to {to:?}");
    }
}

#[test]
fn a_gradient_with_two_stops_keeps_both_however_far_one_is_dragged() {
    let (mut app, _) = reference_document(&[0.25, 0.75]);
    // The stop at 25 % sits at x 250 on the line.
    press(&mut app, [250.0, 300.0], Modifiers::NONE);
    move_to(&mut app, [250.0, 400.0], Modifiers::NONE);
    move_to(&mut app, [250.0, 500.0], Modifiers::NONE);
    release(&mut app, [250.0, 500.0], Modifiers::NONE);
    assert_eq!(locations(&mut app).len(), 2, "the two-stop minimum keeps the stop");
}

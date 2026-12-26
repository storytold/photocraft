//! #18332: once the pointer has moved during an Art History Brush press, new strokes start about
//! ten times as often, moving or held, until release; how many depends on the time held, not on
//! how many moves arrive, and a pointer event at the press point itself keeps the slow rate.

use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;
use crate::stroke_timing_tests::{button, harness, move_to};

/// The canvas with the Art History Brush (Area 50, a 20 px tip) over a black fill; its source,
/// the open state, is white.
fn art_history() -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = harness();
    let app = h.state_mut();
    app.run("tools.setColors", json!({"foreground": [0.0, 0.0, 0.0, 1.0]})).unwrap();
    app.run("edit.fill", json!({"contents": "foreground"})).unwrap();
    app.run("tools.setBrush", json!({"brush": {"size": 20.0, "hardness": 1.0}})).unwrap();
    app.ui.tool = Tool::ArtHistoryBrush;
    app.ui.tool_options.art_history_area = 50.0;
    h.run_steps(1);
    h
}

/// The points of the last committed `paint.artHistoryBrush`: the drag's and one per new stroke.
fn committed(h: &Harness<'static, Box<PhotocraftApp>>) -> usize {
    let (_, p) = h.state().session.journal.iter().rev().find(|(id, _)| id == "paint.artHistoryBrush").cloned().unwrap();
    p["points"].as_array().unwrap().len()
}

/// Press at (100, 50), run `during` (frames of a quarter second each), release where it ends.
fn press(during: impl FnOnce(&mut Harness<'static, Box<PhotocraftApp>>) -> f32) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = art_history();
    move_to(&mut h, 100.0, 50.0);
    button(&mut h, 100.0, 50.0, true);
    let x = during(&mut h);
    button(&mut h, x, 50.0, false);
    h.run_steps(2);
    h
}

/// The same second held still, without a move.
fn still() -> usize {
    committed(&press(|h| {
        h.run_steps(5);
        100.0
    }))
}

#[test]
fn a_move_starts_the_fast_rate_until_release_and_the_time_held_sets_the_count() {
    let slow = still();
    assert!(slow > 10, "a hold starts new strokes at the slow rate: {slow}");
    // One move of a pixel and back: still at the press point, the rate stays fast.
    let back = committed(&press(|h| {
        move_to(h, 101.0, 50.0);
        move_to(h, 100.0, 50.0);
        h.run_steps(3);
        100.0
    }));
    assert!(back > 5 * slow, "back at the press point and still, the rate stays fast: {back} vs {slow}");
    // The same time after the first move, with a move every frame.
    let many = committed(&press(|h| {
        for i in 0..5 {
            move_to(h, if i % 2 == 0 { 101.0 } else { 102.0 }, 50.0);
        }
        101.0
    }));
    let (lo, hi) = (back.min(many) as f64, back.max(many) as f64);
    assert!(hi < 1.3 * lo, "two moves and five moves over the same time start about as many strokes: {back} vs {many}");
    let same = committed(&press(|h| {
        for _ in 0..5 {
            move_to(h, 100.0, 50.0);
        }
        100.0
    }));
    assert!(same < 2 * slow, "events without a position change do not switch to the fast rate: {same} vs {slow}");
}

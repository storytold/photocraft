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

fn steps(h: &Harness<'static, Box<PhotocraftApp>>) -> usize {
    h.state().session.documents()[0].history.past_len()
}

/// Pixels the white source restored over the black fill.
fn restored(h: &Harness<'static, Box<PhotocraftApp>>) -> usize {
    let s = h.state().session.documents()[0].doc.layers[0].surface().unwrap();
    (0..100).flat_map(|y| (0..200).map(move |x| (x, y))).filter(|&(x, y)| s.rgba(x, y)[0] > 0.5).count()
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
fn a_one_pixel_move_makes_the_held_second_start_about_ten_times_as_many_strokes() {
    let slow = still();
    assert!(slow > 10, "a held second starts new strokes at the slow rate: {slow}");
    let fast = committed(&press(|h| {
        move_to(h, 101.0, 50.0);
        h.run_steps(4);
        101.0
    }));
    assert!(fast > 5 * slow, "after a 1 px move the held second starts far more strokes: {fast} vs {slow}");
}

#[test]
fn the_fast_rate_lasts_until_release_also_back_at_the_press_point() {
    let slow = still();
    let back = committed(&press(|h| {
        move_to(h, 101.0, 50.0);
        move_to(h, 100.0, 50.0);
        h.run_steps(3);
        100.0
    }));
    assert!(back > 5 * slow, "back at the press point and still, the rate stays fast: {back} vs {slow}");
}

#[test]
fn the_strokes_follow_the_time_held_not_the_number_of_moves() {
    // The same second after the first move: one move and a still hold, or a move every frame.
    let one = committed(&press(|h| {
        move_to(h, 101.0, 50.0);
        h.run_steps(4);
        101.0
    }));
    let many = committed(&press(|h| {
        for i in 0..5 {
            move_to(h, if i % 2 == 0 { 101.0 } else { 102.0 }, 50.0);
        }
        101.0
    }));
    let (lo, hi) = (one.min(many) as f64, one.max(many) as f64);
    assert!(hi < 1.3 * lo, "one move and five moves over the same time start about as many strokes: {one} vs {many}");
}

#[test]
fn a_pointer_event_at_the_press_point_keeps_the_slow_rate() {
    let slow = still();
    let same = committed(&press(|h| {
        for _ in 0..5 {
            move_to(h, 100.0, 50.0);
        }
        100.0
    }));
    assert!(same < 2 * slow, "events without a position change do not switch to the fast rate: {same} vs {slow}");
}

#[test]
fn the_fast_press_is_one_art_history_brush_state() {
    let mut h = art_history();
    let before = steps(&h);
    move_to(&mut h, 100.0, 50.0);
    button(&mut h, 100.0, 50.0, true);
    move_to(&mut h, 101.0, 50.0);
    h.run_steps(4);
    button(&mut h, 101.0, 50.0, false);
    h.run_steps(2);
    assert!(restored(&h) > 0, "the press painted");
    assert_eq!(steps(&h), before + 1, "the whole press is one state");
    assert_eq!(h.state().session.documents()[0].history.undo_label(), Some("Art History Brush"));
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(restored(&h), 0, "one undo takes the whole press back");
}

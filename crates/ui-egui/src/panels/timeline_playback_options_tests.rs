//! #32235: the transport's gear opens the playback options, with Loop Playback (off by default). Off, playback stops
//! on the last frame; on, it starts again from the first (`late_passes_skip_frames_and_playback_wraps_at_the_end`).

use super::*;
use egui::vec2;
use egui_kittest::{Harness, kittest::Queryable as _};

type H = Harness<'static, Box<PhotocraftApp>>;

/// The panel over a document with a timeline of 10 frames at 10 fps, each pass `dt` seconds after the one before.
fn panel(dt: f32) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 100, "height": 80})).unwrap();
    app.run("timeline.create", json!({"duration": 10, "fps": 10.0})).unwrap();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1000.0, 700.0)).with_step_dt(dt).build_ui_state(|ui, app| body(app, ui), app);
    h.run_steps(2);
    h
}

fn frame(h: &H) -> u64 {
    h.state().session.active().unwrap().doc.timeline.as_ref().unwrap().current as u64
}

/// Presses Play and lets `passes` passes run.
fn play_for(h: &mut H, passes: usize) -> Vec<u64> {
    h.get_by_label(TransportWords::default().play_stop.as_str()).click();
    (0..passes)
        .map(|_| {
            h.step();
            frame(h)
        })
        .collect()
}

#[test]
fn the_gear_opens_loop_playback_by_keyboard_without_a_history_step() {
    let mut h = panel(0.01);
    let doc = |h: &H| {
        let d = h.state().session.active().unwrap();
        (d.history.entries().len(), d.is_dirty())
    };
    let before = doc(&h);
    assert!(!h.state().ui.timeline.loop_playback, "Loop Playback is off by default");
    assert!(h.query_by_label("Loop Playback").is_none(), "the popover starts closed");

    // The gear sits in the transport row, after the transport's buttons.
    let gear = h.get_by_label("Playback Options").rect();
    let stop = h.get_by_label("Stop").rect();
    assert!(gear.center().x > stop.center().x, "after Stop: {gear:?} {stop:?}");
    assert!(stop.y_range().contains(gear.center().y), "on the transport's row: {gear:?} {stop:?}");

    // Space on the focused gear opens the popover, and the focus moves to its check box.
    h.get_by_label("Playback Options").focus();
    h.run_steps(2);
    h.key_press(egui::Key::Space);
    h.run_steps(3);
    assert!(h.get_by_label("Loop Playback").is_focused(), "the focus moves into the popover");
    // No Resolution list: the canvas has no smaller playback picture for it to choose.
    assert!(h.query_by_label_contains("Resolution").is_none());

    // Space checks Loop Playback; again unchecks it; a third time checks it.
    h.key_press(egui::Key::Space);
    h.run_steps(2);
    assert!(h.state().ui.timeline.loop_playback);
    h.key_press(egui::Key::Space);
    h.run_steps(2);
    assert!(!h.state().ui.timeline.loop_playback);
    h.key_press(egui::Key::Space);
    h.run_steps(2);
    assert!(h.state().ui.timeline.loop_playback);

    // Escape closes it, and the focus goes back to the gear.
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.query_by_label("Loop Playback").is_none(), "Escape closed the popover");
    assert!(h.get_by_label("Playback Options").is_focused());
    assert!(h.state().ui.timeline.loop_playback, "the setting stays");

    assert_eq!(doc(&h), before, "no history step, and the document is not marked as changed");
    // An app setting: the UI state saves it.
    assert_eq!(serde_json::to_value(&h.state().ui).unwrap()["timeline"]["loop_playback"], true);
}

#[test]
fn without_loop_playback_playback_stops_on_the_last_frame() {
    // Three frames per pass: the 10 frames are over well before 12 passes.
    let mut h = panel(0.3);
    let seen = play_for(&mut h, 12);
    assert!(!h.state().ui.timeline.playing(), "playback stopped: {seen:?}");
    assert_eq!(frame(&h), 9, "on the last frame: {seen:?}");
    assert!(seen.is_sorted(), "and never went back to the start: {seen:?}");

    // Play on the last frame plays from the first again.
    let seen = play_for(&mut h, 2);
    assert!(h.state().ui.timeline.playing(), "{seen:?}");
    assert!(seen.last().is_some_and(|at| *at < 9), "it started over: {seen:?}");
}

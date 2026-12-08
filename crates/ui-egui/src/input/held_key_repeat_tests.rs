//! A held key's repeats (#21267): the brush size keys step again on each repeat, other commands run once.

use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use serde_json::json;

use super::tests::{app_harness, tap};
use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

fn harness() -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    testing::still_clock(&mut app);
    app.run("file.new", json!({"width": 120, "height": 60, "background": "white"})).unwrap();
    crate::tool_memory::select(&mut app, Tool::Brush);
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.run("tools.setColors", json!({"foreground": "#ff0000", "background": "#0000ff"})).unwrap();
    app.run("tools.setBrush", json!({"brush": {"size": 20, "hardness": 0.5}})).unwrap();
    app_harness(app)
}

/// The OS repeats [`hold`] sends after the press.
const REPEATS: usize = 3;

/// Holds `key` down for its press and [`REPEATS`] OS repeats, a frame each, then lets it go.
fn hold(h: &mut Harness<'_, Box<PhotocraftApp>>, key: Key) {
    h.event(Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    for _ in 0..REPEATS {
        h.event(Event::Key { key, physical_key: None, pressed: true, repeat: true, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.event(Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE });
    h.run_steps(3);
}

/// The brush size after `taps` separate taps of `key` from the start brush.
fn size_after_taps(key: Key, taps: usize) -> f32 {
    let mut h = harness();
    for _ in 0..taps {
        tap(&mut h, key, Modifiers::NONE);
    }
    h.state().session.tools.brush.size
}

#[test]
fn a_held_bracket_key_keeps_stepping_the_brush_size() {
    // The press and each repeat step once, as that many taps do, so a lost repeat leaves the brush short of them.
    for key in [Key::CloseBracket, Key::OpenBracket] {
        let mut held = harness();
        hold(&mut held, key);
        let size = held.state().session.tools.brush.size;
        assert_ne!(size, size_after_taps(key, 1), "the repeats of a held {key:?} step it past one tap");
        assert_eq!(size, size_after_taps(key, 1 + REPEATS), "a held {key:?} steps once for its press and once per repeat");
    }
}

#[test]
fn a_held_key_of_another_command_runs_it_once() {
    let mut h = harness();
    let background = h.state().session.tools.background;
    hold(&mut h, Key::X);
    assert_eq!(h.state().session.tools.foreground, background, "the press swapped the colours and no repeat swapped them back");
}

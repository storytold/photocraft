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

/// Holds `key` down for its press and three OS repeats, a frame each, then lets it go.
fn hold(h: &mut Harness<'_, Box<PhotocraftApp>>, key: Key) {
    h.event(Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    for _ in 0..3 {
        h.event(Event::Key { key, physical_key: None, pressed: true, repeat: true, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.event(Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE });
    h.run_steps(3);
}

#[test]
fn a_held_bracket_key_keeps_stepping_the_brush_size() {
    let mut tapped = harness();
    tap(&mut tapped, Key::CloseBracket, Modifiers::NONE);
    let once = tapped.state().session.tools.brush.size;
    assert!(once > 20.0, "a tap of ] grows the brush");

    let mut held = harness();
    hold(&mut held, Key::CloseBracket);
    assert!(held.state().session.tools.brush.size > once, "the repeats of a held ] grow it further");
    hold(&mut held, Key::OpenBracket);
    assert!(held.state().session.tools.brush.size < once, "the repeats of a held [ shrink it below one step");
}

#[test]
fn a_held_key_of_another_command_runs_it_once() {
    let mut h = harness();
    let background = h.state().session.tools.background;
    hold(&mut h, Key::X);
    assert_eq!(h.state().session.tools.foreground, background, "the press swapped the colours and no repeat swapped them back");
}

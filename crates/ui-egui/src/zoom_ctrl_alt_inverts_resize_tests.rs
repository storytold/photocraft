//! #18196: Ctrl+Alt++ / Ctrl+Alt+- step zoom like Zoom In / Zoom Out but invert Resize Windows to
//! Fit for that one zoom. The preference itself does not change.

use craft::keymap::CommandRef;
use craft::ui::canvas::ViewCommands;
use egui::{Event, InputState, Key, Modifiers};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::document_windows::{invert_resize_for_ctrl_alt_zoom, wants_wrap};
use crate::input::shortcut_dispatch::{command_rows, overrides};
use crate::state::View;

/// A view at `zoom`, asking for Fit Screen or Fill Screen when `fit` / `fill`.
fn view(zoom: f32, fit: bool, fill: bool) -> View {
    let pending = [(fit, ViewCommands::FitOnScreen), (fill, ViewCommands::FillScreen)]
        .into_iter()
        .filter_map(|(asked, command)| asked.then_some(craft::ui::canvas::ViewRequest::Place(command)))
        .collect();
    View { zoom, pending, ..View::default() }
}

fn key(key: Key, modifiers: Modifiers) -> Event {
    Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
}

fn input_with(events: Vec<Event>) -> InputState {
    let mut input = InputState::default();
    input.events = events;
    input
}

#[test]
fn ctrl_alt_zoom_inverts_whether_a_zoom_wraps_the_window() {
    let before = view(1.0, false, false);
    let after = view(2.0, false, false);
    // Preference on: a plain zoom wraps; Ctrl+Alt keeps the window size.
    assert!(wants_wrap(true, &before, &after));
    assert!(!wants_wrap(true ^ true, &before, &after));
    // Preference off: a plain zoom keeps the size; Ctrl+Alt wraps.
    assert!(!wants_wrap(false, &before, &after));
    assert!(wants_wrap(false ^ true, &before, &after));
}

#[test]
fn only_ctrl_alt_with_the_zoom_keys_asks_to_invert() {
    let cmd_alt = Modifiers { command: true, alt: true, ..Modifiers::NONE };
    for key_code in [Key::Equals, Key::Plus, Key::Minus] {
        assert!(invert_resize_for_ctrl_alt_zoom(&input_with(vec![key(key_code, cmd_alt)])), "{key_code:?}");
    }
    // Plain Zoom In / Zoom Out, Alt alone, and a non-zoom Ctrl+Alt key leave the preference alone.
    assert!(!invert_resize_for_ctrl_alt_zoom(&input_with(vec![key(Key::Equals, Modifiers::COMMAND)])));
    assert!(!invert_resize_for_ctrl_alt_zoom(&input_with(vec![key(Key::Minus, Modifiers::COMMAND)])));
    assert!(!invert_resize_for_ctrl_alt_zoom(&input_with(vec![key(Key::Equals, Modifiers::ALT)])));
    assert!(!invert_resize_for_ctrl_alt_zoom(&input_with(vec![key(Key::A, cmd_alt)])));
    // A wheel zoom with Ctrl+Alt held is not these keys.
    assert!(!invert_resize_for_ctrl_alt_zoom(&input_with(vec![Event::MouseWheel {
        source: egui::MouseWheelSource::Unknown,
        unit: egui::MouseWheelUnit::Line,
        delta: egui::vec2(0.0, 1.0),
        phase: egui::TouchPhase::Move,
        modifiers: cmd_alt,
    }])));
}

#[test]
fn ctrl_alt_zoom_bindings_reach_zoom_in_and_zoom_out() {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let rows = command_rows(&app);
    let bound = overrides(&app, &rows);
    let zoom_in = bound.get(&CommandRef::from(ViewCommands::ZoomIn).key()).expect("Zoom In overrides");
    let zoom_out = bound.get(&CommandRef::from(ViewCommands::ZoomOut).key()).expect("Zoom Out overrides");
    for key in ["Cmd+Alt+=", "Cmd+Alt++"] {
        assert!(zoom_in.iter().any(|bound| bound == key), "Zoom In missing {key}: {zoom_in:?}");
    }
    assert!(zoom_out.iter().any(|bound| bound == "Cmd+Alt+-"), "Zoom Out missing Cmd+Alt+-: {zoom_out:?}");
}

#[test]
fn inverting_a_zoom_leaves_the_resize_preference_unchanged() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 800, "height": 1200})).unwrap();
    app.session.prefs.edit(|p| p.general.zoom_resizes_windows = true);
    assert!(app.session.prefs().general.zoom_resizes_windows);
    // The wrap path XORs a one-shot invert; it must not write the preference.
    let _ = wants_wrap(app.session.prefs().general.zoom_resizes_windows ^ true, &view(1.0, false, false), &view(2.0, false, false));
    assert!(app.session.prefs().general.zoom_resizes_windows, "Ctrl+Alt zoom must not flip the stored preference");
    app.session.prefs.edit(|p| p.general.zoom_resizes_windows = false);
    let _ = wants_wrap(app.session.prefs().general.zoom_resizes_windows ^ true, &view(1.0, false, false), &view(2.0, false, false));
    assert!(!app.session.prefs().general.zoom_resizes_windows);
}

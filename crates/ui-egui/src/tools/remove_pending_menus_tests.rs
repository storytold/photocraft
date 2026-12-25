//! #33029: while Remove strokes wait, the menus and shortcuts that would change the image under them or drop them do
//! nothing; Undo, zoom and the brush size keep working, and Apply gives everything back.

use egui::{Key, Modifiers};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::canvas::{ToolEvent, tool_event};
use crate::menus::is_enabled;
use crate::state::Tool;

/// The document's history length and how many strokes wait.
fn state(app: &PhotocraftApp) -> (usize, usize) {
    (app.session.active().unwrap().history.past_len(), app.remove_pending.len())
}

#[test]
fn waiting_strokes_hold_the_menus_and_shortcuts_that_would_touch_them() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.ui.tool = Tool::Remove;
    app.ui.tool_options.remove_after_each_stroke = false;
    testing::shown(&mut app);
    let held = ["image.adjustments.invert", "layer.flattenImage", "select.all", "filter.blur.gaussianBlur", "edit.fill", "file.new", "view.newGuide"];
    assert!(held.iter().all(|id| is_enabled(&app, id)), "all run before a stroke waits");
    for y in [20.0, 40.0] {
        tool_event(&mut app, ToolEvent::Down { x: 12.0, y, pressure: 1.0 }, Modifiers::NONE);
        tool_event(&mut app, ToolEvent::Up { x: 40.0, y }, Modifiers::NONE);
    }
    let waiting = state(&app);
    assert_eq!(waiting.1, 2, "two strokes wait");

    for id in held {
        assert!(!is_enabled(&app, id), "{id} is grey");
    }
    for id in ["edit.undo", "file.save", "view.zoomIn", "window.panel.layers"] {
        assert!(is_enabled(&app, id), "{id} still runs");
    }
    // V picks Move, Shift+J steps to the next tool of Remove's own group, Q is Quick Mask.
    for (key, mods) in
        [(Key::I, Modifiers::COMMAND), (Key::A, Modifiers::COMMAND), (Key::V, Modifiers::NONE), (Key::J, Modifiers::SHIFT), (Key::Q, Modifiers::NONE)]
    {
        testing::key(&mut app, key, mods);
        assert_eq!((app.ui.tool, state(&app)), (Tool::Remove, waiting), "{mods:?} {key:?} changes nothing");
    }
    let size = app.session.tools.brush.size;
    testing::key(&mut app, Key::CloseBracket, Modifiers::NONE);
    assert!(app.session.tools.brush.size > size, "the size key still steps");
    testing::key(&mut app, Key::Z, Modifiers::COMMAND);
    assert_eq!(state(&app), (waiting.0, 1), "Undo takes back the last stroke");

    testing::key(&mut app, Key::Enter, Modifiers::NONE);
    assert_eq!(state(&app).1, 0, "Enter applies");
    assert!(held.iter().all(|id| is_enabled(&app, id)), "all run again");
    testing::key(&mut app, Key::V, Modifiers::NONE);
    assert_eq!(app.ui.tool, Tool::Move);
}

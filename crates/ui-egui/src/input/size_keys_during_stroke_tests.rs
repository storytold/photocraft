//! Brush size and hardness shortcuts during a captured primary stroke (#17735).

use egui::{Key, Modifiers};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{paint_tool, testing};
use crate::state::Tool;

const NONE: Modifiers = Modifiers::NONE;

const BRUSH_KEYS: [(Key, Modifiers); 4] =
    [(Key::OpenBracket, NONE), (Key::CloseBracket, NONE), (Key::OpenBracket, Modifiers::SHIFT), (Key::CloseBracket, Modifiers::SHIFT)];

/// White Background and a black layer above it.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    testing::still_clock(&mut app);
    app.run("file.new", json!({"width": 120, "height": 100, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#000000"})).unwrap();
    app.run("tools.setColors", json!({"foreground": "#ff0000"})).unwrap();
    app
}

fn select(app: &mut PhotocraftApp, tool: Tool) {
    crate::tool_memory::select(app, tool);
    crate::paint_mouse::sync_tool_brush(app);
    app.run("tools.setBrush", json!({"brush": {"size": 20, "hardness": 0.5, "smoothing": {"amount": 0.0}, "mixer": {"wet": 0.0}}})).unwrap();
    if tool == Tool::MixerBrush {
        app.run("brush.mixer.load", json!({})).unwrap();
    }
}

fn tip(app: &PhotocraftApp) -> (f32, f32) {
    (app.session.tools.brush.size, app.session.tools.brush.hardness)
}

#[test]
fn size_and_hardness_keys_are_dropped_during_primary_paint_strokes() {
    let mut app = app();
    for (tool, y) in [(Tool::Brush, 12.0), (Tool::Pencil, 37.0), (Tool::Eraser, 62.0), (Tool::MixerBrush, 87.0)] {
        select(&mut app, tool);
        let before = tip(&app);
        let steps = app.session.active().unwrap().history.past_len();
        testing::press(&mut app, [20.0, y], NONE);
        testing::move_to(&mut app, [60.0, y], NONE);
        assert_eq!(paint_tool::stroking(&app).expect("a captured stroke").tool, tool);
        let journal = app.session.journal.len();

        for (key, mods) in BRUSH_KEYS {
            testing::key(&mut app, key, mods);
            assert_eq!(tip(&app), before, "{tool:?}: {mods:?} {key:?} changed the held tip");
            assert_eq!(app.session.journal.len(), journal, "{tool:?}: the shortcut was recorded");
            assert_eq!(app.session.active().unwrap().history.past_len(), steps);
        }

        testing::release(&mut app, [95.0, y], NONE);
        assert!(paint_tool::stroking(&app).is_none());
        assert_eq!(tip(&app), before, "{tool:?}: a dropped key took effect after release");
        assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1, "{tool:?}: one stroke edit");
    }
}

#[test]
fn a_secondary_erase_stroke_does_not_take_the_brush_size_keys() {
    let mut app = app();
    app.run("prefs.set", json!({"path": "tools.rightClickWithPaintingTools", "value": "erase"})).unwrap();
    select(&mut app, Tool::Brush);
    testing::secondary_press(&mut app, [20.0, 30.0]);
    assert!(paint_tool::stroking(&app).expect("a captured right-erase stroke").erase);
    testing::key(&mut app, Key::CloseBracket, NONE);
    assert_eq!(tip(&app), (25.0, 0.5));
    testing::secondary_release(&mut app, [95.0, 30.0]);
    assert_eq!(tip(&app), (25.0, 0.5));
}

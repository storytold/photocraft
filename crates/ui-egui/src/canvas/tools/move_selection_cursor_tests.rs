//! #12572, as measured in the reference application: in New mode the pointer over the selection is the arrow with a
//! small dashed rectangle, for the marquees, the lassos and the Magic Wand; and a New-mode Magic Wand click beside the
//! canvas adds a "Deselect" History step each time, with or without a selection. Driven through the real canvas.

use craft::behavior::{Cursor, PaintedCursor, PointerGlyph};
use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

/// One tool per place that asks for this cursor: the marquees' and lassos' shared pass, with a drag tool and with the
/// click-driven Polygonal Lasso (#18116), and the Magic Wand's own selection drag (#16817).
#[test]
fn the_selection_tools_show_the_dashed_rectangle_arrow_over_the_selection_in_new_mode() {
    let moving = Some(Cursor::Painted(PaintedCursor::pointer_tool(PointerGlyph::Arrow, crate::icons::tool_icon(Tool::RectMarquee))));
    let mut h = harness(Tool::RectMarquee);
    h.state_mut().run("select.rect", json!({"x": 50, "y": 100, "width": 100, "height": 100})).unwrap();
    let mut at = |tool: Tool, x: f32, mods: Modifiers| {
        h.state_mut().ui.tool = tool;
        hover(&mut h, x, 150.0, mods);
        let cursor = h.state().canvas_tools.last_response.as_ref().and_then(|r| r.cursor.clone());
        assert!(cursor.is_some(), "{tool:?} asks for a cursor");
        cursor
    };
    for tool in [Tool::RectMarquee, Tool::PolygonLasso, Tool::MagicWand] {
        assert_eq!(at(tool, 100.0, Modifiers::NONE), moving, "{tool:?}: over the selection");
        assert_ne!(at(tool, 100.0, Modifiers::SHIFT), moving, "{tool:?}: Shift adds");
        assert_ne!(at(tool, 300.0, Modifiers::NONE), moving, "{tool:?}: outside it");
    }
}

fn click(app: &mut PhotocraftApp, p: [f64; 2], mods: Modifiers) {
    tool_event(app, ToolEvent::Down { x: p[0], y: p[1], pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Up { x: p[0], y: p[1] }, mods);
}

fn history(app: &PhotocraftApp) -> (usize, Option<String>) {
    let entries = app.session.active().unwrap().history.entries();
    (entries.len(), entries.last().map(ToString::to_string))
}

#[test]
fn a_new_mode_wand_click_beside_the_canvas_records_deselect_every_time() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.sync_views();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    app.ui.tool = Tool::MagicWand;
    let (before, _) = history(&app);
    // The first click clears the selection; the others find nothing selected. Left and right of the canvas;
    // the first one well below the selection, whose task bar hangs centred under it and past the canvas's left edge.
    for (n, at) in [[-30.0, 250.0], [430.0, 50.0], [-30.0, 50.0]].into_iter().enumerate() {
        click(&mut app, at, Modifiers::NONE);
        assert_eq!(history(&app), (before + n + 1, Some("Deselect".to_owned())), "click {n}");
        assert!(app.session.active().unwrap().doc.selection.is_none(), "click {n}: nothing is selected");
        assert!(!app.ui.status_error, "click {n}: {}", app.ui.status);
        assert!(crate::dialogs::alerts::alerts(&app).is_empty(), "click {n}: no alert");
    }
}

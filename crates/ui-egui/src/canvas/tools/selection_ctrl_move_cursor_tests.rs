//! ⌘ (Ctrl on Windows) with a selection tool outside the selection, or with none, hands the press to the temporary
//! Move tool, so the pointer is the Move tool's cursor; ⌘+Alt the move-duplicate cursor the selection shows inside
//! (#19882). Inside the selection ⌘ keeps the scissors (the Magnetic Lasso its own cursor: it has no selection cursors
//! inside yet), and releasing ⌘ brings the tool's cursor back.
//! Driven through real egui input on the real canvas; the assertions read the cursor the tool asked the tool host for.

use craft::behavior::{Cursor, CursorBadge, CursorIcon, PaintedCursor};
use egui::Modifiers;
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

/// The cursor the tool host was asked for at document point (`x`, `y`) with `mods` held. The harness's guide is at
/// x = 200, so no point here is on it.
fn cursor_at(h: &mut Harness<'static, Box<PhotocraftApp>>, x: f32, y: f32, mods: Modifiers) -> Option<Cursor> {
    hover(h, x, y, mods);
    h.state().canvas_tools.last_response.as_ref().and_then(|r| r.cursor.clone())
}

/// The Move tool's own cursor over the canvas.
fn move_tools_cursor() -> Option<Cursor> {
    let cursor = cursor_at(&mut harness(Tool::Move), 100.0, 150.0, Modifiers::NONE);
    assert!(cursor.is_some(), "the Move tool asks for a cursor");
    cursor
}

const TOOLS: [Tool; 4] = [Tool::Lasso, Tool::MagneticLasso, Tool::RectMarquee, Tool::EllipseMarquee];

/// The selection over 50..150 × 50..150; (100, 100) is inside it, (300, 220) outside.
fn selected(tool: Tool) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = harness(tool);
    h.state_mut().run("select.rect", json!({"x": 50, "y": 50, "width": 100, "height": 100})).unwrap();
    h.run_steps(2);
    h
}

/// The cursors at (`x`, `y`) without ⌘, with ⌘, ⌘+Shift and ⌘+Alt, and after ⌘ is released.
fn cursors(h: &mut Harness<'static, Box<PhotocraftApp>>, x: f32, y: f32) -> [Option<Cursor>; 5] {
    [
        cursor_at(h, x, y, Modifiers::NONE),
        cursor_at(h, x, y, Modifiers::COMMAND),
        cursor_at(h, x, y, Modifiers::COMMAND | Modifiers::SHIFT),
        cursor_at(h, x, y, Modifiers::COMMAND | Modifiers::ALT),
        cursor_at(h, x, y, Modifiers::NONE),
    ]
}

#[test]
fn command_with_no_selection_shows_the_move_tools_cursor() {
    let mover = move_tools_cursor();
    // The move-duplicate cursor: ⌘+Alt inside a selection.
    let duplicate = cursor_at(&mut selected(Tool::Lasso), 100.0, 100.0, Modifiers::COMMAND | Modifiers::ALT);
    assert_ne!(duplicate, mover, "⌘+Alt duplicates rather than moves");
    for tool in TOOLS {
        let [own, cmd, cmd_shift, cmd_alt, released] = cursors(&mut harness(tool), 300.0, 220.0);
        assert_ne!(own, mover, "{tool:?}: without ⌘ the tool's own cursor");
        assert_eq!(cmd, mover, "{tool:?}, ⌘: the Move tool's cursor");
        assert_eq!(cmd_shift, mover, "{tool:?}, ⌘+Shift: the Move tool's cursor");
        assert_eq!(cmd_alt, duplicate, "{tool:?}, ⌘+Alt: the move-duplicate cursor");
        assert_eq!(released, own, "{tool:?}: releasing ⌘ brings the tool's cursor back");
    }
}

#[test]
fn command_outside_the_selection_shows_the_move_tools_cursor_and_inside_the_tools_own() {
    let mover = move_tools_cursor();
    for tool in TOOLS {
        let mut h = selected(tool);
        let duplicate = cursor_at(&mut h, 100.0, 100.0, Modifiers::COMMAND | Modifiers::ALT);
        let inside = cursor_at(&mut h, 100.0, 100.0, Modifiers::COMMAND);
        assert_ne!(inside, mover, "{tool:?}, ⌘ inside: not the Move tool's cursor");
        let [own, cmd, cmd_shift, cmd_alt, released] = cursors(&mut h, 300.0, 220.0);
        assert_ne!(own, mover, "{tool:?}: without ⌘ the tool's own cursor");
        assert_eq!(cmd, mover, "{tool:?}, ⌘ outside: the Move tool's cursor");
        assert_eq!(cmd_shift, mover, "{tool:?}, ⌘+Shift outside: the Move tool's cursor");
        // The Magnetic Lasso has no selection cursors inside yet (its own item, not this one), so only the others show
        // the scissors and the move-duplicate cursor there.
        if tool != Tool::MagneticLasso {
            let scissors = Some(Cursor::from(PaintedCursor::badged(CursorIcon::Default, CursorBadge::Scissors)));
            assert_eq!(inside, scissors, "{tool:?}, ⌘ inside: the scissors stay");
            assert_eq!(cmd_alt, duplicate, "{tool:?}, ⌘+Alt outside: the move-duplicate cursor shown inside");
        }
        assert_ne!(cmd_alt, mover, "{tool:?}, ⌘+Alt outside duplicates rather than moves");
        assert_eq!(released, own, "{tool:?}: releasing ⌘ brings the tool's cursor back");
    }
}

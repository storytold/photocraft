//! ⌘ (Ctrl on Windows) with a selection tool outside the selection, or with none, hands the press to the temporary
//! Move tool, so the pointer is the Move tool's cursor; ⌘+Alt the move-duplicate cursor the selection shows inside
//! (#19882; the Polygonal Lasso #20372). Inside the selection ⌘ shows Move when the adjustment layer itself
//! is targeted (#29255). On a pixel layer, ⌘ keeps the selection tool's cursor, and releasing ⌘ brings the
//! tool's unmodified cursor back.
//! Driven through real egui input on the real canvas; the assertions read the cursor the tool asked the tool host for.

use craft::behavior::{Cursor, CursorBadge, CursorIcon, PaintedCursor};
use egui::{Modifiers, PointerButton};
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover, screen};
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

const TOOLS: [Tool; 5] = [Tool::Lasso, Tool::PolygonLasso, Tool::MagneticLasso, Tool::RectMarquee, Tool::EllipseMarquee];

/// The selection over 50..150 × 50..150; (100, 100) is inside it, (300, 220) outside.
fn select_rectangle(h: &mut Harness<'static, Box<PhotocraftApp>>) {
    h.state_mut().run("select.rect", json!({"x": 50, "y": 50, "width": 100, "height": 100})).unwrap();
    h.run_steps(2);
}

fn selected(tool: Tool) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = harness(tool);
    select_rectangle(&mut h);
    h
}

fn selected_adjustment(tool: Tool) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = harness(tool);
    h.state_mut().session.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    // Creating the layer from a selection would consume the selection to make its mask.
    select_rectangle(&mut h);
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

#[test]
fn plain_command_inside_an_adjustment_selection_shows_move_for_each_selection_tool() {
    let mover = move_tools_cursor();
    let mut h = selected_adjustment(Tool::RectMarquee);
    for tool in TOOLS.into_iter().chain([Tool::SingleRowMarquee, Tool::SingleColumnMarquee, Tool::MagicWand]) {
        h.state_mut().ui.tool = tool;
        let [own, cmd, shift, alt, released] = cursors(&mut h, 100.0, 100.0);
        assert_eq!(cmd, mover, "{tool:?}, ⌘ inside moves the whole adjustment");
        assert_ne!(shift, mover, "{tool:?}, ⌘+Shift keeps the selection cursor");
        assert_ne!(alt, mover, "{tool:?}, ⌘+Alt keeps the selection cursor");
        assert_ne!(own, mover, "{tool:?}: without ⌘ the tool keeps its cursor");
        assert_eq!(released, own, "{tool:?}: releasing ⌘ brings the tool's cursor back");
    }
}

#[test]
fn command_inside_an_adjustment_selection_keeps_the_mask_channel_and_floating_cursors() {
    let mut h = selected_adjustment(Tool::RectMarquee);
    let scissors = Some(Cursor::from(PaintedCursor::badged(CursorIcon::Default, CursorBadge::Scissors)));
    let app = h.state_mut();
    app.ui.mask_target = true;
    app.sync_mask_targets();
    assert_eq!(cursor_at(&mut h, 100.0, 100.0, Modifiers::COMMAND), scissors, "targeted layer mask");

    let app = h.state_mut();
    app.run("channel.new", json!({"name": "Alpha", "fill": "white"})).unwrap();
    app.run("channel.target", json!({"channel": {"alpha": 0}})).unwrap();
    assert_eq!(cursor_at(&mut h, 100.0, 100.0, Modifiers::COMMAND), scissors, "targeted alpha channel");

    let app = h.state_mut();
    app.run("channel.target", json!({"channel": "composite"})).unwrap();
    app.run("select.float", json!({"target": "mask"})).unwrap();
    app.ui.mask_target = false;
    app.sync_mask_targets();
    assert_eq!(cursor_at(&mut h, 100.0, 100.0, Modifiers::COMMAND), Some(Cursor::System(CursorIcon::Default)), "floating piece");
}

/// A click at document point (`x`, `y`): the Polygonal Lasso's first point, which opens its outline.
fn click(h: &mut Harness<'static, Box<PhotocraftApp>>, x: f32, y: f32) {
    let pos = screen(h, x, y);
    h.event(egui::Event::PointerMoved(pos));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(1);
}

#[test]
fn command_with_a_polygon_outline_open_shows_the_lassos_close_cursor() {
    let mover = move_tools_cursor();
    let mut h = harness(Tool::PolygonLasso);
    click(&mut h, 250.0, 200.0);
    // With the outline open ⌘ does not hand the press to the Move tool: a ⌘-click closes the outline, so the lasso
    // shows its own cursor with the close badge (#20370).
    let own = cursor_at(&mut h, 300.0, 220.0, Modifiers::NONE);
    let cmd = cursor_at(&mut h, 300.0, 220.0, Modifiers::COMMAND);
    let Some(Cursor::Painted(PaintedCursor::PointerTool { pointer, icon, .. })) = own.clone() else {
        panic!("the Polygonal Lasso's own cursor is its pointer with its icon, got {own:?}");
    };
    let close = Some(Cursor::from(PaintedCursor::pointer_tool_badged(pointer, icon, Some(CursorBadge::Close))));
    assert_ne!(cmd, mover, "⌘ with an outline open: not the Move tool's cursor");
    assert_eq!(cmd, close, "⌘ with an outline open: the Polygonal Lasso's close cursor");
}

#[test]
fn command_click_inside_an_adjustment_selection_closes_the_polygon_outline() {
    let mut h = selected_adjustment(Tool::PolygonLasso);
    click(&mut h, 250.0, 200.0);
    click(&mut h, 250.0, 100.0);

    let own = cursor_at(&mut h, 300.0, 220.0, Modifiers::NONE);
    let Some(Cursor::Painted(PaintedCursor::PointerTool { pointer, icon, .. })) = own else {
        panic!("the Polygonal Lasso's own cursor is its pointer with its icon, got {own:?}");
    };
    let close = Some(Cursor::from(PaintedCursor::pointer_tool_badged(pointer, icon, Some(CursorBadge::Close))));
    assert_eq!(cursor_at(&mut h, 100.0, 100.0, Modifiers::COMMAND), close, "⌘ inside the selection offers to close the polygon");

    let pos = screen(&h, 100.0, 100.0);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::COMMAND });
        h.run_steps(1);
    }
    assert!(!h.state().canvas_tools.selection.outline_open(), "⌘-click closes the outline on its canvas");
    let selection = h.state().session.active().unwrap().doc.selection.as_ref().unwrap();
    assert!(selection.sample_channel(220, 130, 0) > 0.0, "the polygon was selected beyond the original rectangle");
}

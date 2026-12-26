//! #16597: ⇧ while dragging a direction handle with ⌥ held (Direct Selection's ⌥, the Pen's ⌥ on a finished path: both are
//! the temporary Convert Point tool) locks the handle onto a 45° step about its anchor keeping the drag's x component,
//! as the Convert Point tool's own ⇧ drag does (#12739). Without ⇧, and for the plain Direct Selection handle drag (⌥ not
//! held, not measured), the drag stays as it was. The framework already turns a ⇧ handle drag itself, keeping the
//! SHORTER offset on a diagonal, so the tests drag where that turn and the lock differ.

use egui::Modifiers;
use photocraft_geom::Point;

use super::convert_point_shift_tests::{app, close, drag, knot, p, steps};
use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

/// The corner path's end anchor (600,100) with its in-handle (500,200) shown by a Direct Selection click (a ⌘-click in the
/// Pen and Convert Point), in `tool`.
fn with_shown_handles(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = app(tool);
    let mods = if tool == Tool::DirectSelection { Modifiers::NONE } else { Modifiers::COMMAND };
    testing::click(&mut app, [600.0, 100.0], mods);
    assert_eq!(app.ui.direct_selection.anchors, vec![[2, 1]], "the click shows the handles");
    app
}

/// Whether `handle` is on a diagonal 45° step about `anchor` that keeps the x the pointer moved the handle to.
fn locked_keeping_x(anchor: Point, handle: Point, pointer_x: f64) -> bool {
    (handle.x - pointer_x).abs() < 1e-3 && ((handle.x - anchor.x).abs() - (handle.y - anchor.y).abs()).abs() < 1e-3
}

/// Drags that in-handle to (660,125) with `mods`: (+60,+25) about the anchor, where the lock keeps x and the framework's
/// turn keeps the shorter offset.
fn drag_in_handle(tool: Tool, mods: Modifiers) -> (Box<PhotocraftApp>, usize) {
    let mut app = with_shown_handles(tool);
    let n = steps(&app);
    drag(&mut app, [500.0, 200.0], [660.0, 125.0], mods);
    let added = steps(&app) - n;
    (app, added)
}

#[test]
fn alt_shift_handle_drag_in_direct_selection_locks_the_angle() {
    let (app, added) = drag_in_handle(Tool::DirectSelection, Modifiers::ALT | Modifiers::SHIFT);
    let k = knot(&app, 2, 1);
    assert!(locked_keeping_x(k.anchor, k.in_ctrl, 660.0), "the handle is on a 45° step and keeps the pointer's x: {k:?}");
    assert!(close(k.out_ctrl, p(600.0, 100.0)), "the opposite handle is unchanged: {k:?}");
    assert_eq!(added, 1, "one history step");
}

#[test]
fn alt_shift_handle_drag_with_the_pen_on_a_finished_path_locks_the_angle() {
    let (app, added) = drag_in_handle(Tool::Pen, Modifiers::ALT | Modifiers::SHIFT);
    let k = knot(&app, 2, 1);
    assert!(locked_keeping_x(k.anchor, k.in_ctrl, 660.0), "the handle is on a 45° step and keeps the pointer's x: {k:?}");
    assert!(close(k.out_ctrl, p(600.0, 100.0)), "the opposite handle is unchanged: {k:?}");
    assert_eq!(added, 1, "one history step");
}

#[test]
fn alt_handle_drag_without_shift_stays_under_the_pointer() {
    for tool in [Tool::DirectSelection, Tool::Pen] {
        let (app, added) = drag_in_handle(tool, Modifiers::ALT);
        let k = knot(&app, 2, 1);
        assert!(close(k.in_ctrl, p(660.0, 125.0)), "{tool:?}: the handle follows the pointer: {k:?}");
        assert_eq!(added, 1, "{tool:?}: one history step");
    }
}

#[test]
fn shift_pressed_after_the_drag_started_takes_effect_from_then_on() {
    let mut app = with_shown_handles(Tool::DirectSelection);
    testing::press(&mut app, [500.0, 200.0], Modifiers::ALT);
    testing::move_to(&mut app, [580.0, 160.0], Modifiers::ALT);
    testing::move_to(&mut app, [660.0, 125.0], Modifiers::ALT | Modifiers::SHIFT);
    testing::release(&mut app, [660.0, 125.0], Modifiers::ALT | Modifiers::SHIFT);
    let k = knot(&app, 2, 1);
    assert!(locked_keeping_x(k.anchor, k.in_ctrl, 660.0), "⇧ held at the end locks the handle: {k:?}");
}

#[test]
fn a_plain_direct_selection_handle_drag_does_not_take_the_convert_point_lock() {
    let (app, _) = drag_in_handle(Tool::DirectSelection, Modifiers::SHIFT);
    let k = knot(&app, 2, 1);
    assert!(!locked_keeping_x(k.anchor, k.in_ctrl, 660.0), "⇧ without ⌥ is not the Convert Point lock: {k:?}");
}

#[test]
fn an_alt_shift_handle_drag_with_the_add_anchor_point_tool_does_not_take_the_lock() {
    let (app, _) = drag_in_handle(Tool::AddAnchorPoint, Modifiers::ALT | Modifiers::SHIFT);
    let k = knot(&app, 2, 1);
    assert!(!locked_keeping_x(k.anchor, k.in_ctrl, 660.0), "the tool's handle drag was not measured and keeps its own turn: {k:?}");
}

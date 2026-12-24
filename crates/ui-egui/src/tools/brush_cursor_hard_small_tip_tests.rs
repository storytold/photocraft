//! #28576: under Normal Brush Tip a round tip shows as the small-tip crosshair while its nominal diameter is under 5 points
//! on screen, and as its ring from 5 on, whatever its hardness. The sizes are the reference application's, measured at
//! 100 % display scaling. Driven through real egui input on the real canvas.

use craft::behavior::{Cursor, PaintedCursor};
use egui::Modifiers;

use super::brush_cursor_small_tip_limit_tests::is_small;
use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

#[test]
fn a_hard_normal_tip_switches_by_its_diameter_on_screen() {
    let mut h = harness(Tool::Brush);
    for (zoom, size, small) in
        [(1.0, 3.0, true), (1.0, 4.0, true), (1.0, 5.0, false), (0.5, 6.0, true), (0.5, 8.0, true), (0.5, 10.0, false), (3.0, 1.0, true), (3.0, 2.0, false)]
    {
        assert_eq!(is_small(&mut h, "normalTip", size, 1.0, zoom), small, "{size} px at zoom {zoom}");
    }
}

#[test]
fn the_remove_tool_follows_the_limit_and_marks_its_ring() {
    let mut h = harness(Tool::Remove);
    assert!(is_small(&mut h, "normalTip", 3.0, 1.0, 1.0), "3 px: the small-tip crosshair");
    assert!(!is_small(&mut h, "normalTip", 5.0, 1.0, 1.0), "5 px: the ring");
    let cursor = h.state().canvas_tools.last_response.as_ref().and_then(|response| response.cursor.clone());
    assert!(matches!(cursor, Some(Cursor::Painted(PaintedCursor::Circle { centre: true, .. }))), "the ring keeps its centre mark: {cursor:?}");
}

#[test]
fn a_flattened_tip_keeps_its_outline() {
    let mut h = harness(Tool::Brush);
    let brush = &mut h.state_mut().session.tools.brush;
    brush.size = 4.0;
    brush.hardness = 1.0;
    brush.roundness = 0.5;
    hover(&mut h, 90.0, 150.0, Modifiers::NONE);
    hover(&mut h, 100.0, 150.0, Modifiers::NONE);
    let cursor = h.state().canvas_tools.last_response.as_ref().and_then(|response| response.cursor.clone());
    assert!(matches!(cursor, Some(Cursor::Painted(PaintedCursor::Outline { .. }))), "{cursor:?}");
}

//! #16597: ⇧ while dragging a direction handle with ⌥ held (Direct Selection's ⌥, the Pen's ⌥ on a finished path: both are
//! the temporary Convert Point tool) locks the handle onto a 45° step about its anchor keeping the drag's x component,
//! as the Convert Point tool's own ⇧ drag does (#12739). Without ⇧, and for the plain Direct Selection handle drag (⌥ not
//! held, not measured), the drag stays as it was. The framework already turns a ⇧ handle drag itself, keeping the
//! SHORTER offset on a diagonal, so the tests drag where that turn and the lock differ.

use egui::Modifiers;
use photocraft_geom::Point;

use super::convert_point_shift_tests::{app, close, knot, p, steps};
use crate::canvas::testing;
use crate::state::Tool;

/// Whether `handle` is on a diagonal 45° step about `anchor` that keeps the x the pointer moved the handle to.
fn locked_keeping_x(anchor: Point, handle: Point, pointer_x: f64) -> bool {
    (handle.x - pointer_x).abs() < 1e-3 && ((handle.x - anchor.x).abs() - (handle.y - anchor.y).abs()).abs() < 1e-3
}

/// Drags the in-handle (500,200) of the anchor (600,100) to (660,125): (+60,+25) about the anchor, where the lock keeps
/// x and the framework's turn keeps the shorter offset. ⇧ counts at the release.
#[test]
fn alt_shift_locks_a_handle_drag_of_direct_selection_and_the_pen_only() {
    const ALT: Modifiers = Modifiers::ALT;
    const BOTH: Modifiers = Modifiers { shift: true, ..Modifiers::ALT };
    let mut app = app(Tool::DirectSelection);
    for (tool, start, end, locks) in [
        (Tool::DirectSelection, BOTH, BOTH, true),
        (Tool::DirectSelection, ALT, BOTH, true),
        (Tool::DirectSelection, BOTH, ALT, false),
        (Tool::DirectSelection, ALT, ALT, false),
        (Tool::DirectSelection, Modifiers::SHIFT, Modifiers::SHIFT, false),
        (Tool::Pen, BOTH, BOTH, true),
        (Tool::Pen, ALT, BOTH, true),
        (Tool::Pen, ALT, ALT, false),
        (Tool::AddAnchorPoint, BOTH, BOTH, false),
    ] {
        let what = format!("{tool:?} {start:?} {end:?}");
        app.ui.tool = tool;
        // Direct Selection's own click shows the handles; its ⌘-click lends Path Selection (#13213).
        let click = if tool == Tool::DirectSelection { Modifiers::NONE } else { Modifiers::COMMAND };
        testing::click(&mut app, [600.0, 100.0], click);
        assert_eq!(app.ui.direct_selection.anchors, vec![[2, 1]], "{what}: the click shows the handles");
        let n = steps(&app);
        testing::press(&mut app, [500.0, 200.0], start);
        testing::move_to(&mut app, [580.0, 160.0], start);
        testing::move_to(&mut app, [660.0, 125.0], end);
        testing::release(&mut app, [660.0, 125.0], end);
        let k = knot(&app, 2, 1);
        assert_eq!(locked_keeping_x(k.anchor, k.in_ctrl, 660.0), locks, "{what}: {k:?}");
        assert_eq!(steps(&app), n + 1, "{what}: one history step");
        if end.alt {
            assert!(close(k.out_ctrl, p(600.0, 100.0)), "{what}: the opposite handle is unchanged: {k:?}");
        }
        if end == ALT {
            assert!(close(k.in_ctrl, p(660.0, 125.0)), "{what}: the handle follows the pointer: {k:?}");
        } else if !locks {
            assert!(close(k.in_ctrl, p(625.0, 125.0)), "{what}: the framework's turn: {k:?}");
        }
        assert!(app.session.undo());
    }
}

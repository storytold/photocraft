//! #12740: ⌥-drag from a corner anchor with the Convert Point tool pulls out one handle.

use egui::Modifiers;

use super::convert_point_shift_tests::{app, close, drag, knot, p, steps};
use crate::state::Tool;

#[test]
fn alt_drag_from_a_corner_pulls_out_one_handle_in_one_step() {
    let mut app = app(Tool::ConvertPoint);
    let n = steps(&app);
    drag(&mut app, [300.0, 300.0], [350.0, 330.0], Modifiers::ALT);
    let k = knot(&app, 0, 1);
    // The measured result: the out handle at the pointer, the other one still on the anchor.
    assert!(close(k.out_ctrl, p(350.0, 330.0)) && close(k.in_ctrl, p(300.0, 300.0)) && close(k.anchor, p(300.0, 300.0)), "{k:?}");
    assert!(!k.smooth, "each handle moves alone afterwards: {k:?}");
    let entries = app.session.active().unwrap().history.entries();
    assert_eq!((entries.len(), entries.last().map(String::as_str)), (n + 1, Some("Change Anchor Point")));
}

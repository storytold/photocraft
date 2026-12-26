//! #25432: a soft round tip switches between the small-tip crosshair and its ring at the reference application's sizes:
//! Normal Brush Tip decides by the nominal diameter, Full Size Brush Tip by the drawn ring, both in points on screen.
//! A hard tip at the limit of Full Size Brush Tip was not measured and keeps its ring; under Normal Brush Tip it switches
//! where a soft one does (#28576, `brush_cursor_hard_small_tip_tests`). Driven through real egui input on the real canvas.

use craft::behavior::{Cursor, PaintedCursor};
use egui::Modifiers;
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

/// Whether a round tip shows as the small-tip crosshair (`true`) or as its ring (`false`) over the canvas.
pub(super) fn is_small(h: &mut Harness<'static, Box<PhotocraftApp>>, painting: &str, size: f32, hardness: f32, zoom: f32) -> bool {
    h.state_mut().run("prefs.set", json!({"path": "cursors.painting", "value": painting})).unwrap();
    h.state_mut().ui.views[0].zoom = zoom;
    let brush = &mut h.state_mut().session.tools.brush;
    brush.size = size;
    brush.hardness = hardness;
    // Two positions, so the cursor is drawn fresh for these settings.
    hover(h, 90.0, 150.0, Modifiers::NONE);
    hover(h, 100.0, 150.0, Modifiers::NONE);
    match h.state().canvas_tools.last_response.as_ref().and_then(|response| response.cursor.clone()) {
        Some(Cursor::Painted(PaintedCursor::SmallTip { .. })) => true,
        Some(Cursor::Painted(PaintedCursor::Circle { .. })) => false,
        other => panic!("{painting}, {size} px at hardness {hardness}, zoom {zoom}: a small tip or a ring, got {other:?}"),
    }
}

#[test]
fn a_soft_normal_tip_switches_by_its_nominal_diameter() {
    let mut h = harness(Tool::Brush);
    for size in [3.0, 4.0] {
        assert!(is_small(&mut h, "normalTip", size, 0.0, 1.0), "{size} px: the small-tip crosshair");
    }
    assert!(!is_small(&mut h, "normalTip", 5.0, 0.0, 1.0), "5 px: the ring");
}

#[test]
fn a_soft_full_size_tip_switches_by_its_drawn_ring() {
    let mut h = harness(Tool::Brush);
    assert!(is_small(&mut h, "fullSizeTip", 2.0, 0.0, 1.0), "2 px: the small-tip crosshair");
    assert!(!is_small(&mut h, "fullSizeTip", 3.0, 0.0, 1.0), "3 px: the ring");
}

#[test]
fn the_limit_follows_the_zoom() {
    let mut h = harness(Tool::Brush);
    for (painting, size) in [("normalTip", 3.0), ("fullSizeTip", 2.0)] {
        assert!(!is_small(&mut h, painting, size, 0.0, 2.0), "{painting}, {size} px at 200 %: the ring");
        assert!(is_small(&mut h, painting, size * 2.0, 0.0, 0.5), "{painting}, {} px at 50 %: the small-tip crosshair", size * 2.0);
    }
}

#[test]
fn a_hard_full_size_tip_at_the_limit_keeps_its_ring() {
    let mut h = harness(Tool::Brush);
    assert!(!is_small(&mut h, "fullSizeTip", 3.0, 1.0, 1.0));
}

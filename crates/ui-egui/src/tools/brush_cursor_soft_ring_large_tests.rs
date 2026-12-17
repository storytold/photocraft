//! #25362: the Normal Brush Tip ring of a large round tip is as wide as the reference application's (1565 px soft,
//! 1999 px hard at 2000 px), and the small-brush widths of #16831 still hold.

use craft::behavior::{Cursor, PaintedCursor};
use egui::Modifiers;
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

/// The ring's stroke outside its centre line, in screen pixels.
const STROKE: f32 = 3.0;

/// The outer width of the Normal ring of a round tip at 100 % zoom, in screen pixels.
fn normal_width(h: &mut Harness<'static, Box<PhotocraftApp>>, size: f32, hardness: f32) -> f32 {
    h.state_mut().run("prefs.set", json!({"path": "cursors.painting", "value": "normalTip"})).unwrap();
    h.state_mut().ui.views[0].zoom = 1.0;
    let brush = &mut h.state_mut().session.tools.brush;
    brush.size = size;
    brush.hardness = hardness;
    // Two positions, so the cursor is drawn fresh for these settings.
    hover(h, 90.0, 150.0, Modifiers::NONE);
    hover(h, 100.0, 150.0, Modifiers::NONE);
    match h.state().canvas_tools.last_response.as_ref().and_then(|response| response.cursor.clone()) {
        Some(Cursor::Painted(PaintedCursor::Circle { radius, .. })) => 2.0 * radius + STROKE,
        other => panic!("{size} px at hardness {hardness}: a round ring, got {other:?}"),
    }
}

#[test]
fn a_2000_px_soft_ring_is_1565_px_wide() {
    let mut h = harness(Tool::Brush);
    let width = normal_width(&mut h, 2000.0, 0.0);
    assert!((width - 1565.0).abs() <= 4.0, "{width} px wide, measured 1565");
}

#[test]
fn a_2000_px_hard_ring_is_1999_px_wide() {
    let mut h = harness(Tool::Brush);
    let width = normal_width(&mut h, 2000.0, 1.0);
    assert!((width - 1999.0).abs() <= 2.0, "{width} px wide, measured 1999");
}

#[test]
fn small_rings_keep_their_widths() {
    let mut h = harness(Tool::Brush);
    for (size, hardness, measured) in [(40.0, 1.0, 41.0), (40.0, 0.0, 31.0)] {
        let width = normal_width(&mut h, size, hardness);
        assert!((width - measured).abs() <= 2.0, "{size} px at hardness {hardness}: {width} px wide, measured {measured}");
    }
}

//! #25431: the Normal and Full Size Brush Tip rings of a soft round tip are as wide as the reference application's from
//! small to large tips, and hard tips keep theirs.

use craft::behavior::{Cursor, PaintedCursor};
use egui::Modifiers;
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

/// The part of a measured outer width that is the ring's stroke, in screen pixels.
const STROKE: f32 = 3.0;
/// How far a ring may be from a measured width.
const TOLERANCE: f32 = 2.0;

/// The outer width of the round tip's ring over the canvas at 100 % zoom, in screen pixels.
fn ring_width(h: &mut Harness<'static, Box<PhotocraftApp>>, painting: &str, size: f32, hardness: f32) -> f32 {
    h.state_mut().run("prefs.set", json!({"path": "cursors.painting", "value": painting})).unwrap();
    h.state_mut().ui.views[0].zoom = 1.0;
    let brush = &mut h.state_mut().session.tools.brush;
    brush.size = size;
    brush.hardness = hardness;
    // Two positions, so the cursor is drawn fresh for these settings.
    hover(h, 90.0, 150.0, Modifiers::NONE);
    hover(h, 100.0, 150.0, Modifiers::NONE);
    match h.state().canvas_tools.last_response.as_ref().and_then(|response| response.cursor.clone()) {
        Some(Cursor::Painted(PaintedCursor::Circle { radius, .. })) => 2.0 * radius + STROKE,
        other => panic!("{painting}, {size} px at hardness {hardness}: a round ring, got {other:?}"),
    }
}

/// The outer widths measured in the reference application at 100 % zoom: preference, size, hardness, width. The 20 px
/// rings are in `brush_cursor_soft_size_tests`.
const MEASURED: [(&str, f32, f32, f32); 9] = [
    ("normalTip", 40.0, 0.0, 31.0),
    ("normalTip", 100.0, 0.0, 78.0),
    ("normalTip", 2000.0, 0.0, 1565.0),
    ("normalTip", 40.0, 1.0, 41.0),
    ("normalTip", 1000.0, 1.0, 999.0),
    ("normalTip", 2000.0, 1.0, 1999.0),
    ("fullSizeTip", 40.0, 0.0, 65.0),
    ("fullSizeTip", 1000.0, 0.0, 1649.0),
    ("fullSizeTip", 40.0, 1.0, 43.0),
];

#[test]
fn rings_match_the_measured_widths_from_small_to_large_tips() {
    let mut h = harness(Tool::Brush);
    let off: Vec<String> = MEASURED
        .iter()
        .map(|&(painting, size, hardness, measured)| (painting, size, hardness, measured, ring_width(&mut h, painting, size, hardness)))
        .filter(|(.., measured, width)| (width - measured).abs() > TOLERANCE)
        .map(|(painting, size, hardness, measured, width)| format!("{painting}, {size} px at hardness {hardness}: {width} px wide, measured {measured}"))
        .collect();
    assert!(off.is_empty(), "{off:#?}");
}

/// The hardness values between the measured ends: a harder tip's Normal ring is wider and its Full Size ring narrower.
#[test]
fn the_rings_close_in_on_each_other_as_a_large_tip_gets_harder() {
    let mut h = harness(Tool::Brush);
    let widths =
        [0.0, 0.25, 0.5, 0.75, 1.0].map(|hardness| (ring_width(&mut h, "normalTip", 1000.0, hardness), ring_width(&mut h, "fullSizeTip", 1000.0, hardness)));
    for pair in widths.windows(2) {
        assert!(pair[0].0 < pair[1].0 && pair[1].1 < pair[0].1, "Normal grows and Full Size shrinks: {widths:?}");
    }
    assert!(widths.iter().all(|(normal, full)| normal <= full), "Full Size is never inside Normal: {widths:?}");
}

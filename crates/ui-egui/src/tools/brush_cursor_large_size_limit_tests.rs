//! #25361: a brush wider than 2000 screen pixels shows the precise crosshair instead of its outline.

use craft::behavior::{Cursor, PaintedCursor};
use egui::Modifiers;
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

/// Whether the pointer over the canvas is the precise crosshair with these settings.
fn crosshair(h: &mut Harness<'static, Box<PhotocraftApp>>, painting: &str, size: f32, hardness: f32, zoom: f32) -> bool {
    h.state_mut().run("prefs.set", json!({"path": "cursors.painting", "value": painting})).unwrap();
    h.state_mut().ui.views[0].zoom = zoom;
    let brush = &mut h.state_mut().session.tools.brush;
    brush.size = size;
    brush.hardness = hardness;
    // Two positions, so the cursor is drawn fresh for these settings.
    hover(h, 90.0, 150.0, Modifiers::NONE);
    hover(h, 100.0, 150.0, Modifiers::NONE);
    let cursor = h.state().canvas_tools.last_response.as_ref().and_then(|response| response.cursor.clone());
    cursor == Some(Cursor::Painted(PaintedCursor::PreciseCrosshair))
}

#[test]
fn a_normal_tip_switches_past_2000_screen_pixels() {
    let mut h = harness(Tool::Brush);
    for hardness in [0.0, 1.0] {
        for (size, zoom, over) in
            [(2000.0, 1.0, false), (2001.0, 1.0, true), (4000.0, 0.5, false), (4002.0, 0.5, true), (666.0, 3.0, false), (667.0, 3.0, true)]
        {
            assert_eq!(crosshair(&mut h, "normalTip", size, hardness, zoom), over, "{size} px at {zoom}x, hardness {hardness}");
        }
    }
}

#[test]
fn a_full_size_tip_switches_by_its_footprint() {
    let mut h = harness(Tool::Brush);
    assert!(!crosshair(&mut h, "fullSizeTip", 1800.0, 1.0, 1.0), "a hard tip's footprint is its size");
    assert!(crosshair(&mut h, "fullSizeTip", 1800.0, 0.0, 1.0), "a soft tip's footprint is wider than its size");
    assert!(!crosshair(&mut h, "normalTip", 1800.0, 0.0, 1.0), "Normal reads the size");
}

#[test]
fn a_flattened_tip_switches_by_its_size() {
    let mut h = harness(Tool::Brush);
    let brush = &mut h.state_mut().session.tools.brush;
    brush.roundness = 0.2;
    brush.angle = 45.0;
    assert!(!crosshair(&mut h, "normalTip", 2000.0, 1.0, 1.0));
    assert!(crosshair(&mut h, "normalTip", 2001.0, 1.0, 1.0));
}

#[test]
fn every_painting_tool_switches() {
    for tool in [
        Tool::Brush,
        Tool::Pencil,
        Tool::Eraser,
        Tool::MixerBrush,
        Tool::HistoryBrush,
        Tool::ArtHistoryBrush,
        Tool::CloneStamp,
        Tool::SpotHealing,
        Tool::Smudge,
        Tool::Dodge,
        Tool::ColorReplacement,
        Tool::BackgroundEraser,
        Tool::QuickSelection,
    ] {
        let mut h = harness(tool);
        assert!(!crosshair(&mut h, "normalTip", 2000.0, 1.0, 1.0), "{tool:?} at the limit");
        assert!(crosshair(&mut h, "normalTip", 2001.0, 1.0, 1.0), "{tool:?} past the limit");
    }
}

#[test]
fn the_standard_cursor_keeps_its_icon() {
    let mut h = harness(Tool::Brush);
    assert!(!crosshair(&mut h, "standard", 5000.0, 1.0, 1.0));
}

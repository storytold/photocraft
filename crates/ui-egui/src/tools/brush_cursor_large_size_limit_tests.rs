//! #25361: a brush wider than 2000 screen pixels shows the precise crosshair instead of its outline.

use craft::behavior::kurbo::Vec2;
use craft::behavior::{Cursor, PaintedCursor};
use craft::ui::canvas_controls::brush::{BrushTip, BrushTipOutline, TipRings};
use egui::{Modifiers, PointerButton};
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

/// #25589: a soft Full Size tip switches by its footprint, at the size the reference application switches (between 1200
/// and 1225 px at 100 % zoom); a hard one keeps the 2000 px limit.
#[test]
fn a_soft_full_size_tip_switches_at_the_measured_size() {
    let mut h = harness(Tool::Brush);
    for (size, hardness, zoom, over) in [
        (1200.0, 0.0, 1.0, false),
        (1225.0, 0.0, 1.0, true),
        (2400.0, 0.0, 0.5, false),
        (2450.0, 0.0, 0.5, true),
        (1500.0, 0.5, 1.0, false),
        (2000.0, 1.0, 1.0, false),
        (2001.0, 1.0, 1.0, true),
    ] {
        assert_eq!(crosshair(&mut h, "fullSizeTip", size, hardness, zoom), over, "{size} px at {zoom}x, hardness {hardness}");
    }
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

fn shown(h: &Harness<'static, Box<PhotocraftApp>>) -> Option<Cursor> {
    h.state().canvas_tools.last_response.as_ref().and_then(|response| response.cursor.clone())
}

fn button(h: &mut Harness<'static, Box<PhotocraftApp>>, x: f32, pressed: bool, modifiers: Modifiers) {
    let pos = crate::guide_cursor_tests::screen(h, x, 150.0);
    h.event(egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers });
    h.run_steps(2);
}

fn big_brush(h: &mut Harness<'static, Box<PhotocraftApp>>, size: f32) {
    h.state_mut().run("prefs.set", json!({"path": "cursors.painting", "value": "normalTip"})).unwrap();
    let brush = &mut h.state_mut().session.tools.brush;
    brush.size = size;
    brush.hardness = 1.0;
}

/// A stroke is painted with the cursor the pointer had before it, and it stays the crosshair until the button is up.
#[test]
fn the_crosshair_stays_during_a_stroke() {
    let mut h = harness(Tool::Brush);
    big_brush(&mut h, 2001.0);
    hover(&mut h, 90.0, 150.0, Modifiers::NONE);
    button(&mut h, 90.0, true, Modifiers::NONE);
    for x in [120.0, 150.0, 180.0] {
        hover(&mut h, x, 150.0, Modifiers::NONE);
        assert_eq!(shown(&h), Some(Cursor::Painted(PaintedCursor::PreciseCrosshair)), "mid-stroke at {x}");
    }
    button(&mut h, 180.0, false, Modifiers::NONE);
    assert_eq!(shown(&h), Some(Cursor::Painted(PaintedCursor::PreciseCrosshair)), "after the stroke");
}

/// Ctrl+Alt-drag resizes the brush: a tip that is too wide keeps the crosshair while the resize runs, and after it ends.
#[test]
fn the_crosshair_returns_after_the_resize_hud() {
    let mut h = harness(Tool::Brush);
    // Ctrl+Alt is two keys only where Ctrl is not the command key: off macOS the host reads Ctrl as ⌘.
    crate::canvas::testing::on_a_mac(h.state());
    big_brush(&mut h, 2001.0);
    let held = Modifiers { alt: true, ctrl: true, ..Default::default() };
    hover(&mut h, 90.0, 150.0, held);
    button(&mut h, 90.0, true, held);
    // Down by 20 points changes the hardness, not the size, so the tip stays wide.
    let to = crate::guide_cursor_tests::screen(&h, 90.0, 170.0);
    h.event(egui::Event::PointerMoved(to));
    h.run_steps(2);
    assert!(h.state().brush_resize.active(), "the resize runs");
    assert_eq!(h.state().session.tools.brush.size.round(), 2001.0, "the size is the same");
    button(&mut h, 90.0, false, held);
    hover(&mut h, 120.0, 150.0, Modifiers::NONE);
    assert!(!h.state().brush_resize.active(), "the resize is over");
    assert_eq!(shown(&h), Some(Cursor::Painted(PaintedCursor::PreciseCrosshair)));
}

/// The diameter the limit reads at 100 % zoom, with the tip's size at 2001 px.
fn screen_diameter(full: Vec<[f32; 2]>) -> f32 {
    let tip = BrushTip::new(2001.0, BrushTipOutline::traced(TipRings::new(vec![]), TipRings::new(vec![full])));
    super::limited_diameter(&tip, true, |v: Vec2| egui::vec2(v.x as f32, v.y as f32))
}

/// A traced ring is drawn about the pointer without recentring: a contour off the bitmap centre is as wide as its
/// points span, not twice its farthest one.
#[test]
fn a_full_size_traced_ring_is_measured_by_its_extent() {
    let off_centre = vec![[-0.3, 0.0], [0.0, 0.2], [1.0, 0.0], [0.0, -0.2]];
    let width = screen_diameter(off_centre);
    assert!(width < 2000.0, "{width} px wide, though its farthest point is 1 radius out, 2001 px by diameter");
    assert!(width > 1200.0, "{width} px wide spans from -0.3 to 1 radius");
    assert!(screen_diameter(vec![[-1.0, 0.0], [0.0, 0.2], [1.0, 0.0], [0.0, -0.2]]) > 2000.0, "a centred ring spans its diameter");
}

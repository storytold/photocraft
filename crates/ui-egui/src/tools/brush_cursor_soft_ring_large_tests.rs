//! #25362: the Normal Brush Tip ring of a large round tip widens beyond the small-brush fit, while small rings, the Full
//! Size ring and traced tips keep their geometry.

use craft::behavior::{Cursor, PaintedCursor};
use craft::ui::canvas_controls::brush::BrushTipOutline;
use egui::Modifiers;
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

/// The ring's stroke outside its centre line, in screen pixels.
const STROKE: f32 = 3.0;

/// The outer width of a round tip's ring at 100 % zoom, in screen pixels.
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
        other => panic!("{size} px at hardness {hardness}: a round ring, got {other:?}"),
    }
}

/// The Normal ring width of the small-brush fit, which small tips keep.
fn small_fit(size: f32, hardness: f32) -> f32 {
    size * (0.68 + 0.30 * hardness) + STROKE
}

#[test]
fn large_normal_rings_are_wider_than_the_small_brush_fit() {
    let mut h = harness(Tool::Brush);
    for hardness in [0.0, 1.0] {
        let width = ring_width(&mut h, "normalTip", 2000.0, hardness);
        assert!(width > small_fit(2000.0, hardness) + 20.0, "hardness {hardness}: {width} px wide, small fit {}", small_fit(2000.0, hardness));
    }
}

#[test]
fn a_large_normal_ring_stays_inside_the_nominal_tip() {
    let mut h = harness(Tool::Brush);
    for hardness in [0.0, 0.5, 1.0] {
        let width = ring_width(&mut h, "normalTip", 2000.0, hardness);
        assert!(width <= 2000.0 + STROKE, "hardness {hardness}: {width} px wide");
    }
}

#[test]
fn a_large_normal_ring_grows_with_the_size() {
    let mut h = harness(Tool::Brush);
    let ratio = |h: &mut Harness<'static, Box<PhotocraftApp>>, size: f32| (ring_width(h, "normalTip", size, 0.0) - STROKE) / size;
    let (small, middle, large) = (ratio(&mut h, 40.0), ratio(&mut h, 400.0), ratio(&mut h, 2000.0));
    assert!(small < middle && middle < large, "{small} < {middle} < {large}");
}

#[test]
fn small_normal_rings_keep_the_small_brush_fit() {
    let mut h = harness(Tool::Brush);
    for (size, hardness) in [(20.0, 0.0), (20.0, 1.0), (40.0, 0.0), (40.0, 1.0)] {
        let width = ring_width(&mut h, "normalTip", size, hardness);
        assert!((width - small_fit(size, hardness)).abs() <= 1.5, "{size} px at hardness {hardness}: {width} px wide");
    }
}

#[test]
fn full_size_rings_keep_their_width() {
    let mut h = harness(Tool::Brush);
    for (size, hardness) in [(40.0, 0.0), (2000.0, 0.0), (2000.0, 1.0)] {
        let width = ring_width(&mut h, "fullSizeTip", size, hardness);
        let expected = size * (1.0 + 0.5 * (1.0 - hardness)) + STROKE;
        assert!((width - expected).abs() <= 1.5, "{size} px at hardness {hardness}: {width} px wide, expected {expected}");
    }
}

#[test]
fn large_shaped_tips_keep_the_traced_outline() {
    for hardness in [0.0, 1.0] {
        let brush = photocraft_paint::brush::BrushSettings { size: 2000.0, hardness, roundness: 0.5, angle: 30.0, ..Default::default() };
        let rings = |full| photocraft_paint::outline::tip_outline(&brush, full).expect("a traced outline");
        let (normal, full) = (rings(false), rings(true));
        match &super::build(&brush, None).outline {
            BrushTipOutline::Traced { normal: n, full: f, .. } => assert_eq!((n.rings(), f.rings()), (&normal[..], &full[..])),
            other => panic!("hardness {hardness}: a flattened, turned tip is traced: {other:?}"),
        }
    }
}

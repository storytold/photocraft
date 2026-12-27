//! #16831: the Normal and Full Size Brush Tip rings of a plain round tip are as wide as the reference application's,
//! soft tips included; shaped tips keep their traced outline.

use craft::behavior::{Cursor, PaintedCursor};
use craft::ui::canvas_controls::brush::BrushTipOutline;
use egui::Modifiers;
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

/// The ring's stroke outside its centre line, in screen pixels, in the fit of the measured outer widths.
const STROKE: f32 = 3.0;
/// How far a ring may be from a measured width.
const TOLERANCE: f32 = 2.0;

/// The radius of the round tip's ring over the canvas, in screen points, with `painting` as the Painting Cursors
/// preference.
fn ring(h: &mut Harness<'static, Box<PhotocraftApp>>, painting: &str, size: f32, hardness: f32) -> f32 {
    h.state_mut().run("prefs.set", json!({"path": "cursors.painting", "value": painting})).unwrap();
    let brush = &mut h.state_mut().session.tools.brush;
    brush.size = size;
    brush.hardness = hardness;
    // Two positions, so the cursor is drawn fresh for these settings.
    hover(h, 90.0, 150.0, Modifiers::NONE);
    hover(h, 100.0, 150.0, Modifiers::NONE);
    match h.state().canvas_tools.last_response.as_ref().and_then(|response| response.cursor.clone()) {
        Some(Cursor::Painted(PaintedCursor::Circle { radius, .. })) => radius,
        other => panic!("{painting}, {size} px at hardness {hardness}: a round ring, got {other:?}"),
    }
}

/// The outer widths measured in the reference application at 100 % zoom: size, hardness, Normal, Full Size. The larger
/// rings are in `brush_cursor_soft_ring_size_tests`.
const MEASURED: [(f32, f32, f32, f32); 2] = [(20.0, 0.0, 15.0, 33.0), (20.0, 0.5, 19.0, 27.0)];

/// Measured at 400 % and scaled back to 100 %: a ring narrower than the crosshair's reach shows the crosshair, a
/// rule of its own that the 20 px soft Normal ring falls under at 100 %.
#[test]
fn round_rings_match_the_measured_widths() {
    const ZOOM: f32 = 4.0;
    let mut h = harness(Tool::Brush);
    h.state_mut().ui.views[0].zoom = ZOOM;
    for (size, hardness, normal, full) in MEASURED {
        for (painting, measured) in [("normalTip", normal), ("fullSizeTip", full)] {
            let width = 2.0 * ring(&mut h, painting, size, hardness) / ZOOM + STROKE;
            assert!((width - measured).abs() <= TOLERANCE, "{painting}, {size} px at hardness {hardness}: {width} px wide, measured {measured}");
        }
    }
}

/// Shaped tips were not measured: they keep the engine's traced outlines.
#[test]
fn shaped_tips_keep_the_traced_outline() {
    let mut brush = photocraft_paint::brush::BrushSettings { size: 40.0, hardness: 0.0, roundness: 0.5, angle: 30.0, ..Default::default() };
    let traced = |brush: &photocraft_paint::brush::BrushSettings| {
        let rings = |full| photocraft_paint::outline::tip_outline(brush, full).expect("a traced outline");
        (rings(false), rings(true))
    };
    let (normal, full) = traced(&brush);
    match &super::build(&brush, None, 0.0).outline {
        BrushTipOutline::Traced { normal: n, full: f, .. } => assert_eq!((n.rings(), f.rings()), (&normal[..], &full[..])),
        other => panic!("a flattened, turned tip is traced: {other:?}"),
    }
    brush.roundness = 1.0;
    brush.angle = 0.0;
    assert!(matches!(super::build(&brush, None, 0.0).outline, BrushTipOutline::Round { .. }), "a plain round tip is two circles");
}

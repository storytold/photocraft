//! #27082: a Rectangular Marquee Fixed Ratio drag that ends past the canvas edge, or starts on the pasteboard, selects a
//! box of the chosen ratio inside the canvas, the box its outline showed; Normal still stops at the edge.

use craft::behavior::kurbo::Rect as BoxRect;
use craft::imaging::ui::select::SelectPhase;
use egui::Modifiers;
use photocraft_geom::Rect;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

/// An 800 x 600 document and the Rectangular Marquee with `style` and `ratio`, snapping off.
fn app(style: &str, ratio: (f32, f32)) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.ui.extras.snap = false;
    app.ui.tool = Tool::RectMarquee;
    let o = &mut app.ui.tool_options;
    (o.marquee_style, o.marquee_width, o.marquee_height) = (style.into(), ratio.0, ratio.1);
    app
}

/// The box the outline showed at the end of the drag, and the bounds of the selection the release made.
/// The drags here run between points inside pixels, so the canvas mapping cannot tip one over a pixel edge.
fn drag(app: &mut PhotocraftApp, from: (f64, f64), to: (f64, f64)) -> (Option<BoxRect>, Rect) {
    let m = Modifiers::NONE;
    tool_event(app, ToolEvent::Down { x: from.0, y: from.1, pressure: 1.0 }, m);
    for t in [0.5, 1.0] {
        tool_event(app, ToolEvent::Move { x: from.0 + (to.0 - from.0) * t, y: from.1 + (to.1 - from.1) * t, pressure: 1.0 }, m);
    }
    let shown = match app.canvas_tools.selection.marquee.phase() {
        SelectPhase::Marquee { rect, .. } => rect,
        phase => panic!("a marquee is being drawn: {phase:?}"),
    };
    tool_event(app, ToolEvent::Up { x: to.0, y: to.1 }, m);
    let selection = app.session.active().unwrap().doc.selection.as_ref();
    (shown, selection.map_or(Rect::EMPTY, |s| s.content_bounds()))
}

#[test]
fn a_fixed_ratio_drag_past_the_edge_selects_the_ratio_it_showed() {
    // Past the far corner, stopped by the bottom edge; back from past that corner, stopped by the right edge; and from
    // the pasteboard on the left.
    let cases = [((2.0, 3.0), (700.5, 500.5), (900.5, 700.5)), ((16.0, 9.0), (850.5, 650.5), (500.5, 300.5)), ((16.0, 9.0), (-60.5, 100.5), (200.5, 320.5))];
    for (ratio, from, to) in cases {
        let (shown, got) = drag(&mut app("fixedRatio", ratio), from, to);
        let case = format!("{ratio:?} {from:?} to {to:?}: {got:?}");
        assert!(got.width() > 1 && got.height() > 1, "{case}");
        assert!(got.x0 >= 0 && got.y0 >= 0 && got.x1 <= 800 && got.y1 <= 600, "inside the canvas, {case}");
        // Rounding out to whole pixels adds less than a pixel at each edge, so less than two to a side.
        let (w, k) = (f64::from(got.width()), f64::from(ratio.0) / f64::from(ratio.1));
        assert!((w - f64::from(got.height()) * k).abs() < 2.0 * k.max(1.0), "keeps the ratio, {case}");
        let outline = BoxRect::new(f64::from(got.x0), f64::from(got.y0), f64::from(got.x1), f64::from(got.y1));
        assert_eq!(shown, Some(outline), "the outline is the selection, {case}");
    }
}

#[test]
fn a_normal_drag_past_the_edge_still_stops_there() {
    let (_, got) = drag(&mut app("normal", (1.0, 1.0)), (700.5, 100.5), (900.5, 300.5));
    assert_eq!(got, Rect::new(700, 100, 800, 301));
}

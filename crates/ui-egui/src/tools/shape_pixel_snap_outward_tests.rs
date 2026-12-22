//! #19006: with Preferences › Tools › Snap Vector Tools and Transforms to Pixel Grid on, a Rectangle, Ellipse,
//! Triangle, Polygon or Star drag grows its box to the whole pixels around it (left and top rounded down, right and
//! bottom up), as the reference application measured, instead of rounding each corner to the nearest pixel, which
//! could shrink it. Off, the box keeps the drag's fractions (with Align Edges off; Align Edges rounds them). Pen and
//! Line points keep the nearest whole pixel. Each drag runs through the canvas as a mouse drag does.

use craft::behavior::kurbo::Point;
use egui::Modifiers;
use photocraft_doc::LayerContent;
use photocraft_doc::vector::LiveShape;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{self, ToolEvent, tool_event};
use crate::state::Tool;

/// The measured drag: its unsnapped box is 373.833…424.167 × 266.5…288.833.
const FROM: [f64; 2] = [373.833, 266.5];
const TO: [f64; 2] = [424.167, 288.833];

/// A 600 × 400 document with the preference as `snap` says and `tool` selected.
fn app(tool: Tool, snap: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 600, "height": 400})).unwrap();
    app.run("prefs.set", json!({"path": "tools.snapVectorToolsAndTransformsToPixelGrid", "value": snap})).unwrap();
    app.sync_views();
    app.ui.tool = tool;
    app
}

fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2]) {
    let none = Modifiers::NONE;
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, none);
    tool_event(app, ToolEvent::Move { x: (from[0] + to[0]) / 2.0, y: (from[1] + to[1]) / 2.0, pressure: 1.0 }, none);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, none);
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, none);
}

/// The active shape layer's live shape.
fn live(app: &PhotocraftApp) -> LiveShape {
    let st = app.session.active().unwrap();
    let LayerContent::Shape(s) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("a shape layer") };
    s.live.clone().expect("a live shape")
}

/// The live box `[x0, y0, x1, y1]` of a box shape.
fn edges(app: &PhotocraftApp) -> [f64; 4] {
    let r = match live(app) {
        LiveShape::Rect { rect, .. } | LiveShape::Ellipse { rect } | LiveShape::Polygon { rect, .. } | LiveShape::Triangle { rect, .. } => rect,
        other => panic!("a box shape, not {other:?}"),
    };
    [r[0], r[1], r[0] + r[2], r[1] + r[3]]
}

fn near(got: [f64; 4], want: [f64; 4], tolerance: f64) -> bool {
    got.iter().zip(want).all(|(g, w)| (g - w).abs() <= tolerance)
}

#[test]
fn with_the_preference_on_every_box_tool_grows_to_the_whole_pixels_around_the_drag() {
    for tool in [Tool::Rectangle, Tool::EllipseShape, Tool::Triangle, Tool::Polygon, Tool::Star] {
        let mut app = app(tool, true);
        drag(&mut app, FROM, TO);
        let got = edges(&app);
        assert_eq!(got, [373.0, 266.0, 425.0, 289.0], "{tool:?}: left and top down, right and bottom up (52 × 23)");
        assert!(got[0] <= FROM[0] && got[1] <= FROM[1] && got[2] >= TO[0] && got[3] >= TO[1], "{tool:?}: the drag stays inside");
    }
}

#[test]
fn an_edge_already_on_a_whole_pixel_stays_on_it() {
    let mut app = app(Tool::Rectangle, true);
    drag(&mut app, [100.0, 120.0], [150.0, 130.5]);
    assert_eq!(edges(&app), [100.0, 120.0, 150.0, 131.0], "only the fractional bottom edge moves out");
}

#[test]
fn with_the_preference_off_the_box_keeps_the_drags_fractions() {
    let mut app = app(Tool::Rectangle, false);
    app.ui.tool_options.align_edges = false;
    drag(&mut app, FROM, TO);
    let got = edges(&app);
    assert!(near(got, [FROM[0], FROM[1], TO[0], TO[1]], 1e-2), "the fractional anchors: {got:?}");
}

#[test]
fn pen_and_line_points_keep_the_nearest_whole_pixel() {
    // x .6 rounds up and y .4 down: neither the outward floor of a left/top edge nor the ceiling of a right/bottom one.
    let mut app = app(Tool::Pen, true);
    testing::click(&mut app, [110.6, 120.4], Modifiers::NONE);
    let anchor = app.ui.pen.as_ref().expect("a Pen draft").draft.knots[0].anchor;
    assert_eq!(anchor, Point::new(111.0, 120.0), "the Pen's point");

    let mut app = self::app(Tool::Line, true);
    app.ui.tool_options.align_edges = false;
    drag(&mut app, [110.6, 120.4], [200.4, 180.6]);
    let (LiveShape::Line { from, to, .. } | LiveShape::ArrowLine { from, to, .. }) = live(&app) else { panic!("a line") };
    assert_eq!((from, to), ([111.0, 120.0], [200.0, 181.0]), "the Line's ends");
}

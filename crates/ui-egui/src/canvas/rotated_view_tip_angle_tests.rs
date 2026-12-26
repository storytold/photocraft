//! #28481: in a rotated view a flat or sampled Brush or Eraser tip keeps its angle on the screen, in the live stroke, the
//! commit and the cursor. A computed tip at 100 % roundness stays with the document.

use craft::behavior::{CanvasView, Cursor, PaintedCursor, kurbo::Vec2};
use photocraft_doc::Document;
use photocraft_paint::{GrayTile, TipShape};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::testing::{move_to, view};
use crate::canvas::{ToolEvent, display_doc, tool_event};
use crate::state::Tool;

const M: egui::Modifiers = egui::Modifiers::NONE;
const SIDE: i32 = 120;
const MIDDLE: f64 = 60.0;

/// How a dab or a cursor lies on the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Lies {
    Flat,
    Upright,
}

/// How the points with these weights lie, by their second moments: clearly longer along one screen axis.
fn lies(points: impl Iterator<Item = (f64, f64, f64)>) -> Option<Lies> {
    let (mut xx, mut yy, mut xy) = (0.0, 0.0, 0.0);
    for (x, y, weight) in points {
        xx += weight * x * x;
        yy += weight * y * y;
        xy += weight * x * y;
    }
    let (long, short, side) = if xx > yy { (xx, yy, Lies::Flat) } else { (yy, xx, Lies::Upright) };
    (long > 2.5 * short && f64::abs(xy) < 0.1 * long).then_some(side)
}

fn pixels(doc: &Document) -> Vec<[f32; 4]> {
    let surface = doc.layers[0].surface().unwrap();
    (0..SIDE * SIDE).map(|i| surface.rgba(i % SIDE, i / SIDE)).collect()
}

/// How the pixels `after` changed lie on the screen.
fn dab_lies(before: &[[f32; 4]], after: &[[f32; 4]], view: &CanvasView) -> Option<Lies> {
    lies(before.iter().zip(after).enumerate().map(|(i, (a, b))| {
        let (x, y) = (i as i32 % SIDE, i as i32 / SIDE);
        let at = view.map_vec(Vec2::new(f64::from(x) + 0.5 - MIDDLE, f64::from(y) + 0.5 - MIDDLE));
        let changed: f32 = a.iter().zip(b).map(|(a, b)| (a - b).abs()).sum();
        (f64::from(at.x), f64::from(at.y), f64::from(changed))
    }))
}

fn cursor_lies(app: &PhotocraftApp) -> Option<Lies> {
    let cursor = app.canvas_tools.last_response.as_ref()?.cursor.as_ref()?;
    let Cursor::Painted(PaintedCursor::Outline { rings, .. }) = cursor else { return None };
    lies(rings.iter().flatten().map(|p| (f64::from(p.x), f64::from(p.y), 1.0)))
}

fn sampled(width: u32, height: u32) -> Value {
    serde_json::to_value(TipShape::Sampled(GrayTile::from_fn(width, height, |_, _| 1.0))).unwrap()
}

#[test]
fn a_tip_keeps_its_screen_angle_in_a_rotated_view() {
    let flat = json!({"roundness": 0.5});
    let bar = json!({"tip": sampled(41, 21)});
    let leaning = |control: &str| json!({"enabled": true, "tiltScale": 2.0, control: {"control": "penTilt"}});
    let across_the_lean = json!({"roundness": 0.5, "shapeDynamics": leaning("angle")});
    let stretched_square = json!({"tip": sampled(41, 41), "shapeDynamics": leaning("size")});
    let stretched_round = json!({"shapeDynamics": leaning("size")});
    // (tool, tip, the view's rotation, the pen's lean along the screen's x, how the dab lies on the screen)
    let cases = [
        (Tool::Brush, &flat, 45.0, 0.0, Lies::Flat),
        (Tool::Eraser, &flat, -30.0, 0.0, Lies::Flat),
        (Tool::Brush, &bar, 90.0, 0.0, Lies::Flat),
        (Tool::Brush, &across_the_lean, 45.0, 45.0, Lies::Upright),
        (Tool::Brush, &stretched_square, 45.0, 60.0, Lies::Upright),
        // Upright in the document, so on its side on the screen.
        (Tool::Brush, &stretched_round, 90.0, 60.0, Lies::Flat),
    ];
    for (tool, tip, rotation, tilt_x, expected) in cases {
        let why = format!("{tool:?} {} at {rotation} degrees, lean {tilt_x}", if tip.get("tip").is_some() { "sampled" } else { "computed" });
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": SIDE, "height": SIDE, "background": "#dc1e1e"})).unwrap();
        app.ui.tool = tool;
        // The tool loads its own brush first, so the tip below is not replaced at the press.
        crate::paint_mouse::sync_tool_brush(&mut app);
        app.run("tools.setBrush", json!({"brush": {"size": 41, "hardness": 1.0, "smoothing": {"amount": 0.0}}})).unwrap();
        app.run("tools.setBrush", json!({ "brush": tip })).unwrap();
        app.sync_views();
        app.ui.views[0].rotation = rotation;
        move_to(&mut app, [MIDDLE, MIDDLE], M);
        if tilt_x == 0.0 {
            assert_eq!(cursor_lies(&app), Some(expected), "{why}: the cursor");
        } else {
            app.stylus.feed.set(Some(crate::stylus::PenSample { pressure: 1.0, tilt_x, ..Default::default() }));
        }
        let shown_view = view(&app).unwrap();
        assert_eq!(shown_view.rotation, f64::from(rotation), "{why}");
        let before = pixels(&app.session.documents()[0].doc);
        tool_event(&mut app, ToolEvent::Down { x: MIDDLE, y: MIDDLE, pressure: 1.0 }, M);
        let live = pixels(&display_doc(&mut app, 0).0);
        // The stroke keeps the angle of its press when the view turns before the release.
        app.ui.views[0].rotation = 10.0;
        tool_event(&mut app, ToolEvent::Up { x: MIDDLE, y: MIDDLE }, M);
        let done = pixels(&app.session.documents()[0].doc);
        assert_eq!(dab_lies(&before, &done, &shown_view), Some(expected), "{why}: the dab");
        assert!(live == done, "{why}: the commit matches the live stroke");
    }
}

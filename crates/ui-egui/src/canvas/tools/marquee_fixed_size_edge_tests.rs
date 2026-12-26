//! #18143: a Rectangular Marquee Fixed Size box placed near the canvas edge is moved inside the
//! canvas at full size instead of being cut off; one larger than the canvas covers it on that axis.

use egui::Modifiers;
use photocraft_geom::Rect;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

/// An 800 x 600 document, the Rectangular Marquee in Fixed Size `w` x `h`, snapping off so the
/// clicks land where they are sent.
fn app(w: f32, h: f32) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.ui.extras.snap = false;
    app.ui.tool = Tool::RectMarquee;
    let o = &mut app.ui.tool_options;
    (o.marquee_style, o.marquee_width, o.marquee_height) = ("fixedSize".into(), w, h);
    app
}

fn click(app: &mut PhotocraftApp, p: [f64; 2], m: Modifiers) {
    tool_event(app, ToolEvent::Down { x: p[0], y: p[1], pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Up { x: p[0], y: p[1] }, m);
}

fn bounds(app: &PhotocraftApp) -> Rect {
    app.session.active().unwrap().doc.selection.as_ref().map_or(Rect::EMPTY, |s| s.content_bounds())
}

fn step(app: &PhotocraftApp) -> Option<String> {
    app.session.active().unwrap().history.undo_label().map(str::to_string)
}

#[test]
fn a_placed_box_moves_inside_the_canvas_only_where_it_would_cross_the_edge() {
    let mut app = app(100.0, 50.0);
    click(&mut app, [780.0, 580.0], Modifiers::NONE);
    assert_eq!(bounds(&app), Rect::new(700, 550, 800, 600), "pushed inside, not cut to 20 x 20");
    assert_eq!(step(&app).as_deref(), Some("Rectangular Marquee"));

    let m = Modifiers::NONE;
    tool_event(&mut app, ToolEvent::Down { x: 200.0, y: 200.0, pressure: 1.0 }, m);
    tool_event(&mut app, ToolEvent::Move { x: 250.0, y: 250.0, pressure: 1.0 }, m);
    tool_event(&mut app, ToolEvent::Move { x: 300.0, y: 300.0, pressure: 1.0 }, m);
    tool_event(&mut app, ToolEvent::Up { x: 300.0, y: 300.0 }, m);
    assert_eq!(bounds(&app), Rect::new(300, 300, 400, 350), "a drag: top-left at the release point");

    // With nothing selected Alt centres the box instead of subtracting it.
    app.run("select.deselect", json!({})).unwrap();
    click(&mut app, [400.0, 300.0], Modifiers::ALT);
    assert_eq!(bounds(&app), Rect::new(350, 275, 450, 325), "Alt: centred on the click");
}

/// Each axis on its own: past the far edge, past the near one, larger than the canvas, and inside.
#[test]
fn a_box_is_fitted_axis_by_axis() {
    use craft::behavior::kurbo::Rect as BoxRect;
    let fit = |x0: f64, y0: f64, w: f64, h: f64| super::inside_canvas(BoxRect::new(x0, y0, x0 + w, y0 + h), 800, 600);
    assert_eq!(fit(780.0, 580.0, 100.0, 50.0), BoxRect::new(700.0, 550.0, 800.0, 600.0));
    assert_eq!(fit(-40.0, -15.0, 100.0, 50.0), BoxRect::new(0.0, 0.0, 100.0, 50.0));
    assert_eq!(fit(100.0, 100.0, 1000.0, 50.0), BoxRect::new(0.0, 100.0, 800.0, 150.0));
    assert_eq!(fit(100.0, 100.0, 1000.0, 1000.0), BoxRect::new(0.0, 0.0, 800.0, 600.0));
}

/// A box with a fractional origin and size near the right edge stays inside the canvas at the full
/// width it has in the middle: fitting before rounding sent x 790, width 11 (right edge 801), and
/// the engine cut the pixel past the canvas.
#[test]
fn a_fractional_box_near_the_edge_stays_inside_at_full_width() {
    use super::{SelectionOperation, SelectionShape, run_commit};
    use craft::behavior::kurbo::Rect as BoxRect;
    let commit = |x0: f64| {
        let mut app = app(10.5, 10.0);
        run_commit(&mut app, Tool::RectMarquee, SelectionShape::Rectangle(BoxRect::new(x0, 100.0, x0 + 10.5, 110.0)), SelectionOperation::New);
        bounds(&app)
    };
    let middle = commit(200.5);
    let edge = commit(789.5);
    assert!(edge.x1 <= 800, "inside the canvas: {edge:?}");
    assert_eq!(edge.width(), middle.width(), "full width at the edge: {edge:?} vs {middle:?}");
}

//! #28927: selected pixels dragged with the Move tool snap to guides and the canvas, not to other layers, as in the
//! reference application; a whole layer still snaps to the others.

use craft::behavior::Axis;
use craft::behavior::geometry::SnapLine;
use serde_json::json;

use crate::canvas::{ToolEvent, tool_event, tool_event_response};
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

/// 1000 x 800 on white, layers A (100,100)-(300,260) and B (600,400)-(750,520), B active; Smart Guides on. The
/// view stays fitted: the test window is smaller than the document at 100 %.
fn app(snap: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 1000, "height": 800, "background": "white"})).unwrap();
    app.sync_views();
    for (name, x, y, w, h) in [("A", 100, 100, 200, 160), ("B", 600, 400, 150, 120)] {
        app.run("layer.new.layer", json!({"name": name})).unwrap();
        app.run("select.rect", json!({"x": x, "y": y, "width": w, "height": h})).unwrap();
        app.run("edit.fill", json!({"color": "#5a5a5a"})).unwrap();
    }
    app.run("select.deselect", json!({})).unwrap();
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_auto_select = false;
    app.ui.extras.snap = snap;
    app.ui.view.show.smart_guides = true;
    app
}

/// [`app`] with 80 x 60 px selected inside B, from (620, 420).
fn with_selection(snap: bool) -> Box<PhotocraftApp> {
    let mut app = app(snap);
    app.run("select.rect", json!({"x": 620, "y": 420, "width": 80, "height": 60})).unwrap();
    app
}

/// Drags from (660, 450) by `by`: the lines of the last move.
fn drag(app: &mut PhotocraftApp, by: [f64; 2], m: egui::Modifiers) -> Vec<SnapLine> {
    let to = [660.0 + by[0], 450.0 + by[1]];
    tool_event(app, ToolEvent::Down { x: 660.0, y: 450.0, pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Move { x: 660.0 + by[0] / 2.0, y: 450.0 + by[1] / 2.0, pressure: 1.0 }, m);
    let lines = tool_event_response(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, m).snapped;
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, m);
    lines
}

/// The selection's left edge once the floating pixels are dropped.
fn selection_left(app: &mut PhotocraftApp) -> i32 {
    app.run("select.drop", json!({})).unwrap();
    app.session.active().unwrap().doc.selection.as_ref().unwrap().content_bounds().x0
}

fn line_at(lines: &[SnapLine], x: f64) -> bool {
    lines.iter().any(|l| l.along == Axis::Y && l.position == x)
}

#[test]
fn selected_pixels_stay_beside_another_layers_edge() {
    // ⌥ floats a copy.
    for alt in [false, true] {
        let mut app = with_selection(true);
        let lines = drag(&mut app, [-517.0, 180.0], egui::Modifiers { alt, ..Default::default() });
        assert_eq!(selection_left(&mut app), 103, "alt {alt}: 3 px right of A's left edge");
        assert!(lines.is_empty(), "alt {alt}: {lines:?}");
    }
}

#[test]
fn selected_pixels_snap_to_a_guide_and_the_canvas() {
    // The left edge 3 px past a guide, the right edge 3 px past the canvas centre, the left edge 3 px inside the canvas.
    for (guide, dx, left, line) in [(Some(850), 233.0, 850, 850.0), (None, -197.0, 420, 500.0), (None, -617.0, 0, 0.0)] {
        let mut app = with_selection(true);
        if let Some(at) = guide {
            app.run("view.newGuide", json!({"orientation": "vertical", "position": at})).unwrap();
        }
        let lines = drag(&mut app, [dx, 180.0], egui::Modifiers::NONE);
        assert_eq!(selection_left(&mut app), left, "guide {guide:?}, {dx} px");
        assert!(line_at(&lines, line), "guide {guide:?}, {dx} px: {lines:?}");
    }
}

/// With Snap off an exact coincidence is still marked with the canvas, not with another layer.
#[test]
fn snap_off_marks_the_canvas_but_no_layer_for_selected_pixels() {
    for (dx, line, marked) in [(-520.0, 100.0, false), (-620.0, 0.0, true)] {
        let mut app = with_selection(false);
        let lines = drag(&mut app, [dx, 180.0], egui::Modifiers::NONE);
        assert_eq!(line_at(&lines, line), marked, "{dx} px: {lines:?}");
    }
}

#[test]
fn a_whole_layer_still_snaps_to_another_layer() {
    let mut app = app(true);
    let lines = drag(&mut app, [-497.0, 180.0], egui::Modifiers::NONE);
    let st = app.session.active().unwrap();
    let left = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().content_bounds().x0;
    assert_eq!(left, 100, "B's left edge on A's");
    assert!(line_at(&lines, 100.0), "{lines:?}");
}

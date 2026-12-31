//! #28922: a shape layer with a stroke snaps, dragged or as a target, by its path, not by the outer edge of its stroke.

use serde_json::{Value, json};

use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

/// The issue's document at 100 %: the pixel layer B (600,400)-(750,520) and over it, active, a rectangle shape with its
/// path at (100,100)-(300,260) and `stroke`; the Move tool without Auto-Select, Snap and Smart Guides on.
fn test_document(stroke: &Value) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 1000, "height": 800})).unwrap();
    app.sync_views();
    app.ui.views[0].zoom = 1.0;
    app.ui.views[0].center = [500.0, 400.0];
    app.ui.views[0].clear_pending();
    app.run("layer.new.layer", json!({"name": "B"})).unwrap();
    app.run("select.rect", json!({"x": 600, "y": 400, "width": 150, "height": 120})).unwrap();
    app.run("edit.fill", json!({"color": "#aaaaaa"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("shape.create", json!({"kind": "rect", "rect": [100, 100, 200, 160], "fill": "#5a5a5a", "stroke": stroke})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_auto_select = false;
    app.ui.extras.snap = true;
    app.ui.view.show.smart_guides = true;
    app
}

fn centred_stroke() -> Value {
    json!({"width": 20, "color": "#000000", "align": "center"})
}

fn select(app: &mut PhotocraftApp, name: &str) {
    let id = app.session.active().unwrap().doc.walk().into_iter().find(|(_, _, l)| l.name == name).unwrap().2.id;
    app.run("layer.select", json!({"layer": id.0})).unwrap();
}

/// The active layer's bounds as shown.
fn shown(app: &PhotocraftApp) -> [i32; 4] {
    let st = app.session.active().unwrap();
    let b = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().content_bounds();
    [b.x0, b.y0, b.x1, b.y1]
}

/// Drags the active layer from `from` by `by`: how far it went.
fn drag(app: &mut PhotocraftApp, from: [f64; 2], by: [f64; 2]) -> [i32; 2] {
    let before = shown(app);
    let none = egui::Modifiers::NONE;
    let [x, y] = from;
    tool_event(app, ToolEvent::Down { x, y, pressure: 1.0 }, none);
    tool_event(app, ToolEvent::Move { x: x + by[0] / 2.0, y: y + by[1] / 2.0, pressure: 1.0 }, none);
    tool_event(app, ToolEvent::Move { x: x + by[0], y: y + by[1], pressure: 1.0 }, none);
    tool_event(app, ToolEvent::Up { x: x + by[0], y: y + by[1] }, none);
    let after = shown(app);
    [after[0] - before[0], after[1] - before[1]]
}

/// Where B's left edge ends when it is dropped at `left`, 200 px further down.
fn drop_b(stroke: &Value, left: f64) -> i32 {
    let mut app = test_document(stroke);
    select(&mut app, "B");
    600 + drag(&mut app, [675.0, 460.0], [left - 600.0, 200.0])[0]
}

#[test]
fn a_layer_snaps_to_the_path_of_a_stroked_shape() {
    for (left, ends) in [(103.0, 100), (303.0, 300), (93.0, 100), (313.0, 313)] {
        assert_eq!(drop_b(&centred_stroke(), left), ends, "dropped at {left}");
    }
}

#[test]
fn a_dragged_stroked_shape_snaps_by_its_path() {
    for (dx, moved) in [(653.0, 650), (657.0, 650), (663.0, 663)] {
        // Grabbed near its left edge: a pointer near the window's edge scrolls the view under the drag.
        assert_eq!(drag(&mut test_document(&centred_stroke()), [120.0, 180.0], [dx, 400.0])[0], moved, "dragged by {dx}");
    }
}

/// Without a visible stroke the shape's bounds are its path's; with one they must not be lost where the path has no
/// area: a horizontal line that is only stroked is still a target.
#[test]
fn a_stroked_line_still_snaps_by_what_it_shows() {
    let mut app = test_document(&Value::Null);
    let path = json!({"subpaths": [{"closed": false, "knots": [[100, 600], [300, 600]]}]});
    app.run("shape.create", json!({"kind": "path", "path": path, "fill": null, "stroke": centred_stroke()})).unwrap();
    let st = app.session.active().unwrap();
    let line = st.doc.layer(st.active_layer.unwrap()).unwrap();
    assert_eq!(super::snapping_rect(&st.doc, line.id), Some([100.0, 590.0, 300.0, 610.0]));
}

/// The distances shown while an ⌥-drag duplicates are not measured for strokes and keep running between what shows.
#[test]
fn the_duplicate_drags_distances_keep_the_strokes_edge() {
    let mut app = test_document(&centred_stroke());
    let alt = egui::Modifiers::ALT;
    tool_event(&mut app, ToolEvent::Down { x: 200.0, y: 180.0, pressure: 1.0 }, alt);
    tool_event(&mut app, ToolEvent::Move { x: 200.0, y: 480.0, pressure: 1.0 }, alt);
    let (original, _) = crate::move_distance::current(&mut app, None, false, true).expect("the duplicate's distances");
    assert_eq!([original.x0, original.y0, original.x1, original.y1], [90.0, 90.0, 310.0, 270.0]);
}

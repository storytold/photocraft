//! #27955: with View > Snap To > Slices a Move drag snaps to the edges of a layer-based slice as to those of a slice
//! drawn by hand, but not to a slice that follows the dragged layer itself.

use serde_json::json;

use crate::canvas::{ToolEvent, tool_event};
use crate::menus::view_cmds::SnapTo;
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

/// The issue's document: 1000 x 800, A (100,100)-(300,260), C (400,100)-(500,200) and B (600,400)-(750,520) on top and
/// active; the Move tool without Auto-Select, Snap on with only Snap To > Slices, and the slices shown. The view stays
/// fitted: the 4 px offsets below are within the snap distance at any zoom that fits.
fn test_document() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 1000, "height": 800})).unwrap();
    app.sync_views();
    for (name, rect) in [("A", [100, 100, 200, 160]), ("C", [400, 100, 100, 100]), ("B", [600, 400, 150, 120])] {
        app.run("layer.new.layer", json!({"name": name})).unwrap();
        app.run("select.rect", json!({"x": rect[0], "y": rect[1], "width": rect[2], "height": rect[3]})).unwrap();
        app.run("edit.fill", json!({"color": "#3366ff"})).unwrap();
    }
    app.run("select.deselect", json!({})).unwrap();
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_auto_select = false;
    app.ui.extras.snap = true;
    app.ui.view.snap_to = SnapTo { guides: false, grid: false, layers: false, slices: true, document_bounds: false };
    app.ui.view.extras = true;
    app.ui.view.show.slices = true;
    app
}

/// Layer > New Layer Based Slice on `layer`; B is active again afterwards.
fn slice_layer(app: &mut PhotocraftApp, layer: &str) {
    app.run("layer.select", json!({"name": layer})).unwrap();
    app.run("layer.newLayerBasedSlice", json!({})).unwrap();
    app.run("layer.select", json!({"name": "B"})).unwrap();
}

/// Drags B sideways by `dx`: how far it went.
fn drag_b(app: &mut PhotocraftApp, dx: f64) -> i32 {
    let m = egui::Modifiers::NONE;
    let (x, y) = (675.0 + dx, 460.0);
    let left = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        st.doc.walk().into_iter().find(|(_, _, l)| l.name == "B").unwrap().2.surface().unwrap().content_bounds().x0
    };
    let before = left(app);
    tool_event(app, ToolEvent::Down { x: 675.0, y, pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Move { x: 675.0 + dx / 2.0, y, pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Move { x, y, pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Up { x, y }, m);
    left(app) - before
}

#[test]
fn a_layer_based_slice_pulls_to_its_edges_and_the_canvas_edge() {
    // B's left edge to 104 and to 304, 4 px off the slice's, and its right edge to 996, 4 px off the canvas edge.
    for (dx, moved) in [(-496.0, -500), (-296.0, -300), (246.0, 250)] {
        let mut app = test_document();
        slice_layer(&mut app, "A");
        assert_eq!(drag_b(&mut app, dx), moved, "dragged by {dx}");
    }
}

#[test]
fn the_slice_pulls_where_its_layer_moved_to() {
    let mut app = test_document();
    slice_layer(&mut app, "A");
    app.run("layer.select", json!({"name": "A"})).unwrap();
    app.run("layer.translate", json!({"dx": 40, "dy": 0})).unwrap();
    app.run("layer.select", json!({"name": "B"})).unwrap();
    assert_eq!(drag_b(&mut app, -456.0), -460, "to 144, 4 px off the slice's new left edge");
}

#[test]
fn no_slice_does_not_pull() {
    for dx in [-496.0, 246.0] {
        assert_eq!(f64::from(drag_b(&mut test_document(), dx)), dx);
    }
}

/// The slice moves along with its layer, so the place it leaves does not hold the layer back.
#[test]
fn the_dragged_layers_own_slice_does_not_pull_it() {
    let mut app = test_document();
    slice_layer(&mut app, "B");
    assert_eq!(drag_b(&mut app, 4.0), 4);
    // Nor does it make the canvas edges pull: B's right edge to 996.
    let mut app = test_document();
    slice_layer(&mut app, "B");
    assert_eq!(drag_b(&mut app, 246.0), 246);
    // The slice of a group around B follows B too. Layer > New Layer Based Slice is greyed for a group (#30565), so
    // the group's layer-based slice is stored directly, as a PSD with one would load.
    let mut app = test_document();
    let group = app.run("layer.groupLayers", json!({})).unwrap()["layer"].as_u64().unwrap();
    app.session
        .edit("group slice", |doc, _| {
            let id = doc.slices.next_id().unwrap();
            doc.slices.list.push(photocraft_doc::slices::Slice {
                id,
                origin: photocraft_doc::slices::SliceOrigin::Layer,
                layer: Some(photocraft_doc::LayerId(group)),
                rect: photocraft_geom::Rect::new(600, 400, 750, 520),
                ..Default::default()
            });
            Ok(())
        })
        .unwrap();
    app.run("layer.select", json!({"name": "B"})).unwrap();
    assert_eq!(drag_b(&mut app, 4.0), 4);
}

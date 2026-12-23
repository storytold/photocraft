//! A layer in a hidden group is invisible, so it is no Snap To > Layers target, however deep the group around it is.

use serde_json::json;

use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

/// The issue's document: 1000 x 800, A (100,100)-(300,260) inside `depth` nested groups, C (400,100)-(500,200) and B
/// (600,400)-(750,520) on top and active; the Move tool without Auto-Select, and Snap on with only Snap To > Layers.
/// `hide_group` hides the outermost group. The view stays fitted: the 4 px offsets below are within the snap distance
/// at any zoom that fits.
fn test_document(depth: usize, hide_group: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 1000, "height": 800})).unwrap();
    app.sync_views();
    for (name, rect) in [("A", [100, 100, 200, 160]), ("C", [400, 100, 100, 100]), ("B", [600, 400, 150, 120])] {
        app.run("layer.new.layer", json!({"name": name})).unwrap();
        app.run("select.rect", json!({"x": rect[0], "y": rect[1], "width": rect[2], "height": rect[3]})).unwrap();
        app.run("edit.fill", json!({"color": "#3366ff"})).unwrap();
    }
    app.run("select.deselect", json!({})).unwrap();
    app.run("layer.select", json!({"name": "A"})).unwrap();
    for _ in 0..depth {
        // The new group is active, so the next round wraps it.
        app.run("layer.groupLayers", json!({})).unwrap();
    }
    if hide_group {
        app.run("layer.setProps", json!({"visible": false})).unwrap();
    }
    let doc = &app.session.active().unwrap().doc;
    let (path, _, a) = doc.walk().into_iter().find(|(_, _, l)| l.name == "A").unwrap();
    assert_eq!((path.len(), a.visible, doc.shown_at(&path)), (depth + 1, true, !hide_group), "only the outermost group is hidden");
    app.run("layer.select", json!({"name": "B"})).unwrap();
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_auto_select = false;
    app.ui.extras.snap = true;
    let to = &mut app.ui.view.snap_to;
    (to.guides, to.grid, to.slices, to.document_bounds, to.layers) = (false, false, false, false, true);
    app
}

/// Where B's left edge is now.
fn b_left(app: &PhotocraftApp) -> i32 {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().content_bounds().x0
}

/// Drags B sideways from where it is so that its left edge would land on `left`: where it lands.
fn drag_b_to(app: &mut PhotocraftApp, left: i32) -> i32 {
    let m = egui::Modifiers::NONE;
    let (from, x, y) = (f64::from(b_left(app)) + 75.0, f64::from(left) + 75.0, 460.0);
    tool_event(app, ToolEvent::Down { x: from, y, pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Move { x: (from + x) / 2.0, y, pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Move { x, y, pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Up { x, y }, m);
    b_left(app)
}

/// Shows or hides the outermost group around A, through the same command as its eye.
fn set_group_visible(app: &mut PhotocraftApp, visible: bool) {
    let doc = &app.session.active().unwrap().doc;
    let (path, _, _) = doc.walk().into_iter().find(|(_, _, l)| l.name == "A").unwrap();
    let group = doc.layer_at(&path[..1]).unwrap().id.0;
    app.run("layer.setProps", json!({"layer": group, "visible": visible})).unwrap();
}

#[test]
fn a_layer_in_a_hidden_group_does_not_pull() {
    for depth in [1, 2] {
        assert_eq!(drag_b_to(&mut test_document(depth, true), 104), 104, "A inside {depth} group(s)");
        assert_eq!(drag_b_to(&mut test_document(depth, true), 404), 400, "C outside the hidden group still pulls");
    }
}

#[test]
fn a_layer_in_a_shown_group_pulls() {
    for depth in [1, 2] {
        assert_eq!(drag_b_to(&mut test_document(depth, false), 104), 100, "A inside {depth} group(s)");
    }
}

#[test]
fn hiding_the_group_between_drags_drops_the_target() {
    for depth in [1, 2] {
        let mut app = test_document(depth, false);
        assert_eq!(drag_b_to(&mut app, 104), 100, "A inside {depth} shown group(s)");
        set_group_visible(&mut app, false);
        assert_eq!(drag_b_to(&mut app, 700), 700, "away from A");
        assert_eq!(drag_b_to(&mut app, 104), 104, "A inside {depth} group(s), hidden since the last drag");
    }
}

#[test]
fn showing_the_group_between_drags_brings_the_target_back() {
    for depth in [1, 2] {
        let mut app = test_document(depth, true);
        assert_eq!(drag_b_to(&mut app, 104), 104, "A inside {depth} hidden group(s)");
        set_group_visible(&mut app, true);
        assert_eq!(drag_b_to(&mut app, 700), 700, "away from A");
        assert_eq!(drag_b_to(&mut app, 104), 100, "A inside {depth} group(s), shown since the last drag");
    }
}

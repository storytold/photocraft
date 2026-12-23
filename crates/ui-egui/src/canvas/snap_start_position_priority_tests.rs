//! #27204: a layer dragged with the Move tool snaps to another target in reach, also when it is as near or nearer to where
//! it started.

use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

/// Drags P by `by` at 100 % with Snap and Smart Guides on, in the issue's 1000 x 700 document: Board1 50,50 to 450,450
/// with P (100 x 100) at 113,137, and Board2 600,80 to 900,380. Where P's top left corner ends.
fn drag_p(by: [f64; 2]) -> [i32; 2] {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 1000, "height": 700})).unwrap();
    app.run("layer.new.artboard", json!({"rect": [600, 80, 300, 300], "name": "Board2"})).unwrap();
    let board = app.run("layer.new.artboard", json!({"rect": [50, 50, 400, 400], "name": "Board1"})).unwrap();
    let p = app.run("layer.new.layer", json!({"name": "P"})).unwrap();
    app.run("layer.moveTo", json!({"layer": p["layer"], "target": board["layer"], "position": "into"})).unwrap();
    app.run("select.rect", json!({"x": 113, "y": 137, "width": 100, "height": 100})).unwrap();
    app.run("edit.fill", json!({"color": "#3366ff"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.sync_views();
    app.ui.views[0].zoom = 1.0;
    app.ui.views[0].center = [180.0, 180.0];
    app.ui.views[0].clear_pending();
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_auto_select = false;
    app.ui.extras.snap = true;
    app.ui.view.show.smart_guides = true;
    let none = egui::Modifiers::NONE;
    let [x, y] = [163.0, 187.0];
    tool_event(&mut app, ToolEvent::Down { x, y, pressure: 1.0 }, none);
    tool_event(&mut app, ToolEvent::Move { x: x + by[0] / 2.0, y: y + by[1] / 2.0, pressure: 1.0 }, none);
    tool_event(&mut app, ToolEvent::Move { x: x + by[0], y: y + by[1], pressure: 1.0 }, none);
    tool_event(&mut app, ToolEvent::Up { x: x + by[0], y: y + by[1] }, none);
    let st = app.session.active().unwrap();
    let p = st.doc.walk().into_iter().find(|(_, _, l)| l.name == "P").unwrap().2.surface().unwrap().content_bounds();
    [p.x0, p.y0]
}

#[test]
fn a_board_in_reach_wins_over_the_start_position() {
    // Sideways, P's left lands on Board1's left (50) or its centre on Board1's (250), and P's bottom goes from its
    // start's 237 to Board2's centre at 230.
    assert_eq!(drag_p([-59.0, 0.0]), [50, 130]);
    assert_eq!(drag_p([83.0, 0.0]), [200, 130]);
    // Up, P's top goes to Board2's top (80), 4 px away; P's centre is 3 px from its start's top.
    assert_eq!(drag_p([0.0, -53.0]), [113, 80]);
}

//! #28547: a selection box that starts beside the artboards and touches no layer leaves none
//! selected.

use egui::Modifiers;
use serde_json::json;

use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

/// A document with a selected layer whose square lies at 200,200 to 240,240; with `board`, on an
/// artboard at 50,50 to 450,450. The Move tool has Auto-Select on.
fn app(board: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 600, "height": 500, "background": "transparent"})).unwrap();
    app.sync_views();
    if board {
        app.run("layer.new.artboard", json!({"name": "Board1", "rect": [50, 50, 400, 400]})).unwrap();
    }
    app.run("layer.new.layer", json!({"name": "C"})).unwrap();
    app.run("select.rect", json!({"x": 200, "y": 200, "width": 40, "height": 40})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_auto_select = true;
    app
}

/// Drags a box and returns how many layers are selected after it.
fn selected(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], mods: Modifiers) -> usize {
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, mods);
    app.session.active().unwrap().selected_layers().len()
}

const BESIDE: [f64; 2] = [20.0, 470.0];
const EMPTY_SPOT: [f64; 2] = [80.0, 400.0];

#[test]
fn an_empty_box_from_beside_the_boards_clears_the_selection() {
    let mut app = app(true);
    let board = app.session.active().unwrap().doc.layers.iter().find(|l| l.artboard().is_some()).unwrap().artboard().unwrap().rect;
    assert!(!board.contains(BESIDE[0] as i32, BESIDE[1] as i32) && board.contains(EMPTY_SPOT[0] as i32, EMPTY_SPOT[1] as i32));
    assert_eq!(app.session.active().unwrap().selected_layers().len(), 1);
    assert_eq!(selected(&mut app, BESIDE, EMPTY_SPOT, Modifiers::SHIFT), 1, "Shift keeps it");
    assert_eq!(selected(&mut app, BESIDE, EMPTY_SPOT, Modifiers::NONE), 0);
    assert_eq!(selected(&mut app, BESIDE, [210.0, 210.0], Modifiers::NONE), 1, "a box that touches a layer selects it");
}

#[test]
fn without_artboards_an_empty_box_keeps_the_selection() {
    let mut app = app(false);
    assert_eq!(selected(&mut app, [-60.0, -60.0], [-20.0, -20.0], Modifiers::NONE), 1, "outside the canvas");
    assert_eq!(selected(&mut app, [10.0, 10.0], [60.0, 60.0], Modifiers::NONE), 1, "on empty canvas");
}

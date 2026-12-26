//! #28547: a selection box that starts beside the artboards and touches no layer leaves none
//! selected.

use egui::Modifiers;
use photocraft_doc::LayerId;
use serde_json::json;

use super::move_marquee_space_tests::space;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

/// A document with a selected layer whose square lies at 200,200 to 240,240; with `board`, on an
/// artboard at 50,50 to 450,450. The Move tool has Auto-Select on.
fn app(board: bool) -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 600, "height": 500, "background": "transparent"})).unwrap();
    app.sync_views();
    if board {
        app.run("layer.new.artboard", json!({"name": "Board1", "rect": [50, 50, 400, 400]})).unwrap();
    }
    app.run("layer.new.layer", json!({"name": "C"})).unwrap();
    let c = app.session.active().unwrap().active_layer.unwrap();
    app.run("select.rect", json!({"x": 200, "y": 200, "width": 40, "height": 40})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_auto_select = true;
    (app, c)
}

/// Drags a box and returns the layers selected after it, which the drag showed already.
fn selected(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], mods: Modifiers) -> Vec<LayerId> {
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, mods);
    let dragged = app.session.active().unwrap().selected_layers().to_vec();
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, mods);
    let released = app.session.active().unwrap().selected_layers().to_vec();
    assert_eq!(dragged, released);
    released
}

const BESIDE: [f64; 2] = [20.0, 470.0];
const EMPTY_SPOT: [f64; 2] = [80.0, 400.0];

#[test]
fn an_empty_box_from_beside_the_boards_clears_the_selection() {
    let (mut app, c) = app(true);
    let board = app.session.active().unwrap().doc.layers.iter().find(|l| l.artboard().is_some()).unwrap().artboard().unwrap().rect;
    assert!(!board.contains(BESIDE[0] as i32, BESIDE[1] as i32) && board.contains(EMPTY_SPOT[0] as i32, EMPTY_SPOT[1] as i32));
    assert_eq!(app.session.active().unwrap().selected_layers(), [c]);
    assert_eq!(selected(&mut app, BESIDE, EMPTY_SPOT, Modifiers::SHIFT), [c], "Shift keeps it");
    assert_eq!(selected(&mut app, BESIDE, EMPTY_SPOT, Modifiers::NONE), [] as [LayerId; 0]);
    assert_eq!(selected(&mut app, BESIDE, [210.0, 210.0], Modifiers::NONE), [c], "a box that touches a layer selects it");
}

/// Space moves the whole box onto the board; it still began beside it.
#[test]
fn an_empty_box_that_space_moves_onto_the_board_clears_the_selection() {
    let (mut app, c) = app(true);
    assert_eq!(app.session.active().unwrap().selected_layers(), [c]);
    tool_event(&mut app, ToolEvent::Down { x: BESIDE[0], y: BESIDE[1], pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Move { x: 30.0, y: 460.0, pressure: 1.0 }, Modifiers::NONE);
    space(&mut app, true);
    tool_event(&mut app, ToolEvent::Move { x: 110.0, y: 400.0, pressure: 1.0 }, Modifiers::NONE);
    let start = app.layer_box.as_ref().unwrap().start;
    assert!(start[0] > 50.0 && start[1] < 450.0, "the box is on the board: {start:?}");
    tool_event(&mut app, ToolEvent::Up { x: 110.0, y: 400.0 }, Modifiers::NONE);
    space(&mut app, false);
    assert_eq!(app.session.active().unwrap().selected_layers(), [] as [LayerId; 0]);
}

#[test]
fn without_artboards_an_empty_box_keeps_the_selection() {
    let (mut app, c) = app(false);
    assert_eq!(selected(&mut app, [-60.0, -60.0], [-20.0, -20.0], Modifiers::NONE), [c], "outside the canvas");
    assert_eq!(selected(&mut app, [10.0, 10.0], [60.0, 60.0], Modifiers::NONE), [c], "on empty canvas");
}

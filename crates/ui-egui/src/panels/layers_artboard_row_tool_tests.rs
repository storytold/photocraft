//! #19671: with the Move tool current, a click on an artboard row in the Layers panel selects the board and
//! makes the Artboard tool current, as in the reference application. Every other tool, every other row, and a
//! `layer.select` run by a command keep today's behaviour.

use craft::behavior::SelectionChange;
use craft::layers::ui::panel::{LayerSelect, LayersEvent};
use photocraft_doc::LayerId;
use serde_json::json;

use super::apply_layers_events;
use crate::PhotocraftApp;
use crate::state::Tool;

/// A 200 x 100 document: an artboard "Board" with the layer "Inside" in it, and the top-level group "Grp".
/// Returns the app and the ids of the board, the layer inside it, the group, and the Move tool is current.
fn app() -> (Box<PhotocraftApp>, u64, u64, u64) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    let id = |r: Result<serde_json::Value, String>| r.expect("the command runs")["layer"].as_u64().expect("a layer id");
    let board = id(app.run("layer.new.artboard", json!({"name": "Board", "x": 20, "y": 20, "width": 120, "height": 60})));
    let inside = id(app.run("layer.new.layer", json!({"name": "Inside"})));
    // A top-level layer and a group around it: select the Background first so the new layer lands outside the board.
    app.run("layer.select", json!({"name": "Background"})).unwrap();
    let loose = id(app.run("layer.new.layer", json!({"name": "Loose"})));
    let group = id(app.run("layer.groupLayers", json!({"layer": loose, "name": "Grp"})));
    app.sync_views();
    crate::tool_memory::select(&mut app, Tool::Move);
    (app, board, inside, group)
}

/// A panel row click selecting exactly `ids`.
fn row_click(app: &mut PhotocraftApp, ids: &[u64]) {
    let ctx = app.ctx().clone();
    let change = SelectionChange::Set(ids.iter().map(|&id| LayerId(id)).collect());
    apply_layers_events(app, &ctx, vec![LayersEvent::Select(LayerSelect::new(change, None))]);
}

fn active(app: &PhotocraftApp) -> Option<LayerId> {
    app.session.active().unwrap().active_layer
}

fn inside_children(app: &PhotocraftApp, board: u64) -> bool {
    let doc = app.session.active().unwrap().doc.clone();
    doc.layer(LayerId(board)).and_then(|l| l.children().map(|c| c.iter().any(|k| k.id.0 != 0))).unwrap_or(false)
}

/// Done-when row 1: Move active, a click on the board's row selects the board and makes the Artboard tool current.
#[test]
fn a_row_click_on_an_artboard_with_move_makes_the_artboard_tool_current() {
    let (mut app, board, _, _) = app();
    row_click(&mut app, &[board]);
    assert_eq!(active(&app), Some(LayerId(board)), "the board is selected");
    assert_eq!(app.ui.tool, Tool::Artboard, "the Artboard tool is active");
}

/// Done-when row 2: each measured tool keeps its tool; the board is still selected.
#[test]
fn a_row_click_on_an_artboard_keeps_every_other_tool() {
    for tool in [Tool::Brush, Tool::RectMarquee, Tool::Type, Tool::Pen, Tool::Gradient, Tool::Eyedropper, Tool::Hand, Tool::Crop] {
        let (mut app, board, _, _) = app();
        crate::tool_memory::select(&mut app, tool);
        row_click(&mut app, &[board]);
        assert_eq!(active(&app), Some(LayerId(board)), "{tool:?} still selects the board");
        assert_eq!(app.ui.tool, tool, "{tool:?} keeps its tool");
    }
}

/// Done-when row 3: a click on a layer row inside the board keeps the Move tool.
#[test]
fn a_row_click_on_a_layer_inside_the_board_keeps_move() {
    let (mut app, board, inside, _) = app();
    assert!(inside_children(&app, board), "the test document has a layer inside the board");
    row_click(&mut app, &[inside]);
    assert_eq!(active(&app), Some(LayerId(inside)), "the layer is selected");
    assert_eq!(app.ui.tool, Tool::Move, "Move stays");
}

/// Done-when row 3: a click on a plain group row keeps the Move tool.
#[test]
fn a_row_click_on_a_plain_group_keeps_move() {
    let (mut app, _, _, group) = app();
    row_click(&mut app, &[group]);
    assert_eq!(active(&app), Some(LayerId(group)), "the group is selected");
    assert_eq!(app.ui.tool, Tool::Move, "Move stays");
}

/// Done-when row 4: selecting a board over automation keeps today's behaviour.
#[test]
fn a_layer_select_command_on_a_board_keeps_the_current_tool() {
    let (mut app, board, _, _) = app();
    app.run("layer.select", json!({"layer": board, "mode": "replace"})).expect("the command runs");
    assert_eq!(active(&app), Some(LayerId(board)), "the board is selected");
    assert_eq!(app.ui.tool, Tool::Move, "the tool is unchanged");
}

/// Not measured, so today's behaviour: a multi-row selection that includes a board does not switch.
#[test]
fn a_multi_row_selection_including_a_board_keeps_move() {
    let (mut app, board, inside, _) = app();
    row_click(&mut app, &[inside, board]);
    assert_eq!(app.ui.tool, Tool::Move, "Move stays");
}

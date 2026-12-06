//! #19671: with the Move tool current, a click on an artboard row in the Layers panel selects the board and
//! makes the Artboard tool current, as in the reference application. A click on any other row, on a sub-row or
//! a thumbnail part, a selection the panel makes without a plain row click (filter bar, right-click, keys), a
//! select that never lands, and a `layer.select` run by a command all keep today's behaviour.

use craft::behavior::SelectionChange;
use craft::layers::ui::panel::{LayerSelect, LayersEvent};
use craft::layers::ui::tree::{LayerPart, LayerRowKey};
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

/// A row click on the name field selecting exactly `ids` (the panel body names the clicked row's `part` and leaves
/// `row` None for a layer row).
fn row_click(app: &mut PhotocraftApp, ids: &[u64]) {
    let ctx = app.ctx().clone();
    let change = SelectionChange::Set(ids.iter().map(|&id| LayerId(id)).collect());
    apply_layers_events(app, &ctx, vec![LayersEvent::Select(LayerSelect::new(change, Some(LayerPart::Pixels)))]);
}

/// A click like the panel body's, but on another row part (`part`) or sub-row (`row`).
fn row_click_at(app: &mut PhotocraftApp, ids: &[u64], part: Option<LayerPart>, row: Option<LayerRowKey<LayerId>>) {
    let ctx = app.ctx().clone();
    let change = SelectionChange::Set(ids.iter().map(|&id| LayerId(id)).collect());
    let mut select = LayerSelect::new(change, part);
    select.row = row;
    apply_layers_events(app, &ctx, vec![LayersEvent::Select(select)]);
}

/// A select the Layers filter bar, a right-click or a key makes: `part` None, `row` None for a layer row.
fn panel_select_without_click(app: &mut PhotocraftApp, ids: &[u64]) {
    row_click_at(app, ids, None, None);
}

fn active(app: &PhotocraftApp) -> Option<LayerId> {
    app.session.active().unwrap().active_layer
}

/// The board has exactly the clicked child `inside`.
fn child_of(app: &PhotocraftApp, board: u64, inside: u64) -> bool {
    let doc = app.session.active().unwrap().doc.clone();
    doc.layer(LayerId(board)).and_then(|l| l.children().map(|c| c.iter().any(|k| k.id == LayerId(inside)))).unwrap_or(false)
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
    assert!(child_of(&app, board, inside), "the clicked layer is a child of the board");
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

/// Done-when row 4: selecting a board over automation keeps today's behaviour. The command never enters the panel's
/// event mapping at all, so this pins the boundary from the other side (a guard test, passing with and without the
/// switch).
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

/// Not measured: a select the filter bar emits when the filter hides rows is the same `Set` without a click part -
/// it keeps Move.
#[test]
fn a_filter_bar_select_of_a_board_keeps_move() {
    let (mut app, board, _, _) = app();
    panel_select_without_click(&mut app, &[board]);
    assert_eq!(active(&app), Some(LayerId(board)), "the board is still selected");
    assert_eq!(app.ui.tool, Tool::Move, "Move stays");
}

/// Not measured: a right-click that selects an unselected board row first sends the same select with no part and
/// opens its menu - it keeps Move.
#[test]
fn a_right_click_select_of_a_board_keeps_move() {
    let (mut app, board, _, _) = app();
    panel_select_without_click(&mut app, &[board]);
    assert_eq!(active(&app), Some(LayerId(board)), "the board is selected");
    assert_eq!(app.ui.tool, Tool::Move, "Move stays");
}

/// Not measured: arrow-key navigation selects with no click part - it keeps Move.
#[test]
fn an_arrow_key_select_of_a_board_keeps_move() {
    let (mut app, board, _, _) = app();
    panel_select_without_click(&mut app, &[board]);
    assert_eq!(active(&app), Some(LayerId(board)), "the board is selected");
    assert_eq!(app.ui.tool, Tool::Move, "Move stays");
}

/// Not measured: a click on a Drop Shadow sub-row under the board selects the board but names its `row` - it keeps Move.
#[test]
fn a_effects_sub_row_click_under_a_board_keeps_move() {
    let (mut app, board, _, _) = app();
    app.run("layer.select", json!({"layer": board})).expect("the board is selected");
    app.run("layer.layerStyle.dropShadow", json!({})).expect("the board gets a Drop Shadow");
    row_click_at(&mut app, &[board], Some(LayerPart::Pixels), Some(LayerRowKey::Effects(LayerId(board), None)));
    assert_eq!(active(&app), Some(LayerId(board)), "the board is selected");
    assert_eq!(app.ui.tool, Tool::Move, "Move stays");
}

/// Not measured: a click on the board's mask thumbnail names that part - it keeps Move.
#[test]
fn a_mask_part_click_on_a_board_keeps_move() {
    let (mut app, board, _, _) = app();
    app.run("layer.select", json!({"layer": board})).expect("the board is selected");
    app.run("layer.layerMask.revealAll", json!({})).expect("the board gets a layer mask");
    row_click_at(&mut app, &[board], Some(LayerPart::LayerMask), None);
    assert_eq!(active(&app), Some(LayerId(board)), "the board is selected");
    assert_eq!(app.ui.tool, Tool::Move, "Move stays");
}

/// "Move current" is the resolved tool: with Brush held down by a spring to Move, a board row click must not call
/// select (which would drop the spring) - the underlying tool comes back.
#[test]
fn a_spring_to_move_over_a_board_row_keeps_the_spring() {
    let (mut app, board, _, _) = app();
    crate::tool_memory::select(&mut app, Tool::Brush);
    app.ui.tool = Tool::Move;
    app.ui.spring =
        Some(crate::spring_tools::Spring { previous: Tool::Brush, tool: Tool::Move, keys: vec!['v'], since: 0.0, up: None, used: true, released: true });
    row_click(&mut app, &[board]);
    assert_eq!(active(&app), Some(LayerId(board)), "the board is selected");
    assert!(app.ui.spring.is_some(), "the held spring survives the click");
    assert_eq!(app.ui.tool, Tool::Move, "the temporary Move stands during the click");
    assert_eq!(crate::tool_memory::selected(&app), Tool::Brush, "releasing the letter returns to Brush");
}

/// The switch lands only when the select did: the armed action pair runs in order, and when the
/// `layer.select` is refused the marker must not switch. (Red without the landed check in run_actions.)
#[test]
fn a_board_row_click_with_a_refused_select_keeps_move() {
    let (mut app, board, _, _) = app();
    let ctx = app.ctx().clone();
    super::run_actions(
        &mut app,
        &ctx,
        vec![("layer.select".into(), json!({"layer": 999_999, "mode": "replace"})), ("ui.artboardToolFromRowClick".into(), json!({"layer": board}))],
    );
    assert_ne!(active(&app), Some(LayerId(board)), "the refused select leaves the board unselected");
    assert_eq!(app.ui.tool, Tool::Move, "the armed switch does not fire for a select that never landed");
}

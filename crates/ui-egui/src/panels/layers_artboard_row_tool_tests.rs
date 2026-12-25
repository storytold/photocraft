//! #19671: with the Move tool current, a click on an artboard row in the Layers panel selects the board and makes the
//! Artboard tool current, as in the reference application. Every other tool, a layer or group row, a select the panel
//! makes without a click (a key, a right-click, the filter bar), a modified click, a sub-row or mask thumbnail, a
//! select that never lands, and a `layer.select` run over automation keep today's behaviour.
//! Built on @hnoerenberg's tests in #20954.

use craft::behavior::SelectionChange;
use craft::keymap::Mods;
use craft::layers::ui::panel::{LayerSelect, LayersEvent};
use craft::layers::ui::tree::{LayerPart, LayerRowKey};
use photocraft_doc::LayerId;
use serde_json::json;

use super::apply_layers_events;
use crate::PhotocraftApp;
use crate::state::Tool;

/// A 200 x 100 document: an artboard "Board" with the layer "Inside" in it, and the top-level group "Grp".
/// Returns the app, with the Move tool current, and the ids of the board, the layer inside it and the group.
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

/// The panel's select of exactly `ids`, as `edit` leaves it.
fn panel_select(app: &mut PhotocraftApp, ids: &[u64], edit: impl FnOnce(LayerSelect<LayerId>) -> LayerSelect<LayerId>) {
    let ctx = app.ctx().clone();
    let change = SelectionChange::Set(ids.iter().map(|&id| LayerId(id)).collect());
    apply_layers_events(app, &ctx, vec![LayersEvent::Select(edit(LayerSelect::new(change, None)))]);
}

/// A plain click on the rows' name area selecting exactly `ids`, as the panel reports it.
fn row_click(app: &mut PhotocraftApp, ids: &[u64]) {
    panel_select(app, ids, LayerSelect::by_click);
}

fn active(app: &PhotocraftApp) -> Option<LayerId> {
    app.session.active().unwrap().active_layer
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

/// Done-when row 3: a click on a layer row inside the board, or on a plain group row, keeps the Move tool.
#[test]
fn a_row_click_on_a_layer_inside_the_board_or_a_group_keeps_move() {
    let (mut app, board, inside, group) = app();
    let doc = app.session.active().unwrap().doc.clone();
    assert!(
        doc.layer(LayerId(board)).and_then(|l| l.children()).is_some_and(|c| c.iter().any(|k| k.id == LayerId(inside))),
        "the clicked layer is in the board"
    );
    for row in [inside, group] {
        row_click(&mut app, &[row]);
        assert_eq!(active(&app), Some(LayerId(row)), "the row is selected");
        assert_eq!(app.ui.tool, Tool::Move, "Move stays");
    }
}

/// Done-when row 4: a `layer.select` over automation keeps the tool.
#[test]
fn a_layer_select_command_on_a_board_keeps_the_current_tool() {
    let (mut app, board, _, _) = app();
    app.run("layer.select", json!({"layer": board, "mode": "replace"})).expect("the command runs");
    assert_eq!(active(&app), Some(LayerId(board)), "the board is selected");
    assert_eq!(app.ui.tool, Tool::Move, "the tool is unchanged");
}

/// Not measured, so today's behaviour: a select of the board the panel makes without a click (an arrow key, a
/// right-click, the filter bar), a modified click, a click on an effects sub-row or the mask thumbnail, and a
/// multi-row click keep Move.
#[test]
fn a_select_of_a_board_that_is_no_plain_row_click_keeps_move() {
    type Edit = fn(LayerSelect<LayerId>) -> LayerSelect<LayerId>;
    let cases: [(&str, Edit); 5] = [
        ("a select without a click", |select| select),
        ("a Shift click", |select| {
            let mut select = select.by_click();
            select.mods = Mods { shift: true, ..Mods::default() };
            select
        }),
        ("a Ctrl click", |select| {
            let mut select = select.by_click();
            select.mods = Mods { ctrl: true, ..Mods::default() };
            select
        }),
        ("a mask thumbnail click", |select| {
            let mut select = select.by_click();
            select.part = Some(LayerPart::LayerMask);
            select
        }),
        ("an effects sub-row click", |select| select.by_click().on_row(&LayerRowKey::Effects(LayerId(0), None))),
    ];
    for (case, edit) in cases {
        let (mut app, board, _, _) = app();
        panel_select(&mut app, &[board], edit);
        assert_eq!(active(&app), Some(LayerId(board)), "{case}: the board is selected");
        assert_eq!(app.ui.tool, Tool::Move, "{case}: Move stays");
    }
    let (mut app, board, inside, _) = app();
    row_click(&mut app, &[inside, board]);
    assert_eq!(app.ui.tool, Tool::Move, "a multi-row click: Move stays");
}

/// A Move tool spring-loaded over Brush is not the Move tool chosen: the click keeps the spring, so releasing the
/// letter gives Brush back.
#[test]
fn a_spring_loaded_move_over_brush_keeps_the_spring() {
    let (mut app, board, _, _) = app();
    crate::tool_memory::select(&mut app, Tool::Brush);
    app.ui.tool = Tool::Move;
    app.ui.spring = Some(crate::spring_tools::Spring {
        previous: Tool::Brush,
        tool: Tool::Move,
        keys: vec!['v'],
        commands: Vec::new(),
        since: 0.0,
        up: None,
        used: true,
        released: false,
        commits_pencil_normal: false,
    });
    row_click(&mut app, &[board]);
    assert_eq!(active(&app), Some(LayerId(board)), "the board is selected");
    assert!(app.ui.spring.is_some(), "the held spring survives the click");
    assert_eq!(crate::tool_memory::selected(&app), Tool::Brush, "releasing the letter returns to Brush");
}

/// The switch waits for the select: a refused select leaves the board unselected and the Move tool current.
#[test]
fn a_board_row_click_whose_select_is_refused_keeps_move() {
    let (mut app, board, _, _) = app();
    let ctx = app.ctx().clone();
    let actions =
        vec![("layer.select".into(), json!({"layer": 999_999, "mode": "replace"})), (super::ARTBOARD_TOOL_AFTER_ROW_CLICK.into(), json!({"layer": board}))];
    super::run_actions(&mut app, &ctx, actions);
    assert_ne!(active(&app), Some(LayerId(board)), "the refused select leaves the board unselected");
    assert_eq!(app.ui.tool, Tool::Move, "the switch does not fire for a select that never landed");
}

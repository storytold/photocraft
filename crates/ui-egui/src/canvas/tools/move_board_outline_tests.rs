//! #25459: while the Move tool drags a board that lines up with another board, both boards are outlined in the Smart
//! Guides colour; with View › Show › Smart Guides off nothing is outlined (the board still snaps), and a layer drag
//! outlines no board. Driven through the canvas host's real press, moves and release.

use egui::Modifiers;
use photocraft_doc::LayerId;
use serde_json::json;

use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

fn id(v: &serde_json::Value) -> LayerId {
    LayerId(v["layer"].as_u64().unwrap())
}

/// The issue's document: 1000 × 700, Board1 at 50,50-450,450 and Board2 at 550,50-950,450 holding a layer C, with
/// Board2 selected, the Move tool, Auto-Select off, View › Snap and Smart Guides on. Returns the app, Board1, Board2
/// and C.
fn boards() -> (Box<PhotocraftApp>, LayerId, LayerId, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    let s = &mut app.session;
    s.execute("file.new", json!({"width": 1000, "height": 700})).unwrap();
    let one = id(&s.execute("layer.new.artboard", json!({"rect": [50, 50, 400, 400], "name": "Board1"})).unwrap());
    let two = id(&s.execute("layer.new.artboard", json!({"rect": [550, 50, 400, 400], "name": "Board2"})).unwrap());
    s.execute("layer.select", json!({"layer": two.0})).unwrap();
    let c = id(&s.execute("layer.new.layer", json!({"name": "C"})).unwrap());
    s.execute("layer.moveTo", json!({"layer": c.0, "target": two.0, "position": "into"})).unwrap();
    s.execute("select.rect", json!({"x": 600, "y": 100, "width": 100, "height": 100})).unwrap();
    s.execute("edit.fill", json!({"color": "#20a040"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("layer.select", json!({"layer": two.0})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_auto_select = false;
    app.ui.extras.snap = true;
    app.ui.view.show.smart_guides = true;
    (app, one, two, c)
}

fn rect(app: &PhotocraftApp, board: LayerId) -> [f64; 4] {
    let r = app.session.active().unwrap().doc.layer(board).unwrap().artboard().unwrap().rect;
    [r.x0, r.y0, r.x1, r.y1].map(f64::from)
}

/// Presses at `from` and drags by `by` with the button still down; returns the outlined boards before the release.
fn outlines_while_dragging(app: &mut PhotocraftApp, from: [f64; 2], by: [f64; 2]) -> Vec<[f64; 4]> {
    let m = Modifiers::NONE;
    let to = [from[0] + by[0], from[1] + by[1]];
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Move { x: from[0] + by[0] / 2.0, y: from[1] + by[1] / 2.0, pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, m);
    let outlines = app.canvas_tools.mover.board_outlines().to_vec();
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, m);
    outlines
}

#[test]
fn a_board_dragged_into_line_with_another_outlines_both() {
    let (mut app, one, two, _) = boards();
    let (r1, r2) = (rect(&app, one), rect(&app, two));
    // 4 px down from an empty spot of Board2: the board snaps back to Board1's top.
    let outlines = outlines_while_dragging(&mut app, [800.0, 350.0], [0.0, 4.0]);
    assert!(outlines.contains(&r1), "Board1 is outlined: {outlines:?}");
    assert!(outlines.contains(&r2), "Board2, snapped back in line, is outlined: {outlines:?}");
    assert_eq!(outlines.len(), 2);
    assert_eq!(rect(&app, two), r2, "the drag snapped back");
    assert_eq!(app.ui.tool, Tool::Move, "the Move tool stays active");
}

#[test]
fn a_board_out_of_line_outlines_nothing() {
    let (mut app, ..) = boards();
    let outlines = outlines_while_dragging(&mut app, [800.0, 350.0], [0.0, 30.0]);
    assert!(outlines.is_empty(), "no edge or centre lines up: {outlines:?}");
}

#[test]
fn smart_guides_off_outlines_nothing_but_the_board_still_snaps() {
    let (mut app, _, two, _) = boards();
    app.ui.view.show.smart_guides = false;
    let r2 = rect(&app, two);
    let outlines = outlines_while_dragging(&mut app, [800.0, 350.0], [0.0, 4.0]);
    assert!(outlines.is_empty(), "{outlines:?}");
    assert_eq!(rect(&app, two), r2, "the board still snapped back");
}

#[test]
fn view_extras_off_outlines_nothing_but_the_board_still_snaps() {
    let (mut app, _, two, _) = boards();
    app.ui.view.extras = false;
    let r2 = rect(&app, two);
    let outlines = outlines_while_dragging(&mut app, [800.0, 350.0], [0.0, 4.0]);
    assert!(outlines.is_empty(), "{outlines:?}");
    assert_eq!(rect(&app, two), r2, "the board still snapped back");
}

#[test]
fn snap_off_outlines_nothing_for_a_board_dragged_exactly_into_line() {
    let (mut app, one, two, _) = boards();
    app.ui.extras.snap = false;
    let (r1, r2) = (rect(&app, one), rect(&app, two));
    // Board2 starts at Board1's top, so a drag along x keeps the tops exactly in line.
    let outlines = outlines_while_dragging(&mut app, [800.0, 350.0], [10.0, 0.0]);
    assert!(outlines.is_empty(), "{outlines:?}");
    assert_ne!(rect(&app, two), r2, "the board moved");
    assert_eq!(rect(&app, one), r1);
}

#[test]
fn a_layer_drag_outlines_no_board() {
    let (mut app, _, _, c) = boards();
    app.session.execute("layer.select", json!({"layer": c.0})).unwrap();
    app.sync_views();
    let outlines = outlines_while_dragging(&mut app, [650.0, 150.0], [0.0, 4.0]);
    assert!(outlines.is_empty(), "only boards in the drag are outlined: {outlines:?}");
}

#[test]
fn a_hidden_board_that_lines_up_is_not_outlined() {
    let (mut app, one, two, _) = boards();
    // Board2 starts at Board1's top, so a drag along x keeps the tops exactly in line.
    let outlined = outlines_while_dragging(&mut app, [800.0, 350.0], [10.0, 0.0]);
    assert!(outlined.contains(&rect(&app, one)), "control: Board1 is outlined while it shows: {outlined:?}");
    app.session.execute("layer.hideLayers", json!({"layer": one.0})).unwrap();
    app.session.execute("layer.select", json!({"layer": two.0})).unwrap();
    app.sync_views();
    let outlines = outlines_while_dragging(&mut app, [800.0, 350.0], [10.0, 0.0]);
    assert!(outlines.is_empty(), "Board1 is hidden, so it is no snap target and lining up with it is not outlined: {outlines:?}");
}

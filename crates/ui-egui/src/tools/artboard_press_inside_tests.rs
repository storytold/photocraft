//! The Artboard tool's presses inside a board (#19827): the board moves by its name label, a press inside the
//! board hands its drag to the Move tool, which stays selected and picks and moves the layer there (#33046).

use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{self, ToolEvent, tool_event};
use crate::state::Tool;

/// The issue's document: "Artboard 1" at 100,100-400,400 holding a filled square at 150,150-210,210, with the Artboard
/// tool selected and the board active. Returns the app and the board.
fn board() -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let s = &mut app.session;
    s.execute("file.new", json!({"width": 1000, "height": 800, "background": "transparent"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 150, "y": 150, "width": 60, "height": 60})).unwrap();
    s.execute("edit.fill", json!({"color": "#c02020"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    let board = LayerId(s.execute("layer.new.artboardFromLayers", json!({"name": "Artboard 1"})).unwrap()["layer"].as_u64().unwrap());
    s.execute("layer.artboard.set", json!({"layer": board.0, "rect": [100, 100, 300, 300], "moveContents": false})).unwrap();
    s.execute("layer.select", json!({"layer": board.0})).unwrap();
    app.sync_views();
    app.ui.extras.snap = false;
    app.ui.view.show.smart_guides = false;
    app.ui.tool = Tool::Artboard;
    testing::shown(&mut app);
    (app, board)
}

fn rect(app: &PhotocraftApp, board: LayerId) -> photocraft_geom::Rect {
    app.session.active().unwrap().doc.layer(board).and_then(|l| l.artboard()).unwrap().rect
}

/// The left, top corner of the square's pixels.
fn square_at(app: &PhotocraftApp, square: LayerId) -> [f64; 2] {
    let doc = &app.session.active().unwrap().doc;
    let [x0, y0, ..] = photocraft_engine::snap::target_rect_of(doc, doc.layer(square).unwrap()).unwrap();
    [x0, y0]
}

fn square(app: &PhotocraftApp, board: LayerId) -> LayerId {
    app.session.active().unwrap().doc.layer(board).and_then(|l| l.children()).and_then(|c| c.first()).unwrap().id
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

/// A drag from `from` to `to` in document coordinates; `during` runs after the first move, with the button still down.
fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], during: impl FnOnce(&mut PhotocraftApp)) {
    let m = egui::Modifiers::NONE;
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Move { x: (from[0] + to[0]) / 2.0, y: (from[1] + to[1]) / 2.0, pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, m);
    during(app);
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, m);
}

/// A point on the board's name label: just above its top-left corner on screen, where the name shows.
fn on_label(app: &PhotocraftApp, board: LayerId) -> [f64; 2] {
    let zoom = testing::view(app).expect("the canvas was shown").zoom;
    let r = rect(app, board);
    [f64::from(r.x0) + 8.0 / zoom, f64::from(r.y0) - 10.0 / zoom]
}

#[test]
fn dragging_the_name_label_moves_the_board_as_one_history_step() {
    let (mut app, board) = board();
    let (before, s0) = (rect(&app, board), steps(&app));
    let from = on_label(&app, board);
    drag(&mut app, from, [from[0] + 40.0, from[1] + 30.0], |_| {});
    let after = rect(&app, board);
    assert!(after.x0 > before.x0 && after.y0 > before.y0, "the board moved down and right: {before:?} -> {after:?}");
    assert_eq!(after.width(), before.width(), "a move keeps the board's size");
    assert_eq!(steps(&app), s0 + 1, "one history step");
    assert_eq!(app.ui.tool, Tool::Artboard, "the Artboard tool stays selected");
}

#[test]
fn a_press_on_an_empty_part_of_a_board_hands_the_drag_to_the_move_tool() {
    let (mut app, board) = board();
    app.ui.tool_options.move_auto_select = true;
    let before = rect(&app, board);
    let mut moving = false;
    drag(&mut app, [330.0, 330.0], [360.0, 350.0], |app| {
        moving = app.ui.tool == Tool::Move && app.canvas_tools.mover.dragging();
    });
    assert!(moving, "the Move tool runs the drag while the button is down");
    assert_eq!(app.ui.tool, Tool::Move, "the Move tool stays selected after the release");
    assert_eq!(rect(&app, board), before, "the board does not move");
}

#[test]
fn a_click_on_an_empty_part_of_a_board_selects_the_move_tool_and_moves_nothing() {
    let (mut app, board) = board();
    let (before, s0) = (rect(&app, board), steps(&app));
    drag(&mut app, [330.0, 330.0], [330.0, 330.0], |_| {});
    assert_eq!(app.ui.tool, Tool::Move);
    assert_eq!(rect(&app, board), before);
    assert_eq!(steps(&app), s0, "a click adds no history step");
}

/// #33046: the press picks the layer under it, whose drag moves it alone.
#[test]
fn a_drag_on_a_layer_in_a_board_moves_that_layer_with_the_move_tool() {
    let (mut app, board) = board();
    let square = square(&app, board);
    let (before, at, s0) = (rect(&app, board), square_at(&app, square), steps(&app));
    drag(&mut app, [180.0, 180.0], [200.0, 190.0], |_| {});
    assert_eq!(app.ui.tool, Tool::Move);
    assert_eq!(app.session.active().unwrap().selected_layers(), [square]);
    assert_eq!(square_at(&app, square), [at[0] + 20.0, at[1] + 10.0], "the layer follows the pointer");
    assert_eq!(rect(&app, board), before, "the board stays");
    assert_eq!(steps(&app), s0 + 1);
}

/// #33046: a click held over several frames, and one that starts and ends in the same frame.
#[test]
fn a_click_on_a_layer_in_a_board_selects_it_and_the_move_tool() {
    for quick in [false, true] {
        let (mut app, board) = board();
        let square = square(&app, board);
        let s0 = steps(&app);
        if quick {
            testing::click(&mut app, [180.0, 180.0], egui::Modifiers::NONE);
        } else {
            drag(&mut app, [180.0, 180.0], [180.0, 180.0], |_| {});
        }
        assert_eq!(app.ui.tool, Tool::Move, "quick: {quick}");
        assert_eq!(app.session.active().unwrap().selected_layers(), [square], "quick: {quick}");
        assert_eq!(steps(&app), s0, "a click adds no history step (quick: {quick})");
    }
}

/// #33116: outside the boards a click selects the layer there and the Move tool, on an empty spot the Move tool alone.
/// (That a drag from there still draws, and that a click still places, are the framework's and the add mode's tests.)
#[test]
fn a_click_outside_the_boards_selects_the_layer_there_and_the_move_tool() {
    let (mut app, board) = board();
    app.run("layer.new.layer", json!({"name": "Loose"})).unwrap();
    let loose = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.moveTo", json!({"layer": loose.0, "target": board.0, "position": "above"})).unwrap();
    app.run("select.rect", json!({"x": 500, "y": 500, "width": 100, "height": 100})).unwrap();
    app.run("edit.fill", json!({"color": "#2040c0"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    for (at, picked) in [([700.0, 700.0], board), ([550.0, 550.0], loose)] {
        app.run("layer.select", json!({"layer": board.0})).unwrap();
        app.ui.tool = Tool::Artboard;
        let s0 = steps(&app);
        drag(&mut app, at, at, |_| {});
        assert_eq!(app.ui.tool, Tool::Move, "{at:?}");
        assert_eq!(app.session.active().unwrap().selected_layers(), [picked], "{at:?}");
        assert_eq!(steps(&app), s0, "a click adds no history step");
    }
}

/// A handed-over click is refused as the Move tool's own click is while several colour channels are targeted: the
/// layer selection stays and the status says why.
#[test]
fn a_handed_over_click_is_refused_while_several_colour_channels_are_targeted() {
    let (mut app, board) = board();
    let square = square(&app, board);
    {
        let st = app.session.active_mut().unwrap();
        st.channel_view.target = photocraft_engine::channel_cmds::ChannelTarget::Color(0);
        st.channel_view.selected_colors = vec![0, 1];
    }
    assert!(crate::canvas::strokes::multiple_color_target(&app));
    for at in [[180.0, 180.0], [700.0, 700.0]] {
        app.ui.tool = Tool::Artboard;
        app.ui.status.clear();
        drag(&mut app, at, at, |_| {});
        assert_eq!(app.session.active().unwrap().selected_layers(), [board], "{at:?}");
        assert_ne!(app.session.active().unwrap().selected_layers(), [square], "{at:?}");
        assert!(app.ui.status.contains("several color channels"), "{at:?}: {}", app.ui.status);
    }
}

#[test]
fn a_hidden_layer_is_no_content_to_press() {
    let (mut app, board) = board();
    let square = app.session.active().unwrap().doc.layer(board).and_then(|l| l.children()).and_then(|c| c.first()).map(|l| l.id).unwrap();
    app.session.execute("layer.hideLayers", json!({"layer": square.0})).unwrap();
    app.session.execute("layer.select", json!({"layer": board.0})).unwrap();
    let before = rect(&app, board);
    drag(&mut app, [180.0, 180.0], [180.0, 180.0], |_| {});
    assert_eq!(app.ui.tool, Tool::Move, "a press over a hidden layer is a press on an empty part of the board");
    assert_eq!(rect(&app, board), before);
}

#[test]
fn a_quick_click_on_an_empty_part_of_a_board_leaves_no_press_behind() {
    let (mut app, _) = board();
    testing::click(&mut app, [330.0, 330.0], egui::Modifiers::NONE);
    assert_eq!(app.ui.tool, Tool::Move);
    assert!(!app.canvas_tools.mover.has_active_press(), "the click ended with its pass; the Move tool waits for no drag");
}

#[test]
fn a_small_move_after_the_hand_over_moves_the_selected_pixels() {
    let (mut app, board) = board();
    let square = app.session.active().unwrap().doc.layer(board).and_then(|l| l.children()).and_then(|c| c.first()).map(|l| l.id).unwrap();
    app.session.execute("layer.select", json!({"layer": square.0})).unwrap();
    app.session.execute("select.rect", json!({"x": 150, "y": 150, "width": 60, "height": 60})).unwrap();
    // Two screen points: inside the host's click slop, which a Move tool press takes all the same.
    let zoom = testing::view(&app).expect("the canvas was shown").zoom;
    let (from, to) = ([330.0, 330.0], [330.0 + 2.0 / zoom, 330.0]);
    let m = egui::Modifiers::NONE;
    testing::press(&mut app, from, m);
    testing::move_to(&mut app, to, m);
    testing::release(&mut app, to, m);
    assert_eq!(app.ui.tool, Tool::Move);
    // The piece floats until it is dropped: its offset is the move.
    let offset = photocraft_engine::float_cmds::floating(app.session.active().unwrap()).map(|f| f.offset);
    assert!(offset.is_some_and(|(dx, _)| dx > 0), "the selected pixels float moved right: {offset:?}");
}

#[test]
fn a_fill_layer_a_hide_all_mask_hides_is_no_content() {
    let (mut app, board) = board();
    app.session.execute("layer.newFillLayer.solidColor", json!({"color": "#2040c0"})).unwrap();
    let fill = app.session.active().unwrap().active_layer.unwrap();
    app.session.execute("layer.layerMask.hideAll", json!({"layer": fill.0})).unwrap();
    app.session.execute("layer.select", json!({"layer": board.0})).unwrap();
    let before = rect(&app, board);
    drag(&mut app, [330.0, 330.0], [330.0, 330.0], |_| {});
    assert_eq!(app.ui.tool, Tool::Move, "a press where the hidden fill would be is a press on an empty part of the board");
    assert_eq!(rect(&app, board), before);
}

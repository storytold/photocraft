//! The Artboard tool's presses inside a board (#19827): the board moves by its name label, a press inside the
//! board hands its drag to the Move tool, which stays selected and picks and moves the layer there (#33046).

use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;
use craft::behavior::GesturePhase;

use super::hand_over;
use crate::canvas::document_display::CanvasHost;
use crate::canvas::testing::{self, ToolEvent, tool_event};
use crate::canvas::tools::move_tool::{MoveTool, drag_handed_over};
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

/// #33046: a press the host ended in the pass that handed it over, released away from where it went down, is the drag
/// the Move tool never saw: it moves the layer as a held drag does.
#[test]
fn a_handed_over_press_released_away_in_the_same_pass_moves_the_layer() {
    let (mut app, ab) = board();
    let layer = square(&app, ab);
    let (before, at, s0) = (rect(&app, ab), square_at(&app, layer), steps(&app));
    crate::tool_memory::select(&mut app, Tool::Move);
    let view = testing::view(&app).expect("the canvas was shown");
    drag_handed_over(&mut app, [180.0, 180.0], [200.0, 190.0], craft::keymap::Mods::NONE, craft::keymap::Mods::NONE, &view, 4.0);
    assert_eq!(app.ui.tool, Tool::Move);
    assert_eq!(app.session.active().unwrap().selected_layers(), [layer]);
    assert_eq!(square_at(&app, layer), [at[0] + 20.0, at[1] + 10.0], "the layer follows the pointer");
    assert_eq!(rect(&app, ab), before, "the board stays");
    assert_eq!(steps(&app), s0 + 1, "one Move step");
    // A release less than half a pixel away is still a click: the pick, and no step.
    let (mut app, other) = board();
    let layer = square(&app, other);
    let (at, s0) = (square_at(&app, layer), steps(&app));
    crate::tool_memory::select(&mut app, Tool::Move);
    drag_handed_over(&mut app, [180.0, 180.0], [180.3, 180.0], craft::keymap::Mods::NONE, craft::keymap::Mods::NONE, &view, 4.0);
    assert_eq!(app.session.active().unwrap().selected_layers(), [layer]);
    assert_eq!(square_at(&app, layer), at, "a move under half a pixel moves nothing");
    assert_eq!(steps(&app), s0);
}

/// The release's own modifiers lock the one-shot drag (⇧ at the release, not at the press), and Snap To pulls it onto a
/// target within reach as the held drag does.
#[test]
fn a_handed_over_drag_ended_in_the_same_pass_follows_the_release_modifiers_and_snaps() {
    let none = craft::keymap::Mods::NONE;
    let (mut app, ab) = board();
    let layer = square(&app, ab);
    let at = square_at(&app, layer);
    crate::tool_memory::select(&mut app, Tool::Move);
    let view = testing::view(&app).expect("the canvas was shown");
    drag_handed_over(&mut app, [180.0, 180.0], [210.0, 190.0], none, craft::keymap::Mods::SHIFT, &view, 4.0);
    assert_eq!(square_at(&app, layer), [at[0] + 30.0, at[1]], "⇧ held at the release locks the drag to its axis");
    let (mut app, ab) = board();
    let layer = square(&app, ab);
    let at = square_at(&app, layer);
    crate::tool_memory::select(&mut app, Tool::Move);
    drag_handed_over(&mut app, [180.0, 180.0], [210.0, 190.0], craft::keymap::Mods::SHIFT, none, &view, 4.0);
    assert_eq!(square_at(&app, layer), [at[0] + 30.0, at[1] + 10.0], "⇧ held only at the press does not");
    // 2 px short of the target the document's grid gives at x = 250, the square's left edge is pulled onto it with Snap
    // on, and stays with Snap off.
    for (snap, moved) in [(true, 100.0), (false, 98.0)] {
        let (mut app, ab) = board();
        app.ui.extras.snap = snap;
        let layer = square(&app, ab);
        let at = square_at(&app, layer);
        crate::tool_memory::select(&mut app, Tool::Move);
        drag_handed_over(&mut app, [180.0, 180.0], [278.0, 180.0], none, none, &view, 4.0);
        assert_eq!(square_at(&app, layer), [at[0] + moved, at[1]], "snap: {snap}");
    }
}

/// Floats the square's pixels, moved 5 px right and down.
fn float_square(app: &mut PhotocraftApp, board: LayerId) {
    let layer = square(app, board);
    app.session.execute("layer.select", json!({"layer": layer.0})).unwrap();
    app.session.execute("select.rect", json!({"x": 150, "y": 150, "width": 60, "height": 60})).unwrap();
    app.session.execute("select.float", json!({"dx": 5, "dy": 5})).unwrap();
    assert_eq!(float_offset(app), Some((5, 5)), "the pixels float");
}

fn float_offset(app: &PhotocraftApp) -> Option<(i32, i32)> {
    photocraft_engine::float_cmds::floating(app.session.active().unwrap()).map(|f| f.offset)
}

/// A release less than half a document pixel from the press is a click even when the pointer is not where it went down:
/// pixels already floating stay as they are, with no history step.
#[test]
fn a_handed_over_press_released_inside_its_slop_leaves_floating_pixels_alone() {
    let (mut app, ab) = board();
    float_square(&mut app, ab);
    crate::tool_memory::select(&mut app, Tool::Move);
    let (view, s0) = (testing::view(&app).expect("the canvas was shown"), steps(&app));
    drag_handed_over(&mut app, [180.0, 180.0], [180.3, 180.0], craft::keymap::Mods::NONE, craft::keymap::Mods::NONE, &view, 4.0);
    assert_eq!(float_offset(&app), Some((5, 5)), "the floating pixels were not dropped");
    assert_eq!(steps(&app), s0, "a click adds no history step");
}

/// The same click with a jitter the host delivers as a drag, in a pass of its own: the Move tool's press does not start,
/// so it drops nothing.
#[test]
fn a_move_that_does_not_leave_a_handed_over_press_keeps_floating_pixels() {
    let (mut app, ab) = board();
    float_square(&mut app, ab);
    let s0 = steps(&app);
    drag(&mut app, [180.0, 180.0], [180.3, 180.0], |app| {
        assert!(app.canvas_tools.mover.has_active_press() && !app.canvas_tools.mover.dragging(), "the press is still pending");
    });
    assert_eq!(app.ui.tool, Tool::Move);
    assert_eq!(float_offset(&app), Some((5, 5)), "the floating pixels were not dropped");
    assert_eq!(steps(&app), s0, "a click adds no history step");
}

/// Hands the Move tool a press at `press` in a pass whose host reported the gesture's end, after a frame in which each
/// button of `releases` came up in turn at its point with `mods` held. No input puts a press and its release in one pass
/// here, so this runs what `drain` runs for such a hand-over.
fn hand_over_ended(app: &mut PhotocraftApp, press: [f64; 2], releases: &[(egui::PointerButton, [f64; 2])], mods: egui::Modifiers) {
    let mut events = Vec::new();
    for &(button, to) in releases {
        let pos = testing::to_screen(app, to);
        events.extend([egui::Event::PointerMoved(pos), egui::Event::PointerButton { pos, button, pressed: false, modifiers: mods }]);
    }
    testing::raw_frame(app, events);
    let host = CanvasHost::main(app.session.active_index().unwrap());
    let mut mover = MoveTool::default();
    hand_over(app, &mut mover, host, press, craft::keymap::Mods::NONE, Some(GesturePhase::Commit));
    assert!(!mover.has_active_press(), "an ended press waits for no drag");
}

/// A hand-over the host ended in the same pass reads the release: a drag to where it went up, under the modifiers held
/// there, and a click where it went up on the press or where no primary release is found. Another button's release after
/// the primary's in the pass leaves the primary's own release point the drag's end.
#[test]
fn a_hand_over_ended_in_the_same_pass_routes_by_the_release() {
    let (left, right) = (egui::PointerButton::Primary, egui::PointerButton::Secondary);
    let (none, shift) = (egui::Modifiers::NONE, egui::Modifiers::SHIFT);
    for (releases, mods, moved) in [
        (vec![(left, [210.0, 190.0])], none, [30.0, 10.0]),
        (vec![(left, [210.0, 190.0])], shift, [30.0, 0.0]),
        (vec![(left, [180.0, 180.0])], none, [0.0, 0.0]),
        (vec![(right, [210.0, 190.0])], none, [0.0, 0.0]),
        (vec![(left, [210.0, 190.0]), (right, [180.0, 180.0])], none, [30.0, 10.0]),
    ] {
        let (mut app, ab) = board();
        let layer = square(&app, ab);
        let (at, s0) = (square_at(&app, layer), steps(&app));
        hand_over_ended(&mut app, [180.0, 180.0], &releases, mods);
        let case = format!("{releases:?} {mods:?}");
        assert_eq!(app.ui.tool, Tool::Move, "{case}");
        assert_eq!(app.session.active().unwrap().selected_layers(), [layer], "{case}");
        assert_eq!(square_at(&app, layer), [at[0] + moved[0], at[1] + moved[1]], "{case}");
        assert_eq!(steps(&app), s0 + usize::from(moved != [0.0, 0.0]), "{case}");
    }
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
    // The selection reaches past the square to the press, on an empty part of the board: only a press inside it drags the
    // selected pixels (#27053).
    app.session.execute("select.rect", json!({"x": 150, "y": 150, "width": 200, "height": 200})).unwrap();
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

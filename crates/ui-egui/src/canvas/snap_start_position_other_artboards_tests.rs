//! #28347: every other artboard repeats the start box of a dragged layer or group with two points, its top left corner
//! measured from the board's top left and its bottom right corner measured from the board's bottom right. The moving box
//! lines up with them and, with Snap on, is pulled to them.

use super::*;
use crate::canvas::{ToolEvent, tool_event, tool_event_response};
use craft::behavior::geometry::SnapLine;
use serde_json::json;

/// The dragged layer's own board, and the places of the others, left, top, right and bottom.
const HOME: [i32; 4] = [0, 0, 400, 400];
const LEVEL: [i32; 4] = [500, 0, 900, 300];
const LOWER: [i32; 4] = [560, 60, 960, 360];
const THIRD: [i32; 4] = [450, 330, 700, 680];
/// Layer P's box.
const P: [i32; 4] = [50, 50, 170, 130];

/// A 1000 x 700 document at 100 % with [`HOME`] and `boards`, Snap To without the canvas, the Move tool without
/// Auto-Select and Smart Guides on.
fn document(boards: &[[i32; 4]], snap: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 1000, "height": 700})).unwrap();
    for (i, [x0, y0, x1, y1]) in std::iter::once(&HOME).chain(boards).enumerate() {
        app.run("layer.new.artboard", json!({"rect": [x0, y0, x1 - x0, y1 - y0], "name": format!("Board{}", i + 1)})).unwrap();
    }
    app.sync_views();
    app.ui.views[0].zoom = 1.0;
    // High enough that no drag ends near the edge of the view, where it would scroll.
    app.ui.views[0].center = [350.0, 250.0];
    app.ui.views[0].clear_pending();
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_auto_select = false;
    app.ui.extras.snap = snap;
    app.ui.view.snap_to.document_bounds = false;
    app.ui.view.show.smart_guides = true;
    app
}

fn id_of(app: &PhotocraftApp, name: &str) -> LayerId {
    app.session.active().unwrap().doc.walk().into_iter().find(|(_, _, l)| l.name == name).unwrap().2.id
}

/// Adds the filled layer `name`, selected, in `board` or outside every artboard.
fn add(app: &mut PhotocraftApp, name: &str, [x0, y0, x1, y1]: [i32; 4], board: Option<&str>) {
    let layer = app.run("layer.new.layer", json!({"name": name})).unwrap();
    let place = match board {
        Some(board) => json!({"layer": layer["layer"], "target": id_of(app, board).0, "position": "into"}),
        None => json!({"layer": layer["layer"], "target": id_of(app, "Board1").0, "position": "below"}),
    };
    app.run("layer.moveTo", place).unwrap();
    // Filled only now: a move from one artboard into another takes the pixels along.
    app.run("select.rect", json!({"x": x0, "y": y0, "width": x1 - x0, "height": y1 - y0})).unwrap();
    app.run("edit.fill", json!({"color": "#3366ff"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    let home = app.session.active().unwrap().doc.artboard_of(id_of(app, name));
    assert_eq!(home, board.map(|b| id_of(app, b)), "{name} is in {board:?}");
    let b = app.session.active().unwrap().doc.layer(id_of(app, name)).unwrap().surface().unwrap().content_bounds();
    assert_eq!([b.x0, b.y0, b.x1, b.y1], [x0, y0, x1, y1], "{name} starts there");
}

/// [`document`] with P in its own board.
fn with_p(boards: &[[i32; 4]], snap: bool) -> Box<PhotocraftApp> {
    let mut app = document(boards, snap);
    add(&mut app, "P", P, Some("Board1"));
    app
}

/// [`document`] with a group in P's board, selected: P and P2, whose union is 50,50 to 280,220.
fn with_group(snap: bool) -> Box<PhotocraftApp> {
    let mut app = with_p(&[LEVEL], snap);
    add(&mut app, "P2", [200, 160, 280, 220], Some("Board1"));
    app.run("layer.select", json!({"name": "P", "mode": "add"})).unwrap();
    app.run("layer.groupLayers", json!({"name": "PG"})).unwrap();
    app
}

/// Drags the selection so that P's top left corner is at `to`: the last move's lines and where P's corner ends.
fn drag(app: &mut PhotocraftApp, to: [i32; 2]) -> (Vec<SnapLine>, [i32; 2]) {
    let none = egui::Modifiers::NONE;
    let [x, y] = [f64::from(P[0] + 20), f64::from(P[1] + 20)];
    let [dx, dy] = [f64::from(to[0] - P[0]), f64::from(to[1] - P[1])];
    tool_event(app, ToolEvent::Down { x, y, pressure: 1.0 }, none);
    tool_event(app, ToolEvent::Move { x: x + dx / 2.0 + 30.0, y: y + dy / 2.0 + 30.0, pressure: 1.0 }, none);
    let lines = tool_event_response(app, ToolEvent::Move { x: x + dx, y: y + dy, pressure: 1.0 }, none).snapped;
    tool_event(app, ToolEvent::Up { x: x + dx, y: y + dy }, none);
    let b = app.session.active().unwrap().doc.layer(id_of(app, "P")).unwrap().surface().unwrap().content_bounds();
    (lines, [b.x0, b.y0])
}

/// The far ends of all lines along `along` at `at`, from the first to the last; `None` without one.
fn reach(lines: &[SnapLine], along: Axis, at: i32) -> Option<(f64, f64)> {
    let spans = lines.iter().filter(|l| l.along == along && (l.position - f64::from(at)).abs() < 1e-6).filter_map(|l| l.span);
    spans.reduce(|(a, b), (c, d)| (a.min(c), b.max(d)))
}

#[test]
fn the_points_pull_a_layer_with_and_without_smart_guides() {
    for smart_guides in [true, false] {
        let end = |boards: &[[i32; 4]], to| {
            let mut app = with_p(boards, true);
            app.ui.view.show.smart_guides = smart_guides;
            drag(&mut app, to).1
        };
        assert_eq!(end(&[LEVEL], [554, 113])[0], 550, "the left on the top left point");
        assert_eq!(end(&[LEVEL], [553, 113])[0], 550, "the right, 673, on the bottom right point");
        // Still in its own board, P meets the points of another one: the top left, then the bottom right.
        assert_eq!(end(&[LEVEL, THIRD], [120, 384])[1], 380);
        assert_eq!(end(&[LEVEL, THIRD], [353, 230])[0], 350, "the right, 473, on 470");
    }
}

#[test]
fn a_sideways_drag_draws_the_line_from_the_start_to_the_point() {
    let (lines, end) = drag(&mut with_p(&[LEVEL], false), [140, 50]);
    assert_eq!(end, [140, 50]);
    assert_eq!(reach(&lines, Axis::X, 50), Some((50.0, 550.0)), "{lines:?}");
    assert_eq!(reach(&lines, Axis::X, 130), Some((50.0, 260.0)), "no point there: {lines:?}");
    // The other board lies lower: P's centre meets its bottom right point.
    let (lines, _) = drag(&mut with_p(&[LOWER], false), [140, 50]);
    assert_eq!(reach(&lines, Axis::X, 90), Some((110.0, 730.0)), "{lines:?}");
    assert_eq!(reach(&lines, Axis::X, 50), Some((50.0, 260.0)), "{lines:?}");
}

/// The same with Snap on, where the point is among the targets that pull.
#[test]
fn the_line_runs_from_the_start_with_snap_on_too() {
    let (lines, end) = drag(&mut with_p(&[LEVEL], true), [240, 52]);
    assert_eq!(end[1], 50);
    assert_eq!(reach(&lines, Axis::X, 50), Some((50.0, 550.0)), "{lines:?}");
}

#[test]
fn an_upright_line_starts_at_the_point() {
    let (lines, _) = drag(&mut with_p(&[LEVEL], false), [550, 113]);
    assert_eq!(reach(&lines, Axis::Y, 550), Some((50.0, 193.0)), "{lines:?}");
    assert_eq!(reach(&lines, Axis::Y, 670), Some((30.0, 193.0)), "{lines:?}");
    assert_eq!(reach(&lines, Axis::Y, 610), None, "the start's centre is not repeated: {lines:?}");
}

#[test]
fn the_starts_centre_is_not_repeated() {
    let (lines, end) = drag(&mut with_p(&[LEVEL], false), [140, 0]);
    assert_eq!(end, [140, 0]);
    assert_eq!(reach(&lines, Axis::X, 40), None, "P's centre at 40: {lines:?}");
}

#[test]
fn a_group_repeats_its_union() {
    let (lines, _) = drag(&mut with_group(false), [140, 50]);
    assert_eq!(reach(&lines, Axis::X, 50).map(|(_, to)| to), Some(550.0), "{lines:?}");
    let (lines, _) = drag(&mut with_group(false), [140, 120]);
    assert_eq!(reach(&lines, Axis::X, 120).map(|(_, to)| to), Some(780.0), "{lines:?}");
    // P's own bottom right corner would be at 670,30.
    let (lines, _) = drag(&mut with_group(false), [140, 30]);
    assert_eq!(reach(&lines, Axis::X, 30), None, "{lines:?}");
    assert_eq!(drag(&mut with_group(true), [554, 87]).1[0], 550);
    assert_eq!(drag(&mut with_group(true), [150, 124]).1[1], 120);
}

/// Not measured, so nothing new pulls.
#[test]
fn a_layer_outside_or_a_selection_across_boards_keeps_its_place() {
    let mut outside = document(&[LEVEL], true);
    add(&mut outside, "P", P, None);
    let mut across = with_p(&[LEVEL], true);
    add(&mut across, "Q", [560, 200, 600, 240], Some("Board2"));
    across.run("layer.select", json!({"name": "P", "mode": "add"})).unwrap();
    let mut hidden = with_p(&[LEVEL], true);
    let board = id_of(&hidden, "Board2");
    hidden
        .session
        .edit("hide", |doc, _| {
            doc.layer_mut(board).unwrap().visible = false;
            Ok(())
        })
        .unwrap();
    for (case, app) in [("outside", &mut outside), ("across", &mut across), ("hidden board", &mut hidden)] {
        assert_eq!(drag(app, [554, 113]).1[0], 554, "{case}");
    }
}

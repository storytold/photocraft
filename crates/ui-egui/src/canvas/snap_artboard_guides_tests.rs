//! #27081: on a document with artboards the guides that pull are the guides that are drawn, each over the length it is
//! drawn with. The drags end 3 px from a guide, inside the snap distance at any zoom that fits the document, and the
//! expected places are the guides' own positions or the raw drag.

use egui::Modifiers;
use serde_json::json;

use super::*;
use crate::canvas::{ToolEvent, tool_event, tool_event_response};
use crate::menus::view_cmds::SnapTo;

/// A 1000 x 800 document, fitted in its view, with board A over x 0 to 400 and B over x 500 to 900, both over y 0 to 400, and
/// guides at x 350 (on A), x 700 (on B) and y 210 (across both, so the active board's). Layer P at (40, 40), 50 x 40,
/// lies in A and is active; the Move tool snaps to guides alone. Returns the app and the two boards.
fn app() -> (Box<PhotocraftApp>, LayerId, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 1000, "height": 800})).unwrap();
    app.sync_views();
    let b = board(&mut app, [500, 0, 400, 400]);
    let a = board(&mut app, [0, 0, 400, 400]);
    app.run("layer.new.layer", json!({"name": "P"})).unwrap();
    app.run("select.rect", json!({"x": 40, "y": 40, "width": 50, "height": 40})).unwrap();
    app.run("edit.fill", json!({"color": "#3366ff"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    for (orientation, position) in [("vertical", 350), ("vertical", 700), ("horizontal", 210)] {
        app.run("view.newGuide", json!({"orientation": orientation, "position": position})).unwrap();
    }
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_auto_select = false;
    app.ui.extras.snap = true;
    app.ui.view.snap_to = SnapTo { guides: true, grid: false, layers: false, slices: false, document_bounds: false };
    let st = app.session.active().unwrap();
    assert_eq!(st.active_layer.and_then(|p| st.doc.artboard_of(p)), Some(a), "P lies in A");
    (app, a, b)
}

fn board(app: &mut PhotocraftApp, rect: [i32; 4]) -> LayerId {
    let made = app.run("layer.new.artboard", json!({"rect": rect})).unwrap();
    LayerId(made["layer"].as_u64().unwrap())
}

fn show_inactive(app: &mut PhotocraftApp, on: bool) {
    app.run("prefs.set", json!({"path": "guidesGridAndSlices.showInactiveArtboardGuides", "value": on})).unwrap();
}

/// Drags P so that its top left would lie at `to`, and takes the drag back: where it landed.
fn drag_p(app: &mut PhotocraftApp, to: [f64; 2]) -> [i32; 2] {
    let m = Modifiers::NONE;
    let (x, y) = (to[0] + 20.0, to[1] + 20.0);
    tool_event(app, ToolEvent::Down { x: 60.0, y: 60.0, pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Move { x, y, pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Up { x, y }, m);
    let st = app.session.active().unwrap();
    let r = st.doc.walk().into_iter().find(|(_, _, l)| l.name == "P").unwrap().2.surface().unwrap().content_bounds();
    app.run("edit.undo", json!({})).unwrap();
    [r.x0, r.y0]
}

/// The vertical guide a box over y 100 to 140 meets near `x`.
fn pulls_at(app: &PhotocraftApp, x: f64) -> bool {
    targets(app, 0, &[]).nearest_at(Axis::Y, x, (100.0, 140.0), 1.0, craft::behavior::geometry::SnapKinds::ALL).is_some()
}

#[test]
fn a_boards_guide_pulls_only_on_its_board_and_while_it_is_drawn() {
    let (mut app, ..) = app();
    show_inactive(&mut app, false);
    // The guide across A: over A, and in the gap between the boards.
    assert_eq!(drag_p(&mut app, [150.0, 213.0]), [150, 210]);
    assert_eq!(drag_p(&mut app, [425.0, 213.0]), [425, 213]);
    // The guide down A: over A, and below it.
    assert_eq!(drag_p(&mut app, [353.0, 100.0]), [350, 100]);
    assert_eq!(drag_p(&mut app, [353.0, 500.0]), [353, 500]);
    // B's own guide, over B.
    assert_eq!(drag_p(&mut app, [703.0, 100.0]), [703, 100], "inactive guides hidden");
    show_inactive(&mut app, true);
    assert_eq!(drag_p(&mut app, [703.0, 100.0]), [700, 100], "inactive guides shown");
}

/// Point type picks each axis's snap from its glyph edges, its box's centre and its baseline origin. Its top ends 1 px or
/// less above the board's lower end and 3 px right of the board's guide, which holds it, unless a guide of the canvas
/// moves it down past that end.
#[test]
fn point_type_moved_past_a_guides_end_by_the_other_axis_lets_it_go() {
    for by_centre in [true, false] {
        let (mut app, a, _) = app();
        let made = app.run("type.create", json!({"x": 100, "y": 200, "text": "Hxg", "font": "Inter", "size": 60})).unwrap();
        let id = LayerId(made["layer"].as_u64().unwrap());
        for below in [false, true] {
            // The x that meets the guide, and the top of what it belongs to; the box's centre down the page.
            let place = |app: &PhotocraftApp| {
                let doc = &app.session.active().unwrap().doc;
                let [x0, y0, x1, y1] = tree_rect(doc, id).unwrap();
                let glyphs = point_type_guides(doc, doc.layer(id).unwrap()).expect("upright point type").glyphs;
                let (x, top) = if by_centre { (x0.midpoint(x1), y0) } else { (glyphs[0], glyphs[1]) };
                (x, top, y0.midpoint(y1))
            };
            assert_eq!(app.session.active().unwrap().doc.artboard_of(id), Some(a), "the type lies in A");
            let (x, top, middle) = place(&app);
            let (dx, dy) = ((353.0 - x).round(), (400.0 - top).floor());
            if below {
                app.run("view.newGuide", json!({"orientation": "horizontal", "position": middle + dy + 3.0})).unwrap();
            }
            let m = Modifiers::NONE;
            tool_event(&mut app, ToolEvent::Down { x: 60.0, y: 60.0, pressure: 1.0 }, m);
            let moved = tool_event_response(&mut app, ToolEvent::Move { x: 60.0 + dx, y: 60.0 + dy, pressure: 1.0 }, m);
            tool_event(&mut app, ToolEvent::Up { x: 60.0 + dx, y: 60.0 + dy }, m);
            let case = format!("by centre: {by_centre}, canvas guide: {below}");
            let (landed, landed_top, _) = place(&app);
            assert_eq!(landed_top, top + dy + if below { 3.0 } else { 0.0 }, "{case}");
            assert_eq!((landed - 350.0).abs() < 1.0, !below, "lands at x {landed}, {case}");
            assert_eq!(moved.snapped.iter().any(|line| line.along == Axis::Y), !below, "the board's guide is marked only where it holds, {case}");
            app.run("edit.undo", json!({})).unwrap();
        }
    }
}

/// A tool's point, here a marquee's corner, follows the same rule as a moved box.
#[test]
fn a_marquee_corner_meets_a_boards_guide_only_on_the_board() {
    let (mut app, ..) = app();
    app.ui.tool = Tool::RectMarquee;
    for (y, right) in [(300.0, 350), (600.0, 353)] {
        let m = Modifiers::NONE;
        tool_event(&mut app, ToolEvent::Down { x: 250.0, y: 500.0, pressure: 1.0 }, m);
        tool_event(&mut app, ToolEvent::Move { x: 353.0, y, pressure: 1.0 }, m);
        tool_event(&mut app, ToolEvent::Up { x: 353.0, y }, m);
        let selection = app.session.active().unwrap().doc.selection.as_ref().expect("a selection").content_bounds();
        assert_eq!(selection.x1, right, "corner at y {y}");
        app.run("edit.undo", json!({})).unwrap();
    }
}

/// Neither step moves the document revision here, so the cached targets must notice them by themselves.
#[test]
fn another_active_board_or_the_preference_changes_the_targets() {
    let (mut app, _, b) = app();
    assert!(pulls_at(&app, 350.0) && !pulls_at(&app, 700.0), "A's guide alone");
    show_inactive(&mut app, true);
    assert!(pulls_at(&app, 350.0) && pulls_at(&app, 700.0), "both");
    show_inactive(&mut app, false);
    assert!(pulls_at(&app, 350.0) && !pulls_at(&app, 700.0), "A's guide alone again");
    app.session.active_mut().unwrap().set_active_layer(Some(b));
    assert!(!pulls_at(&app, 350.0) && pulls_at(&app, 700.0), "B's guide alone");
}

/// With no board active a board's guide is not drawn, so it does not pull; Show Inactive Artboard Guides draws them as
/// canvas guides, and they pull everywhere.
#[test]
fn with_no_active_board_a_boards_guide_pulls_only_while_inactive_guides_are_shown() {
    let (mut app, ..) = app();
    app.run("select.deselectLayers", json!({})).unwrap();
    assert!(app.session.active().unwrap().active_layer.is_none());
    let kinds = craft::behavior::geometry::SnapKinds::ALL;
    for shown in [false, true] {
        show_inactive(&mut app, shown);
        let targets = targets(&app, 0, &[]);
        for (along, at) in [(Axis::Y, 350.0), (Axis::Y, 700.0), (Axis::X, 210.0)] {
            assert_eq!(
                targets.nearest_at(along, at, (600.0, 640.0), 1.0, kinds).is_some(),
                shown,
                "the guide at {at}, beside every board, inactive guides shown: {shown}"
            );
        }
    }
}

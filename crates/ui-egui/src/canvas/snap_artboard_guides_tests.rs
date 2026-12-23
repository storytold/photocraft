//! #27081: on a document with artboards the guides that pull are the guides that are drawn, each over the length it is
//! drawn with. The drags end 3 px from a guide, inside the snap distance at 100 %, and the expected places are the
//! guides' own positions or the raw drag.

use egui::Modifiers;
use serde_json::json;

use super::*;
use crate::canvas::{ToolEvent, tool_event};
use crate::menus::view_cmds::SnapTo;

/// A 1000 x 800 document at 100 % with board A over x 0 to 400 and B over x 500 to 900, both over y 0 to 400, and
/// guides at x 350 (on A), x 700 (on B) and y 210 (across both, so the active board's). Layer P at (40, 40), 50 x 40,
/// lies in A and is active; the Move tool snaps to guides alone. Returns the app and the two boards.
fn app() -> (Box<PhotocraftApp>, LayerId, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 1000, "height": 800})).unwrap();
    app.sync_views();
    app.ui.views[0].zoom = 1.0;
    app.ui.views[0].center = [500.0, 400.0];
    app.ui.views[0].clear_pending();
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

/// Drags P so that its top left would lie at `to`: where it lands.
fn drag_p(app: &mut PhotocraftApp, to: [f64; 2]) -> [i32; 2] {
    let m = Modifiers::NONE;
    let (x, y) = (to[0] + 20.0, to[1] + 20.0);
    tool_event(app, ToolEvent::Down { x: 60.0, y: 60.0, pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Move { x, y, pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Up { x, y }, m);
    let st = app.session.active().unwrap();
    let r = st.doc.walk().into_iter().find(|(_, _, l)| l.name == "P").unwrap().2.surface().unwrap().content_bounds();
    [r.x0, r.y0]
}

/// The vertical guide a box over y 100 to 140 meets near `x`.
fn pulls_at(app: &PhotocraftApp, x: f64) -> bool {
    targets(app, 0, &[]).nearest_at(Axis::Y, x, (100.0, 140.0), 1.0, craft::behavior::geometry::SnapKinds::ALL).is_some()
}

#[test]
fn a_guide_on_an_inactive_board_pulls_only_while_it_is_drawn() {
    for (shown, x) in [(false, 703), (true, 700)] {
        let (mut app, ..) = app();
        show_inactive(&mut app, shown);
        assert_eq!(drag_p(&mut app, [703.0, 100.0]), [x, 100], "inactive guides shown: {shown}");
    }
}

#[test]
fn a_boards_guide_does_not_pull_beside_the_board() {
    // Over A, in the gap between the boards, and over B.
    for (x, y) in [(150, 210), (425, 213), (600, 213)] {
        assert_eq!(drag_p(&mut app().0, [f64::from(x), 213.0]), [x, y], "at x {x}");
    }
    // Over A, and below it.
    for (y, x) in [(100, 350), (500, 353)] {
        assert_eq!(drag_p(&mut app().0, [353.0, f64::from(y)]), [x, y], "at y {y}");
    }
}

/// A tool's point, here a marquee's corner, follows the same rule as a moved box.
#[test]
fn a_marquee_corner_meets_a_boards_guide_only_on_the_board() {
    for (y, right) in [(300.0, 350), (600.0, 353)] {
        let (mut app, ..) = app();
        app.ui.tool = Tool::RectMarquee;
        let m = Modifiers::NONE;
        tool_event(&mut app, ToolEvent::Down { x: 250.0, y: 500.0, pressure: 1.0 }, m);
        tool_event(&mut app, ToolEvent::Move { x: 353.0, y, pressure: 1.0 }, m);
        tool_event(&mut app, ToolEvent::Up { x: 353.0, y }, m);
        let selection = app.session.active().unwrap().doc.selection.as_ref().expect("a selection").content_bounds();
        assert_eq!(selection.x1, right, "corner at y {y}");
    }
}

/// Neither step edits the document, so the cached targets must notice them.
#[test]
fn another_active_board_or_the_preference_changes_the_targets() {
    let (mut app, _, b) = app();
    assert!(pulls_at(&app, 350.0) && !pulls_at(&app, 700.0), "A's guide alone");
    show_inactive(&mut app, true);
    assert!(pulls_at(&app, 350.0) && pulls_at(&app, 700.0), "both");
    show_inactive(&mut app, false);
    assert!(pulls_at(&app, 350.0) && !pulls_at(&app, 700.0), "A's guide alone again");
    app.session.active_mut().unwrap().active_layer = Some(b);
    assert!(!pulls_at(&app, 350.0) && pulls_at(&app, 700.0), "B's guide alone");
}

#[test]
fn with_no_active_board_every_guide_pulls_everywhere() {
    let (mut app, ..) = app();
    app.run("select.deselectLayers", json!({})).unwrap();
    assert!(app.session.active().unwrap().active_layer.is_none());
    let targets = targets(&app, 0, &[]);
    let kinds = craft::behavior::geometry::SnapKinds::ALL;
    for (along, at) in [(Axis::Y, 350.0), (Axis::Y, 700.0), (Axis::X, 210.0)] {
        assert!(targets.nearest_at(along, at, (600.0, 640.0), 1.0, kinds).is_some(), "the guide at {at}, beside every board");
    }
}

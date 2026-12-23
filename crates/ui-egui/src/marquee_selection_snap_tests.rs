//! #28094: a marquee drawn beside an existing selection ends where the pointer is, not on the selection's edge, as in
//! the reference application; guides still pull it, and other drags still snap to the selection.

use egui::Modifiers;
use serde_json::json;

use crate::canvas::snap_ui::options;
use crate::canvas::{ToolEvent, tool_event};
use crate::menus::view_cmds::SnapTo;
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

/// The bottom edge of the selection there is, and where the new marquee ends.
const EDGE: i32 = 600;
const END: f64 = 604.0;

/// The issue's document, 1000 x 800 at 100 %, 200,500 to 400,600 selected, Snap on with `snap_to`, under `tool`.
fn app(tool: Tool, snap_to: SnapTo) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 1000, "height": 800})).unwrap();
    app.sync_views();
    app.ui.views[0].zoom = 1.0;
    app.ui.views[0].center = [500.0, 500.0];
    app.ui.views[0].clear_pending();
    app.run("select.rect", json!({"x": 200, "y": 500, "width": 200, "height": 100})).unwrap();
    app.ui.panels.context_task_bar = false;
    app.ui.tool = tool;
    app.ui.extras.snap = true;
    app.ui.view.snap_to = snap_to;
    app
}

fn snap_to(all: bool) -> SnapTo {
    SnapTo { guides: all, grid: all, layers: all, slices: all, document_bounds: all }
}

/// Drags from `from` to `to` with Shift held (Add) and gives the bottom edge of the selection.
fn add_box(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2]) -> i32 {
    // Shift pressed before the drag adds; let go after the press it does not make a square.
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, Modifiers::SHIFT);
    for t in [0.5, 1.0] {
        let [x, y] = [0, 1].map(|i| from[i] + (to[i] - from[i]) * t);
        tool_event(app, ToolEvent::Move { x, y, pressure: 1.0 }, Modifiers::NONE);
    }
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, Modifiers::NONE);
    app.session.active().unwrap().doc.selection.as_ref().expect("the drag selects").content_bounds().y1
}

const BOXES: [Tool; 2] = [Tool::RectMarquee, Tool::EllipseMarquee];

#[test]
fn an_added_marquee_is_not_pulled_to_the_selection() {
    for tool in BOXES {
        for all in [false, true] {
            let bottom = add_box(&mut app(tool, snap_to(all)), [500.0, 550.0], [650.0, END]);
            assert!((f64::from(bottom) - END).abs() <= 1.0 && bottom != EDGE, "{tool:?}, all {all}: ends at {bottom}");
        }
    }
}

#[test]
fn a_guide_beside_the_selection_still_pulls_the_marquee() {
    let mut app = app(Tool::RectMarquee, snap_to(true));
    app.run("view.newGuide", json!({"orientation": "horizontal", "position": 607})).unwrap();
    assert_eq!(add_box(&mut app, [500.0, 550.0], [650.0, END]), 607);
}

/// A guide dragged from the ruler with a marquee tool active is no marquee: the selection stays its target.
#[test]
fn a_dragged_guide_still_snaps_to_the_selection() {
    for tool in BOXES {
        let mut app = app(tool, snap_to(true));
        assert!(!options(&app, None).selection, "{tool:?} itself leaves the selection out");
        app.guide_dragging = true;
        assert!(options(&app, None).selection, "{tool:?}: the guide drag keeps it");
    }
}

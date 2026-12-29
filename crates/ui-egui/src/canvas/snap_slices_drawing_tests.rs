//! #27954: with only View › Snap To › Slices checked, a Rectangular Marquee, a Rectangle shape and a crop box drawn
//! beside a user slice start on its corner, as in the reference application. With slices or Extras hidden they start
//! where the pointer went down. #32890: an Elliptical Marquee, an Ellipse and a Line start on the corner too.

use serde_json::json;

use super::*;
use crate::canvas::{ToolEvent, tool_event};
use crate::menus::view_cmds::SnapTo;

/// The user slice's bottom-right corner; the slice is 230,330 to 370,470.
const CORNER: [f64; 2] = [370.0, 470.0];
/// The measured press, within the snap distance of `CORNER` at 100 %.
const PRESS: [f64; 2] = [374.0, 474.0];
/// The measured release, away from every edge.
const END: [f64; 2] = [566.0, 696.0];

/// The measured document, 1000 x 800 at 100 % with the user slice, under `tool`: View › Snap on with only Snap To ›
/// Slices checked, and View › Show › Slices on.
fn app(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 1000, "height": 800})).unwrap();
    app.sync_views();
    app.ui.views[0].zoom = 1.0;
    app.ui.views[0].center = [500.0, 500.0];
    app.ui.views[0].clear_pending();
    app.run("slice.new", json!({"rect": [230, 330, 140, 140]})).unwrap();
    app.ui.panels.context_task_bar = false;
    app.ui.tool = tool;
    app.ui.extras.snap = true;
    app.ui.view.snap_to = SnapTo { guides: false, grid: false, layers: false, slices: true, document_bounds: false };
    app.ui.view.extras = true;
    app.ui.view.show.slices = true;
    app
}

/// Drags from `PRESS` to `END` and gives the top-left corner of what the tool drew.
fn drawn_start(app: &mut PhotocraftApp) -> [f64; 2] {
    let m = egui::Modifiers::NONE;
    tool_event(app, ToolEvent::Down { x: PRESS[0], y: PRESS[1], pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Move { x: PRESS[0].midpoint(END[0]), y: PRESS[1].midpoint(END[1]), pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Move { x: END[0], y: END[1], pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Up { x: END[0], y: END[1] }, m);
    match app.ui.tool {
        Tool::RectMarquee | Tool::EllipseMarquee => {
            let b = app.session.active().unwrap().doc.selection.as_ref().expect("the drag selects").content_bounds();
            [f64::from(b.x0), f64::from(b.y0)]
        }
        Tool::Rectangle | Tool::EllipseShape => {
            let id = app.session.active().unwrap().active_layer.unwrap();
            let info = app.session.execute("shape.info", json!({"layer": id.0})).unwrap();
            let [x, y, _, _]: [f64; 4] = serde_json::from_value(info["live"]["rect"].clone()).expect("a live rectangle");
            [x, y]
        }
        Tool::Line => {
            let id = app.session.active().unwrap().active_layer.unwrap();
            let info = app.session.execute("shape.info", json!({"layer": id.0})).unwrap();
            serde_json::from_value(info["live"]["from"].clone()).expect("a live line")
        }
        Tool::Crop => {
            assert!(crate::crop_ui::apply(app), "the crop applies: {}", app.ui.status);
            let size = app.session.active().unwrap().doc.size;
            [END[0] - f64::from(size.width), END[1] - f64::from(size.height)]
        }
        other => panic!("no reading for {other:?}"),
    }
}

const TOOLS: [Tool; 3] = [Tool::RectMarquee, Tool::Rectangle, Tool::Crop];

/// The crop frame is rounded to whole pixels as it is applied, so a corner may be up to a pixel off.
fn at(got: [f64; 2], want: [f64; 2]) -> bool {
    got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 1.0)
}

#[test]
fn a_drawn_box_starts_on_the_slice_corner_within_reach() {
    for tool in TOOLS.into_iter().chain([Tool::EllipseMarquee, Tool::EllipseShape, Tool::Line]) {
        let start = drawn_start(&mut app(tool));
        assert!(at(start, CORNER), "{tool:?} starts at {start:?}");
    }
}

#[test]
fn hidden_slices_do_not_pull_a_drawn_box() {
    for tool in TOOLS {
        let mut no_slices = app(tool);
        no_slices.ui.view.show.slices = false;
        let start = drawn_start(&mut no_slices);
        assert!(at(start, PRESS), "{tool:?} with slices hidden starts at {start:?}");
        let mut no_extras = app(tool);
        no_extras.ui.view.extras = false;
        let start = drawn_start(&mut no_extras);
        assert!(at(start, PRESS), "{tool:?} with Extras off starts at {start:?}");
    }
}

/// A guide dragged from the ruler is no drag of the active tool, so the tool's slice targets stay out of it.
#[test]
fn a_dragged_guide_gets_no_slice_targets_from_a_drawing_tool() {
    for tool in TOOLS {
        let mut app = app(tool);
        app.guide_dragging = true;
        let found = targets(&app, 0, &[]).nearest(Axis::Y, PRESS[0], 7.0);
        assert!(found.is_none(), "{tool:?}: {found:?}");
    }
}

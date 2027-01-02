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

/// Drags from `PRESS` to `END` and gives the top-left corner of what the tool drew, or where a line starts.
fn drawn_start(app: &mut PhotocraftApp) -> [f64; 2] {
    let m = egui::Modifiers::NONE;
    tool_event(app, ToolEvent::Down { x: PRESS[0], y: PRESS[1], pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Move { x: PRESS[0].midpoint(END[0]), y: PRESS[1].midpoint(END[1]), pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Move { x: END[0], y: END[1], pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Up { x: END[0], y: END[1] }, m);
    match app.ui.tool {
        Tool::RectMarquee => {
            let b = app.session.active().unwrap().doc.selection.as_ref().expect("the drag selects").content_bounds();
            [f64::from(b.x0), f64::from(b.y0)]
        }
        Tool::Rectangle => {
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

#[test]
fn a_drawn_box_starts_on_the_slice_corner_within_reach() {
    for tool in [Tool::RectMarquee, Tool::Rectangle, Tool::Line, Tool::Crop] {
        let start = drawn_start(&mut app(tool));
        // The crop frame is rounded to whole pixels as it is applied, so a corner may be up to a pixel off.
        assert!(start.iter().zip(CORNER).all(|(got, want)| (got - want).abs() <= 1.0), "{tool:?} starts at {start:?}");
    }
}

/// The slice's right edge is a target of the drawing tools' own drags while the slices show, but not of a guide dragged
/// from the ruler.
#[test]
fn the_slice_is_a_target_of_the_drawing_tools_while_slices_show() {
    let mut app = app(Tool::RectMarquee);
    let pulls = |app: &PhotocraftApp| targets(app, 0, &[]).nearest(Axis::Y, PRESS[0], 7.0).is_some();
    for tool in [Tool::RectMarquee, Tool::EllipseMarquee, Tool::Rectangle, Tool::EllipseShape, Tool::Line, Tool::Crop] {
        app.ui.tool = tool;
        assert!(pulls(&app), "{tool:?}");
        app.guide_dragging = true;
        assert!(!pulls(&app), "{tool:?}, a dragged guide");
        app.guide_dragging = false;
        app.ui.view.show.slices = false;
        assert!(!pulls(&app), "{tool:?}, slices hidden");
        app.ui.view.show.slices = true;
        app.ui.view.extras = false;
        assert!(!pulls(&app), "{tool:?}, Extras off");
        app.ui.view.extras = true;
    }
    app.ui.tool = Tool::RectMarquee;
    app.ui.view.show.slices = false;
    assert_eq!(drawn_start(&mut app), PRESS, "a marquee drawn with slices hidden");
}

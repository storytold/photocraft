//! #25467: the Move tool's transform controls draw the box and its handles without the reference point, until a drag
//! from the box's centre takes hold of it.

use egui::{Modifiers, Shape};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

const CENTRE: [f64; 2] = [200.0, 160.0];

/// A 400 × 300 document at 100 % with one layer filled round [`CENTRE`] and the Move tool's transform controls on.
fn fixture() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    for (command, params) in [
        ("file.new", json!({"width": 400, "height": 300})),
        ("layer.new.layer", json!({})),
        ("select.rect", json!({"x": 100, "y": 100, "width": 200, "height": 120})),
        ("edit.fill", json!({"color": "#0000ff"})),
        ("select.deselect", json!({})),
    ] {
        app.run(command, params).unwrap();
    }
    app.sync_views();
    app.ui.views[0].zoom = 1.0;
    app.ui.views[0].clear_pending();
    app.ui.extras.snap = false;
    app.ui.tool_options.move_auto_select = false;
    app.ui.tool_options.move_show_transform = true;
    app.ui.tool = Tool::Move;
    testing::shown(&mut app);
    app
}

/// How many handle-sized shapes the next frame paints centred on document point `at`: a handle's square, or the
/// reference point's ring and cross.
fn marks_at(app: &mut PhotocraftApp, at: [f64; 2]) -> usize {
    fn count(shape: &Shape, at: egui::Pos2) -> usize {
        match shape {
            Shape::Vec(shapes) => shapes.iter().map(|shape| count(shape, at)).sum(),
            Shape::PaintChunk(chunk) => chunk.iter().map(|clipped| count(&clipped.shape, at)).sum(),
            _ => {
                let bounds = shape.visual_bounding_rect();
                usize::from(bounds.is_positive() && bounds.width().max(bounds.height()) < 40.0 && bounds.center().distance(at) < 1.5)
            }
        }
    }
    let at = testing::to_screen(app, at);
    app.canvas_tools.frames.as_mut().expect("the canvas is shown").record_paint();
    testing::frame(app);
    let mut paint = app.canvas_tools.frames.as_mut().and_then(|frames| frames.take_paint()).expect("the frame was recorded");
    paint.textures_delta.clear();
    paint.shapes.iter().map(|clipped| count(&clipped.shape, at)).sum()
}

#[test]
fn the_controls_draw_no_reference_point_until_a_centre_drag_opens_free_transform() {
    let mut app = fixture();
    assert!(marks_at(&mut app, [100.0, 100.0]) > 0, "the corner handle is drawn");
    assert_eq!(marks_at(&mut app, CENTRE), 0, "no reference point before the first press");

    let to = [250.0, 190.0];
    testing::press(&mut app, CENTRE, Modifiers::NONE);
    testing::move_to(&mut app, [225.0, 175.0], Modifiers::NONE);
    testing::move_to(&mut app, to, Modifiers::NONE);
    testing::release(&mut app, to, Modifiers::NONE);
    assert!(app.ui.transform.is_some(), "a drag from the centre opens Free Transform");
    assert!(marks_at(&mut app, to) > 0, "the session draws the moved reference point");

    testing::key(&mut app, egui::Key::Escape, Modifiers::NONE);
    assert!(app.ui.transform.is_none(), "Escape cancels Free Transform");
    assert_eq!(marks_at(&mut app, CENTRE), 0, "the controls are back without the point");
}

/// A session opened from a corner handle shows the reference point as the options bar's checkbox says.
#[test]
fn a_session_opened_from_the_controls_follows_the_reference_point_checkbox() {
    for show in [false, true] {
        let mut app = fixture();
        crate::transform_tool::set_reference_point(&mut app, show);
        assert_eq!(marks_at(&mut app, CENTRE), 0, "checkbox {show}: the controls draw no point");
        testing::click(&mut app, [100.0, 100.0], Modifiers::NONE);
        assert!(app.ui.transform.is_some(), "a corner click opens Free Transform");
        assert_eq!(marks_at(&mut app, CENTRE) > 0, show, "checkbox {show}: the session's point");
    }
}

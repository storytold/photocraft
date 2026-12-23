//! #25467: the Move tool's transform controls draw the box and its handles without the reference point, until a drag
//! from the box's centre takes hold of it. The whole window runs: the options bar takes part in the drag.

use egui::{Event, Modifiers, PointerButton, Shape};
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

const CENTRE: [f64; 2] = [300.0, 275.0];
const CORNER: [f64; 2] = [200.0, 200.0];

/// A layer filled round [`CENTRE`] at 100 % with the Move tool's transform controls on, and the reference point's
/// checkbox at `point`.
fn move_controls(point: bool) -> AppHarness {
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).with_pixels_per_point(1.0).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        for (command, params) in [
            ("file.new", json!({"width": 1000, "height": 700, "background": "white"})),
            ("layer.new.layer", json!({"name": "A"})),
            ("select.rect", json!({"x": 200, "y": 200, "width": 200, "height": 150})),
            ("edit.fill", json!({"contents": "color", "color": "#ffcc66"})),
            ("select.deselect", json!({})),
        ] {
            app.run(command, params).unwrap();
        }
        crate::transform_tool::set_reference_point(&mut app, point);
        app.ui.tool = Tool::Move;
        app.ui.tool_options.move_show_transform = true;
        app.ui.tool_options.move_auto_select = false;
        app.ui.extras.snap = false;
        app
    });
    h.run_steps(4);
    let view = &mut h.state_mut().ui.views[0];
    view.zoom = 1.0;
    view.center = [300.0, 275.0];
    view.clear_pending();
    h.run_steps(30);
    h
}

/// How many handle-sized shapes the window painted last centred on document point `at`: a handle's square, or the
/// reference point's ring and cross.
fn marks_at(h: &AppHarness, at: [f64; 2]) -> usize {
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
    let at = testing::to_screen(h.state(), at);
    h.output().shapes.iter().map(|clipped| count(&clipped.shape, at)).sum()
}

fn button(h: &mut AppHarness, at: [f64; 2], pressed: bool) {
    let pos = testing::to_screen(h.state(), at);
    h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    h.run_steps(3);
}

fn move_to(h: &mut AppHarness, at: [f64; 2]) {
    let pos = testing::to_screen(h.state(), at);
    h.hover_at(pos);
    h.run_steps(3);
}

fn pivot(h: &AppHarness) -> [f64; 2] {
    let pivot = h.state().ui.transform.as_ref().expect("Free Transform is open").session.pivot();
    [pivot.x, pivot.y]
}

/// The point appears under a drag from the centre, follows it to the end, and afterwards shows as the checkbox says.
#[test]
fn the_controls_draw_no_reference_point_and_a_centre_drag_still_moves_it() {
    for point in [false, true] {
        let mut h = move_controls(point);
        assert!(marks_at(&h, CORNER) > 0, "the corner handle is drawn");
        assert_eq!(marks_at(&h, CENTRE), 0, "checkbox {point}: no reference point before the first press");

        move_to(&mut h, CENTRE);
        button(&mut h, CENTRE, true);
        let mut to = CENTRE;
        for _ in 0..5 {
            to = [to[0] + 10.0, to[1] + 6.0];
            move_to(&mut h, to);
        }
        assert!(marks_at(&h, to) > 0, "checkbox {point}: the dragged point is drawn");
        button(&mut h, to, false);
        let at = pivot(&h);
        assert!((at[0] - to[0]).abs() <= 1.0 && (at[1] - to[1]).abs() <= 1.0, "checkbox {point}: the point follows the whole drag: {at:?}");
        assert_eq!(marks_at(&h, to) > 0, point, "checkbox {point}: the session's point after the release");

        h.key_press(egui::Key::Escape);
        h.run_steps(6);
        assert!(h.state().ui.transform.is_none(), "one Escape closes the session");
        assert_eq!(marks_at(&h, CENTRE), 0, "checkbox {point}: the controls are back without the point");
    }
}

/// A session opened from a corner handle shows the reference point as the options bar's checkbox says.
#[test]
fn a_session_opened_from_the_controls_follows_the_reference_point_checkbox() {
    for point in [false, true] {
        let mut h = move_controls(point);
        move_to(&mut h, CORNER);
        button(&mut h, CORNER, true);
        button(&mut h, CORNER, false);
        assert!(h.state().ui.transform.is_some(), "a corner click opens Free Transform");
        assert_eq!(marks_at(&h, CENTRE) > 0, point, "checkbox {point}: the session's point");
    }
}

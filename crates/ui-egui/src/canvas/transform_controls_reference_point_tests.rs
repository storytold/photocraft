//! #25467: the Move tool's transform controls draw and take the reference point only with the Show Reference Point
//! preference on. The whole window runs: the options bar takes part in the drag.

use egui::{Event, Modifiers, PointerButton, Shape};
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

const CENTRE: [f64; 2] = [300.0, 275.0];
const CORNER: [f64; 2] = [200.0, 200.0];

/// A layer filled round [`CENTRE`] at 100 % with the Move tool's transform controls on, and the Show Reference
/// Point preference at `point`.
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

/// Drags from the box's centre by (50, 30) in steps and returns where the drag ended.
fn drag_the_centre(h: &mut AppHarness) -> [f64; 2] {
    move_to(h, CENTRE);
    button(h, CENTRE, true);
    let mut to = CENTRE;
    for _ in 0..5 {
        to = [to[0] + 10.0, to[1] + 6.0];
        move_to(h, to);
    }
    button(h, to, false);
    to
}

fn layer_bounds(h: &AppHarness) -> photocraft_geom::Rect {
    let st = h.state().session.active().unwrap();
    photocraft_engine::transform_cmds::transform_bounds(&st.doc, st.doc.layer(st.active_layer.unwrap()).unwrap())
}

#[test]
fn with_the_preference_off_no_point_is_drawn_and_a_centre_drag_moves_the_layer() {
    let mut h = move_controls(false);
    let before = layer_bounds(&h);
    assert!(marks_at(&h, CORNER) > 0, "the corner handle is drawn");
    assert_eq!(marks_at(&h, CENTRE), 0, "no reference point");
    drag_the_centre(&mut h);
    assert!(h.state().ui.transform.is_none(), "no Free Transform");
    assert_eq!(layer_bounds(&h), before.translate(50, 30), "the layer moves with the drag");
}

#[test]
fn with_the_preference_on_a_centre_drag_moves_the_drawn_point_to_its_end() {
    let mut h = move_controls(true);
    let before = layer_bounds(&h);
    assert!(marks_at(&h, CENTRE) > 0, "the reference point is drawn");
    let to = drag_the_centre(&mut h);
    let pivot = h.state().ui.transform.as_ref().expect("the drag opens Free Transform").session.pivot();
    assert!((pivot.x - to[0]).abs() <= 1.0 && (pivot.y - to[1]).abs() <= 1.0, "the point follows the whole drag: {pivot:?}");
    assert!(marks_at(&h, to) > 0, "and stays drawn after the release");
    h.key_press(egui::Key::Escape);
    h.run_steps(6);
    assert!(h.state().ui.transform.is_none(), "Escape closes the session");
    assert_eq!(layer_bounds(&h), before, "the layer stays where it was");
    assert!(marks_at(&h, CENTRE) > 0, "the point is back at the centre");
}

/// The canvas is kept between frames, so a change of the preference alone has to run it again.
#[test]
fn a_change_of_the_preference_shows_at_once() {
    let mut h = move_controls(false);
    for point in [true, false] {
        h.state_mut().run("prefs.set", json!({"path": "tools.showReferencePoint", "value": point})).unwrap();
        h.run_steps(4);
        assert_eq!(marks_at(&h, CENTRE) > 0, point, "preference {point}");
    }
}

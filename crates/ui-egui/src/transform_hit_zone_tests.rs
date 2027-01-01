use super::*;
use crate::PhotocraftApp;
use crate::control::{ControlRequest, Reply};
use crate::state::Tool;
use egui::{Modifiers, vec2};
use egui_kittest::Harness;
use photocraft_doc::LayerId;
use serde_json::json;

fn move_controls_fixture(first: [i32; 4]) -> (Harness<'static, Box<PhotocraftApp>>, [LayerId; 2]) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300, "background": "transparent"})).unwrap();
    let layers = [first, [230, 150, 40, 40]].map(|rect| {
        app.run("shape.create", json!({"kind": "rect", "rect": rect, "fill": "#ff0000"})).unwrap();
        app.session.active().unwrap().active_layer.unwrap()
    });
    app.run("layer.select", json!({"layer": layers[0].0, "mode": "replace"})).unwrap();
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_show_transform = true;
    app.ui.tool_options.move_auto_select = true;
    app.ui.tool_options.move_target = "layer".into();
    app.ui.extras.snap = false;
    // The shape layer's contextual task bar (#16755) would sit over the points these tests press.
    app.ui.panels.context_task_bar = false;
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_context(ctx).with_size(vec2(1000.0, 800.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    h.run_steps(4);
    (h, layers)
}

/// Delivers one pointer event at the document point `at`: through `ui.pointer` (`control`), which the frames after
/// the request carry out, or as window input.
fn move_pointer(h: &mut Harness<'static, Box<PhotocraftApp>>, control: bool, kind: &str, [x, y]: [f64; 2]) {
    if control {
        let (request, _receiver) = ControlRequest::new("ui.pointer", json!({"events": [{"kind": kind, "x": x, "y": y}]}));
        let ctx = h.ctx.clone();
        let Reply::Done(reply) = crate::control::handle(h.state_mut(), &ctx, &request) else { panic!("ui.pointer: expected an immediate reply") };
        assert_eq!(reply["ok"], true, "{reply}");
        for _ in 0..8 {
            if craft::ui::runtime::windows::WindowHost::of(&ctx).injected_idle() {
                break;
            }
            h.run_steps(1);
        }
    } else {
        let pos = crate::canvas::testing::to_screen(h.state_mut(), [x, y]);
        h.hover_at(pos);
        if kind != "move" {
            h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: kind == "down", modifiers: Modifiers::NONE });
        }
        h.run_steps(2);
    }
}

/// Whether the screen point of the document point `at` lies in the Move controls' press band: the frame grown by
/// 18 points.
fn in_press_band(h: &mut Harness<'static, Box<PhotocraftApp>>, at: [f64; 2]) -> bool {
    let frame = frame(h.state()).expect("the first layer has visible transform controls");
    let a = crate::canvas::testing::to_screen(h.state_mut(), [frame.x0, frame.y0]);
    let b = crate::canvas::testing::to_screen(h.state_mut(), [frame.x1, frame.y1]);
    let p = crate::canvas::testing::to_screen(h.state_mut(), at);
    egui::Rect::from_two_pos(a, b).expand(18.0).contains(p)
}

#[test]
fn move_controls_allow_auto_select_on_another_layer_outside_the_press_band() {
    for control in [false, true] {
        let (mut h, layers) = move_controls_fixture([60, 60, 80, 60]);
        let at = [250.0, 170.0];
        assert!(!in_press_band(&mut h, at));
        assert_eq!(h.state().session.active().unwrap().selected_layers(), vec![layers[0]]);
        let before = h.state().session.active().unwrap().doc.clone();
        move_pointer(&mut h, control, "down", at);
        move_pointer(&mut h, control, "up", at);
        let state = h.state().session.active().unwrap();
        assert!(h.state().ui.transform.is_none(), "control={control}: Auto-Select does not start Free Transform");
        assert_eq!(state.selected_layers(), vec![layers[1]], "control={control}");
        assert_eq!(state.doc, before);
    }
}

#[test]
fn move_controls_allow_a_layer_marquee_from_empty_canvas_outside_the_press_band() {
    for control in [false, true] {
        let (mut h, layers) = move_controls_fixture([60, 60, 80, 60]);
        let start = [190.0, 125.0];
        let end = [285.0, 210.0];
        assert!(!in_press_band(&mut h, start));
        assert_eq!(h.state().session.active().unwrap().selected_layers(), vec![layers[0]]);
        let before = h.state().session.active().unwrap().doc.clone();
        move_pointer(&mut h, control, "down", start);
        move_pointer(&mut h, control, "move", end);
        assert!(h.state().layer_box.is_some(), "control={control}: the empty-canvas drag starts a layer marquee");
        move_pointer(&mut h, control, "up", end);
        let state = h.state().session.active().unwrap();
        assert!(h.state().ui.transform.is_none(), "control={control}: the marquee does not start Free Transform");
        assert!(h.state().layer_box.is_none(), "the marquee ends on release");
        assert_eq!(state.selected_layers(), vec![layers[1]], "control={control}");
        assert_eq!(state.doc, before);
    }
}

fn rotation_cursor_is_showing(h: &Harness<'_, Box<PhotocraftApp>>) -> bool {
    use craft::behavior::{Cursor, PaintedCursor};
    matches!(craft::ui::runtime::cursor::current(&h.ctx), Some(Cursor::Painted(PaintedCursor::Turn { .. })))
}

#[test]
fn move_controls_only_offer_rotation_near_the_frame() {
    let (mut h, layers) = move_controls_fixture([60, 60, 120, 6]);
    let far = [250.0, 170.0];
    assert!(!in_press_band(&mut h, far));
    move_pointer(&mut h, false, "move", far);
    assert!(!rotation_cursor_is_showing(&h));
    move_pointer(&mut h, false, "down", far);
    move_pointer(&mut h, false, "up", far);
    assert!(h.state().ui.transform.is_none());
    assert_eq!(h.state().session.active().unwrap().selected_layers(), [layers[1]]);

    h.state_mut().run("layer.select", json!({"layer": layers[0].0, "mode": "replace"})).unwrap();
    let near = [50.0, 50.0];
    assert!(in_press_band(&mut h, near));
    move_pointer(&mut h, false, "move", near);
    assert!(rotation_cursor_is_showing(&h));
    move_pointer(&mut h, false, "down", near);
    move_pointer(&mut h, false, "move", [42.0, 53.0]);
    move_pointer(&mut h, false, "move", [32.0, 61.0]);
    move_pointer(&mut h, false, "up", [32.0, 61.0]);
    let transform = h.state().ui.transform.as_ref().expect("the rotation cursor has a matching press action");
    let [top_left, top_right, ..] = transform.quad_array();
    assert!((top_right[1] - top_left[1]).abs() > 1.0, "the drag rotates the upper edge");
}

// ---- A middle drag over an open Free Transform box (#27076) ----

/// A 400 x 300 picture at 500 %, larger than the window, with a red square on a layer, and Free Transform open on it.
fn open_box_on_a_zoomed_picture() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.sync_views();
    app.run("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("paint", |doc, layer| {
            let square = photocraft_geom::Rect::new(160, 110, 240, 190);
            doc.layer_mut(layer.unwrap()).unwrap().surface_mut().unwrap().fill_rect(square, &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
    app.ui.panels.context_task_bar = false;
    app.ui.extras.snap = false;
    crate::canvas::testing::window(&mut app, vec2(1400.0, 1000.0));
    app.ui.views[0].zoom = 5.0;
    app.ui.views[0].center = [200.0, 150.0];
    app.ui.views[0].clear_pending();
    let ctx = app.ctx().clone();
    crate::transform_tool::begin(&mut app, &ctx).unwrap();
    crate::canvas::testing::shown(&mut app);
    app
}

/// Drags with `button` from the document point `at` by `by` screen points, and returns how far the picture moved on
/// screen.
fn drag_and_measure_pan(app: &mut PhotocraftApp, button: egui::PointerButton, at: [f64; 2], by: egui::Vec2) -> egui::Vec2 {
    use crate::canvas::testing;
    let from = testing::to_screen(app, at);
    let canvas = testing::view(app).expect("the canvas shows the picture").rect;
    assert!(canvas.shrink(20.0).contains(from), "the press at {at:?} lands on the canvas: {from:?} in {canvas:?}");
    let change = |pos, pressed| egui::Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE };
    for event in [
        egui::Event::PointerMoved(from),
        change(from, true),
        egui::Event::PointerMoved(from + by / 2.0),
        egui::Event::PointerMoved(from + by),
        change(from + by, false),
    ] {
        testing::raw_frame(app, vec![event]);
    }
    testing::shown(app);
    testing::to_screen(app, at) - from
}

const MIDDLE_DRAG: egui::Vec2 = vec2(40.0, 30.0);

#[test]
fn a_middle_drag_pans_the_canvas_under_an_open_transform_box() {
    for (place, at) in [("inside", [180.0, 130.0]), ("a corner handle", [240.0, 190.0]), ("outside", [130.0, 140.0])] {
        let mut app = open_box_on_a_zoomed_picture();
        let before = *app.ui.transform.as_ref().unwrap().session.state();
        let panned = drag_and_measure_pan(&mut app, egui::PointerButton::Middle, at, MIDDLE_DRAG);
        assert!((panned - MIDDLE_DRAG).length() < 1.0, "{place}: the canvas pans by the distance dragged: {panned:?}");
        let session = &app.ui.transform.as_ref().expect("the box stays open").session;
        assert_eq!(*session.state(), before, "{place}: the box keeps its place, size and angle in the document");

        let panned = drag_and_measure_pan(&mut app, egui::PointerButton::Primary, at, MIDDLE_DRAG);
        assert!(panned.length() < 1.0, "{place}: a primary drag does not pan: {panned:?}");
        let session = &app.ui.transform.as_ref().expect("the box stays open").session;
        assert_ne!(*session.state(), before, "{place}: a primary drag still edits the box");
    }
}

#[test]
fn a_middle_drag_pans_the_canvas_under_the_warp_controls() {
    use crate::state::SessionWarp;
    use craft::draw::ui::transform::TransformEdit;
    use photocraft_geom::warp::{Warp, WarpStyle};
    let bounds = [160.0, 110.0, 240.0, 190.0];
    let arc = Warp { style: WarpStyle::Arc, bend: 50.0, ..Warp::none(bounds) };
    let bend = arc.bend_handle().expect("a preset style has a bend handle");
    let cylinder = Warp::cylinder(&[160.0, 190.0, 240.0, 110.0, 0.5, 0.5, 0.85], bounds).expect("a cylinder");
    for (kind, warp, handle) in [("grid", None, [160.0, 110.0]), ("preset", Some(arc), bend), ("cylinder", Some(cylinder), [240.0, 110.0])] {
        for (place, at) in [("inside", [185.0, 140.0]), ("a handle", handle), ("outside", [130.0, 140.0])] {
            let mut app = open_box_on_a_zoomed_picture();
            let ctx = app.ctx().clone();
            crate::transform_tool::enter_warp(&mut app, &ctx).unwrap();
            if let Some(warp) = &warp {
                let _ = app.ui.transform.as_mut().unwrap().session.apply(TransformEdit::Warp(SessionWarp::new(warp.clone(), false)), 0.0);
            }
            crate::canvas::testing::shown(&mut app);
            let before = app.ui.transform.as_ref().unwrap().session.warp().expect("Warp mode").clone();
            let box_before = *app.ui.transform.as_ref().unwrap().session.state();
            let panned = drag_and_measure_pan(&mut app, egui::PointerButton::Middle, at, MIDDLE_DRAG);
            assert!((panned - MIDDLE_DRAG).length() < 1.0, "{kind}, {place}: the canvas pans by the distance dragged: {panned:?}");
            let session = &app.ui.transform.as_ref().expect("Warp mode stays open").session;
            assert_eq!(session.warp(), Some(&before), "{kind}, {place}: the warp is unchanged");
            assert_eq!(*session.state(), box_before, "{kind}, {place}: the box is unchanged");

            if place == "a handle" {
                drag_and_measure_pan(&mut app, egui::PointerButton::Primary, at, MIDDLE_DRAG);
                let session = &app.ui.transform.as_ref().expect("Warp mode stays open").session;
                assert_ne!(session.warp(), Some(&before), "{kind}: a primary drag at the same point edits the warp");
            }
        }
    }
}

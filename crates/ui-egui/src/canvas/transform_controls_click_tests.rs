//! #25468, #26897: a click on a Move transform handle or in the rotate zone opens Free Transform without making an edit.

use super::{PhotocraftApp, Tool, TransformMode};
use crate::canvas::testing;
use egui::accesskit::Role;
use egui::{Key, Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

fn move_controls() -> AppHarness {
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).with_pixels_per_point(1.0).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        for (command, params) in [
            ("file.new", json!({"width": 1000, "height": 700, "background": "white"})),
            ("layer.new.layer", json!({"name": "A"})),
            ("select.rect", json!({"x": 200, "y": 200, "width": 200, "height": 150})),
            ("edit.fill", json!({"contents": "color", "color": "#ff0000"})),
            ("select.deselect", json!({})),
        ] {
            app.run(command, params).unwrap();
        }
        app.ui.tool = Tool::Move;
        app.ui.tool_options.move_show_transform = true;
        app.ui.tool_options.move_auto_select = false;
        app.ui.panels.context_task_bar = true;
        app
    });
    h.run_steps(4);
    show_at(&mut h, 1.0, 0.0, [300.0, 275.0]);
    h
}

/// Shows the document at `zoom` and `rotation` round `center`, and checks that the canvas really shows it so: a click
/// mapped through a view still on its way would miss the corner and prove nothing.
fn show_at(h: &mut AppHarness, zoom: f32, rotation: f32, center: [f32; 2]) {
    let view = &mut h.state_mut().ui.views[0];
    view.zoom = zoom;
    view.rotation = rotation;
    view.center = center;
    view.clear_pending();
    h.run_steps(30);
    let shown = testing::view(h.state()).unwrap();
    assert!((shown.zoom - f64::from(zoom)).abs() < 1e-6, "the canvas shows {zoom}");
    assert_eq!(shown.rotation != 0.0, rotation != 0.0);
}

fn button(h: &mut AppHarness, pos: egui::Pos2, pressed: bool) {
    h.event(egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    h.run_steps(2);
}

fn click(h: &mut AppHarness, at: [f64; 2]) {
    let pos = testing::to_screen(h.state(), at);
    h.hover_at(pos);
    h.run_steps(2);
    for pressed in [true, false] {
        button(h, pos, pressed);
        if pressed {
            assert!(h.state().ui.transform.is_none(), "press alone at {at:?} leaves the gesture undecided");
        }
    }
    h.run_steps(4);
}

#[test]
fn corner_click_opens_the_unchanged_box_and_enter_or_escape_leaves_no_history() {
    for key in [Key::Enter, Key::Escape] {
        let mut h = move_controls();
        let before = h.state().session.active().unwrap();
        let (doc, steps) = (before.doc.clone(), before.history.past_len());
        click(&mut h, [400.0, 350.0]);
        let t = h.state().ui.transform.as_ref().expect("the corner click opens Free Transform");
        assert_eq!(t.session.current_mode(), TransformMode::Free);
        assert_eq!(t.quad_array(), [[200.0, 200.0], [400.0, 200.0], [400.0, 350.0], [200.0, 350.0]]);
        let canvas = testing::view(h.state()).unwrap().rect;
        assert!(h.query_all_by_role_and_label(Role::SpinButton, "Width").any(|n| n.rect().center().y < canvas.top()), "the options bar shows Width");
        let [x0, y0, x1, y1] = crate::transform_task_bar::shown_rect(h.state(), &h.ctx).expect("the transform task bar shows");
        let bar = egui::Rect::from_min_max(egui::pos2(x0, y0), egui::pos2(x1, y1));
        for label in ["Cancel", "Done"] {
            assert!(h.query_all_by_role_and_label(Role::Button, label).any(|n| bar.contains(n.rect().center())), "{label} in the task bar");
        }
        h.key_press(key);
        h.run_steps(6);
        assert!(h.state().ui.transform.is_none(), "{key:?} closes Free Transform");
        assert_eq!(h.state().ui.tool, Tool::Move);
        let after = h.state().session.active().unwrap();
        assert_eq!(after.doc, doc);
        assert_eq!(after.history.past_len(), steps);
    }
}

#[test]
fn a_click_on_any_control_opens_the_unchanged_box_at_every_zoom() {
    let mut h = move_controls();
    let before = h.state().session.active().unwrap();
    let (doc, steps) = (before.doc.clone(), before.history.past_len());
    for (view, (zoom, rotation)) in [(0.5, 0.0), (1.0, 0.0), (2.0, 0.0), (1.0, 30.0)].into_iter().enumerate() {
        show_at(&mut h, zoom, rotation, [300.0, 275.0]);
        // A corner, an edge handle, and 15 screen pixels past the corner along both axes: the rotate zone.
        let past = 15.0 / f64::from(zoom);
        for (control, at) in [[400.0, 350.0], [400.0, 275.0], [400.0 + past, 350.0 + past]].into_iter().enumerate() {
            click(&mut h, at);
            let t = h.state().ui.transform.as_ref().unwrap_or_else(|| panic!("click at {at:?}, zoom {zoom}, rotation {rotation}"));
            assert_eq!(t.quad_array(), [[200.0, 200.0], [400.0, 200.0], [400.0, 350.0], [200.0, 350.0]], "{at:?} at {zoom}");
            // Each control is closed with both keys over the views.
            let key = if (view + control) % 2 == 0 { Key::Enter } else { Key::Escape };
            h.key_press(key);
            h.run_steps(6);
            assert!(h.state().ui.transform.is_none(), "{key:?} closes Free Transform");
            let after = h.state().session.active().unwrap();
            assert_eq!(after.doc, doc);
            assert_eq!(after.history.past_len(), steps);
        }
    }
}

#[test]
fn clicks_inside_and_past_the_rotate_zone_stay_with_move() {
    let mut h = move_controls();
    for zoom in [0.5, 1.0, 2.0] {
        show_at(&mut h, zoom, 0.0, [300.0, 275.0]);
        for at in [[260.0, 250.0], [400.0 + 60.0 / f64::from(zoom), 275.0]] {
            click(&mut h, at);
            assert!(h.state().ui.transform.is_none(), "click at {at:?}, zoom {zoom}");
        }
    }
}

/// Opening the session would drop the piece into its layer, a history step Escape leaves behind.
#[test]
fn a_click_on_a_control_keeps_floating_pixels_floating() {
    let mut h = move_controls();
    let app = h.state_mut();
    app.run("select.rect", json!({"x": 200, "y": 200, "width": 200, "height": 150})).unwrap();
    assert!(crate::move_ui::float_selected(app, false, 20.0, 10.0));
    h.run_steps(4);
    let corner = super::frame(h.state()).expect("the controls frame the piece");
    assert_eq!([corner.x1, corner.y1], [420.0, 360.0]);
    let steps = h.state().session.active().unwrap().history.past_len();
    for at in [[420.0, 360.0], [420.0, 285.0], [435.0, 375.0]] {
        click(&mut h, at);
        let after = h.state().session.active().unwrap();
        assert!(photocraft_engine::float_cmds::floating(after).is_some(), "the piece still floats after a click at {at:?}");
        assert_eq!(after.history.past_len(), steps);
        assert!(h.state().ui.transform.is_none());
    }
}

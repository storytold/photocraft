//! #25468: clicking a Move corner opens Free Transform without making an edit.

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
    let view = &mut h.state_mut().ui.views[0];
    view.zoom = 1.0;
    view.center = [300.0, 275.0];
    view.clear_pending();
    h.run_steps(4);
    h
}

fn click(h: &mut AppHarness, at: [f64; 2]) {
    let pos = testing::to_screen(h.state(), at);
    h.hover_at(pos);
    h.run_steps(2);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(2);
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
fn inside_edge_rotation_and_other_zoom_clicks_stay_with_move() {
    let mut h = move_controls();
    for at in [[250.0, 250.0], [400.0, 275.0], [414.0, 350.0]] {
        click(&mut h, at);
        assert!(h.state().ui.transform.is_none(), "click at {at:?}");
    }
    let view = &mut h.state_mut().ui.views[0];
    view.zoom = 2.0;
    view.clear_pending();
    h.run_steps(4);
    click(&mut h, [400.0, 350.0]);
    assert!(h.state().ui.transform.is_none(), "200% retains drag-only corners");
}

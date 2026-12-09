//! #19012: Rotate View label scrubs are live, bounded view-only edits. Requires the shared
//! NavigateBar label scrub implementation and a separate merged-only craft-libs pin update.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;
use std::sync::Arc;

use crate::PhotocraftApp;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

fn app(ppp: f32) -> H {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_pixels_per_point(ppp).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.background_jobs = false;
        app.run("prefs.set", json!({"values": {"general.animatedZoom": false}})).unwrap();
        for _ in 0..2 {
            app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
        }
        app.ui.tool = Tool::RotateView;
        app.ui.remember_group_tool(Tool::RotateView);
        app
    });
    h.run_steps(4);
    h.state_mut().ui.views[0].rotation = -23.0;
    h.run_steps(4);
    // Model monitor DPI, not a temporary UI zoom that Auto display scaling replaces.
    assert_eq!(h.ctx.native_pixels_per_point(), Some(ppp));
    assert_eq!(h.ctx.pixels_per_point(), ppp, "the drag uses the requested monitor scale");
    h
}

fn caption(h: &H) -> Pos2 {
    h.get_by_role_and_label(Role::Label, "Rotation Angle").rect().center()
}

fn hold_drag(h: &mut H, from: Pos2, dx: f32, mods: Modifiers) {
    h.event(Event::ModifiersChanged(mods));
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    h.event(Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: mods });
    h.run_steps(1);
    for step in 1..=4 {
        h.event(Event::PointerMoved(from + vec2(dx * step as f32 / 4.0, 0.0)));
        h.run_steps(1);
    }
    h.run_steps(2);
}

fn release(h: &mut H, at: Pos2, mods: Modifiers) {
    h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: false, modifiers: mods });
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(4);
}

fn angle(h: &H) -> f32 {
    h.state().ui.views[1].rotation
}

fn assert_drawn_angle(h: &H, expected: f64) {
    assert_eq!(crate::canvas::document_display::active_view(h.state()).unwrap().rotation, expected, "the live canvas uses the angle");
}

#[test]
fn label_scrub_turns_the_active_view_before_release_without_document_history() {
    for ppp in [1.0, 2.0] {
        let mut h = app(ppp);
        let before = h.state().ui.views[1].clone();
        let other = h.state().ui.views[0].clone();
        let documents: Vec<_> = h.state().session.documents().iter().map(|st| (st.doc.clone(), st.history.past_len())).collect();
        let from = caption(&h);
        hold_drag(&mut h, from, 20.0 / ppp, Modifiers::NONE);
        assert_eq!(angle(&h), 20.0, "one degree per physical screen pixel at {ppp}x, before release");
        assert_drawn_angle(&h, 20.0);
        release(&mut h, from + vec2(20.0 / ppp, 0.0), Modifiers::NONE);
        assert_eq!(angle(&h), 20.0);
        let from = caption(&h);
        hold_drag(&mut h, from, -40.0 / ppp, Modifiers::NONE);
        assert_eq!(angle(&h), -20.0, "left subtracts at the same rate");
        release(&mut h, from + vec2(-40.0 / ppp, 0.0), Modifiers::NONE);
        assert_eq!((h.state().ui.views[1].zoom, h.state().ui.views[1].center), (before.zoom, before.center));
        assert_eq!(h.state().ui.views[0], other, "the inactive view stays unchanged");
        for (st, (doc, history)) in h.state().session.documents().iter().zip(&documents) {
            assert!(Arc::ptr_eq(&st.doc, doc), "scrubbing does not edit document data");
            assert_eq!(st.history.past_len(), *history);
        }
    }
}

#[test]
fn shift_scrubs_tenfold_and_both_signed_bounds_survive_commit() {
    for (start, dx, mods, expected) in [(0.0, 10.0, Modifiers::SHIFT, 100.0), (170.0, 60.0, Modifiers::NONE, 180.0), (-170.0, -60.0, Modifiers::NONE, -180.0)] {
        let mut h = app(1.0);
        h.state_mut().ui.views[1].rotation = start;
        h.run_steps(4);
        let history = h.state().session.active().unwrap().history.past_len();
        let from = caption(&h);
        hold_drag(&mut h, from, dx, mods);
        assert_eq!(angle(&h), expected, "the live view stops at the signed endpoint");
        assert_drawn_angle(&h, f64::from(expected));
        release(&mut h, from + vec2(dx, 0.0), mods);
        assert_eq!(angle(&h), expected, "release must not wrap -180 to +180");
        assert_eq!(h.state().session.active().unwrap().history.past_len(), history);
    }
}

#[test]
fn angle_body_typing_rounds_degrees_and_keeps_the_signed_endpoint() {
    let mut h = app(1.0);
    let history = h.state().session.active().unwrap().history.past_len();
    h.state_mut().ui.views[1].rotation = 12.5;
    h.run_steps(4);
    assert_eq!(angle(&h), 12.5, "displaying the angle does not quantize a fractional canvas turn");
    for (text, expected) in [("12.5", 13.0), ("-180", -180.0), ("180", 180.0)] {
        h.get_by_role_and_label(Role::SpinButton, "Rotation Angle").click();
        h.run_steps(2);
        h.key_press_modifiers(Modifiers::CTRL | Modifiers::COMMAND, Key::A);
        h.event(Event::Text(text.to_owned()));
        h.run_steps(2);
        h.key_press(Key::Enter);
        h.run_steps(4);
        assert_eq!(angle(&h), expected, "typed values follow the official whole-degree field policy without folding -180");
    }
    assert_eq!(h.state().session.active().unwrap().history.past_len(), history);
}

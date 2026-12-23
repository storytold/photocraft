//! #19012: dragging the Rotate View options bar's "Rotation Angle" label turns the active document's view live, one
//! degree per physical screen pixel (ten with Shift), within -180..=180, and adds no history state. The bar is the
//! framework's; these tests drive it in the whole app, where the app stores the bar's angle in the document's view.

use egui::accesskit::Role;
use egui::{CursorIcon, Event, Key, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;
use std::sync::Arc;

use crate::PhotocraftApp;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The whole app at `ppp` device pixels per point with two documents open, the second active, and Rotate View picked.
/// The inactive document's view is turned so that a write to the wrong view shows.
fn app(ppp: f32) -> H {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_pixels_per_point(ppp).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.use_en_us_number_region();
        app.background_jobs = false;
        app.run("prefs.set", json!({"values": {"general.animatedZoom": false}})).unwrap();
        for _ in 0..2 {
            app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
        }
        app.ui.tool = Tool::RotateView;
        app
    });
    h.run_steps(4);
    assert_eq!(h.state().session.active_index(), Some(1), "the second document is the active one");
    h.state_mut().ui.views[0].rotation = -23.0;
    h.run_steps(4);
    assert_eq!(h.ctx.pixels_per_point(), ppp, "the app runs at the requested display scale");
    h
}

/// The centre of the bar's "Rotation Angle" label, the scrub handle.
fn caption(h: &H) -> Pos2 {
    h.get_by_role_and_label(Role::Label, "Rotation Angle").rect().center()
}

/// Presses the primary button at `from` with `mods` held and drags `dx` points to the right, keeping the button down.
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

/// Releases the primary button at `at`, then lets go of the modifiers.
fn release(h: &mut H, at: Pos2, mods: Modifiers) {
    h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: false, modifiers: mods });
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(4);
}

/// The active document's stored view angle.
fn angle(h: &H) -> f32 {
    h.state().ui.views[1].rotation
}

/// The angle the active document's canvas was last drawn at.
fn drawn_angle(h: &H) -> f64 {
    crate::canvas::document_display::active_view(h.state()).expect("the active canvas was drawn").rotation
}

/// The history length of every open document.
fn history_lengths(h: &H) -> Vec<usize> {
    h.state().session.documents().iter().map(|st| st.history.past_len()).collect()
}

#[test]
fn label_scrub_turns_the_view_by_physical_pixels() {
    for ppp in [1.0, 2.0] {
        let mut h = app(ppp);
        let before = h.state().ui.views[1].clone();
        let other = h.state().ui.views[0].clone();
        let docs: Vec<_> = h.state().session.documents().iter().map(|st| st.doc.clone()).collect();
        let history = history_lengths(&h);

        let from = caption(&h);
        hold_drag(&mut h, from, 20.0 / ppp, Modifiers::NONE);
        assert_eq!(angle(&h), 20.0, "twenty physical pixels turn twenty degrees before release at {ppp}x");
        assert_eq!(drawn_angle(&h), 20.0, "the canvas turns while dragging at {ppp}x");
        release(&mut h, from + vec2(20.0 / ppp, 0.0), Modifiers::NONE);
        assert_eq!(angle(&h), 20.0, "release keeps the live angle at {ppp}x");

        let from = caption(&h);
        hold_drag(&mut h, from, -40.0 / ppp, Modifiers::NONE);
        assert_eq!(angle(&h), -20.0, "dragging left subtracts at the same rate at {ppp}x");
        release(&mut h, from + vec2(-40.0 / ppp, 0.0), Modifiers::NONE);
        assert_eq!(angle(&h), -20.0);

        let after = &h.state().ui.views[1];
        assert_eq!((after.zoom, after.center), (before.zoom, before.center), "the scrub only turns the view");
        assert_eq!(h.state().ui.views[0], other, "the inactive document's view is untouched");
        for (st, doc) in h.state().session.documents().iter().zip(&docs) {
            assert!(Arc::ptr_eq(&st.doc, doc), "scrubbing does not edit the document");
        }
        assert_eq!(history_lengths(&h), history, "scrubbing adds no history state");
    }
}

#[test]
fn shift_label_scrub_is_tenfold_and_stops_at_both_signed_bounds() {
    for (start, dx, mods, expected) in [(0.0, 10.0, Modifiers::SHIFT, 100.0), (170.0, 60.0, Modifiers::NONE, 180.0), (-170.0, -60.0, Modifiers::NONE, -180.0)] {
        let mut h = app(1.0);
        h.state_mut().ui.views[1].rotation = start;
        h.run_steps(4);
        let history = history_lengths(&h);
        let from = caption(&h);
        hold_drag(&mut h, from, dx, mods);
        assert_eq!(angle(&h), expected, "from {start}, {dx} px with {mods:?} before release");
        assert_eq!(drawn_angle(&h), f64::from(expected), "the canvas turns while dragging from {start}");
        release(&mut h, from + vec2(dx, 0.0), mods);
        assert_eq!(angle(&h), expected, "from {start}: release keeps the signed angle");
        assert_eq!(history_lengths(&h), history, "scrubbing adds no history state");
    }
}

#[test]
fn hovering_the_label_shows_the_scrub_cursor() {
    let mut h = app(1.0);
    let from = caption(&h);
    h.event(Event::PointerMoved(from));
    h.run_steps(2);
    assert_eq!(h.output().platform_output.cursor_icon, CursorIcon::ResizeHorizontal, "the shared scrub cursor over the label");
    assert_eq!(angle(&h), 0.0, "hovering does not turn the view");
}

#[test]
fn typing_the_angle_still_commits() {
    let mut h = app(1.0);
    let history = history_lengths(&h);
    for (text, expected) in [("45", 45.0), ("12.5", 13.0), ("-180", -180.0)] {
        h.get_by_role_and_label(Role::SpinButton, "Rotation Angle").click();
        h.run_steps(2);
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.event(Event::Text(text.to_owned()));
        h.run_steps(2);
        h.key_press(Key::Enter);
        h.run_steps(4);
        assert_eq!(angle(&h), expected, "typing {text}");
    }
    assert_eq!(history_lengths(&h), history, "typing the angle adds no history state");
}

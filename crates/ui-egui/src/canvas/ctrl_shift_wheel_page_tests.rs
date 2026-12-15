//! The document canvas opts into the measured Ctrl+Shift wheel page gesture (#16778).

use craft::host::target::Os;
use egui::{Modifiers, MouseWheelSource, MouseWheelUnit, TouchPhase, Vec2, vec2};
use egui_kittest::Harness;
use serde_json::json;

use super::{PhotocraftApp, active_view, navigation};

fn harness(os: Os, zoom: f32, zoom_with_wheel: bool) -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 3000, "height": 2000})).expect("new document");
    app.session.edit_prefs(|prefs| {
        prefs.tools.overscroll = true;
        prefs.general.animated_zoom = false;
        prefs.general.zoom_with_scroll_wheel = zoom_with_wheel;
    });
    app.sync_views();
    let ctx = app.ctx().clone();
    craft::ui::testing::windows::set_os(&ctx, os);
    let mut h = Harness::builder().with_context(ctx).with_pixels_per_point(1.0).with_size(vec2(1200.0, 900.0)).with_max_steps(64).build_eframe(move |_cc| app);
    h.run_steps(6);
    let view = &mut h.state_mut().ui.views[0];
    view.zoom = zoom;
    view.center = [1500.0, 1000.0];
    view.clear_pending();
    h.run_steps(4);
    h
}

fn ctrl(os: Os, shift: bool) -> Modifiers {
    match os {
        Os::Mac => Modifiers { mac_cmd: true, command: true, shift, ..Modifiers::NONE },
        _ => Modifiers { ctrl: true, command: true, shift, ..Modifiers::NONE },
    }
}

fn wheel(h: &mut Harness<'static, Box<PhotocraftApp>>, delta: Vec2, unit: MouseWheelUnit, source: MouseWheelSource, modifiers: Modifiers) {
    h.event_modifiers(egui::Event::MouseWheel { source, unit, delta, phase: TouchPhase::Move, modifiers }, modifiers);
    h.run_steps(8);
}

#[test]
fn ctrl_shift_mouse_wheel_pages_the_document_sideways() {
    for os in [Os::Windows, Os::Linux] {
        for zoom in [0.5, 1.0, 2.0] {
            for lines in [-1.0, 1.0] {
                let mut h = harness(os, zoom, false);
                let options = navigation(h.state());
                assert!(options.ctrl_shift_wheel_pages);
                assert!(!options.ctrl_wheel_sideways, "the app uses the gesture-specific option");
                let before = active_view(h.state()).expect("shown canvas");
                h.hover_at(before.rect.center());
                h.run_steps(1);
                wheel(&mut h, vec2(0.0, lines), MouseWheelUnit::Line, MouseWheelSource::Unknown, ctrl(os, true));
                let after = active_view(h.state()).expect("shown canvas");
                let moved = (after.center.x - before.center.x) * before.zoom;
                let expected = -f64::from(lines * (before.rect.width() - 16.0));
                assert!((moved - expected).abs() < 0.1, "{os:?}, zoom {zoom}, lines {lines}: {moved} != {expected}");
                assert_eq!(after.center.y, before.center.y);
                assert_eq!(after.zoom, before.zoom);
                assert_eq!(h.state().session.active().expect("active document").history.past_len(), 0);
            }
        }
    }
}

#[test]
fn enabling_wheel_zoom_keeps_ctrl_zoom_and_ctrl_shift_ladder_steps() {
    for os in [Os::Windows, Os::Linux] {
        for (shift, expected) in [(false, 1.1), (true, 2.0)] {
            let mut h = harness(os, 1.0, true);
            let before = active_view(h.state()).expect("shown canvas");
            let pointer = before.rect.center() + vec2(70.0, 25.0);
            let anchor = before.to_doc(pointer);
            h.hover_at(pointer);
            h.run_steps(1);
            wheel(&mut h, vec2(0.0, 1.0), MouseWheelUnit::Line, MouseWheelSource::Unknown, ctrl(os, shift));
            let after = active_view(h.state()).expect("shown canvas");
            assert!((after.zoom - expected).abs() < 1e-6, "{os:?}, shift {shift}: {} != {expected}", after.zoom);
            let held = after.to_doc(pointer);
            assert!((held.x - anchor.x).abs() < 0.01 && (held.y - anchor.y).abs() < 0.01, "the pointer keeps its document point");
            assert_eq!(h.state().session.active().expect("active document").history.past_len(), 0);
        }
    }
}

#[test]
fn unmeasured_ctrl_shift_wheels_never_page() {
    // Not measured: the Mac, horizontal wheels, trackpads and motion finer than a notch keep today's Ctrl+Shift wheel,
    // whatever that does, but never take the page step.
    for (os, delta, source) in [
        (Os::Mac, vec2(0.0, 1.0), MouseWheelSource::Unknown),
        (Os::Windows, vec2(1.0, 0.0), MouseWheelSource::Wheel),
        (Os::Linux, vec2(1.0, 0.0), MouseWheelSource::Unknown),
        (Os::Windows, vec2(0.0, 1.0), MouseWheelSource::Trackpad),
        (Os::Linux, vec2(0.0, 0.25), MouseWheelSource::Unknown),
    ] {
        let mut h = harness(os, 1.0, false);
        let before = active_view(h.state()).expect("shown canvas");
        h.hover_at(before.rect.center());
        h.run_steps(1);
        wheel(&mut h, delta, MouseWheelUnit::Line, source, ctrl(os, true));
        let after = active_view(h.state()).expect("shown canvas");
        let moved = ((after.center.x - before.center.x) * before.zoom).abs();
        let page = f64::from(before.rect.width() - 16.0);
        assert!(moved < page / 2.0, "{os:?}, {source:?}, {delta:?}: paged sideways by {moved}");
        assert_eq!(h.state().session.active().expect("active document").history.past_len(), 0);
    }
}

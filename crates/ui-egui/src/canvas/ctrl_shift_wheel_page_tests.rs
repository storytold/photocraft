//! The document canvas opts into the measured Ctrl+Shift wheel page gesture (#16778). Which wheels page, and by how
//! much, is craft-ui-canvas's to decide and tested there (`ctrl_shift_wheel_page`).

use craft::host::target::Os;
use egui::{Modifiers, MouseWheelSource, MouseWheelUnit, TouchPhase, vec2};
use egui_kittest::Harness;
use serde_json::json;

use super::{PhotocraftApp, active_view};

/// The pointer's place, from the canvas's centre.
const OFF_CENTRE: egui::Vec2 = vec2(70.0, 25.0);

/// One notch up of the mouse wheel over the canvas, with Ctrl and Shift held.
fn ctrl_shift_notch(h: &mut Harness<'static, Box<PhotocraftApp>>) {
    let modifiers = Modifiers { ctrl: true, command: true, shift: true, ..Modifiers::NONE };
    let at = active_view(h.state()).expect("shown canvas").rect.center() + OFF_CENTRE;
    h.hover_at(at);
    h.run_steps(1);
    let (source, unit) = (MouseWheelSource::Unknown, MouseWheelUnit::Line);
    h.event_modifiers(egui::Event::MouseWheel { source, unit, delta: vec2(0.0, 1.0), phase: TouchPhase::Move, modifiers }, modifiers);
    h.run_steps(4);
}

#[test]
fn a_ctrl_shift_wheel_pages_the_document_sideways_and_with_wheel_zoom_steps_the_zoom() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 3000, "height": 2000})).expect("new document");
    app.session.edit_prefs(|prefs| {
        prefs.tools.overscroll = true;
        prefs.general.animated_zoom = false;
    });
    app.sync_views();
    let ctx = app.ctx().clone();
    craft::ui::testing::windows::set_os(&ctx, Os::Windows);
    let mut h = Harness::builder().with_context(ctx).with_pixels_per_point(1.0).with_size(vec2(1200.0, 900.0)).with_max_steps(64).build_eframe(move |_cc| app);
    h.run_steps(6);
    let view = &mut h.state_mut().ui.views[0];
    view.zoom = 2.0;
    view.center = [1500.0, 1000.0];
    view.clear_pending();
    h.run_steps(2);

    let before = active_view(h.state()).expect("shown canvas");
    ctrl_shift_notch(&mut h);
    let paged = active_view(h.state()).expect("shown canvas");
    let moved = (paged.center.x - before.center.x) * before.zoom;
    let page = f64::from(before.rect.width() - 16.0);
    assert!((moved + page).abs() < 0.1, "a notch up pages left by the view's width less 16 points: {moved}, {page}");
    assert_eq!((paged.center.y, paged.zoom), (before.center.y, before.zoom));

    // With Zoom with Scroll Wheel on, the same notch goes to the next zoom stop.
    h.state_mut().session.edit_prefs(|prefs| prefs.general.zoom_with_scroll_wheel = true);
    ctrl_shift_notch(&mut h);
    let zoomed = active_view(h.state()).expect("shown canvas");
    assert!((zoomed.zoom - 3.0).abs() < 1e-6, "from 200 % to 300 %: {}", zoomed.zoom);
    let pointer = paged.rect.center() + OFF_CENTRE;
    let held = zoomed.to_screen(paged.to_doc(pointer));
    // At a whole zoom the canvas puts the document's origin on a whole pixel.
    assert!(held.distance(pointer) < 1.0, "the document point under the pointer stays there: {pointer}, {held}");
    assert_eq!(h.state().session.active().expect("active document").history.past_len(), 0);
}

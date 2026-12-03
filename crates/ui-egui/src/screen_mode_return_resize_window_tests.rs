//! Returning from a full-screen document canvas refits only its active floating window.

use craft::behavior::{Monitor, MonitorKey};
use craft::ui::shell::ScreenMode;
use egui::{Context, Rect, pos2, vec2};
use photocraft_doc::DocId;
use serde_json::json;

use crate::{PhotocraftApp, Services};

use super::{
    RETURN_RESIZE_SETTLE, ReturnPlacement, ReturningWindow, fresh_return_placement, record_return_dispatch, remember_return, return_resize_enabled,
    return_to_standard, return_work_area, returned_outer_rect, settle_return_dispatch,
};

#[test]
fn the_captured_window_waits_for_native_geometry_even_when_another_window_gains_focus() {
    let ctx = Context::default();
    let first = (1, DocId(10));
    let second = (2, DocId(20));
    let wanted = ReturningWindow { id: 2, doc: DocId(20), pending: None };
    assert_eq!(return_to_standard(&ctx, false, true, Some(first)), None, "ordinary Standard has no pending resize");
    assert_eq!(return_to_standard(&ctx, true, false, None), None);
    assert_eq!(return_to_standard(&ctx, true, false, None), None, "the two full-screen modes both hide the floating windows");
    assert_eq!(return_to_standard(&ctx, false, true, Some(second)), Some(wanted));
    assert_eq!(return_to_standard(&ctx, false, true, Some(first)), Some(wanted), "reopened focus must not retarget or cancel a resize");
    assert_eq!(return_to_standard(&ctx, false, true, None), Some(wanted), "the captured window can report geometry on a later pass");
}

#[test]
fn preference_off_completion_and_a_new_screen_cycle_clear_the_previous_request() {
    let ctx = Context::default();
    let target = (2, DocId(20));
    assert_eq!(return_to_standard(&ctx, true, false, None), None);
    assert_eq!(return_to_standard(&ctx, false, false, Some(target)), None);
    assert_eq!(return_to_standard(&ctx, false, true, Some(target)), None, "turning the preference on later does not resize");

    assert_eq!(return_to_standard(&ctx, true, false, None), None);
    assert!(return_to_standard(&ctx, false, true, Some(target)).is_some());
    remember_return(&ctx, None);
    assert_eq!(return_to_standard(&ctx, false, true, Some(target)), None, "a completed resize is not sent again");

    assert_eq!(return_to_standard(&ctx, true, false, None), None);
    assert!(return_to_standard(&ctx, false, true, Some(target)).is_some());
    assert_eq!(return_to_standard(&ctx, true, false, None), None);
    let other = (7, DocId(70));
    assert_eq!(return_to_standard(&ctx, false, true, Some(other)), Some(ReturningWindow { id: 7, doc: DocId(70), pending: None }));
}

#[test]
fn stale_reported_geometry_cannot_replace_the_requested_size() {
    let before = Rect::from_min_size(pos2(28.0, 20.0), vec2(532.0, 391.0));
    let requested = Rect::from_min_size(pos2(30.0, 21.0), vec2(704.0, 955.0));
    assert!(!fresh_return_placement(before, requested, before));
    assert!(!fresh_return_placement(before, requested, Rect::from_min_size(requested.min, before.size())));
    assert!(fresh_return_placement(before, requested, requested));
    let capped = Rect::from_min_size(requested.min, vec2(704.0, 950.0));
    assert!(fresh_return_placement(before, requested, capped), "a new reported size can include OS caps");
}

#[test]
fn an_unacknowledged_dispatch_releases_normal_tracking_without_saving_a_speculative_rect() -> Result<(), String> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 800, "height": 1200}))?;
    app.sync_views();
    let doc = app.session.active().ok_or("missing active document")?.doc.id;
    app.run("file.new", json!({"width": 400, "height": 300}))?;
    app.sync_views();
    let other_index = app.session.active_index().ok_or("missing second document")?;
    let other_doc = app.session.documents()[other_index].doc.id;
    let other_zoom = app.ui.views[other_index].zoom;
    let before = Rect::from_min_size(pos2(30.0, 21.0), vec2(532.0, 391.0));
    let wanted = Rect::from_min_size(before.min, vec2(704.0, 955.0));
    let id = app.ui.document_windows.float(&doc, before).ok_or("could not float the document")?;
    let other_rect = Rect::from_min_size(pos2(760.0, 31.0), vec2(450.0, 340.0));
    let other = app.ui.document_windows.float(&other_doc, other_rect).ok_or("could not float the second document")?;
    let placement = |app: &PhotocraftApp, id| app.ui.document_windows.floating.iter().find(|(group, _)| group.id == id).map(|(_, rect)| *rect);
    let ctx = app.ctx().clone();
    assert_eq!(return_to_standard(&ctx, true, false, None), None);
    let mut request = return_to_standard(&ctx, false, true, Some((id, doc))).ok_or("missing return request")?;
    let sent_at = 10.0;
    let deadline = sent_at + RETURN_RESIZE_SETTLE.as_secs_f64();
    let done = record_return_dispatch(&mut app, &mut request, before, wanted, false, sent_at);
    remember_return(&ctx, (!done).then_some(request));
    assert_eq!(request.pending, None);
    assert_eq!(placement(&app, id), Some(before));
    assert_eq!(return_to_standard(&ctx, false, true, Some((id, doc))), None);

    assert!(!record_return_dispatch(&mut app, &mut request, before, wanted, true, sent_at));
    assert_eq!(request.pending, Some(ReturnPlacement { before, deadline, refit: false }));
    assert_eq!(placement(&app, id), Some(wanted));
    assert!(!settle_return_dispatch(&mut app, &mut request, wanted, Some(before), sent_at, false));
    assert_eq!(placement(&app, id), Some(wanted), "an early stale report does not undo a dispatched resize");

    let moved = Rect::from_min_size(before.min + vec2(10.0, 4.0), before.size());
    let done = settle_return_dispatch(&mut app, &mut request, wanted, Some(moved), deadline, false);
    remember_return(&ctx, (!done).then_some(request));
    assert_eq!(placement(&app, id), Some(moved), "the final observed placement wins once the resize did not settle");
    assert_eq!(return_to_standard(&ctx, false, true, Some((other, other_doc))), None);

    assert!(!record_return_dispatch(&mut app, &mut request, before, wanted, true, sent_at));
    assert!(settle_return_dispatch(&mut app, &mut request, wanted, None, deadline, false));
    assert_eq!(placement(&app, id), Some(before), "an absent viewport report restores the last real placement");

    assert!(!record_return_dispatch(&mut app, &mut request, before, wanted, true, sent_at));
    let capped = Rect::from_min_size(wanted.min, wanted.size() - vec2(0.0, 5.0));
    assert!(settle_return_dispatch(&mut app, &mut request, wanted, Some(capped), sent_at, false), "an OS-capped size acknowledges the resize");
    assert_eq!(placement(&app, id), Some(capped));

    assert!(!record_return_dispatch(&mut app, &mut request, before, wanted, true, sent_at));
    assert!(!settle_return_dispatch(&mut app, &mut request, wanted, Some(capped), sent_at, true), "a zoom on the acknowledgement pass still needs a resize");
    assert_eq!(request.pending, None, "the next pass may use the latest zoom");
    assert_eq!(placement(&app, id), Some(capped), "the refit starts from the acknowledged geometry");
    remember_return(&ctx, Some(request));
    assert_eq!(return_to_standard(&ctx, false, true, Some((other, other_doc))), Some(request), "the refit stays with the captured document");

    assert!(!record_return_dispatch(&mut app, &mut request, before, wanted, true, sent_at));
    assert!(!settle_return_dispatch(&mut app, &mut request, wanted, Some(before), sent_at, true));
    assert!(!settle_return_dispatch(&mut app, &mut request, wanted, Some(moved), deadline, false));
    assert_eq!(request.pending, None, "a zoom before an unacknowledged resize expires is retained too");
    assert_eq!(placement(&app, id), Some(moved));
    assert_eq!(placement(&app, other), Some(other_rect), "the other window keeps its place and size");
    assert_eq!(app.ui.views[other_index].zoom, other_zoom, "the other window keeps its zoom");
    Ok(())
}

#[test]
fn wrapping_keeps_the_window_origin_and_caps_the_outer_size_to_its_work_area() -> Result<(), String> {
    let origin = pos2(30.0, 21.0);
    let prior = Rect::from_min_size(origin, vec2(532.0, 391.0));
    let work = Rect::from_min_max(pos2(10.0, 10.0), pos2(1460.0, 976.0));
    let canvas = vec2(506.0, 345.0);
    let frame = vec2(16.0, 32.0);

    // The 800x1200 document at ~84.8%, plus the 26x46 frame and chrome.
    let large = returned_outer_rect(origin, prior, canvas, vec2(678.0, 1018.0), frame, work).ok_or("missing capped rect")?;
    assert_eq!(large, Rect::from_min_size(origin, vec2(704.0, 955.0)));
    let small = returned_outer_rect(origin, prior, canvas, vec2(400.0, 600.0), frame, work).ok_or("missing fitting rect")?;
    assert_eq!(small, Rect::from_min_size(origin, vec2(426.0, 646.0)));
    Ok(())
}

#[test]
fn docking_a_document_before_standard_keeps_the_floating_window_geometry() -> Result<(), String> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 400, "height": 300, "name": "dock"}))?;
    app.run("file.new", json!({"width": 800, "height": 1200, "name": "float"}))?;
    app.sync_views();
    app.session.prefs.edit(|p| p.general.zoom_resizes_windows = true);
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "window.arrange.floatAllInWindows", json!({}))?;
    assert!(return_resize_enabled(&app));
    app.ui.view.screen_mode = ScreenMode::FullScreen;
    assert_eq!(return_to_standard(&ctx, true, false, None), None);
    let dock = app.session.documents().first().ok_or("missing document to dock")?.doc.id;
    let id = app.ui.document_windows.floating.iter().find(|(group, _)| group.documents.contains(&dock)).map(|(group, _)| group.id);
    app.ui.document_windows.close_window(id.ok_or("missing window to dock")?);
    app.ui.view.screen_mode = ScreenMode::Standard;
    assert!(!return_resize_enabled(&app), "the other document is still floating, but a tab is now present");
    assert_eq!(
        return_to_standard(&ctx, false, return_resize_enabled(&app), Some((0, DocId(0)))),
        None,
        "the saved full-screen marker cannot arm a return on a mixed layout"
    );
    Ok(())
}

#[test]
fn work_area_is_selected_in_physical_pixels_and_converted_at_the_window_scale() {
    let primary = Monitor::new(MonitorKey::new("primary", [1920, 1080]), [0, 0], [1920, 1080], 1.0);
    let hidpi = Monitor::new(MonitorKey::new("right", [2560, 1600]), [1920, -400], [2560, 1600], 2.0).with_work_px([1920, -360], [2560, 1500]);
    // The same logical x=1000 appears on the primary at 1x; this window is actually at physical x=2000.
    let outer = Rect::from_min_size(pos2(1000.0, -100.0), vec2(532.0, 391.0));
    assert_eq!(return_work_area(&[primary.clone(), hidpi], outer, 2.0), Some(Rect::from_min_max(pos2(960.0, -180.0), pos2(2240.0, 570.0))));
    let outer = Rect::from_min_size(pos2(30.0, 21.0), vec2(532.0, 391.0));
    assert_eq!(
        return_work_area(&[primary], outer, 1.0),
        Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1920.0, 1032.0))),
        "the SDK reserves space when the monitor doesn't report its work area"
    );
}

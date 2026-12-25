//! #12069: a canvas right-click with the Zoom tool lists Fit on Screen, 100%, 200%, Print Size, a
//! separator, Zoom In and Zoom Out, as measured in the reference application: no Fill Screen, with
//! or without a selection. The other rows keep their results and add no history state.

use serde_json::json;

use super::count_tests::{call, listed, right_click};
use super::*;

/// A 400 × 300 document, everything selected, the Zoom tool's menu open on it.
fn zoom_menu() -> (Box<PhotocraftApp>, egui::Context) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("select.all", json!({})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Zoom;
    let ctx = app.ctx().clone();
    right_click(&mut app, 100.0, 100.0);
    (app, ctx)
}

#[test]
fn the_zoom_menu_lists_the_fixed_zooms_then_the_steps_without_fill_screen() {
    let (mut app, ctx) = zoom_menu();
    assert_eq!(
        listed(&mut app, &ctx),
        ["view.fitOnScreen", "view.actualPixels", "view.twoHundredPercent", "view.printSize", "―", "view.zoomIn", "view.zoomOut"]
    );
}

#[test]
fn a_row_zooms_without_a_history_state() {
    let (mut app, ctx) = zoom_menu();
    let zoom = app.ui.views[0].zoom;
    let before = app.session.active().unwrap().history.past_len();
    assert_eq!(call(&mut app, &ctx, "ui.context.choose", json!({"id": "view.twoHundredPercent"}))["ok"], true);
    // The canvas runs the view command the row asked of it in its next frame.
    crate::canvas::testing::frame(&mut app);
    assert!(app.ui.views[0].zoom > zoom, "200% zooms in");
    assert_eq!(app.session.active().unwrap().history.past_len(), before, "and adds no history state");
}

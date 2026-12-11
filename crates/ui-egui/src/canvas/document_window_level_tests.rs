//! #10893: a floating document window, Float in Window's and New Window for Document's alike, stays in front of the
//! main window while the app is in use, so a click on the toolbar, the options bar or a panel no longer sends it
//! behind; under a dialog in the main window it gives way, so it cannot cover the dialog.

use egui::{Context, Pos2, Rect, ViewportId, ViewportIdMap, ViewportInfo, WindowLevel};
use serde_json::json;

use crate::PhotocraftApp;

/// One pass in the order eframe runs them, with the main window focused (the user just clicked it), and the level
/// each floating document window's OS window was built with in it, by window title.
fn pass(app: &mut PhotocraftApp, ctx: &Context) -> Vec<(String, Option<WindowLevel>)> {
    use eframe::App as _;
    let window = Rect::from_min_size(Pos2::new(200.0, 100.0), egui::vec2(1000.0, 720.0));
    let mut viewports = ViewportIdMap::default();
    viewports.insert(
        ViewportId::ROOT,
        ViewportInfo {
            inner_rect: Some(window),
            outer_rect: Some(window),
            focused: Some(true),
            minimized: Some(false),
            native_pixels_per_point: Some(1.0),
            ..Default::default()
        },
    );
    let local = Rect::from_min_size(Pos2::ZERO, window.size());
    let mut input = egui::RawInput { viewport_id: ViewportId::ROOT, screen_rect: Some(local), viewports, focused: true, ..Default::default() };
    app.raw_input_hook(ctx, &mut input);
    let mut frame = eframe::Frame::_new_kittest();
    let mut output = ctx.run_ui(input, |ui| {
        app.logic(ui.ctx(), &mut frame);
        app.ui(ui, &mut frame);
    });
    output.textures_delta.clear();
    output
        .viewport_output
        .iter()
        .filter(|(id, _)| **id != ViewportId::ROOT)
        .filter_map(|(_, out)| out.builder.title.clone().filter(|title| title.contains("— window")).map(|title| (title, out.builder.window_level)))
        .collect()
}

/// The app with one document floated in its own window and a second view of it from New Window for Document, both
/// OS windows of their own as on the desktop; `dialog` opens a dialog in the main window first. Returns the level
/// each document window last stood at.
fn document_window_levels(dialog: bool) -> Vec<(String, Option<WindowLevel>)> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({ "width": 300, "height": 220, "name": "doc" })).unwrap();
    app.sync_views();
    let ctx = app.ctx().clone();
    PhotocraftApp::setup_context(&ctx, Default::default());
    ctx.set_embed_viewports(false);
    for _ in 0..3 {
        pass(&mut app, &ctx);
    }
    crate::menus::invoke(&mut app, &ctx, "window.arrange.floatInWindow", json!({})).expect("the document floats");
    crate::menus::invoke(&mut app, &ctx, "window.arrange.newWindowForDocument", json!({})).expect("a second view opens");
    if dialog {
        let _dialog = crate::filter_dialog::open(&mut app, "image.rotation.arbitrary");
        assert!(app.dialog_open(), "the dialog is open in the main window");
    }
    let mut last: Vec<(String, Option<WindowLevel>)> = Vec::new();
    for _ in 0..4 {
        for (title, level) in pass(&mut app, &ctx) {
            match last.iter_mut().find(|(seen, _)| *seen == title) {
                Some(entry) => entry.1 = level.or(entry.1),
                None => last.push((title, level)),
            }
        }
    }
    assert_eq!(app.ui.document_windows.floating.len(), 2, "two floating document windows");
    assert_eq!(last.len(), 2, "both are OS windows of their own: {last:?}");
    last
}

#[test]
fn floating_document_windows_stay_in_front_of_the_focused_main_window() {
    for (title, level) in document_window_levels(false) {
        assert_eq!(level, Some(WindowLevel::AlwaysOnTop), "{title} stays above the main window the user clicked");
    }
}

#[test]
fn floating_document_windows_give_way_to_a_dialog_in_the_main_window() {
    for (title, level) in document_window_levels(true) {
        assert_ne!(level, Some(WindowLevel::AlwaysOnTop), "{title} must not cover the main window's dialog");
    }
}

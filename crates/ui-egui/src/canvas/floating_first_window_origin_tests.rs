//! Arrange origins for documents opened directly into floating windows.

use std::cell::RefCell;
use std::rc::Rc;

use egui::{Pos2, Rect, ViewportId, ViewportInfo, vec2};
use serde_json::json;

use super::{app_window, arranged, desktop, pass, placed};
use crate::PhotocraftApp;

fn open_document(app: &mut PhotocraftApp, number: usize) {
    app.run("file.new", json!({ "width": 400, "height": 300, "name": format!("doc {number}") })).expect("open test document");
    app.sync_views();
}

fn assert_top_left(rect: Rect, expected: Pos2) {
    assert!((rect.min - expected).length() < 0.5, "window {rect:?} should start at {expected:?}");
}

/// Run real child viewport passes and record each initial desktop placement sent to the window host.
fn native_windows() -> Rc<RefCell<Vec<(ViewportId, Rect)>>> {
    let opened = Rc::new(RefCell::new(Vec::<(ViewportId, Rect)>::new()));
    let host = Rc::clone(&opened);
    egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
        let id = viewport.ids.this;
        assert_ne!(id, ViewportId::ROOT);
        let root = ctx.input(|input| input.viewport().clone());
        let (size, viewports) = {
            let mut opened = host.borrow_mut();
            let rect = if let Some((_, rect)) = opened.iter().find(|(window, _)| *window == id) {
                *rect
            } else {
                let rect = Rect::from_min_size(
                    viewport.builder.position.expect("the initial viewport has a desktop position"),
                    viewport.builder.inner_size.expect("the initial viewport has a size"),
                );
                opened.push((id, rect));
                rect
            };
            let mut viewports = egui::ViewportIdMap::default();
            for &(window, rect) in opened.iter() {
                viewports.insert(
                    window,
                    ViewportInfo {
                        inner_rect: Some(rect),
                        outer_rect: Some(rect),
                        focused: Some(false),
                        native_pixels_per_point: root.native_pixels_per_point,
                        ..Default::default()
                    },
                );
            }
            viewports.insert(ViewportId::ROOT, root);
            (rect.size(), viewports)
        };
        let input =
            egui::RawInput { viewport_id: id, viewports, screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)), focused: false, ..Default::default() };
        let mut output = ctx.run_ui(input, |ui| {
            assert_eq!(ui.ctx().viewport_id(), id);
            (viewport.viewport_ui_cb)(ui);
        });
        output.textures_delta.clear();
    });
    opened
}

#[test]
fn first_floating_document_and_its_cascade_start_in_the_document_area() {
    let window = app_window();
    let (mut app, ctx) = desktop(0, Some(window), 1.25);
    let opened = native_windows();
    app.session.prefs.edit(|prefs| {
        prefs.general.auto_show_home_screen = true;
        prefs.workspace.open_documents_as_tabs = false;
    });
    pass(&mut app, &ctx, Some(window), 1.25);
    assert!(app.home_screen_up());

    open_document(&mut app, 1);
    pass(&mut app, &ctx, Some(window), 1.25);
    assert!(app.ui.document_windows.docked.is_empty(), "the first document is only in its floating window");
    let local = app.dock_drop_rect.expect("the document-area drop band is laid out").min;
    assert!(local.x > 0.0 && local.y > 0.0, "the area is inside the toolbar and top bars: {local:?}");
    let origin = window.min + local.to_vec2();
    assert_top_left(placed(&app)[0], origin);
    assert_eq!(opened.borrow().len(), 1, "the document opened its own viewport");
    assert_top_left(opened.borrow()[0].1, origin);

    let step = craft::ui::style::StyleCx::with_root(&ctx, |cx| cx.tokens.size.window.cascade);
    for number in 2..=3 {
        open_document(&mut app, number);
        pass(&mut app, &ctx, Some(window), 1.25);
        let windows = placed(&app);
        assert_eq!(windows.len(), number);
        assert_top_left(windows[0], origin);
        let cascade = (number - 1) as f32 * step;
        assert_top_left(windows[number - 1], origin + vec2(cascade, cascade));
        assert_eq!(opened.borrow().len(), number, "each floating document opens a separate viewport");
        assert_top_left(opened.borrow()[0].1, origin);
        assert_top_left(opened.borrow()[number - 1].1, origin + vec2(cascade, cascade));
    }
}

#[test]
fn arrange_requests_each_documents_window_size_on_scaled_displays() {
    use craft::ui::canvas::ToolHost;
    use craft::ui::style::StyleCx;

    // Leave room for the documents at actual size and the docked panels.
    let window = Rect::from_min_size(app_window().min, vec2(1800.0, 1200.0));
    let sources = [(500, 360), (600, 440)];
    for scale in [1.0, 1.25, 2.0] {
        for (command, count, rulers) in [("floatInWindow", 1, false), ("floatInWindow", 1, true), ("floatAllInWindows", 2, false)] {
            let (mut app, ctx) = desktop(0, Some(window), scale);
            app.ui.extras.rulers = rulers;
            for (number, &(width, height)) in sources[..count].iter().enumerate() {
                app.run("file.new", json!({ "width": width, "height": height, "name": format!("doc {number}") })).expect("open test document");
            }
            app.sync_views();
            pass(&mut app, &ctx, Some(window), scale);
            assert_eq!(ctx.pixels_per_point(), scale);
            let area = app.document_arrange_area.expect("the document area is laid out").size();
            let docked = super::super::tabs::main_canvas_document(&app).expect("a test document is docked");
            let (title, status, scrollbars) = StyleCx::with_root(&ctx, |cx| (cx.tokens.size.bar.title, cx.tokens.size.bar.status, cx.tokens.size.icon.md));
            let docked_chrome = if command == "floatInWindow" {
                let canvas = super::super::document_display::CanvasHost::main(docked);
                let drawn = ToolHost::shown_space(&ctx, canvas.canvas_id()).expect("the docked document was drawn");
                // The single docked view includes the strip it shares with the status bar.
                app.last_canvas_rect.size() + vec2(0.0, scrollbars) - drawn.view.rect.size()
            } else {
                // Float All has already moved the tabs when it sizes the new windows. None has drawn yet.
                egui::Vec2::ZERO
            };
            let margin = 2.0 * super::super::document_display::fit_margin_px(&app, docked) / scale;
            let chrome = docked_chrome + vec2(scrollbars + margin, title + status + scrollbars + margin);

            // Keep 100 % and choose sizes that need neither capping to the area nor enlarging to the window minimum.
            for view in &mut app.ui.views {
                view.zoom = 1.0;
                view.clear_pending();
            }
            let opened = native_windows();
            arranged(&mut app, &ctx, command, json!({})).expect("Arrange opens the floating windows");
            pass(&mut app, &ctx, Some(window), scale);

            let opened = opened.borrow();
            assert_eq!(opened.len(), count, "{command} at {scale}: each document opens its own viewport");
            assert_eq!(app.ui.document_windows.floating.len(), count, "{command} at {scale}: each viewport has its own window");
            for (group, placement) in &app.ui.document_windows.floating {
                assert_eq!(group.documents.len(), 1);
                let index = app.session.documents().iter().position(|st| st.doc.id == group.documents[0].doc).expect("the floating document is open");
                let (width, height) = sources[index];
                let picture = vec2(width as f32, height as f32) / scale;
                assert!(picture.x >= 240.0 && picture.y >= 160.0, "fixture stays above the document window minimum");
                let expected = picture + chrome;
                assert!(
                    expected.x < area.x && expected.y < area.y,
                    "{command} at {scale}: document {index} and its chrome need {expected:?} points inside the {area:?} document area"
                );
                assert!((expected - area * 0.5).length() > 1.0, "fixture distinguishes image sizing from half the document area");
                let (_, request) = opened.iter().find(|(_, rect)| (rect.min - placement.min).length() < 0.5).expect("the matching viewport was opened");
                // The builder carries points. Model the host's single conversion to device pixels.
                let requested_pixels = request.size() * scale;
                let expected_pixels = expected * scale;
                assert!(
                    (requested_pixels - expected_pixels).length() < 0.25,
                    "{command} at {scale}: document {index} requested {requested_pixels:?} pixels, expected {expected_pixels:?}"
                );
            }
        }
    }
}

#[test]
fn a_new_floating_document_below_a_docked_tab_uses_the_existing_canvas_origin() {
    let window = app_window();
    let (mut app, _ctx) = desktop(1, Some(window), 1.25);
    let area = app.last_canvas_rect;
    assert!(area.is_positive() && area.min.x > 0.0 && area.min.y > 0.0);
    assert!(area.top() > app.dock_drop_rect.expect("the docked tab strip is laid out").top());
    app.session.prefs.edit(|prefs| prefs.workspace.open_documents_as_tabs = false);
    open_document(&mut app, 2);
    let windows = placed(&app);
    assert_eq!(windows.len(), 1);
    assert_eq!(app.ui.document_windows.docked.len(), 1);
    assert_top_left(windows[0], window.min + area.min.to_vec2());
}

#[test]
fn an_explicit_window_position_is_kept_when_the_document_area_first_lays_out() {
    let window = app_window();
    let (mut app, ctx) = desktop(0, Some(window), 1.0);
    let opened = native_windows();
    app.session.prefs.edit(|prefs| prefs.workspace.open_documents_as_tabs = false);
    open_document(&mut app, 1);
    arranged(&mut app, &ctx, "floatInWindow", json!({ "position": [300.0, 240.0] })).expect("place the floating document explicitly");
    pass(&mut app, &ctx, Some(window), 1.0);
    let expected = window.min + vec2(300.0, 240.0);
    assert_top_left(placed(&app)[0], expected);
    assert_eq!(opened.borrow().len(), 1);
    assert_top_left(opened.borrow()[0].1, expected);
}

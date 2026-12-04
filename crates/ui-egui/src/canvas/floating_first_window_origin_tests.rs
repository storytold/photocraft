//! Arrange origins for documents opened directly into floating windows.

use egui::{Pos2, Rect, vec2};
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

#[test]
fn first_floating_document_and_its_cascade_start_in_the_document_area() {
    let window = app_window();
    let (mut app, ctx) = desktop(0, Some(window), 1.25);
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

    let step = craft::ui::style::StyleCx::with_root(&ctx, |cx| cx.tokens.size.window.cascade);
    for number in 2..=3 {
        open_document(&mut app, number);
        pass(&mut app, &ctx, Some(window), 1.25);
        let windows = placed(&app);
        assert_eq!(windows.len(), number);
        assert_top_left(windows[0], origin);
        let cascade = (number - 1) as f32 * step;
        assert_top_left(windows[number - 1], origin + vec2(cascade, cascade));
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
    app.session.prefs.edit(|prefs| prefs.workspace.open_documents_as_tabs = false);
    open_document(&mut app, 1);
    arranged(&mut app, &ctx, "floatInWindow", json!({ "position": [300.0, 240.0] })).expect("place the floating document explicitly");
    pass(&mut app, &ctx, Some(window), 1.0);
    assert_top_left(placed(&app)[0], window.min + vec2(300.0, 240.0));
}

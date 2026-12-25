//! #16893: Window › Arrange › New Window for <document> opens a second view of the active document as a new tab right
//! after the original, active at 100 %, while the original keeps its zoom; both show one document, closing one keeps
//! the document open, and the new view takes part in the other arrangements like any tab.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::super::document_windows::{front_key, view_of, views_of};
use super::super::tabs::{close_tab, docked_view_keys, main_canvas_key};
use super::{CanvasHost, pane_views};
use crate::PhotocraftApp;
use crate::state::ViewKey;
use crate::theme::AppTheme;

type App = Harness<'static, Box<PhotocraftApp>>;

/// The zoom W1 shows before New Window, as in the issue's measurement.
const W1_ZOOM: f32 = 0.667;

/// A real app window, wide enough for seven tabs, with six documents W1..W6 in tabs, W1 active at 66.7 %.
fn six_documents() -> App {
    let mut h = Harness::builder().with_size(vec2(2400.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        for n in 1..=6 {
            app.run("file.new", json!({"width": 600, "height": 400, "name": format!("W{n}")})).unwrap();
        }
        app
    });
    h.run_steps(4);
    h.state_mut().session.set_active(0);
    let view = &mut h.state_mut().ui.views[0];
    view.zoom = W1_ZOOM;
    view.clear_pending();
    h.run_steps(3);
    h
}

fn invoke(h: &mut App, id: &str, params: serde_json::Value) -> Result<serde_json::Value, String> {
    let ctx = h.ctx.clone();
    let out = crate::menus::invoke(h.state_mut(), &ctx, id, params);
    h.run_steps(4);
    out
}

/// The tab strip's tab texts, left to right (the tiled titles inside the panes are not on the strip).
fn strip_tabs(h: &App) -> Vec<String> {
    let area = h.state().last_canvas_rect;
    let mut tabs: Vec<(f32, String)> = h
        .query_all_by_role(Role::Tab)
        .filter(|n| !area.contains(n.rect().center()))
        .filter_map(|n| Some((n.rect().left(), n.accesskit_node().label()?.to_string())))
        .filter(|(_, label)| label.starts_with('W'))
        .collect();
    tabs.sort_by(|a, b| a.0.total_cmp(&b.0));
    tabs.into_iter().map(|(_, label)| label).collect()
}

/// The documents' names in the strip's tab order.
fn tab_names(h: &App) -> Vec<String> {
    strip_tabs(h).iter().map(|label| label.split(" @ ").next().unwrap_or_default().to_string()).collect()
}

/// W1's two views: the first one and the one New Window opened.
fn w1_views(h: &App) -> (ViewKey, ViewKey) {
    let w1 = h.state().session.documents()[0].doc.id;
    let views = views_of(h.state(), w1);
    assert_eq!(views.len(), 2, "W1 has two views: {views:?}");
    (ViewKey::first(w1), views.into_iter().find(|k| k.view != 0).unwrap())
}

fn zoom_of(h: &App, key: ViewKey) -> f32 {
    view_of(h.state(), key).expect("the view is kept").zoom
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-4
}

#[test]
fn new_window_opens_a_second_tab_after_the_original_at_100_percent() {
    // The tab titles are written with the shared number format, which another test sets for its own run.
    let _format = crate::i18n::lock_shared_number_format();
    let mut h = six_documents();
    assert_eq!(tab_names(&h), ["W1", "W2", "W3", "W4", "W5", "W6"]);
    invoke(&mut h, "window.arrange.newWindowForDocument", json!({})).unwrap();
    let (first, second) = w1_views(&h);
    let tabs = strip_tabs(&h);
    eprintln!("tabs after New Window: {tabs:?}");
    assert_eq!(tab_names(&h), ["W1", "W1", "W2", "W3", "W4", "W5", "W6"], "both W1 tabs show, side by side: {tabs:?}");
    let original = format!("W1 @ {}% (RGB/8)", crate::i18n::framework_i18n().format().number_ungrouped(66.7, 1));
    assert!(tabs[0].starts_with(&original) && tabs[1].starts_with("W1 @ 100% (RGB/8)"), "the same title, each with its zoom: {tabs:?}");
    let app = h.state();
    assert_eq!(docked_view_keys(app).iter().map(|(_, key)| *key).take(2).collect::<Vec<_>>(), [first, second], "the new tab right after the original");
    assert_eq!(main_canvas_key(app), Some(second), "the new tab is the selected one");
    assert_eq!(app.session.active_index(), Some(0));
    assert_eq!(front_key(app, 0), Some(second), "the View menu, Navigator and status bar follow the new view");
    assert!(near(app.ui.views[0].zoom, 1.0), "the new view opens at 100 %: {}", app.ui.views[0].zoom);
    assert!(near(zoom_of(&h, first), W1_ZOOM), "the original keeps 66.7 %: {}", zoom_of(&h, first));
    assert!(h.state().ui.document_windows.floating.is_empty(), "no floating window opens");
    assert_eq!(h.state().session.documents().len(), 6, "the view is not a new document");
    eprintln!("measured: tabs={} active zoom={} original zoom={} documents={}", tabs.len(), zoom_of(&h, second), zoom_of(&h, first), 6);
}

#[test]
fn selecting_the_other_tab_shows_its_own_zoom() {
    let mut h = six_documents();
    invoke(&mut h, "window.arrange.newWindowForDocument", json!({})).unwrap();
    let (first, second) = w1_views(&h);
    super::super::document_windows::activate_view(h.state_mut(), first);
    h.run_steps(3);
    let app = h.state();
    assert_eq!(main_canvas_key(app), Some(first));
    assert!(near(app.ui.views[0].zoom, W1_ZOOM), "the front view is the original again: {}", app.ui.views[0].zoom);
    assert!(near(zoom_of(&h, second), 1.0));
    // A zoom of the front view leaves the other view as it was.
    h.state_mut().ui.views[0].zoom = 2.0;
    h.state_mut().ui.views[0].clear_pending();
    h.run_steps(3);
    assert!(near(zoom_of(&h, second), 1.0), "the second view keeps its zoom");
    assert!(strip_tabs(&h)[0].starts_with("W1 @ 200%"), "{:?}", strip_tabs(&h));
}

#[test]
fn both_views_show_one_document_and_closing_one_keeps_it_open() {
    for close_original in [false, true] {
        let mut h = six_documents();
        invoke(&mut h, "window.arrange.newWindowForDocument", json!({})).unwrap();
        let (first, second) = w1_views(&h);
        // An edit while the second view is active lands in the one document both views show.
        let layers = h.state().session.documents()[0].doc.layers.len();
        h.state_mut().run("layer.new.layer", json!({})).unwrap();
        h.run_steps(2);
        assert_eq!(h.state().session.documents()[0].doc.layers.len(), layers + 1);
        assert_eq!(first.doc, second.doc, "both tabs show the same document");
        let (closing, staying) = if close_original { (first, second) } else { (second, first) };
        let ctx = h.ctx.clone();
        close_tab(h.state_mut(), &ctx, closing);
        h.run_steps(3);
        let app = h.state();
        assert!(app.discard.is_none(), "closing one of two views asks nothing, even with unsaved changes");
        assert_eq!(app.session.documents().len(), 6, "the document stays open");
        assert_eq!(tab_names(&h), ["W1", "W2", "W3", "W4", "W5", "W6"]);
        let app = h.state();
        assert_eq!(views_of(app, first.doc), [staying]);
        assert_eq!(front_key(app, 0), Some(staying), "the remaining view is in front");
        let want = if close_original { 1.0 } else { W1_ZOOM };
        assert!(near(app.ui.views[0].zoom, want), "the remaining view keeps its zoom: {}", app.ui.views[0].zoom);
        // Its last view's close closes the document, through the guarded close.
        let ctx = h.ctx.clone();
        close_tab(h.state_mut(), &ctx, staying);
        h.run_steps(3);
        assert!(h.state().discard.is_some(), "the last view's close asks about the unsaved changes");
    }
}

#[test]
fn the_second_view_takes_part_in_tile_n_up_float_and_consolidate() {
    let mut h = six_documents();
    invoke(&mut h, "window.arrange.newWindowForDocument", json!({})).unwrap();
    let (first, second) = w1_views(&h);

    invoke(&mut h, "window.arrange.tile", json!({})).unwrap();
    let app = h.state();
    let panes = pane_views(app, app.last_canvas_rect).expect("the views are tiled");
    assert_eq!(panes.len(), 7, "a pane per view");
    let keys: Vec<ViewKey> = panes.iter().map(|(key, _, _)| *key).collect();
    assert!(keys.contains(&first) && keys.contains(&second), "both W1 views have a pane: {keys:?}");
    let host = |key: ViewKey| CanvasHost { view: key.view, ..CanvasHost::main(0) };
    assert_ne!(host(first).canvas_id(), host(second).canvas_id(), "the two W1 panes are two canvases");
    assert!(near(zoom_of(&h, first), W1_ZOOM) && near(zoom_of(&h, second), 1.0), "each pane keeps its view's zoom");

    invoke(&mut h, "window.arrange.twoUpVertical", json!({})).unwrap();
    let app = h.state();
    let docked: Vec<ViewKey> = app.ui.document_windows.docked.iter().flat_map(|g| g.documents.iter().copied()).collect();
    assert_eq!(app.ui.document_windows.docked.len(), 2);
    assert!(docked.contains(&first) && docked.contains(&second), "2-up keeps both views: {docked:?}");

    invoke(&mut h, "window.arrange.consolidateAllToTabs", json!({})).unwrap();
    assert_eq!(tab_names(&h), ["W1", "W1", "W2", "W3", "W4", "W5", "W6"], "Consolidate keeps both tabs");

    invoke(&mut h, "window.arrange.floatAllInWindows", json!({})).unwrap();
    assert_eq!(h.state().ui.document_windows.floating.len(), 7, "Float All floats both views");
    invoke(&mut h, "window.arrange.consolidateAllToTabs", json!({})).unwrap();

    // The second tab torn off floats alone; the original stays a tab.
    invoke(&mut h, "window.arrange.floatInWindow", json!({"document": second.doc.0, "view": second.view})).unwrap();
    let app = h.state();
    assert_eq!(app.ui.document_windows.floating.len(), 1);
    assert_eq!(app.ui.document_windows.floating[0].0.documents, [second]);
    assert_eq!(tab_names(&h), ["W1", "W2", "W3", "W4", "W5", "W6"]);
    assert_eq!(h.state().session.documents().len(), 6);
}

#[test]
fn new_window_and_float_refuse_bad_input_without_a_panic() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    assert!(crate::menus::invoke(&mut app, &ctx, "window.arrange.newWindowForDocument", json!({})).is_err(), "no document");
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.sync_views();
    let doc = app.session.documents()[0].doc.id.0;
    for view in [json!(7), json!(-1), json!("one"), json!(u64::MAX), json!(1.5)] {
        let out = crate::menus::invoke(&mut app, &ctx, "window.arrange.floatInWindow", json!({"document": doc, "view": view}));
        assert!(out.is_err(), "view {view} is refused: {out:?}");
    }
    assert!(app.ui.document_windows.floating.is_empty());
}

#[test]
fn a_first_view_key_serialises_as_its_document_id() {
    let first = ViewKey::first(photocraft_doc::DocId(4));
    let second = ViewKey { doc: photocraft_doc::DocId(4), view: 2 };
    assert_eq!(serde_json::to_value(first).unwrap(), json!(4));
    assert_eq!(serde_json::to_value(second).unwrap(), json!({"doc": 4, "view": 2}));
    for key in [first, second] {
        assert_eq!(serde_json::from_value::<ViewKey>(serde_json::to_value(key).unwrap()).unwrap(), key);
    }
}

/// The tab menu's Close on one of two views goes through the tab's guarded close: a complete Perspective Crop quad on
/// the document keeps both views open, as it keeps the document's last tab (review of #17781). Without the quad the
/// view closes alone.
#[test]
fn the_tab_menus_close_of_one_view_keeps_the_perspective_crop_guard() {
    let mut h = six_documents();
    invoke(&mut h, "window.arrange.newWindowForDocument", json!({})).unwrap();
    let (first, second) = w1_views(&h);
    h.state_mut().ui.tool = crate::Tool::PerspectiveCrop;
    h.state_mut().ui.extras.snap = false;
    h.run_steps(4);
    let (from, to) = (crate::canvas::testing::to_screen(h.state(), [40.0, 30.0]), crate::canvas::testing::to_screen(h.state(), [560.0, 370.0]));
    for (at, pressed) in [(from, true), (to, true), (to, false)] {
        h.event(egui::Event::PointerMoved(at));
        if pressed || at == to {
            h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        }
        h.run_steps(1);
    }
    h.run_steps(2);
    assert!(crate::perspective_crop_ui::quad(h.state()).is_some(), "the quad is complete");
    let ctx = h.ctx.clone();
    super::super::tabs::tab_item(h.state_mut(), &ctx, first, "file.close", json!({"document": 0}));
    h.run_steps(2);
    assert_eq!(views_of(h.state(), first.doc), [first, second], "the quad keeps both views open");
    assert!(h.state().discard.is_none());

    crate::perspective_crop_ui::cancel(h.state_mut());
    h.run_steps(2);
    super::super::tabs::tab_item(h.state_mut(), &ctx, first, "file.close", json!({"document": 0}));
    h.run_steps(2);
    assert_eq!(views_of(h.state(), first.doc), [second], "without a quad the view closes alone");
    assert_eq!(h.state().session.documents().len(), 6);
}

/// Consolidate All to Here is enabled for one document shown in two places (review of #17781): a tab and the floating
/// window of its other view. Two tabs of one bar have nothing to gather (#27789).
#[test]
fn consolidate_all_is_enabled_for_two_views_of_one_document() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.sync_views();
    let id = app.session.documents()[0].doc.id;
    let consolidate = |app: &PhotocraftApp| super::super::tabs::tab_context_items(id, 0, 1, super::super::tabs::can_consolidate(app), false)[0].3;
    assert!(!consolidate(&app), "one view: nothing to consolidate");
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "window.arrange.newWindowForDocument", json!({})).unwrap();
    assert!(!consolidate(&app), "two tabs of one document share one bar");
    let second = views_of(&app, id).into_iter().find(|key| key.view != 0).unwrap();
    crate::menus::invoke(&mut app, &ctx, "window.arrange.floatInWindow", json!({"document": id.0, "view": second.view})).unwrap();
    assert_eq!(app.ui.document_windows.floating.len(), 1);
    assert!(consolidate(&app), "a tab and the floating window of the other view");
}

/// Scroll All Windows and Zoom All Windows (`each_other_view`) leave the view the gesture ran in, also when that is
/// not its document's front view, and move the document's front view as one more shown view (review of #17781).
#[test]
fn scroll_all_skips_the_dragged_view_and_moves_the_documents_other_view() {
    let mut h = six_documents();
    invoke(&mut h, "window.arrange.newWindowForDocument", json!({})).unwrap();
    let (first, second) = w1_views(&h);
    invoke(&mut h, "window.arrange.tile", json!({})).unwrap();
    // The original is in front; the drag runs in the second view's pane.
    super::super::document_windows::activate_view(h.state_mut(), first);
    h.run_steps(3);
    let center = |h: &App, key: ViewKey| view_of(h.state(), key).unwrap().center;
    let (first_before, second_before) = (center(&h, first), center(&h, second));
    let w2 = ViewKey::first(h.state().session.documents()[1].doc.id);
    let w2_before = center(&h, w2);
    let pan = craft::ui::canvas::ViewPan::new(craft::behavior::kurbo::Vec2::new(10.0, 5.0), true);
    super::super::scroll_all_windows::follow(h.state_mut(), super::super::scroll_all_windows::Source::Main { idx: 0, view: second.view }, pan);
    assert_eq!(center(&h, second), second_before, "the dragged view is not moved again");
    assert_eq!(center(&h, first), [first_before[0] + 10.0, first_before[1] + 5.0], "the document's front view follows");
    assert_eq!(center(&h, w2), [w2_before[0] + 10.0, w2_before[1] + 5.0], "another document's pane follows");

    // Zoom All Windows walks the same views: each one once, the source's not at all.
    let mut visited = Vec::new();
    let source = super::super::scroll_all_windows::Source::Main { idx: 0, view: first.view };
    super::super::scroll_all_windows::each_other_view(h.state_mut(), source, |doc, v| visited.push((doc, v.zoom)));
    assert_eq!(visited.len(), 6, "the six other panes: {visited:?}");
    assert_eq!(visited.iter().filter(|(doc, _)| *doc == Some(0)).count(), 1, "W1's second view, once: {visited:?}");
    assert!(visited.iter().any(|(doc, zoom)| *doc == Some(0) && near(*zoom, 1.0)), "at its own zoom: {visited:?}");
}

/// #28420: New Window for a floating document adds the second view as a tab of the same window, active at 100 %. The
/// first view keeps its zoom, and the window grows by its tab row, so the picture keeps its room.
#[test]
fn new_window_for_a_floating_document_adds_a_tab_to_its_window() {
    let mut h = six_documents();
    invoke(&mut h, "window.arrange.floatInWindow", json!({})).unwrap();
    h.state_mut().ui.views[0].zoom = W1_ZOOM;
    h.state_mut().ui.views[0].clear_pending();
    h.run_steps(4);
    let (window, before) = h.state().ui.document_windows.floating.first().map(|(group, rect)| (group.id, *rect)).expect("W1 floats");
    let docked = docked_view_keys(h.state());

    invoke(&mut h, "window.arrange.newWindowForDocument", json!({})).unwrap();
    let (first, second) = w1_views(&h);
    let app = h.state();
    let [(group, after)] = app.ui.document_windows.floating.as_slice() else {
        panic!("one floating window: {:?}", app.ui.document_windows.floating);
    };
    assert_eq!((group.id, group.documents.as_slice(), group.shown), (window, [first, second].as_slice(), Some(second)));
    assert_eq!(front_key(app, 0), Some(second), "the new view is in front");
    assert_eq!(docked_view_keys(app), docked, "the docked tabs stay as they are");
    assert!(near(zoom_of(&h, first), W1_ZOOM), "the first view keeps its zoom: {}", zoom_of(&h, first));
    assert!(near(zoom_of(&h, second), 1.0), "the second opens at 100 %: {}", zoom_of(&h, second));
    assert_eq!((after.min, after.width()), (before.min, before.width()), "the window stays where it is");
    assert!(after.height() > before.height() + 1.0, "and grows by its tab row: {before:?} -> {after:?}");
}

/// In a floating window of several documents (#19797) the new view goes right after its original, and a document
/// opened while that view is in front joins the same window.
#[test]
fn new_window_in_a_floating_window_of_tabs_goes_after_the_original() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for name in ["A", "B"] {
        app.run("file.new", json!({"width": 40, "height": 30, "name": name})).unwrap();
    }
    app.sync_views();
    let ids: Vec<photocraft_doc::DocId> = app.session.documents().iter().map(|st| st.doc.id).collect();
    let rect = egui::Rect::from_min_size(egui::pos2(40.0, 40.0), vec2(300.0, 200.0));
    app.ui.document_windows.float(&ViewKey::first(ids[0]), rect).unwrap();
    super::super::document_windows::join_active_window(&mut app, ids[0], &[ids[1]]);
    app.session.set_active(0);

    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "window.arrange.newWindowForDocument", json!({})).unwrap();
    let second = views_of(&app, ids[0]).into_iter().find(|key| key.view != 0).expect("a second view of A");
    let (a, b) = (ViewKey::first(ids[0]), ViewKey::first(ids[1]));
    assert_eq!(app.ui.document_windows.floating.len(), 1, "no other window opens");
    assert_eq!(app.ui.document_windows.floating[0].0.documents, [a, second, b]);

    app.sync_views();
    app.run("file.new", json!({"width": 40, "height": 30, "name": "C"})).unwrap();
    app.sync_views();
    let c = app.session.documents().iter().find(|st| st.doc.name == "C").unwrap().doc.id;
    assert_eq!(app.ui.document_windows.floating[0].0.documents, [a, second, b, ViewKey::first(c)], "C joins the second view's window");
    assert!(app.ui.document_windows.docked.iter().all(|group| group.documents.is_empty()));
}

/// Tiled, the two views of the active document are two panes; only the front view's pane carries the contextual task
/// bar, as only the active tile does.
#[test]
fn only_the_front_views_pane_shows_the_contextual_task_bar() {
    let mut h = six_documents();
    invoke(&mut h, "window.arrange.newWindowForDocument", json!({})).unwrap();
    invoke(&mut h, "window.arrange.tile", json!({})).unwrap();
    h.run_steps(3);
    let bars = h.query_all_by_label("Remove background").count();
    assert_eq!(bars, 1, "one task bar for the two W1 panes");
}

/// One open document shown in two views has two windows to arrange: 2-up and Match Zoom are enabled and work, and
/// with one view floating, Float in Window is still enabled for the docked one (the entries count views, not
/// documents).
#[test]
fn arrange_entries_count_views_with_one_document() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300, "name": "W1"})).unwrap();
    app.sync_views();
    let id = app.session.documents()[0].doc.id;
    let enabled = |app: &PhotocraftApp, id: &str| crate::menus::is_enabled(app, id);
    assert!(!enabled(&app, "window.arrange.twoUpVertical"), "one view: nothing to lay out side by side");
    // Match Zoom, Location, All and Rotation work from one document (craft-libs `Arrangement::enabled`; Match
    // Rotation since craft-libs #19791, `match_rotation_is_enabled_from_one_document`, where it changes nothing).
    assert!(enabled(&app, "window.arrange.matchRotation"));
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "window.arrange.newWindowForDocument", json!({})).unwrap();
    let second = views_of(&app, id).into_iter().find(|key| key.view != 0).unwrap();
    let first = ViewKey::first(id);
    for entry in
        ["window.arrange.twoUpVertical", "window.arrange.matchRotation", "window.arrange.matchZoom", "window.arrange.matchAll", "window.arrange.floatInWindow"]
    {
        assert!(enabled(&app, entry), "{entry} is enabled for two views of one document");
    }

    crate::menus::invoke(&mut app, &ctx, "window.arrange.twoUpVertical", json!({})).unwrap();
    assert_eq!(app.ui.document_windows.docked.len(), 2, "2-up gives each view a pane");
    // The front view is the new one at 100 %; Match Zoom gives the original its zoom.
    app.ui.views[0].zoom = 2.0;
    app.ui.views[0].clear_pending();
    crate::menus::invoke(&mut app, &ctx, "window.arrange.matchZoom", json!({})).unwrap();
    assert_eq!(front_key(&app, 0), Some(second));
    assert!(near(view_of(&app, first).unwrap().zoom, 2.0), "the other view matches: {}", view_of(&app, first).unwrap().zoom);

    crate::menus::invoke(&mut app, &ctx, "window.arrange.consolidateAllToTabs", json!({})).unwrap();
    crate::menus::invoke(&mut app, &ctx, "window.arrange.floatInWindow", json!({"document": id.0, "view": second.view})).unwrap();
    assert_eq!(app.ui.document_windows.floating.len(), 1);
    assert!(enabled(&app, "window.arrange.floatInWindow"), "the docked view can still float");
    crate::menus::invoke(&mut app, &ctx, "window.arrange.floatInWindow", json!({"document": id.0, "view": first.view})).unwrap();
    assert_eq!(app.ui.document_windows.floating.len(), 2);
    assert!(!enabled(&app, "window.arrange.floatInWindow"), "every view floats: nothing docked is left to float");
}

/// A close of a view that is gone (its tab closed a moment before, or a stale tab menu) does nothing: it neither
/// closes the document nor asks about it.
#[test]
fn closing_a_view_that_is_gone_keeps_the_document_open() {
    let mut h = six_documents();
    invoke(&mut h, "window.arrange.newWindowForDocument", json!({})).unwrap();
    let (first, second) = w1_views(&h);
    let ctx = h.ctx.clone();
    close_tab(h.state_mut(), &ctx, second);
    h.run_steps(3);
    assert_eq!(views_of(h.state(), first.doc), [first]);
    // The same close again, and the tab menu's Close for the gone view.
    close_tab(h.state_mut(), &ctx, second);
    h.run_steps(3);
    super::super::tabs::tab_item(h.state_mut(), &ctx, second, "file.close", json!({"document": 0}));
    h.run_steps(3);
    let app = h.state();
    assert_eq!(app.session.documents().len(), 6, "W1 stays open");
    assert!(app.discard.is_none(), "nothing asks about W1");
    assert_eq!(views_of(app, first.doc), [first], "its remaining view stays");
}

/// Tiled, the active document's other view is a pane of its own: a context request on that pane's canvas belongs to
/// an inactive tile, as one on another document's pane does; the front view's own pane is the active tile.
#[test]
fn the_active_documents_other_pane_is_an_inactive_tile() {
    let mut h = six_documents();
    invoke(&mut h, "window.arrange.newWindowForDocument", json!({})).unwrap();
    let (first, second) = w1_views(&h);
    invoke(&mut h, "window.arrange.tile", json!({})).unwrap();
    let app = h.state();
    assert_eq!(front_key(app, 0), Some(second));
    let canvas = |key: ViewKey| CanvasHost { view: key.view, ..CanvasHost::main(0) }.canvas_id();
    assert_eq!(super::inactive_tiled_document(app, canvas(first)), Some(0), "the original's pane is an inactive tile");
    assert_eq!(super::inactive_tiled_document(app, canvas(second)), None, "the front view's pane is the active tile");
    let w2 = CanvasHost::main(1).canvas_id();
    assert_eq!(super::inactive_tiled_document(app, w2), Some(1));
}

/// A saved state whose views were numbered before `ExtraViews::next` was kept (or with a stale `next`) gives a new
/// view a number no view holds yet.
#[test]
fn a_restored_state_numbers_the_next_view_after_every_kept_view() {
    let doc = photocraft_doc::DocId(4);
    let saved = json!({"others": [[{"doc": 4, "view": 3}, crate::state::View::default()]], "fronts": [[4, 5]], "next": 1});
    let mut extra: crate::state::ExtraViews = serde_json::from_value(saved).unwrap();
    assert_eq!(extra.mint(doc).view, 6, "after views 3 and 5");

    // A view only the document groups hold is not numbered again either.
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.sync_views();
    let id = app.session.documents()[0].doc.id;
    let held = ViewKey { doc: id, view: 9 };
    app.ui.document_windows.docked[0].documents.push(held);
    let ctx = app.ctx().clone();
    let out = crate::menus::invoke(&mut app, &ctx, "window.arrange.newWindowForDocument", json!({})).unwrap();
    assert_eq!(out["view"], json!(10), "{out}");
}

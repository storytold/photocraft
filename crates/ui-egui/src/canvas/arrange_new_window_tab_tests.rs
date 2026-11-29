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
    let mut h = six_documents();
    assert_eq!(tab_names(&h), ["W1", "W2", "W3", "W4", "W5", "W6"]);
    invoke(&mut h, "window.arrange.newWindowForDocument", json!({})).unwrap();
    let (first, second) = w1_views(&h);
    let tabs = strip_tabs(&h);
    eprintln!("tabs after New Window: {tabs:?}");
    assert_eq!(tab_names(&h), ["W1", "W1", "W2", "W3", "W4", "W5", "W6"], "both W1 tabs show, side by side: {tabs:?}");
    assert!(tabs[0].starts_with("W1 @ 66.7% (RGB/8)") && tabs[1].starts_with("W1 @ 100% (RGB/8)"), "the same title, each with its zoom: {tabs:?}");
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

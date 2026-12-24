//! #19909: Window › Arrange › 4-up and 6-up count document windows (every docked tab and every floating window, a
//! second window of a document included): 4-up comes on with the fourth and 6-up with the sixth. 2-up and 3-up keep
//! counting documents. The rows are read as `ui.menu.list` reports them.

use serde_json::json;

use super::*;

const FOUR_UP: &str = "window.arrange.fourUp";
const SIX_UP: &str = "window.arrange.sixUp";

/// `n` documents, every one tabbed in the single tab group.
fn documents(n: usize) -> (Box<PhotocraftApp>, egui::Context) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for i in 0..n {
        app.run("file.new", json!({ "width": 300, "height": 200, "name": format!("W{}", i + 1) })).unwrap();
    }
    app.sync_views();
    let ctx = app.ctx().clone();
    (app, ctx)
}

/// Whether menu row `id` is enabled, as `ui.menu.list` reports it.
fn enabled(app: &mut PhotocraftApp, ctx: &egui::Context, id: &str) -> bool {
    let (req, _rx) = crate::control::ControlRequest::new("ui.menu.list", json!({}));
    let reply = match crate::control::handle(app, ctx, &req) {
        crate::control::Reply::Done(listed) => listed,
        _ => panic!("ui.menu.list: expected an immediate reply"),
    };
    let rows = reply["result"].as_array().expect("ui.menu.list returns an array");
    let row = rows.iter().find(|row| row["id"] == json!(id)).unwrap_or_else(|| panic!("the menu has no {id} row"));
    row["enabled"].as_bool().unwrap_or(false)
}

/// Four and five document windows enable 4-up and keep 6-up greyed; the sixth enables 6-up.
#[test]
fn six_up_waits_for_the_sixth_document_window() {
    for n in [4, 5] {
        let (mut app, ctx) = documents(n);
        assert!(enabled(&mut app, &ctx, FOUR_UP), "{n} document windows: 4-up is enabled");
        assert!(!enabled(&mut app, &ctx, SIX_UP), "{n} document windows: 6-up is greyed");
    }
    let (mut app, ctx) = documents(6);
    assert!(enabled(&mut app, &ctx, FOUR_UP), "6 document windows: 4-up is enabled");
    assert!(enabled(&mut app, &ctx, SIX_UP), "6 document windows: 6-up is enabled");
}

/// Three documents grey 4-up; a second window of one of them is a fourth document window, which enables 4-up while
/// 6-up stays greyed.
#[test]
fn a_second_window_of_a_document_counts_toward_four_up() {
    let (mut app, ctx) = documents(3);
    assert!(!enabled(&mut app, &ctx, FOUR_UP), "three document windows: 4-up is greyed");
    let doc = app.session.active().unwrap().doc.id;
    let before = crate::canvas::document_windows::views_of(&app, doc).len();
    crate::menus::invoke(&mut app, &ctx, "window.arrange.newWindowForDocument", json!({})).unwrap();
    // Main's #21700 (later) opens the second window as a docked tab, not a floating window.
    assert!(crate::canvas::document_windows::views_of(&app, doc).len() > before, "New Window for Document opened a second window");
    assert_eq!(app.session.documents().len(), 3, "the second window is not a new document");
    assert!(enabled(&mut app, &ctx, FOUR_UP), "three documents plus a second window: 4-up is enabled");
    assert!(!enabled(&mut app, &ctx, SIX_UP), "three documents plus a second window: 6-up is greyed");
}

/// 2-up counts the views: one document in two windows has two to lay out side by side (main's #16893, later than
/// #19909; arrange_new_window_tab_tests::arrange_entries_count_views_with_one_document).
#[test]
fn two_up_keeps_counting_documents() {
    let (mut app, ctx) = documents(1);
    assert!(!enabled(&mut app, &ctx, "window.arrange.twoUpVertical"), "one window: nothing to lay out side by side");
    crate::menus::invoke(&mut app, &ctx, "window.arrange.newWindowForDocument", json!({})).unwrap();
    assert!(enabled(&mut app, &ctx, "window.arrange.twoUpVertical"), "a second window of the one document enables 2-up");
}

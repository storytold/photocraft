//! #27789: the tab menu's Consolidate All to Here is greyed when every document is a tab of one bar.

use serde_json::json;

use super::super::tabs::{can_consolidate, tab_context_items};
use crate::{PhotocraftApp, Services};

fn enabled(app: &PhotocraftApp) -> bool {
    let id = app.session.documents()[0].doc.id;
    tab_context_items(id, 0, app.session.documents().len(), can_consolidate(app), false, false, false)[0].3
}

#[test]
fn consolidate_all_to_here_needs_a_second_pane_or_a_floating_window() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    for name in ["A", "B", "C", "D"] {
        app.run("file.new", json!({"width": 40, "height": 30, "name": name})).unwrap();
    }
    app.sync_views();
    let ctx = app.ctx().clone();
    let run = |app: &mut PhotocraftApp, command: &str, params: serde_json::Value| {
        crate::menus::invoke(app, &ctx, command, params).unwrap();
    };
    assert!(!enabled(&app), "four tabs in one bar");

    let id = app.session.documents()[1].doc.id;
    run(&mut app, "window.arrange.floatInWindow", json!({"document": id.0}));
    assert_eq!(app.ui.document_windows.floating.len(), 1);
    assert!(enabled(&app), "a floating window to bring back");
    run(&mut app, "window.arrange.consolidateAllToTabs", json!({}));
    assert!(!enabled(&app), "gathered again");

    run(&mut app, "window.arrange.twoUpVertical", json!({}));
    assert_eq!(app.ui.document_windows.docked.len(), 2);
    assert!(enabled(&app), "two panes");
}

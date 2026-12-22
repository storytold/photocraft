//! #27781: the document tab menu's Consolidate All to Here adds floating documents after the tab bar's own tabs and
//! keeps showing the tab that was in front.

use serde_json::json;

use crate::PhotocraftApp;

#[test]
fn consolidate_all_to_here_adds_the_floating_document_last_and_keeps_the_front_tab() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for name in ["T1", "T2", "T3", "T4"] {
        app.run("file.new", json!({"width": 200, "height": 150, "name": name})).unwrap();
    }
    app.sync_views();
    let ids: Vec<_> = app.session.documents().iter().map(|st| st.doc.id).collect();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "window.arrange.floatInWindow", json!({"document": ids[2].0})).unwrap();

    // T2 is in front in the tab bar while the floating T3 is active.
    let front = app.ui.document_windows.docked[0].documents.iter().copied().find(|key| key.doc == ids[1]);
    app.ui.document_windows.docked[0].shown = front;
    assert!(app.session.set_active(2));

    let (_, command, params, _) = super::tabs::tab_context_items(ids[1], 1, 4, super::tabs::view_count(&app), false)[0].clone();
    crate::menus::invoke(&mut app, &ctx, command, params).unwrap();

    let docs = app.session.documents();
    let strip: Vec<&str> = super::tabs::docked_document_indices(&app).into_iter().map(|i| docs[i].doc.name.as_str()).collect();
    assert_eq!(strip, ["T1", "T2", "T4", "T3"]);
    assert_eq!(app.session.active().map(|st| st.doc.id), Some(ids[1]));
}

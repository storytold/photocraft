//! #27781: the document tab menu's Consolidate All to Here adds floating documents after the tab bar's own tabs and
//! keeps showing the tab that was in front.

use serde_json::json;

use crate::PhotocraftApp;

/// Tabs T1 to T4 with T2 in front, the documents at `floating` moved to their own windows and the one at `active`
/// active; then the tab menu's Consolidate All to Here. The tab bar's names and the active document's name.
fn consolidate_here(floating: &[usize], active: usize) -> (Vec<String>, Option<String>) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for name in ["T1", "T2", "T3", "T4"] {
        app.run("file.new", json!({"width": 200, "height": 150, "name": name})).unwrap();
    }
    app.sync_views();
    let ids: Vec<_> = app.session.documents().iter().map(|st| st.doc.id).collect();
    let ctx = app.ctx().clone();
    for idx in floating {
        crate::menus::invoke(&mut app, &ctx, "window.arrange.floatInWindow", json!({"document": ids[*idx].0})).unwrap();
    }
    let front = app.ui.document_windows.docked[0].documents.iter().copied().find(|key| key.doc == ids[1]);
    app.ui.document_windows.docked[0].shown = front;
    assert!(app.session.set_active(active));

    let (_, command, params, _) = super::tabs::tab_context_items(ids[1], 1, 4, super::tabs::can_consolidate(&app), false, false, false)[0].clone();
    crate::menus::invoke(&mut app, &ctx, command, params).unwrap();

    let shown = app.ui.document_windows.docked[0].shown.map(|key| key.doc);
    assert_eq!(shown, app.session.active().map(|st| st.doc.id), "the tab bar shows the active document");
    let docs = app.session.documents();
    let strip = super::tabs::docked_document_indices(&app).into_iter().map(|i| docs[i].doc.name.clone()).collect();
    (strip, app.session.active().map(|st| st.doc.name.clone()))
}

#[test]
fn consolidate_all_to_here_adds_the_floating_document_last_and_keeps_the_front_tab() {
    let (strip, active) = consolidate_here(&[2], 2);
    assert_eq!(strip, ["T1", "T2", "T4", "T3"]);
    assert_eq!(active.as_deref(), Some("T2"));
}

/// The active document's window is the front one, so it joins last, whichever of the two it is.
#[test]
fn consolidate_all_to_here_joins_several_floating_documents_back_to_front() {
    let (strip, active) = consolidate_here(&[2, 3], 2);
    assert_eq!(strip, ["T1", "T2", "T4", "T3"]);
    assert_eq!(active.as_deref(), Some("T2"));

    let (strip, active) = consolidate_here(&[2, 3], 3);
    assert_eq!(strip, ["T1", "T2", "T3", "T4"]);
    assert_eq!(active.as_deref(), Some("T2"));
}

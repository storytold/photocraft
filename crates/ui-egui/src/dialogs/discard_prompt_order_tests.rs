//! The order in which Close All and Close Others ask about unsaved documents (#27771).

use super::*;

/// Five modified documents, opened one after another, with the second one active.
fn five_dirty_documents() -> (Box<PhotocraftApp>, Vec<DocId>) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for _ in 0..5 {
        app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
    }
    app.sync_views();
    app.session.set_active(1);
    let ids = app.session.documents().iter().map(|d| d.doc.id).collect();
    (app, ids)
}

#[test]
fn the_active_document_is_asked_about_first_then_opening_order() {
    let (mut app, ids) = five_dirty_documents();
    let [a, b, c, d, e] = [ids[0], ids[1], ids[2], ids[3], ids[4]];
    // Moving a tab changes neither the opening order nor the active document.
    app.session.move_document(4, 0);
    assert_eq!(discarded(&app, "file.closeAll", &json!({})).1, [b, a, c, d, e]);
    // D is now the last tab.
    assert_eq!(discarded(&app, "file.closeOthers", &json!({"document": 4})).1, [b, a, c, e]);
    // Keeping the active document (now tab 2) leaves the others in opening order.
    assert_eq!(discarded(&app, "file.closeOthers", &json!({"document": 2})).1, [a, c, d, e]);
}

#[test]
fn the_prompt_starts_with_the_active_document() {
    let (mut app, ids) = five_dirty_documents();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "file.closeAll", json!({})).unwrap();
    for expected in [ids[1], ids[0], ids[2], ids[3], ids[4]] {
        assert_eq!(app.session.active().map(|d| d.doc.id), Some(expected));
        advance(&mut app, &ctx);
    }
    assert!(app.session.documents().is_empty());
}

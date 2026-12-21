//! #16884: the 2-up, 3-up, 4-up and 6-up layouts from one tab strip. The active document's pane keeps it and every
//! document not split out, in tab order; each other pane takes one document from the end of the strip, skipping the
//! active one. The expected panes are the reference application's, measured with six documents W1..W6 (panes listed
//! in reading order). Documents that are split up already keep their panes (#19780,
//! `canvas/arrange_from_split_panes_tests.rs`).

use craft::behavior::dock::{Arrangement, DocumentGroup};
use serde_json::json;

use crate::PhotocraftApp;

/// Six documents W1..W6, opened in that order and tabbed in one strip, W1 active.
fn six_documents() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for i in 1..=6 {
        app.run("file.new", json!({"width": 200, "height": 150, "name": format!("W{i}")})).unwrap();
    }
    app.sync_views();
    activate(&mut app, "W1");
    app
}

fn activate(app: &mut PhotocraftApp, name: &str) {
    let i = app.session.documents().iter().position(|st| st.doc.name == name).expect("the document is open");
    assert!(app.session.set_active(i), "{name} made active");
    app.sync_views();
}

fn invoke(app: &mut PhotocraftApp, command: &str) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, &format!("window.arrange.{command}"), json!({})).unwrap();
}

fn name(app: &PhotocraftApp, id: photocraft_doc::DocId) -> String {
    app.session.documents().iter().find(|st| st.doc.id == id).map(|st| st.doc.name.clone()).unwrap_or_default()
}

/// The docked panes, as document names, in the order the layout's cells read.
fn panes(app: &PhotocraftApp) -> Vec<Vec<String>> {
    app.ui.document_windows.docked.iter().map(|group| group.documents.iter().map(|key| name(app, key.doc)).collect()).collect()
}

/// The active document's name, and the document the first pane shows.
fn active_and_first_shown(app: &PhotocraftApp) -> (Option<String>, Option<String>) {
    let active = app.session.active().map(|st| st.doc.name.clone());
    let shown = app.ui.document_windows.docked.first().and_then(|group| group.shown).map(|key| name(app, key.doc));
    (active, shown)
}

#[test]
fn each_layout_places_the_documents_as_measured_with_w1_active() {
    let rows: [(&str, &[&[&str]]); 6] = [
        ("threeUpVertical", &[&["W1", "W2", "W3", "W4"], &["W6"], &["W5"]]),
        ("threeUpStacked", &[&["W1", "W2", "W3", "W4"], &["W6"], &["W5"]]),
        // Top left, top right, bottom left, bottom right: the split-out documents are not in reading order.
        ("fourUp", &[&["W1", "W2", "W3"], &["W5"], &["W6"], &["W4"]]),
        ("sixUp", &[&["W1"], &["W5"], &["W3"], &["W6"], &["W4"], &["W2"]]),
        ("twoUpHorizontal", &[&["W1", "W2", "W3", "W4", "W5"], &["W6"]]),
        ("twoUpVertical", &[&["W1", "W2", "W3", "W4", "W5"], &["W6"]]),
    ];
    for (layout, expected) in rows {
        let mut app = six_documents();
        invoke(&mut app, layout);
        assert_eq!(panes(&app), expected, "{layout}");
        let (active, shown) = active_and_first_shown(&app);
        assert_eq!(active.as_deref(), Some("W1"), "{layout} keeps W1 active");
        assert_eq!(shown.as_deref(), Some("W1"), "{layout} shows W1 in the first pane");
    }
}

#[test]
fn three_up_horizontal_reads_the_strip_in_the_order_it_shows() {
    let mut app = six_documents();
    // A tab drag moves W2 behind W5: the strip reads W1 W3 W4 W5 W2 W6.
    app.run("document.move", json!({"document": 1, "to": 4})).unwrap();
    app.sync_views();
    activate(&mut app, "W1");
    invoke(&mut app, "threeUpHorizontal");
    assert_eq!(panes(&app), [vec!["W1", "W3", "W4", "W5"], vec!["W6"], vec!["W2"]]);
}

#[test]
fn three_up_vertical_keeps_another_active_document_in_the_first_pane() {
    for (active, expected) in [("W3", [vec!["W1", "W2", "W3", "W4"], vec!["W6"], vec!["W5"]]), ("W6", [vec!["W1", "W2", "W3", "W6"], vec!["W5"], vec!["W4"]])] {
        let mut app = six_documents();
        activate(&mut app, active);
        invoke(&mut app, "threeUpVertical");
        assert_eq!(panes(&app), expected, "{active} active");
        let (now, shown) = active_and_first_shown(&app);
        assert_eq!(now.as_deref(), Some(active), "{active} stays active");
        assert_eq!(shown.as_deref(), Some(active), "{active} is shown in the first pane");
    }
}

#[test]
fn documents_split_up_already_keep_their_panes() {
    // Three panes [W1 W2] [W3 W4] [W5 W6], then 2-up Vertical: the active W1's pane and the next pane stay, the last
    // pane's tabs join W1's (#19780).
    let mut app = six_documents();
    let ids: Vec<_> = app.session.documents().iter().map(|st| st.doc.id).collect();
    app.ui.document_windows.docked = ids
        .chunks(2)
        .enumerate()
        .map(|(id, pane)| {
            let mut group = DocumentGroup::new(id as u64, pane.iter().copied().map(crate::state::ViewKey::first).collect());
            group.shown = group.documents.first().copied();
            group
        })
        .collect();
    app.ui.document_windows.arrangement = Some(Arrangement::ThreeUpVertical);
    invoke(&mut app, "twoUpVertical");
    assert_eq!(panes(&app), [vec!["W1", "W2", "W5", "W6"], vec!["W3", "W4"]]);
}

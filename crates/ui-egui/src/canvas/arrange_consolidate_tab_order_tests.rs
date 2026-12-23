//! #19781: Consolidate All to Tabs joins the panes into one tab strip with the active document's pane first, then the
//! other panes in pane order, each pane's tabs in their own order. Grids are read down each column; docked panes come
//! before floating windows, and floating windows count as one-tab panes from back to front. The active document stays
//! active and shown. The cases the reference was not measured in keep the strip's order.

use craft::behavior::dock::{Arrangement, DocumentGroup};
use photocraft_doc::DocId;
use serde_json::json;

use super::{App, arrange, desktop, steps};
use crate::PhotocraftApp;

/// Six documents W1..W6, opened in that order and tabbed in one strip.
fn six_documents() -> (Box<PhotocraftApp>, Vec<DocId>) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for i in 1..=6 {
        app.run("file.new", json!({"width": 200, "height": 150, "name": format!("W{i}")})).unwrap();
    }
    app.sync_views();
    let ids = app.session.documents().iter().map(|st| st.doc.id).collect();
    (app, ids)
}

/// The main window's tab strip, as document names.
fn strip(app: &PhotocraftApp) -> Vec<String> {
    let docs = app.session.documents();
    crate::canvas::tabs::docked_document_indices(app).into_iter().map(|i| docs[i].doc.name.clone()).collect()
}

fn name(app: &PhotocraftApp, id: DocId) -> String {
    app.session.documents().iter().find(|st| st.doc.id == id).map(|st| st.doc.name.clone()).unwrap_or_default()
}

fn active_name(app: &PhotocraftApp) -> Option<String> {
    app.session.active().map(|st| st.doc.name.clone())
}

/// The document the one strip left after Consolidate shows.
fn shown_name(app: &PhotocraftApp) -> Option<String> {
    app.ui.document_windows.docked.first().and_then(|group| group.shown).map(|key| name(app, key.doc))
}

/// The document named `name` made active.
fn activate(app: &mut PhotocraftApp, name: &str) {
    let i = app.session.documents().iter().position(|st| st.doc.name == name).expect("the document is open");
    assert!(app.session.set_active(i), "{name} made active");
}

fn invoke(app: &mut PhotocraftApp, command: &str) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, &format!("window.arrange.{command}"), json!({})).unwrap();
}

/// Docked panes holding `panes` (1-based W numbers, each pane's first document shown), laid out as `arrangement`.
fn panes(app: &mut PhotocraftApp, w: &[DocId], panes: &[&[usize]], arrangement: Option<Arrangement>) {
    app.ui.document_windows.docked = panes
        .iter()
        .enumerate()
        .map(|(id, pane)| {
            let mut group = DocumentGroup::new(id as u64, pane.iter().map(|n| crate::state::ViewKey::first(w[n - 1])).collect());
            group.shown = group.documents.first().copied();
            group
        })
        .collect();
    app.ui.document_windows.arrangement = arrangement;
}

/// Measured row: panes [W3 W1 W5 W6] | [W2 W4], W3 active.
#[test]
fn consolidate_puts_the_active_pane_first_then_the_others_in_pane_order() {
    let (mut app, w) = six_documents();
    panes(&mut app, &w, &[&[3, 1, 5, 6], &[2, 4]], Some(Arrangement::TwoUpVertical));
    activate(&mut app, "W3");

    invoke(&mut app, "consolidateAllToTabs");
    assert_eq!(active_name(&app).as_deref(), Some("W3"), "W3 stays active");
    assert_eq!(shown_name(&app).as_deref(), Some("W3"), "and shown");
    assert_eq!(strip(&app), ["W3", "W1", "W5", "W6", "W2", "W4"], "the active pane leads, each pane keeps its own tab order");
}

/// 3-up Vertical through the app's own commands, then a document of the second pane made active: that pane leads.
#[test]
fn consolidate_after_three_up_leads_with_the_active_documents_pane() {
    let (mut app, _) = six_documents();
    activate(&mut app, "W1");
    invoke(&mut app, "threeUpVertical");
    let panes: Vec<Vec<String>> = app.ui.document_windows.docked.iter().map(|g| g.documents.iter().map(|key| name(&app, key.doc)).collect()).collect();
    let lead = 1;
    let picked = panes[lead].first().cloned().expect("the second pane holds a document");
    activate(&mut app, &picked);

    invoke(&mut app, "consolidateAllToTabs");
    let mut want: Vec<String> = panes[lead].clone();
    want.extend(panes.iter().enumerate().filter(|(i, _)| *i != lead).flat_map(|(_, p)| p.clone()));
    assert_eq!(active_name(&app).as_deref(), Some(picked.as_str()), "{picked} stays active");
    assert_eq!(strip(&app), want, "panes before Consolidate: {panes:?}");
}

/// Measured row: Tile All Vertically built with W4 active. W4's one-tab pane leads, the others follow in order.
#[test]
fn consolidate_after_tile_all_leads_with_the_active_documents_pane() {
    let (mut app, _) = six_documents();
    activate(&mut app, "W4");
    invoke(&mut app, "tileAllVertically");
    invoke(&mut app, "consolidateAllToTabs");
    assert_eq!(strip(&app), ["W4", "W1", "W2", "W3", "W5", "W6"]);
    assert_eq!(active_name(&app).as_deref(), Some("W4"));
}

/// Measured rows: 3-up [W1 W2 W3 W4] | W6 | W5. With W3 active its pane leads and W3 stays third, active and shown;
/// with W6 active, W6's pane leads.
#[test]
fn the_active_document_keeps_its_place_inside_its_panes_run() {
    let (mut app, w) = six_documents();
    panes(&mut app, &w, &[&[1, 2, 3, 4], &[6], &[5]], Some(Arrangement::ThreeUpVertical));
    activate(&mut app, "W3");
    invoke(&mut app, "consolidateAllToTabs");
    assert_eq!(strip(&app), ["W1", "W2", "W3", "W4", "W6", "W5"], "W3 stays third");
    assert_eq!(active_name(&app).as_deref(), Some("W3"), "and active");
    assert_eq!(shown_name(&app).as_deref(), Some("W3"), "and shown");

    let (mut app, w) = six_documents();
    panes(&mut app, &w, &[&[1, 2, 3, 4], &[6], &[5]], Some(Arrangement::ThreeUpVertical));
    activate(&mut app, "W6");
    invoke(&mut app, "consolidateAllToTabs");
    assert_eq!(strip(&app), ["W6", "W1", "W2", "W3", "W4", "W5"]);
    assert_eq!(active_name(&app).as_deref(), Some("W6"));
}

/// Measured rows: 4-up and 6-up are read down each column. The docked panes are in rows, left to right.
#[test]
fn grids_are_read_down_each_column() {
    // 4-up: top-left [W1 W2 W3], top-right W5, bottom-left W6, bottom-right W4.
    let (mut app, w) = six_documents();
    panes(&mut app, &w, &[&[1, 2, 3], &[5], &[6], &[4]], Some(Arrangement::FourUp));
    activate(&mut app, "W1");
    invoke(&mut app, "consolidateAllToTabs");
    assert_eq!(strip(&app), ["W1", "W2", "W3", "W6", "W5", "W4"]);

    // 6-up: panes W5, W1, W4, W3, W2, W6 down the columns; in rows W5 W4 W2 / W1 W3 W6.
    let (mut app, w) = six_documents();
    panes(&mut app, &w, &[&[5], &[4], &[2], &[1], &[3], &[6]], Some(Arrangement::SixUp));
    activate(&mut app, "W5");
    invoke(&mut app, "consolidateAllToTabs");
    assert_eq!(strip(&app), ["W5", "W1", "W4", "W3", "W2", "W6"]);
    assert_eq!(active_name(&app).as_deref(), Some("W5"));
}

/// Measured rows: Float in Window with W1 active. The floating W1 leads while active, and joins after the docked
/// tabs when a docked document is active.
#[test]
fn one_floating_window_leads_only_while_its_document_is_active() {
    let (mut app, _) = six_documents();
    activate(&mut app, "W1");
    invoke(&mut app, "floatInWindow");
    invoke(&mut app, "consolidateAllToTabs");
    assert_eq!(strip(&app), ["W1", "W2", "W3", "W4", "W5", "W6"]);

    let (mut app, _) = six_documents();
    activate(&mut app, "W1");
    invoke(&mut app, "floatInWindow");
    activate(&mut app, "W3");
    invoke(&mut app, "consolidateAllToTabs");
    assert_eq!(strip(&app), ["W2", "W3", "W4", "W5", "W6", "W1"]);
    assert_eq!(active_name(&app).as_deref(), Some("W3"));
    assert_eq!(shown_name(&app).as_deref(), Some("W3"));
}

/// Measured row: Float All in Windows built with W3 active. W3's window is in front, the others behind it in order.
#[test]
fn float_all_then_consolidate_leads_with_the_active_window() {
    let (mut app, _) = six_documents();
    activate(&mut app, "W3");
    invoke(&mut app, "floatAllInWindows");
    invoke(&mut app, "consolidateAllToTabs");
    assert_eq!(strip(&app), ["W3", "W1", "W2", "W4", "W5", "W6"]);
    assert_eq!(active_name(&app).as_deref(), Some("W3"));
    assert_eq!(shown_name(&app).as_deref(), Some("W3"));
}

/// Floating windows join from back to front: after Float All in Windows the user brings the third window forward,
/// then the second. The second leads, the windows never brought forward follow, then the first (which Float All in
/// Windows brought forward), then the third.
#[test]
fn floating_windows_join_in_the_order_they_stand() {
    let (mut h, host) = desktop(4, 0);
    arrange(&mut h, &host, "floatAllInWindows", json!({})).unwrap();
    let window = |h: &egui_kittest::Harness<'static, App>, name: &str| {
        let doc = h.state().session.documents().iter().find(|st| st.doc.name == name).map(|st| st.doc.id).expect("the document is open");
        let (group, _) = h.state().ui.document_windows.floating.iter().find(|(group, _)| group.documents.iter().any(|key| key.doc == doc)).expect("it floats");
        group.id
    };
    for name in ["doc 2", "doc 1"] {
        let viewport = host.borrow().viewport_of(window(&h, name));
        host.borrow_mut().keyboard = viewport;
        steps(&mut h, &host, 4);
        assert_eq!(active_name(h.state()).as_deref(), Some(name), "the window brought forward makes its document active");
    }

    arrange(&mut h, &host, "consolidateAllToTabs", json!({})).unwrap();
    assert_eq!(strip(h.state()), ["doc 1", "doc 3", "doc 0", "doc 2"]);
    assert_eq!(active_name(h.state()).as_deref(), Some("doc 1"));
}

/// One tab strip after a tab drag: there is nothing to consolidate, and the strip keeps the dragged order.
#[test]
fn one_tab_strip_keeps_its_order() {
    let (mut app, _) = six_documents();
    app.run("document.move", json!({"document": 4, "to": 0})).unwrap();
    activate(&mut app, "W3");
    let before = strip(&app);
    assert_eq!(before, ["W5", "W1", "W2", "W3", "W4", "W6"], "the drag moved W5 to the front");
    invoke(&mut app, "consolidateAllToTabs");
    assert_eq!(strip(&app), before);
    assert_eq!(active_name(&app).as_deref(), Some("W3"));
}

/// Not measured: panes split by the user, with no arrangement. The strip keeps the session's order, as before.
#[test]
fn a_split_the_user_made_keeps_the_strip_order() {
    let (mut app, w) = six_documents();
    panes(&mut app, &w, &[&[3, 1, 5, 6], &[2, 4]], None);
    activate(&mut app, "W2");
    invoke(&mut app, "consolidateAllToTabs");
    assert_eq!(strip(&app), ["W1", "W2", "W3", "W4", "W5", "W6"]);
    assert_eq!(active_name(&app).as_deref(), Some("W2"));
}

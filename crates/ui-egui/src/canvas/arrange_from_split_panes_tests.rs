//! #19780, #28394: the 2-up, 3-up, 4-up and 6-up layouts from documents that are split up
//! already (several panes or floating windows). A layout's panes are read column by column, top to bottom inside a
//! column, the docked panes before the floating windows, those back to front. With more panes than the layout needs,
//! the active document's pane leads, the next panes stay in order and the rest join the active pane; with as many,
//! nothing moves; with fewer, the panes keep their slots and each new pane takes the last tab that is not the active
//! document from the last pane with more than one tab. The expected panes are the reference application's, measured
//! with six documents W1..W6. Panes are listed as the document area stores them: in reading order, so 4-up and 6-up
//! are row by row.

use craft::behavior::dock::{Arrangement, DocumentGroup};
use photocraft_doc::DocId;
use serde_json::json;

use super::{App, arrange, desktop, steps};
use crate::PhotocraftApp;

/// Six documents W1..W6, opened in that order and tabbed in one strip, W1 active.
fn six_documents() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for i in 1..=6 {
        app.run("file.new", json!({"width": 200, "height": 150, "name": format!("W{i}")})).unwrap();
    }
    app.sync_views();
    activate(&mut app, 1);
    app
}

fn id(app: &PhotocraftApp, w: usize) -> DocId {
    app.session.documents().iter().find(|st| st.doc.name == format!("W{w}")).map(|st| st.doc.id).expect("the document is open")
}

/// The W number of a document.
fn w(app: &PhotocraftApp, id: DocId) -> usize {
    let name = app.session.documents().iter().find(|st| st.doc.id == id).map(|st| st.doc.name.clone()).unwrap_or_default();
    name.trim_start_matches('W').parse().unwrap_or(0)
}

/// Makes W`n` active, and shows it in its pane as the document area's next pass does.
fn activate(app: &mut PhotocraftApp, n: usize) {
    let doc = id(app, n);
    let i = app.session.documents().iter().position(|st| st.doc.id == doc).expect("the document is open");
    assert!(app.session.set_active(i), "W{n} made active");
    app.sync_views();
    if let Some(group) = app.ui.document_windows.docked.iter_mut().find(|group| group.documents.iter().any(|key| key.doc == doc)) {
        group.shown = Some(crate::state::ViewKey::first(doc));
    }
}

fn invoke(app: &mut PhotocraftApp, command: &str) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, &format!("window.arrange.{command}"), json!({})).unwrap();
}

/// The docked panes as W numbers.
fn panes(app: &PhotocraftApp) -> Vec<Vec<usize>> {
    app.ui.document_windows.docked.iter().map(|group| group.documents.iter().map(|key| w(app, key.doc)).collect()).collect()
}

/// The W number each docked pane shows.
fn shown(app: &PhotocraftApp) -> Vec<Option<usize>> {
    app.ui.document_windows.docked.iter().map(|group| group.shown.map(|key| w(app, key.doc))).collect()
}

/// Docked panes holding `layout` (W numbers, each pane showing its first), arranged as `arrangement`.
fn set_panes(app: &mut PhotocraftApp, layout: &[&[usize]], arrangement: Arrangement) {
    let docked = layout
        .iter()
        .enumerate()
        .map(|(i, pane)| {
            let mut group = DocumentGroup::new(100 + i as u64, pane.iter().map(|n| crate::state::ViewKey::first(id(app, *n))).collect());
            group.shown = group.documents.first().copied();
            group
        })
        .collect();
    app.ui.document_windows.docked = docked;
    app.ui.document_windows.arrangement = Some(arrangement);
}

fn active(app: &PhotocraftApp) -> usize {
    app.session.active().map_or(0, |st| w(app, st.doc.id))
}

/// Tile All Vertically, built with W`built` active, then W`then` made active.
fn tiled(built: usize, then: usize) -> Box<PhotocraftApp> {
    let mut app = six_documents();
    activate(&mut app, built);
    invoke(&mut app, "tileAllVertically");
    assert_eq!(panes(&app), [[1], [2], [3], [4], [5], [6]], "Tile All Vertically gives every document its own pane in order");
    activate(&mut app, then);
    app
}

/// Measured cases 1-4: from Tile All Vertically's six panes, the active pane leads, the next panes stay in order and
/// the rest join the active pane at the end; the active document stays active and shown.
#[test]
fn more_panes_than_the_layout_needs_join_the_rest_into_the_active_pane() {
    let rows: [(usize, usize, &str, &[&[usize]]); 4] = [
        (1, 1, "twoUpHorizontal", &[&[1, 3, 4, 5, 6], &[2]]),
        // Top-left [W1 W5 W6], bottom-left W2, top-right W3, bottom-right W4.
        (1, 1, "fourUp", &[&[1, 5, 6], &[3], &[2], &[4]]),
        (4, 4, "twoUpHorizontal", &[&[4, 2, 3, 5, 6], &[1]]),
        (1, 4, "threeUpVertical", &[&[4, 3, 5, 6], &[1], &[2]]),
    ];
    for (built, then, layout, expected) in rows {
        let mut app = tiled(built, then);
        invoke(&mut app, layout);
        assert_eq!(panes(&app), expected, "Tile All built with W{built} active, W{then} active, then {layout}");
        assert_eq!(active(&app), then, "{layout}: W{then} stays active");
        let lead = app
            .ui
            .document_windows
            .docked
            .iter()
            .find(|group| group.documents.iter().any(|key| key.doc == id(&app, then)))
            .and_then(|group| group.shown)
            .map(|key| key.doc);
        assert_eq!(lead, Some(id(&app, then)), "{layout}: W{then} stays shown");
    }
}

/// Measured cases 5 and 6: a 4-up grid is read down each column, so its bottom-left pane comes before its top-right.
#[test]
fn a_four_up_grid_is_read_down_each_column() {
    let mut app = tiled(1, 1);
    invoke(&mut app, "fourUp");
    invoke(&mut app, "threeUpVertical");
    assert_eq!(panes(&app), [vec![1, 5, 6, 4], vec![2], vec![3]], "case 5");

    let mut app = tiled(1, 1);
    invoke(&mut app, "fourUp");
    activate(&mut app, 4);
    invoke(&mut app, "twoUpVertical");
    assert_eq!(panes(&app), [vec![4, 2, 3], vec![1, 5, 6]], "case 6");
    assert_eq!(shown(&app), [Some(4), Some(1)], "case 6: the right pane shows W1");
}

/// Measured case 8: as many panes as the layout needs. Nothing moves, although the active document is in pane 2.
#[test]
fn as_many_panes_as_the_layout_needs_only_change_the_geometry() {
    let mut app = six_documents();
    set_panes(&mut app, &[&[4, 2, 3, 5, 6], &[1]], Arrangement::TwoUpVertical);
    activate(&mut app, 1);
    let before = app.ui.document_windows.docked.clone();
    invoke(&mut app, "twoUpHorizontal");
    assert_eq!(app.ui.document_windows.docked, before, "no pane or tab moved");
    assert_eq!(app.ui.document_windows.arrangement, Some(Arrangement::TwoUpHorizontal));
    assert_eq!(active(&app), 1);
}

/// Measured cases 7 and 9-12: 2-up and 3-up made from one strip, then other layouts.
#[test]
fn fewer_panes_keep_their_slots_and_split_the_last_tab_off_the_last_pane() {
    // Case 7: 2-up Vertical from the strip, then W6 active, then 3-up Vertical. W6's pane is not moved to the front.
    let mut app = six_documents();
    invoke(&mut app, "twoUpVertical");
    assert_eq!(panes(&app), [vec![1, 2, 3, 4, 5], vec![6]]);
    activate(&mut app, 6);
    invoke(&mut app, "threeUpVertical");
    assert_eq!(panes(&app), [vec![1, 2, 3, 4], vec![6], vec![5]], "case 7");

    // Case 9: 3-up Vertical from the strip, then W5 active, then 2-up Vertical.
    let nine = || {
        let mut app = six_documents();
        invoke(&mut app, "threeUpVertical");
        assert_eq!(panes(&app), [vec![1, 2, 3, 4], vec![6], vec![5]]);
        activate(&mut app, 5);
        invoke(&mut app, "twoUpVertical");
        app
    };
    let app = nine();
    assert_eq!(panes(&app), [vec![5, 6], vec![1, 2, 3, 4]], "case 9");
    assert_eq!(shown(&app), [Some(5), Some(1)], "case 9: the right pane shows W1");

    // Cases 10 and 11: 3-up Vertical from #9's result, with W1 or W5 active.
    for then in [1, 5] {
        let mut app = nine();
        activate(&mut app, then);
        invoke(&mut app, "threeUpVertical");
        assert_eq!(panes(&app), [vec![5, 6], vec![1, 2, 3], vec![4]], "W{then} active");
        assert_eq!(active(&app), then);
    }

    // Case 12: 6-up from #9's result. Top-left W5, bottom-left W1, top-centre W4, bottom-centre W3, top-right W2,
    // bottom-right W6.
    let mut app = nine();
    invoke(&mut app, "sixUp");
    assert_eq!(panes(&app), [vec![5], vec![4], vec![2], vec![1], vec![3], vec![6]], "case 12");
}

/// #28394: 3-up Horizontal keeps the panes as 3-up Vertical does, from fewer panes than it needs and from more.
#[test]
fn three_up_horizontal_keeps_the_split_panes() {
    // Measured: [W1 W3 W4 W5 W6] | W2 keeps both panes and splits W6 off the first one.
    let mut app = six_documents();
    set_panes(&mut app, &[&[1, 3, 4, 5, 6], &[2]], Arrangement::TwoUpVertical);
    invoke(&mut app, "threeUpHorizontal");
    assert_eq!(panes(&app), [vec![1, 3, 4, 5], vec![2], vec![6]]);

    let mut app = six_documents();
    invoke(&mut app, "twoUpVertical");
    invoke(&mut app, "threeUpHorizontal");
    assert_eq!(panes(&app), [vec![1, 2, 3, 4], vec![6], vec![5]], "from 2-up Vertical");
    assert_eq!((active(&app), shown(&app)[0]), (1, Some(1)), "W1 stays active and shown");

    let mut app = tiled(1, 4);
    invoke(&mut app, "threeUpHorizontal");
    assert_eq!(panes(&app), [vec![4, 3, 5, 6], vec![1], vec![2]], "from Tile All Vertically with W4 active");
    assert_eq!((active(&app), shown(&app)[0]), (4, Some(4)), "W4 stays active and shown");
}

/// #28394, measured: 3-up Stacked from Tile All Vertically with W4 active is W4's pane left, W1 over W2 right.
#[test]
fn three_up_stacked_keeps_the_split_panes() {
    let mut app = tiled(1, 4);
    invoke(&mut app, "threeUpStacked");
    assert_eq!(panes(&app), [vec![4, 3, 5, 6], vec![1], vec![2]]);
    assert_eq!((active(&app), shown(&app)[0]), (4, Some(4)), "W4 stays active and shown");
}

/// Measured cases 13-16: the pane split from is the last one with a tab to spare, not the one with the most tabs; the
/// tab taken is its last one that is not the active document, whether or not it is the shown one.
#[test]
fn the_split_takes_the_last_non_active_tab_of_the_last_pane_that_has_one_to_spare() {
    let thirteen = || {
        let mut app = tiled(1, 1);
        invoke(&mut app, "fourUp");
        activate(&mut app, 2);
        invoke(&mut app, "threeUpVertical");
        assert_eq!(panes(&app), [vec![2, 4], vec![1, 5, 6], vec![3]], "case 13's 3-up step");
        activate(&mut app, 3);
        invoke(&mut app, "twoUpVertical");
        assert_eq!(panes(&app), [vec![3, 1, 5, 6], vec![2, 4]], "case 13");
        app
    };

    let mut app = thirteen();
    invoke(&mut app, "threeUpVertical");
    assert_eq!(panes(&app), [vec![3, 1, 5, 6], vec![2], vec![4]], "case 14: split from pane 2, though pane 1 has more tabs");

    // Case 15: pane 2 shows W4 (it was active), W3 is active again: W4 is still the one split out.
    let mut app = thirteen();
    activate(&mut app, 4);
    activate(&mut app, 3);
    assert_eq!(shown(&app), [Some(3), Some(4)]);
    invoke(&mut app, "threeUpVertical");
    assert_eq!(panes(&app), [vec![3, 1, 5, 6], vec![2], vec![4]], "case 15");
    assert_eq!(shown(&app)[1], Some(2), "case 15: pane 2 lost its shown tab and shows its new last one");

    // Case 16: W4 active is skipped.
    let mut app = thirteen();
    activate(&mut app, 4);
    invoke(&mut app, "threeUpVertical");
    assert_eq!(panes(&app), [vec![3, 1, 5, 6], vec![4], vec![2]], "case 16");
}

/// Measured floating cases with Float in Window: the floating W1 is a one-tab pane after the docked strip.
#[test]
fn a_floating_window_is_a_pane_after_the_docked_ones() {
    // W1 active: one pane short, so the strip's last tab W6 goes, and the strip shows its new last tab W5.
    let mut app = six_documents();
    invoke(&mut app, "floatInWindow");
    invoke(&mut app, "threeUpVertical");
    assert_eq!(panes(&app), [vec![2, 3, 4, 5], vec![1], vec![6]]);
    assert_eq!(shown(&app), [Some(5), Some(1), Some(6)]);
    assert!(app.ui.document_windows.floating.is_empty(), "the window docked as a pane");

    // W3 active: two panes for 2-up, so nothing moves.
    let mut app = six_documents();
    invoke(&mut app, "floatInWindow");
    activate(&mut app, 3);
    invoke(&mut app, "twoUpVertical");
    assert_eq!(panes(&app), [vec![2, 3, 4, 5, 6], vec![1]]);
    assert_eq!(shown(&app)[0], Some(3));
}

/// Floating windows count as one-tab panes from back to front, the order they stand in, not the order they were made
/// in: after Float All in Windows the user brings doc 2's window forward, then doc 1's.
#[test]
fn floating_windows_are_panes_in_the_order_they_stand() {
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
    }

    // Back to front doc 3, doc 0, doc 2, doc 1: doc 1's pane leads, doc 3 stays, doc 0 and doc 2 join doc 1's pane.
    arrange(&mut h, &host, "twoUpVertical", json!({})).unwrap();
    let app = h.state();
    let names: Vec<Vec<String>> = app
        .ui
        .document_windows
        .docked
        .iter()
        .map(|group| {
            group.documents.iter().filter_map(|doc| app.session.documents().iter().find(|st| st.doc.id == doc.doc)).map(|st| st.doc.name.clone()).collect()
        })
        .collect();
    assert_eq!(names, [vec!["doc 1", "doc 0", "doc 2"], vec!["doc 3"]]);
}

/// Not measured: panes the user split without a layout. They keep today's joining and even cutting.
#[test]
fn a_split_the_user_made_keeps_the_even_runs() {
    let mut app = six_documents();
    set_panes(&mut app, &[&[3, 1, 5, 6], &[2, 4]], Arrangement::TwoUpVertical);
    app.ui.document_windows.arrangement = None;
    activate(&mut app, 3);
    invoke(&mut app, "threeUpVertical");
    assert_eq!(panes(&app), [vec![3, 1], vec![5, 6], vec![2, 4]], "a split the user made");
}

//! #12770: ⌥-click with Delete Anchor Point on an anchor of the targeted path selects its whole
//! subpath and edits nothing, and an ⌥-drag from one copies the subpath (#33470); on a segment ⌥ still adds an anchor (Add Anchor Point).

use egui::Modifiers;
use serde_json::json;

use super::add_anchor_lock_tests::click_with_modifiers;
use super::delete_anchor_targeted_path_tests::{setup, steps};
use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::direct_select::PathRef;
use crate::state::Tool;

/// Delete Anchor Point with the saved path "Path 1", a closed corner square
/// (100,300)(300,300)(300,500)(100,500) and an open line, targeted in the Paths panel.
fn square() -> Box<PhotocraftApp> {
    let (mut app, _) = setup(Tool::DeleteAnchorPoint);
    let path = json!({"subpaths": [{"closed": true, "knots": [[100, 300], [300, 300], [300, 500], [100, 500]]}, {"closed": false, "knots": [[400, 300], [700, 300]]}]});
    app.run("path.set", json!({"name": "Path 1", "path": path})).unwrap();
    app.ui.selected_path = Some("Path 1".into());
    app
}

fn knots(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().doc.paths[0].path.subpaths[0].knots.len()
}

#[test]
fn alt_click_on_an_anchor_selects_the_whole_subpath_and_records_nothing() {
    let mut app = square();
    let n = steps(&app);
    click_with_modifiers(&mut app, [300.0, 500.0], Modifiers::ALT);
    app.sync_views();
    let ds = &app.ui.direct_selection;
    assert_eq!(ds.target, Some(PathRef::Saved(0)));
    assert_eq!(ds.anchors, vec![[0, 0], [0, 1], [0, 2], [0, 3]]);
    assert_eq!(knots(&app), 4);
    assert_eq!(steps(&app), n);
}

#[test]
fn alt_click_on_a_segment_still_adds_an_anchor() {
    let mut app = square();
    let n = steps(&app);
    click_with_modifiers(&mut app, [200.0, 300.0], Modifiers::ALT);
    assert_eq!(knots(&app), 5);
    assert_eq!(steps(&app), n + 1);
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Add Anchor Point"));
}

/// #33470: the drag did nothing.
#[test]
fn alt_drag_from_an_anchor_copies_its_subpath_in_one_duplicate_paths_step() {
    let mut app = square();
    let (before, n) = (app.session.active().unwrap().doc.paths[0].path.clone(), steps(&app));
    // Clear of every edge and centre the drag would snap to.
    testing::press(&mut app, [300.0, 500.0], Modifiers::ALT);
    testing::move_to(&mut app, [360.0, 560.0], Modifiers::ALT);
    testing::release(&mut app, [360.0, 560.0], Modifiers::ALT);
    app.sync_views();
    let st = app.session.active().unwrap();
    let path = &st.doc.paths[0].path;
    assert_eq!(path.subpaths.len(), 3);
    assert_eq!(path.subpaths[..2], before.subpaths[..], "the square and the line stay");
    assert_eq!((path.subpaths[2].closed, path.subpaths[2].knots.len()), (true, 4));
    for (copy, source) in path.subpaths[2].knots.iter().zip(&before.subpaths[0].knots) {
        let (from, to) = (source.anchor, copy.anchor);
        assert!((to.x - from.x - 60.0).abs() < 0.5 && (to.y - from.y - 60.0).abs() < 0.5, "{from:?} -> {to:?}");
    }
    assert_eq!((steps(&app), st.history.undo_label()), (n + 1, Some("Duplicate Paths")));
    assert_eq!(app.ui.direct_selection.anchors, vec![[2, 0], [2, 1], [2, 2], [2, 3]], "the copy is selected");
}

/// A closed rectangle of `per_side * 4` knots, 600 x 400 px from (100,100), on the saved path "Path 1".
fn crowded_square(per_side: usize) -> Box<PhotocraftApp> {
    let (mut app, _) = setup(Tool::DeleteAnchorPoint);
    let at = |i: usize| i as f64 / per_side as f64;
    let mut knots = Vec::new();
    knots.extend((0..per_side).map(|i| [100.0 + 600.0 * at(i), 100.0]));
    knots.extend((0..per_side).map(|i| [700.0, 100.0 + 400.0 * at(i)]));
    knots.extend((0..per_side).map(|i| [700.0 - 600.0 * at(i), 500.0]));
    knots.extend((0..per_side).map(|i| [100.0, 500.0 - 400.0 * at(i)]));
    app.run("path.set", json!({"name": "Path 1", "path": {"subpaths": [{"closed": true, "knots": knots}]}})).unwrap();
    app.ui.selected_path = Some("Path 1".into());
    app
}

/// The engine refuses a copy that takes the path over its 4096 knots: nothing is added, and the anchors selected
/// stay, not the copy's, which does not exist.
#[test]
fn alt_drag_copy_refused_by_the_engine_keeps_the_selection_from_before() {
    let mut app = crowded_square(550);
    let (before, n) = (app.session.active().unwrap().doc.paths[0].path.clone(), steps(&app));
    testing::press(&mut app, [100.0, 100.0], Modifiers::ALT);
    testing::move_to(&mut app, [160.0, 160.0], Modifiers::ALT);
    app.sync_views();
    let selected = |app: &PhotocraftApp| {
        let ds = &app.ui.direct_selection;
        (ds.target, ds.anchors.clone(), ds.segment, ds.shown.clone())
    };
    let held = selected(&app);
    testing::release(&mut app, [160.0, 160.0], Modifiers::ALT);
    app.sync_views();
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.paths[0].path, before, "no copy was made");
    assert_eq!(st.history.entries().len(), n);
    assert!(app.ui.status_error, "the refusal is shown");
    assert_eq!(selected(&app), held);
    assert!(app.ui.direct_selection.anchors.iter().all(|[subpath, _]| *subpath == 0), "no anchor of a copy that does not exist");
}

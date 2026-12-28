//! #12709: ⌥ with Add Anchor Point works on a whole subpath, as in the reference application. An
//! ⌥-click on a segment selects the subpath and records nothing; an ⌥-drag on a segment copies the
//! subpath and moves the copy (one step, Drag Path), and so does one on an anchor (#33085, Duplicate
//! Paths). ⌥ never turns the tool into Delete Anchor Point.
//! The overlay reports these edits (craft-libs#2284, #11584); these tests check what PhotoCraft makes of them.

use egui::Modifiers;
use photocraft_doc::vector::Path;
use photocraft_geom::Point;
use serde_json::json;

use super::add_anchor_lock_tests::click_with_modifiers;
use super::delete_anchor_targeted_path_tests::{select_layer, setup, shape_path, steps};
use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::direct_select::PathRef;
use crate::state::Tool;

/// The epic's test document: the saved path "Path 1", targeted in the Paths panel, with the closed
/// square A (100,300)-(300,500), the open line B (400,300)→(700,300) and the open S-curve C
/// (400,450)→(700,450).
fn path_one() -> Box<PhotocraftApp> {
    let (mut app, _) = setup(Tool::AddAnchorPoint);
    let path = json!({"subpaths": [
        {"closed": true, "knots": [[100, 300], [300, 300], [300, 500], [100, 500]]},
        {"closed": false, "knots": [[400, 300], [700, 300]]},
        {"closed": false, "knots": [{"anchor": [400, 450], "in": [400, 450], "out": [500, 350]}, {"anchor": [700, 450], "in": [600, 550], "out": [700, 450]}]},
    ]});
    app.run("path.set", json!({"name": "Path 1", "path": path})).unwrap();
    app.ui.selected_path = Some("Path 1".into());
    app
}

fn path(app: &PhotocraftApp) -> Path {
    app.session.active().unwrap().doc.paths[0].path.clone()
}

fn undo_label(app: &PhotocraftApp) -> Option<&str> {
    app.session.active().unwrap().history.undo_label()
}

/// The canvas maps screen points in f32, so a drag lands within a hundredth of a pixel.
fn near(got: Point, want: [f64; 2], what: &str) {
    assert!((got.x - want[0]).abs() < 0.01 && (got.y - want[1]).abs() < 0.01, "{what}: got ({}, {}), want {want:?}", got.x, got.y);
}

fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], mods: Modifiers) {
    testing::press(app, from, mods);
    testing::move_to(app, [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0], mods);
    testing::move_to(app, to, mods);
    testing::release(app, to, mods);
}

#[test]
fn alt_click_on_a_segment_selects_the_whole_subpath_and_adds_nothing() {
    let mut app = path_one();
    let (before, n) = (path(&app), steps(&app));
    click_with_modifiers(&mut app, [200.0, 300.0], Modifiers::ALT);
    app.sync_views();
    assert_eq!(path(&app), before, "no anchor added");
    assert_eq!(steps(&app), n, "no History step");
    let ds = &app.ui.direct_selection;
    assert_eq!(ds.target, Some(PathRef::Saved(0)));
    assert_eq!(ds.anchors, vec![[0, 0], [0, 1], [0, 2], [0, 3]], "A's four anchors");
}

#[test]
fn alt_drag_on_a_segment_copies_the_subpath_and_moves_the_copy_in_one_drag_path_step() {
    let mut app = path_one();
    let (before, n) = (path(&app), steps(&app));
    // C's middle: the S-curve passes (550,450) at t = 0.5.
    drag(&mut app, [550.0, 450.0], [550.0, 500.0], Modifiers::ALT);
    app.sync_views();
    let p = path(&app);
    assert_eq!(p.subpaths.len(), 4, "a fourth subpath");
    assert_eq!(p.subpaths[..3], before.subpaths[..], "A, B and C stay where they were");
    let copy = &p.subpaths[3];
    assert!(!copy.closed);
    near(copy.knots[0].anchor, [400.0, 500.0], "the copy's first anchor");
    near(copy.knots[1].anchor, [700.0, 500.0], "the copy's last anchor");
    near(copy.knots[0].out_ctrl, [500.0, 400.0], "handles move with the copy");
    near(copy.knots[1].in_ctrl, [600.0, 600.0], "handles move with the copy");
    assert_eq!(steps(&app), n + 1);
    assert_eq!(undo_label(&app), Some("Drag Path"));
    assert_eq!(app.ui.direct_selection.anchors, vec![[3, 0], [3, 1]], "the copy is selected");
    assert!(app.session.undo());
    assert_eq!(path(&app), before);
}

#[test]
fn alt_click_on_an_anchor_deletes_nothing() {
    let mut app = path_one();
    let (before, n) = (path(&app), steps(&app));
    click_with_modifiers(&mut app, [100.0, 300.0], Modifiers::ALT);
    assert_eq!(path(&app), before);
    assert_eq!(steps(&app), n);
    assert_ne!(undo_label(&app), Some("Delete Anchor Point"));
}

/// #33085: the drag from the corner did nothing.
#[test]
fn alt_drag_on_an_anchor_copies_its_subpath_in_one_duplicate_paths_step() {
    let mut app = path_one();
    let (before, n) = (path(&app), steps(&app));
    // Clear of every edge and centre the drag would snap to.
    drag(&mut app, [100.0, 300.0], [50.0, 350.0], Modifiers::ALT);
    let p = path(&app);
    assert_eq!(p.subpaths.len(), 4, "a fourth subpath");
    assert_eq!(p.subpaths[..3], before.subpaths[..], "A, B and C stay where they were");
    assert!(p.subpaths[3].closed);
    near(p.subpaths[3].knots[0].anchor, [50.0, 350.0], "the copy's grabbed corner");
    near(p.subpaths[3].knots[2].anchor, [250.0, 550.0], "the copy's opposite corner");
    assert_eq!((steps(&app), undo_label(&app)), (n + 1, Some("Duplicate Paths")));
}

/// A drag that passes the click slop and comes back to its start copies nothing, so it selects nothing either.
#[test]
fn alt_drag_on_an_anchor_away_and_back_keeps_the_path_the_steps_and_the_selection() {
    let mut app = path_one();
    // Anchors of C selected beforehand.
    click_with_modifiers(&mut app, [550.0, 450.0], Modifiers::ALT);
    app.sync_views();
    let selected = (app.ui.direct_selection.target, app.ui.direct_selection.anchors.clone(), app.ui.direct_selection.segment);
    let (before, n) = (path(&app), steps(&app));
    testing::press(&mut app, [100.0, 300.0], Modifiers::ALT);
    testing::move_to(&mut app, [50.0, 350.0], Modifiers::ALT);
    testing::move_to(&mut app, [100.0, 300.0], Modifiers::ALT);
    testing::release(&mut app, [100.0, 300.0], Modifiers::ALT);
    app.sync_views();
    assert_eq!((path(&app), steps(&app)), (before, n));
    let ds = &app.ui.direct_selection;
    assert_eq!((ds.target, ds.anchors.clone(), ds.segment), selected, "the selection from before the drag stays");
}

/// A copy the engine refuses (here past the 4096-knot limit) adds nothing, so the selection from before the drag stays
/// instead of naming the anchors of a copy that does not exist.
#[test]
fn alt_drag_on_an_anchor_refused_by_the_knot_limit_keeps_the_path_the_steps_and_the_selection() {
    let (mut app, _) = setup(Tool::AddAnchorPoint);
    let run = |first: [f64; 2], y: f64| -> Vec<[f64; 2]> { std::iter::once(first).chain((1..2000).map(|i| [400.0 + i as f64 * 0.1, y])).collect() };
    let shape = json!({"subpaths": [
        {"closed": true, "knots": run([100.0, 300.0], 550.0)},
        {"closed": false, "knots": run([700.0, 300.0], 600.0)},
    ]});
    app.run("path.set", json!({"name": "Path 1", "path": shape})).unwrap();
    app.ui.selected_path = Some("Path 1".into());
    // An anchor of the second subpath selected beforehand.
    click_with_modifiers(&mut app, [700.0, 300.0], Modifiers::NONE);
    app.sync_views();
    let selected = (app.ui.direct_selection.target, app.ui.direct_selection.anchors.clone(), app.ui.direct_selection.segment);
    assert!(!selected.1.is_empty(), "an anchor is selected");
    let (before, n) = (path(&app), steps(&app));
    drag(&mut app, [100.0, 300.0], [50.0, 350.0], Modifiers::ALT);
    app.sync_views();
    assert!(app.ui.status_error, "the engine refused the copy: {}", app.ui.status);
    assert_eq!((path(&app), steps(&app)), (before, n));
    let ds = &app.ui.direct_selection;
    assert_eq!((ds.target, ds.anchors.clone(), ds.segment), selected, "the selection from before the drag stays");
}

#[test]
fn alt_drag_on_empty_canvas_or_with_shift_on_an_anchor_edits_nothing() {
    let mut app = path_one();
    let (before, n) = (path(&app), steps(&app));
    // Not measured in the reference: such a drag neither deletes nor copies.
    drag(&mut app, [100.0, 300.0], [100.0, 350.0], Modifiers::ALT | Modifiers::SHIFT);
    drag(&mut app, [200.0, 400.0], [200.0, 450.0], Modifiers::ALT);
    assert_eq!((path(&app), steps(&app)), (before, n));
}

#[test]
fn delete_anchor_point_with_alt_still_adds_an_anchor() {
    let mut app = path_one();
    app.ui.tool = Tool::DeleteAnchorPoint;
    let n = steps(&app);
    click_with_modifiers(&mut app, [200.0, 300.0], Modifiers::ALT);
    assert_eq!(path(&app).subpaths[0].knots.len(), 5);
    assert_eq!(steps(&app), n + 1);
    assert_eq!(undo_label(&app), Some("Add Anchor Point"));
}

/// The anchors of subpath `s` of a path in the compact JSON form (`[x, y]` corners or `{"anchor"}`).
fn json_anchors(v: &serde_json::Value, s: usize) -> Vec<[f64; 2]> {
    let knots = v["subpaths"][s]["knots"].as_array().cloned().unwrap_or_default();
    knots.iter().map(|k| if k.is_array() { k } else { &k["anchor"] }).map(|a| [a[0].as_f64().unwrap(), a[1].as_f64().unwrap()]).collect()
}

#[test]
fn alt_drag_copies_a_subpath_of_the_active_shape_layer() {
    let (mut app, shape) = setup(Tool::AddAnchorPoint);
    select_layer(&mut app, shape);
    let (before, n) = (shape_path(&mut app, shape), steps(&app));
    drag(&mut app, [550.0, 100.0], [550.0, 60.0], Modifiers::ALT);
    let after = shape_path(&mut app, shape);
    assert_eq!(after["subpaths"].as_array().map(Vec::len), Some(2), "{after}");
    assert_eq!(json_anchors(&after, 0), json_anchors(&before, 0), "the original stays");
    let moved: Vec<[f64; 2]> = json_anchors(&before, 0).into_iter().map(|[x, y]| [x, y - 40.0]).collect();
    assert_eq!(json_anchors(&after, 1).len(), moved.len());
    for (got, want) in json_anchors(&after, 1).into_iter().zip(moved) {
        near(Point::new(got[0], got[1]), want, "the copy moved up 40 px");
    }
    assert_eq!(steps(&app), n + 1);
    assert_eq!(undo_label(&app), Some("Drag Path"));
}

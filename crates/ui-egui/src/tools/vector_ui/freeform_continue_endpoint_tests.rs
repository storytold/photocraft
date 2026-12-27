//! The measured Freeform Pen Work Path gestures in #12836, #33227 and #33971.

use super::*;
use crate::canvas::testing;
use crate::direct_select::PathRef;
use crate::state::Tool;
use craft::behavior::{Cursor, CursorBadge, PaintedCursor};
use craft::draw::ui::VectorMode;
use egui::Modifiers;
use photocraft_doc::vector::Path;
use serde_json::json;

fn work_path(app: &PhotocraftApp) -> &Path {
    app.session.active().unwrap().doc.work_path.as_ref().unwrap()
}

fn drag(app: &mut PhotocraftApp, a: [f64; 2], b: [f64; 2]) {
    testing::press(app, a, Modifiers::NONE);
    for i in 1..50 {
        let t = f64::from(i) / 50.0;
        testing::move_to(app, [a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])], Modifiers::NONE);
    }
    testing::release(app, b, Modifiers::NONE);
}

fn shows_continue(app: &mut PhotocraftApp, point: [f64; 2]) -> bool {
    testing::move_to(app, point, Modifiers::NONE);
    matches!(
        app.canvas_tools.last_response.as_ref().and_then(|response| response.cursor.as_ref()),
        Some(Cursor::Painted(PaintedCursor::Tool { badge: Some(CursorBadge::Continue), .. }))
    )
}

fn with_open_work_path() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width":800,"height":600})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::FreeformPen;
    app.ui.tool_options.vector_mode = VectorMode::Path;
    app.ui.extras.snap = false;
    drag(&mut app, [100.0, 400.0], [500.0, 400.0]);
    assert_eq!(work_path(&app).subpaths.len(), 1);
    assert_eq!(work_path(&app).subpaths[0].knots.len(), 2);
    app
}

#[test]
fn selected_work_path_endpoint_continues_as_one_named_undo_step() {
    let mut app = with_open_work_path();
    assert!(!shows_continue(&mut app, [500.0, 400.0]));
    testing::click(&mut app, [300.0, 400.0], Modifiers::COMMAND);
    assert_eq!(app.ui.direct_selection.target, Some(PathRef::Work), "temporary Direct Selection picks the Work Path");
    assert_eq!(app.ui.direct_selection.segment, Some([0, 0]), "the open line segment is selected");
    assert!(!shows_continue(&mut app, [530.0, 390.0]));
    let continue_at_end = shows_continue(&mut app, [500.0, 400.0]);
    let before = work_path(&app).clone();
    let history = app.session.active().unwrap().history.past_len();
    drag(&mut app, [500.0, 400.0], [700.0, 300.0]);

    assert_eq!(work_path(&app).subpaths.len(), 1, "the second trace continues the existing subpath");
    assert!(continue_at_end, "the Pen's continue badge appears at the selected end");
    let subpath = &work_path(&app).subpaths[0];
    assert!(!subpath.closed);
    assert_eq!(subpath.knots.len(), 3);
    assert_eq!(subpath.knots[0], before.subpaths[0].knots[0]);
    let join = &subpath.knots[1];
    assert_eq!(join.anchor, before.subpaths[0].knots[1].anchor);
    assert_eq!(join.out_ctrl, join.anchor);
    let end = subpath.knots[2].anchor;
    assert!((end.x - 700.0).abs() < 1.0 && (end.y - 300.0).abs() < 1.0, "{end:?}");
    let h = &app.session.active().unwrap().history;
    assert_eq!(h.past_len(), history + 1);
    assert_eq!(h.undo_label(), Some("Freeform Pen"));
    assert!(app.session.undo());
    assert_eq!(work_path(&app), &before);
}

#[test]
fn either_unselected_end_continues_the_work_path() {
    let near = |a: photocraft_geom::Point, b: [f64; 2]| (a.x - b[0]).abs() < 1.0 && (a.y - b[1]).abs() < 1.0;
    // The last anchor, then the first, which turns the subpath round (#33227).
    for (from, far, to) in [([500.0, 400.0], [100.0, 400.0], [600.0, 300.0]), ([100.0, 400.0], [500.0, 400.0], [100.0, 250.0])] {
        let mut app = with_open_work_path();
        let before = work_path(&app).clone();
        let history = app.session.active().unwrap().history.past_len();
        assert!(!shows_continue(&mut app, from), "the badge is for a selected end");
        drag(&mut app, from, to);
        assert_eq!(work_path(&app).subpaths.len(), 1, "from {from:?}");
        let sub = &work_path(&app).subpaths[0];
        assert!(!sub.closed && sub.knots.len() == 3, "from {from:?}: {sub:?}");
        assert!(near(sub.knots[0].anchor, far) && near(sub.knots[1].anchor, from) && near(sub.knots[2].anchor, to), "{sub:?}");
        // The join keeps its handle into the old segment and gets none into the new one.
        let old = before.subpaths[0].knots.iter().find(|k| near(k.anchor, from)).unwrap();
        let handle = if from[0] < far[0] { old.out_ctrl } else { old.in_ctrl };
        assert_ne!(handle, old.anchor);
        assert_eq!((sub.knots[1].in_ctrl, sub.knots[1].out_ctrl), (handle, old.anchor));
        assert_eq!(app.session.active().unwrap().history.past_len(), history + 1);
        assert!(app.session.undo());
        assert_eq!(work_path(&app), &before);
    }
}

/// #33971: strokes that end on an end of an open subpath, each in a document of its own.
#[test]
fn a_release_on_an_end_joins_that_subpath() {
    let near = |a: photocraft_geom::Point, b: [f64; 2]| (a.x - b[0]).abs() < 1.0 && (a.y - b[1]).abs() < 1.0;
    let anchors = |app: &PhotocraftApp, want: &[[f64; 2]], closed: bool| {
        assert_eq!(work_path(app).subpaths.len(), 1, "{:?}", work_path(app));
        let sub = &work_path(app).subpaths[0];
        assert_eq!((sub.closed, sub.knots.len()), (closed, want.len()), "{sub:?}");
        assert!(sub.knots.iter().zip(want).all(|(k, at)| near(k.anchor, *at)), "{sub:?}");
    };
    // The subpath runs on from the new stroke. A release (3,3) off still joins, at the old anchor.
    for (from, release, end, far) in
        [([600.0, 300.0], [503.0, 403.0], [500.0, 400.0], [100.0, 400.0]), ([250.0, 250.0], [100.0, 400.0], [100.0, 400.0], [500.0, 400.0])]
    {
        let mut app = with_open_work_path();
        let before = work_path(&app).clone();
        let history = app.session.active().unwrap().history.past_len();
        drag(&mut app, from, release);
        anchors(&app, &[from, end, far], false);
        let join = &work_path(&app).subpaths[0].knots[1];
        assert!(join.in_ctrl != join.anchor && join.out_ctrl == join.anchor, "the stroke's handle in, none out: {join:?}");
        assert_eq!(app.session.active().unwrap().history.past_len(), history + 1);
        assert!(app.session.undo());
        assert_eq!(work_path(&app), &before);
    }

    // From one subpath's end to another's: the three become one, and the subpath in between stays.
    let mut app = with_open_work_path();
    let subpaths = json!([
        {"closed":false,"knots":[[550,400],[400,400]]},
        {"closed":false,"knots":[[100,100],[200,100]]},
        {"closed":false,"knots":[[100,400],[250,400]]},
    ]);
    app.run("path.set", json!({"name":"work","path":{"subpaths":subpaths}})).unwrap();
    drag(&mut app, [250.0, 400.0], [400.0, 400.0]);
    assert_eq!(work_path(&app).subpaths.len(), 2);
    assert!(near(work_path(&app).subpaths[0].knots[0].anchor, [100.0, 100.0]), "the untouched subpath");
    let joined: Vec<_> = work_path(&app).subpaths[1].knots.iter().map(|k| k.anchor.x.round()).collect();
    assert_eq!(joined, [100.0, 250.0, 400.0, 550.0]);

    // Back to the subpath's own other end: closed.
    let mut app = with_open_work_path();
    app.run("path.set", json!({"name":"work","path":{"subpaths":[{"closed":false,"knots":[[100,300],[100,450],[300,450],[300,300]]}]}})).unwrap();
    drag(&mut app, [300.0, 300.0], [100.0, 300.0]);
    anchors(&app, &[[100.0, 300.0], [100.0, 450.0], [300.0, 450.0], [300.0, 300.0]], true);
    let first = &work_path(&app).subpaths[0].knots[0];
    assert!(first.in_ctrl.x > first.anchor.x + 1.0, "the closing stroke's handle: {first:?}");
}

#[test]
fn a_trace_away_from_the_ends_draws_a_new_subpath() {
    let mut app = with_open_work_path();
    let before = work_path(&app).clone();
    let history = app.session.active().unwrap().history.past_len();
    drag(&mut app, [530.0, 390.0], [700.0, 300.0]);
    assert_eq!(work_path(&app).subpaths.len(), 2);
    assert_eq!(work_path(&app).subpaths[0], before.subpaths[0]);
    assert_eq!(app.session.active().unwrap().history.past_len(), history + 1);
    drag(&mut app, [600.0, 250.0], [505.0, 400.0]);
    assert_eq!(work_path(&app).subpaths.len(), 3, "a release 5 px off an end joins nothing");
}

#[test]
fn a_short_trace_back_to_the_end_it_started_from_draws_a_new_subpath() {
    for end in [[500.0, 400.0], [100.0, 400.0]] {
        let mut app = with_open_work_path();
        let before = work_path(&app).clone();
        let history = app.session.active().unwrap().history.past_len();
        let out = [end[0], end[1] - 10.0];
        testing::press(&mut app, end, Modifiers::NONE);
        testing::move_to(&mut app, out, Modifiers::NONE);
        testing::release(&mut app, end, Modifiers::NONE);
        assert_eq!(work_path(&app).subpaths.len(), 2, "from {end:?}");
        assert_eq!(work_path(&app).subpaths[0], before.subpaths[0], "from {end:?}");
        assert_eq!(app.session.active().unwrap().history.past_len(), history + 1);
    }
}

#[test]
fn a_single_anchor_is_not_a_measured_continuation_endpoint() {
    let mut app = with_open_work_path();
    app.run("path.set", json!({"name":"work","path":{"subpaths":[{"knots":[[100,400]]}]}})).unwrap();
    let before = work_path(&app).clone();
    assert_eq!(before.subpaths[0].knots.len(), 1);
    assert!(!shows_continue(&mut app, [100.0, 400.0]));
    drag(&mut app, [100.0, 400.0], [300.0, 300.0]);
    assert_eq!(work_path(&app).subpaths.len(), 2);
    assert_eq!(work_path(&app).subpaths[0], before.subpaths[0]);
}

#[test]
fn selecting_an_earlier_anchor_or_segment_leaves_the_end_unselected() {
    let mut app = with_open_work_path();
    app.run("path.set", json!({"name":"work","path":{"subpaths":[{"closed":false,"knots":[[100,400],[300,400],[500,400]]}]}})).unwrap();
    assert!(!work_path(&app).subpaths[0].closed);
    let history = app.session.active().unwrap().history.past_len();
    for point in [[100.0, 400.0], [200.0, 400.0]] {
        testing::click(&mut app, point, Modifiers::COMMAND);
        assert_eq!(app.ui.direct_selection.target, Some(PathRef::Work));
        assert!(!shows_continue(&mut app, [500.0, 400.0]));
    }
    assert!(shows_continue(&mut app, [100.0, 400.0]), "the first segment is the first anchor's");
    testing::click(&mut app, [400.0, 400.0], Modifiers::COMMAND);
    assert_eq!(app.ui.direct_selection.segment, Some([0, 1]));
    assert!(shows_continue(&mut app, [500.0, 400.0]));
    drag(&mut app, [500.0, 400.0], [700.0, 300.0]);
    assert_eq!(work_path(&app).subpaths.len(), 1);
    assert_eq!(work_path(&app).subpaths[0].knots.len(), 4);
    assert_eq!(app.session.active().unwrap().history.past_len(), history + 1);
}

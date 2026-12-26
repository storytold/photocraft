//! The measured Freeform Pen gestures from a path's end: the Work Path in #12836 and #33227, a shape in #33954.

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

/// The active shape layer's content.
fn shape(app: &PhotocraftApp) -> photocraft_doc::ShapeLayer {
    let st = app.session.active().unwrap();
    let LayerContent::Shape(sh) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("no shape layer") };
    sh.clone()
}

/// #33954: a stroke from an end of the open shape carries it on; one from elsewhere makes its own layer.
#[test]
fn a_stroke_from_an_open_shapes_end_continues_it() {
    let layers = |app: &PhotocraftApp| app.session.active().unwrap().doc.layers.len();
    let mut app = with_open_work_path();
    app.ui.tool_options.vector_mode = VectorMode::Shape;
    drag(&mut app, [100.0, 300.0], [300.0, 300.0]);
    let (count, before) = (layers(&app), shape(&app));
    let history = app.session.active().unwrap().history.past_len();
    // The next new shape's Align Edges is not this one's.
    app.ui.tool_options.align_edges = !before.use_aligned_rendering;

    drag(&mut app, [300.0, 300.0], [300.0, 100.0]);
    assert_eq!(layers(&app), count, "no second layer");
    let after = shape(&app);
    assert_eq!(after.path.subpaths.len(), 1);
    assert!(!after.path.subpaths[0].closed && after.path.subpaths[0].knots.len() == 3, "{:?}", after.path);
    assert_eq!((after.fill, after.stroke, after.use_aligned_rendering), (before.fill.clone(), before.stroke.clone(), before.use_aligned_rendering));
    let h = &app.session.active().unwrap().history;
    assert_eq!((h.past_len(), h.undo_label()), (history + 1, Some("Freeform Pen")));
    assert!(app.session.undo());
    assert_eq!(shape(&app).path, before.path);

    // A locked shape refuses the edit, so the stroke makes a layer of its own there too.
    app.run("layer.lockLayers", json!({"all": true})).unwrap();
    drag(&mut app, [300.0, 300.0], [300.0, 100.0]);
    assert_eq!(layers(&app), count + 1);
    drag(&mut app, [500.0, 500.0], [600.0, 450.0]);
    assert_eq!(layers(&app), count + 2);
}

/// A refused stroke goes in later by a retry or by a save: the same step either way.
#[test]
fn a_retried_continuation_is_still_a_freeform_stroke() {
    for by_save in [false, true] {
        let mut app = with_open_work_path();
        app.ui.tool_options.vector_mode = VectorMode::Shape;
        drag(&mut app, [100.0, 300.0], [300.0, 300.0]);
        let before = shape(&app);
        app.ui.tool_options.align_edges = !before.use_aligned_rendering;
        app.session.authorize = Some(|id, _| if id == "shape.edit" { Err(photocraft_engine::EngineError::Other("refused".into())) } else { Ok(()) });
        drag(&mut app, [300.0, 300.0], [300.0, 100.0]);
        assert_eq!(shape(&app).path, before.path, "the edit was refused");
        app.session.authorize = None;
        let history = app.session.active().unwrap().history.past_len();

        if by_save {
            crate::vector_ui::save_draft(&mut app).unwrap();
        } else {
            assert!(crate::vector_ui::pen_commit(&mut app, false), "{}", app.ui.status);
        }
        let after = shape(&app);
        assert_eq!(after.path.subpaths[0].knots.len(), 3);
        assert_eq!(after.use_aligned_rendering, before.use_aligned_rendering);
        let h = &app.session.active().unwrap().history;
        assert_eq!((h.past_len(), h.undo_label()), (history + 1, Some("Freeform Pen")));
    }
}

#[test]
fn a_continuation_from_the_first_anchor_leaves_a_joined_hole_open() {
    let mut app = with_open_work_path();
    app.ui.tool_options.vector_mode = VectorMode::Shape;
    let path = json!({"subpaths": [
        {"closed": false, "knots": [[100, 100], [500, 100], [500, 500], [100, 500]]},
        {"closed": true, "op": "join", "knots": [[200, 200], [200, 400], [400, 400], [400, 200]]},
    ]});
    app.run("shape.create", json!({"kind": "path", "path": path, "fill": "#ff0000"})).unwrap();
    let filled = |app: &PhotocraftApp, x, y| photocraft_vector::path_coverage(&shape(app).path, photocraft_geom::Rect::new(x, y, x + 1, y + 1))[0];
    assert!(filled(&app, 300, 300) < 0.5, "a hole to begin with");

    drag(&mut app, [100.0, 100.0], [100.0, 50.0]);
    assert_eq!(shape(&app).path.subpaths[0].knots.len(), 5, "continued");
    assert!(filled(&app, 300, 300) < 0.5, "the hole stays open");
    assert!(filled(&app, 150, 300) > 0.5);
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

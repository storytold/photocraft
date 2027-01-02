//! #12892, #33412: ↩ ends a Pen or Curvature Pen path and deselects the Work Path: it stays in the Paths
//! panel, no outline is drawn and the Make buttons are greyed, so the next path replaces it. Esc
//! keeps it selected, and so does ↩ into a saved path or a vector mask.

use egui::{Key, Modifiers};
use serde_json::json;

use super::overlay::overlay_paths;
use super::{PathRow, active_path_name, path_rows, work_path_shown};
use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

/// The canvas alone, on a 200 × 100 document with `tool`: what ↩ and Esc change is in the document and the app's state.
fn app(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.sync_views();
    app.ui.tool = tool;
    app
}

fn clicks(app: &mut PhotocraftApp, pts: [[f64; 2]; 2]) {
    for p in pts {
        testing::click(app, p, Modifiers::NONE);
    }
}

fn press(app: &mut PhotocraftApp, key: Key) {
    testing::key(app, key, Modifiers::NONE);
}

fn draw_path(app: &mut PhotocraftApp, pts: [[f64; 2]; 2], key: Key) {
    clicks(app, pts);
    press(app, key);
}

/// The anchors of each subpath of the Work Path.
fn work_anchors(app: &PhotocraftApp) -> Vec<Vec<[f64; 2]>> {
    let doc = &app.session.active().unwrap().doc;
    let work = doc.work_path.as_ref().expect("a work path");
    work.subpaths.iter().map(|s| s.knots.iter().map(|k| [k.anchor.x.round(), k.anchor.y.round()]).collect()).collect()
}

fn listed(app: &PhotocraftApp) -> bool {
    let st = app.session.active().unwrap();
    path_rows(&st.doc, st.active_layer).iter().any(|r| r.kind == PathRow::Work)
}

/// How many paths the canvas overlay shows.
fn overlaid(app: &PhotocraftApp) -> usize {
    let doc = app.session.active().unwrap().doc.id;
    overlay_paths(app, doc).len()
}

#[test]
fn enter_deselects_the_work_path_and_the_next_path_replaces_it() {
    let mut app = app(Tool::Pen);
    draw_path(&mut app, [[20.0, 20.0], [120.0, 20.0]], Key::Enter);
    assert!(app.ui.pen.is_none(), "drawing ended");
    assert_eq!(work_anchors(&app), [[[20.0, 20.0], [120.0, 20.0]]]);
    assert!(listed(&app), "the Work Path is still in the Paths panel");
    assert_eq!(app.ui.selected_path, None, "but not selected");
    assert!(!work_path_shown(&app), "the Work Path is hidden");
    assert_eq!(overlaid(&app), 0, "no outline on the canvas");
    assert_eq!(active_path_name(&app), None, "no target path: the Make buttons are greyed");

    draw_path(&mut app, [[30.0, 60.0], [150.0, 80.0]], Key::Enter);
    assert_eq!(work_anchors(&app), [[[30.0, 60.0], [150.0, 80.0]]], "the new path replaced the old one");
    assert_eq!(app.ui.selected_path, None, "and is deselected in turn");

    // Not measured: with the Work Path deselected, Delete with the Pen reaches Delete Layer, as after ⌘↩ (Make
    // Selection), instead of deleting the path as after Esc (#5702).
    let layers = |app: &PhotocraftApp| app.session.active().unwrap().doc.layers.len();
    let before = layers(&app);
    app.run("layer.new.layer", json!({})).unwrap();
    press(&mut app, Key::Delete);
    assert_eq!(layers(&app), before, "the new layer is deleted");
    assert_eq!(work_anchors(&app), [[[30.0, 60.0], [150.0, 80.0]]], "the Work Path stays");
}

/// #17301: ↩ after Esc, with nothing being drawn, deselects the Work Path as ↩ while drawing does, with no History
/// step.
#[test]
fn escape_keeps_the_work_path_selected_until_enter() {
    let mut app = app(Tool::Pen);
    draw_path(&mut app, [[20.0, 20.0], [120.0, 20.0]], Key::Escape);
    assert_eq!(app.ui.selected_path.as_deref(), Some("work"));
    assert!(work_path_shown(&app));
    assert!(overlaid(&app) > 0, "the outline stays");
    assert!(active_path_name(&app).is_some(), "a target path: the Make buttons are live");

    draw_path(&mut app, [[30.0, 60.0], [150.0, 80.0]], Key::Escape);
    assert_eq!(work_anchors(&app), [vec![[20.0, 20.0], [120.0, 20.0]], vec![[30.0, 60.0], [150.0, 80.0]]], "a second subpath");

    let steps = app.session.active().unwrap().history.past_len();
    press(&mut app, Key::Enter);
    assert!(listed(&app), "the Work Path is still in the Paths panel");
    assert_eq!(app.ui.selected_path, None, "but not selected");
    assert!(!work_path_shown(&app), "the Work Path is hidden");
    assert_eq!(app.session.active().unwrap().history.past_len(), steps, "no History step");
}

#[test]
fn enter_keeps_a_selected_saved_path_selected() {
    let mut app = app(Tool::Pen);
    let saved = json!({"subpaths": [{"closed": false, "knots": [{"anchor": [10, 90]}, {"anchor": [60, 90]}]}]});
    app.run("path.set", json!({"name": "Saved", "path": saved})).unwrap();
    app.ui.selected_path = Some("Saved".into());
    // With nothing being drawn too: only the Work Path is measured (#17301).
    press(&mut app, Key::Enter);
    assert_eq!(app.ui.selected_path.as_deref(), Some("Saved"));
    draw_path(&mut app, [[20.0, 20.0], [120.0, 20.0]], Key::Enter);
    let doc = &app.session.active().unwrap().doc;
    assert_eq!(doc.paths.iter().find(|p| p.name == "Saved").map(|p| p.path.subpaths.len()), Some(2), "the path joined the saved path");
    assert!(doc.work_path.is_none());
    assert_eq!(app.ui.selected_path.as_deref(), Some("Saved"), "which stays selected");
    assert!(active_path_name(&app).is_some(), "a target path: the Make buttons are live");
}

#[test]
fn enter_into_a_vector_mask_keeps_the_work_path_selected() {
    let mut app = app(Tool::Pen);
    draw_path(&mut app, [[20.0, 20.0], [120.0, 20.0]], Key::Escape);
    app.run("layer.new.layer", json!({})).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap();
    let mask = json!({"subpaths": [{"closed": true, "knots": [[150, 70], [190, 70], [190, 95]]}]});
    app.run("layer.vectorMask.add", json!({"layer": id.0, "path": mask})).unwrap();
    app.ui.vector_mask_target = true;
    draw_path(&mut app, [[30.0, 60.0], [100.0, 80.0]], Key::Enter);
    let doc = &app.session.active().unwrap().doc;
    assert_eq!(doc.layer(id).unwrap().vector_mask.as_ref().map(|m| m.path.subpaths.len()), Some(2), "the path went into the mask");
    assert_eq!(work_anchors(&app), [[[20.0, 20.0], [120.0, 20.0]]], "not into the Work Path");
    assert_eq!(app.ui.selected_path.as_deref(), Some("work"), "which stays selected");
    assert!(work_path_shown(&app));
}

/// ↩ deselects the Work Path it wrote even when the new path is the same as the one it replaced.
#[test]
fn enter_deselects_a_new_work_path_identical_to_the_one_it_replaced() {
    let mut app = app(Tool::CurvaturePen);
    for round in ["first", "identical"] {
        draw_path(&mut app, [[20.0, 20.0], [120.0, 20.0]], Key::Enter);
        assert_eq!(work_anchors(&app), [[[20.0, 20.0], [120.0, 20.0]]], "{round}");
        assert_eq!(app.ui.selected_path, None, "{round}: not selected");
        assert_eq!(overlaid(&app), 0, "{round}: no outline on the canvas");
    }
}

/// ↩ on a refused draft that went stale drops it without a write, so the Work Path stays selected.
#[test]
fn enter_that_drops_a_stale_draft_keeps_the_work_path_selected() {
    for tool in [Tool::Pen, Tool::CurvaturePen] {
        let mut app = app(tool);
        draw_path(&mut app, [[20.0, 20.0], [120.0, 20.0]], Key::Escape);
        clicks(&mut app, [[30.0, 60.0], [150.0, 80.0]]);
        let pen = app.ui.pen.as_mut().expect("a path being drawn");
        // As after a refused commit of a path that a save had put into the document. A live Work Path draft would
        // follow its path instead of going stale.
        pen.commit_failed = true;
        pen.saved = true;
        pen.live_path = false;
        app.run("layer.new.layer", json!({})).unwrap();
        testing::frame(&mut app);
        let steps = app.session.active().unwrap().history.past_len();
        press(&mut app, Key::Enter);
        assert!(app.ui.pen.is_none(), "{tool:?}: the draft is dropped");
        assert_eq!(app.session.active().unwrap().history.past_len(), steps, "{tool:?}: nothing was written");
        assert_eq!(app.ui.selected_path.as_deref(), Some("work"), "{tool:?}: still selected");
    }
}

/// ↩ on a draft whose document is no longer the active one commits it to its own document and leaves the active
/// document's selected Work Path alone.
#[test]
fn enter_that_commits_a_draft_to_another_document_keeps_the_work_path_selected() {
    for tool in [Tool::Pen, Tool::CurvaturePen] {
        let mut app = app(tool);
        clicks(&mut app, [[20.0, 20.0], [120.0, 20.0]]);
        // As after a refused commit of a path that a save had put into the document: a frame in another document
        // leaves such a draft as it is, and only ↩ retries it.
        let pen = app.ui.pen.as_mut().expect("a path being drawn");
        pen.commit_failed = true;
        pen.saved = true;
        pen.live_path = false;
        app.session.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
        let path = json!({"subpaths": [{"closed": false, "knots": [{"anchor": [10, 90]}, {"anchor": [60, 90]}]}]});
        app.session.execute("path.set", json!({"name": "work", "path": path})).unwrap();
        testing::frame(&mut app);
        assert!(app.ui.pen.is_some(), "{tool:?}: the draft waits for ↩");
        // The switch cleared the selection: select the active document's Work Path again.
        app.ui.selected_path = Some("work".into());
        testing::frame(&mut app);
        let steps = |app: &PhotocraftApp| app.session.documents().iter().map(|st| st.history.past_len()).collect::<Vec<_>>();
        let before = steps(&app);
        press(&mut app, Key::Enter);
        assert!(app.ui.pen.is_none(), "{tool:?}: the draft is finished");
        let after = steps(&app);
        let drawn = app.session.documents()[0].doc.work_path.as_ref().expect("a work path");
        let drawn: Vec<[f64; 2]> = drawn.subpaths[0].knots.iter().map(|k| [k.anchor.x.round(), k.anchor.y.round()]).collect();
        assert_eq!(drawn, [[20.0, 20.0], [120.0, 20.0]], "{tool:?}: it is in the document it was drawn in");
        assert_eq!(after[1], before[1], "{tool:?}: and nothing went into the active one");
        assert_eq!(work_anchors(&app), [[[10.0, 90.0], [60.0, 90.0]]], "{tool:?}: the active Work Path is as it was");
        assert_eq!(app.ui.selected_path.as_deref(), Some("work"), "{tool:?}: still selected");
        assert!(work_path_shown(&app), "{tool:?}: still shown");
    }
}

/// #33412: ↩ with the Curvature Pen hides the Work Path as the Pen's does, and the next path replaces it.
#[test]
fn enter_with_the_curvature_pen_deselects_the_work_path_and_the_next_path_replaces_it() {
    let mut app = app(Tool::CurvaturePen);
    draw_path(&mut app, [[20.0, 20.0], [120.0, 20.0]], Key::Enter);
    assert!(app.ui.pen.is_none(), "drawing ended");
    assert!(listed(&app), "the Work Path is still in the Paths panel");
    assert_eq!(overlaid(&app), 0, "no outline on the canvas");

    draw_path(&mut app, [[30.0, 60.0], [150.0, 80.0]], Key::Escape);
    assert_eq!(work_anchors(&app), [[[30.0, 60.0], [150.0, 80.0]]], "the new path replaced the old one");
    press(&mut app, Key::Enter);
    assert_eq!(app.ui.selected_path.as_deref(), Some("work"), "not measured with nothing being drawn");
    assert!(work_path_shown(&app));
}

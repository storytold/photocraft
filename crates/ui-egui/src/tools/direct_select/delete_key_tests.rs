//! #13203, #13291: with Direct Selection, Delete / Backspace edits the targeted path, never the
//! active layer. A selected anchor goes with its two segments, a selected segment on its own
//! (History: Delete Anchor Point), and with nothing selected the targeted path, saved path, Work
//! Path or vector mask, is deleted (Delete Path).

use egui::Modifiers;
use photocraft_doc::vector::Path;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

/// 800 x 600 on white, pixel layer Red active, saved path Path 1 (a closed corner square and the
/// open line (400,300)-(700,300)) targeted in the Paths panel, Direct Selection on.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.sync_views();
    app.run("layer.new.layer", json!({"name": "Red"})).unwrap();
    let path = json!({"subpaths": [
        {"closed": true, "knots": [[100, 300], [300, 300], [300, 500], [100, 500]]},
        {"closed": false, "knots": [[400, 300], [700, 300]]},
    ]});
    app.run("path.set", json!({"name": "Path 1", "path": path})).unwrap();
    app.ui.selected_path = Some("Path 1".into());
    app.ui.tool = Tool::DirectSelection;
    app
}

fn path1(app: &PhotocraftApp) -> Option<Path> {
    app.session.active().unwrap().doc.paths.iter().find(|p| p.name == "Path 1").map(|p| p.path.clone())
}

fn layers(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().doc.layers.len()
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn last_step(app: &PhotocraftApp) -> Option<String> {
    app.session.active().unwrap().history.undo_label().map(str::to_string)
}

fn click(app: &mut PhotocraftApp, at: [f64; 2]) {
    testing::click(app, at, Modifiers::NONE);
}

/// A Direct Selection drag from `from`, off every path, to `to`.
fn marquee(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2]) {
    testing::press(app, from, Modifiers::NONE);
    for i in 1..=6 {
        let t = f64::from(i) / 6.0;
        testing::move_to(app, [from[0] + (to[0] - from[0]) * t, from[1] + (to[1] - from[1]) * t], Modifiers::NONE);
    }
    testing::release(app, to, Modifiers::NONE);
}

/// A key as the canvas gets it: the overlay's session keys first, then the app's key route.
fn press(app: &mut PhotocraftApp, key: egui::Key) {
    testing::key(app, key, Modifiers::NONE);
}

fn anchors(path: &Path, s: usize) -> (Vec<[f64; 2]>, bool) {
    let sp = &path.subpaths[s];
    (sp.knots.iter().map(|k| [k.anchor.x, k.anchor.y]).collect(), sp.closed)
}

#[test]
fn delete_on_a_selected_anchor_of_a_saved_path_keeps_every_layer() {
    for key in [egui::Key::Delete, egui::Key::Backspace] {
        let mut app = app();
        let (before, n, count) = (path1(&app), steps(&app), layers(&app));
        click(&mut app, [300.0, 300.0]);
        assert_eq!(app.ui.direct_selection.anchors, vec![[0, 1]], "{key:?}: the click selects the corner");
        assert_eq!(steps(&app), n, "{key:?}: a click moves nothing");
        press(&mut app, key);
        assert_eq!(layers(&app), count, "{key:?}: every layer is still there");
        let p = path1(&app).unwrap();
        assert_eq!(anchors(&p, 0), (vec![[300.0, 500.0], [100.0, 500.0], [100.0, 300.0]], false), "{key:?}: the square opens at the next anchor");
        assert_eq!(anchors(&p, 1).0.len(), 2, "{key:?}: the line is untouched");
        assert_eq!((steps(&app), last_step(&app).as_deref()), (n + 1, Some("Delete Anchor Point")), "{key:?}");
        assert!(app.session.undo());
        assert_eq!(path1(&app), before, "{key:?}: Undo restores the closed square");
    }
}

#[test]
fn delete_on_a_selected_segment_removes_only_that_segment() {
    for key in [egui::Key::Delete, egui::Key::Backspace] {
        let mut app = app();
        let (before, n, count) = (path1(&app), steps(&app), layers(&app));
        click(&mut app, [100.0, 400.0]);
        assert_eq!((app.ui.direct_selection.segment, app.ui.direct_selection.anchors.len()), (Some([0, 3]), 0), "{key:?}: the left edge");
        press(&mut app, key);
        assert_eq!(layers(&app), count, "{key:?}: every layer is still there");
        let p = path1(&app).unwrap();
        assert_eq!(
            anchors(&p, 0),
            (vec![[100.0, 300.0], [300.0, 300.0], [300.0, 500.0], [100.0, 500.0]], false),
            "{key:?}: open, all four anchors, from (100,300) to (100,500)"
        );
        assert_eq!((steps(&app), last_step(&app).as_deref()), (n + 1, Some("Delete Anchor Point")), "{key:?}");
        assert!(app.session.undo());
        assert_eq!(path1(&app), before, "{key:?}");
    }
}

/// #33483: Delete pressed again takes the rest of the subpath the segment was on, in both halves of an open one that
/// split, and only then the path.
#[test]
fn delete_again_after_a_segment_removes_the_rest_of_its_subpath_and_then_the_path() {
    let square = json!({"closed": true, "op": "exclude", "knots": [[100, 300], [300, 300], [300, 500], [100, 500]]});
    // Combine: an open subpath that excludes is not split (#13606).
    let line = json!({"closed": false, "op": "combine", "knots": [[400, 300], [550, 300], [700, 300]]});
    let other = json!({"closed": false, "op": "exclude", "knots": [[400, 450], [700, 450]]});
    let three = json!([square, line, other]);
    for (subpaths, subpath, at) in [(&three, 0, [100.0, 400.0]), (&three, 1, [475.0, 300.0]), (&json!([square]), 0, [100.0, 400.0])] {
        let mut app = app();
        app.run("path.set", json!({"name": "Path 1", "path": {"subpaths": subpaths}})).unwrap();
        let (mut others, n, layers_before) = (path1(&app).unwrap().subpaths, steps(&app), app.session.active().unwrap().doc.layers.clone());
        others.remove(subpath);
        click(&mut app, at);
        assert_eq!(app.ui.direct_selection.segment.map(|[s, _]| s), Some(subpath));
        press(&mut app, egui::Key::Delete);
        let shown = app.ui.direct_selection.shown.clone();
        assert_eq!(shown, Some(if subpath == 1 { vec![1, 2] } else { vec![0] }), "only what is left of it shows its anchors");
        press(&mut app, egui::Key::Delete);
        assert_eq!(path1(&app).map(|p| p.subpaths), Some(others), "subpath {subpath}: only the rest of it goes");
        assert_eq!((steps(&app), last_step(&app).as_deref()), (n + 2, Some("Delete Selection")), "subpath {subpath}");
        press(&mut app, egui::Key::Delete);
        assert!(path1(&app).is_none(), "subpath {subpath}: the third Delete takes the path");
        assert_eq!((steps(&app), last_step(&app).as_deref()), (n + 3, Some("Delete Path")), "subpath {subpath}");
        assert_eq!(app.session.active().unwrap().doc.layers, layers_before, "subpath {subpath}: no layer changes");
    }
}

/// #33483: a work path can't be left empty, so after a segment of its only subpath nothing is selected and the next
/// Delete takes the path.
#[test]
fn delete_again_after_a_segment_of_the_only_subpath_removes_the_work_path() {
    let mut app = app();
    app.run("path.set", json!({"path": {"subpaths": [{"closed": true, "knots": [[100, 300], [300, 300], [300, 500], [100, 500]]}]}})).unwrap();
    app.ui.selected_path = Some("work".into());
    let count = layers(&app);
    click(&mut app, [100.0, 400.0]);
    press(&mut app, egui::Key::Delete);
    assert_eq!(last_step(&app).as_deref(), Some("Delete Anchor Point"));
    press(&mut app, egui::Key::Delete);
    assert!(app.session.active().unwrap().doc.work_path.is_none(), "the work path goes: {}", app.ui.status);
    assert_eq!((layers(&app), last_step(&app).as_deref()), (count, Some("Delete Path")));
}

/// #13606: an open subpath that intersects splits into halves the reference may fold in
/// differently, so its segment's Delete is refused with an alert, and still never deletes the layer.
#[test]
fn delete_on_a_segment_of_an_intersecting_open_subpath_is_refused() {
    let mut app = app();
    let path = json!({"subpaths": [
        {"closed": true, "knots": [[100, 300], [300, 300], [300, 500], [100, 500]]},
        {"closed": false, "knots": [[400, 300], [550, 300], [700, 300]], "op": "Intersect"},
    ]});
    app.run("path.set", json!({"name": "Path 1", "path": path})).unwrap();
    let (before, n, count) = (path1(&app), steps(&app), layers(&app));
    click(&mut app, [475.0, 300.0]);
    assert_eq!((app.ui.direct_selection.segment, app.ui.direct_selection.anchors.len()), (Some([1, 0]), 0));
    press(&mut app, egui::Key::Delete);
    assert_eq!(layers(&app), count, "every layer is still there");
    assert_eq!((path1(&app), steps(&app)), (before, n), "the path and History are unchanged");
    assert!(app.ui.status_error, "the refusal is shown: {}", app.ui.status);
}

#[test]
fn delete_on_an_open_lines_start_leaves_its_end() {
    let mut app = app();
    let count = layers(&app);
    click(&mut app, [400.0, 300.0]);
    assert_eq!(app.ui.direct_selection.anchors, vec![[1, 0]]);
    press(&mut app, egui::Key::Delete);
    assert_eq!(layers(&app), count);
    assert_eq!(anchors(&path1(&app).unwrap(), 1), (vec![[700.0, 300.0]], false));
    assert_eq!(last_step(&app).as_deref(), Some("Delete Anchor Point"));
}

#[test]
fn delete_with_nothing_selected_deletes_the_targeted_saved_path() {
    for key in [egui::Key::Delete, egui::Key::Backspace] {
        let mut app = app();
        let count = layers(&app);
        press(&mut app, key);
        assert_eq!(layers(&app), count, "{key:?}: every layer is still there");
        assert!(path1(&app).is_none(), "{key:?}: Path 1 is deleted");
        assert_eq!(last_step(&app).as_deref(), Some("Delete Path"), "{key:?}");
        assert!(app.session.undo());
        assert!(path1(&app).is_some(), "{key:?}: Undo brings it back");
    }
}

#[test]
fn delete_with_nothing_selected_deletes_the_targeted_work_path() {
    let mut app = app();
    app.run("path.set", json!({"path": {"subpaths": [{"closed": false, "knots": [[10, 10], [90, 90]]}]}})).unwrap();
    app.ui.selected_path = Some("work".into());
    let count = layers(&app);
    press(&mut app, egui::Key::Delete);
    assert_eq!(layers(&app), count);
    let st = app.session.active().unwrap();
    assert!(st.doc.work_path.is_none() && path1(&app).is_some(), "only the Work Path goes");
    assert_eq!(last_step(&app).as_deref(), Some("Delete Path"));
}

/// #13291: the targeted vector mask goes in one "Delete Path" step, as a saved path does.
#[test]
fn delete_with_nothing_selected_deletes_the_targeted_vector_mask() {
    for key in [egui::Key::Delete, egui::Key::Backspace] {
        let mut app = app();
        app.run("layer.vectorMask.fromPath", json!({"name": "Path 1"})).unwrap();
        app.ui.selected_path = None;
        app.ui.vector_mask_target = true;
        let (count, red, n) = (layers(&app), app.session.active().unwrap().active_layer.unwrap(), steps(&app));
        press(&mut app, key);
        let st = app.session.active().unwrap();
        assert_eq!(layers(&app), count, "{key:?}: every layer is still there");
        assert!(st.doc.layer(red).unwrap().vector_mask.is_none(), "{key:?}: the vector mask is deleted");
        assert!(path1(&app).is_some(), "{key:?}: the saved path stays");
        assert_eq!((steps(&app), last_step(&app).as_deref()), (n + 1, Some("Delete Path")), "{key:?}");
        app.run("edit.undo", json!({})).unwrap();
        assert!(app.session.active().unwrap().doc.layer(red).unwrap().vector_mask.is_some(), "{key:?}: Undo brings the mask back");
    }
}

/// #13291, measured 2026-11-23 in the reference application: with Direct Selection, a shape layer's
/// path targeted and nothing selected, Delete and Backspace delete the whole shape layer in one
/// "Delete Layer" step. True for a live shape and for a shape made from a drawn path.
#[test]
fn delete_with_nothing_selected_deletes_the_targeted_shape_layer() {
    for from_path in [false, true] {
        for key in [egui::Key::Delete, egui::Key::Backspace] {
            let mut app = app();
            let red = app.session.active().unwrap().active_layer.unwrap();
            let info = if from_path {
                app.run("path.toShape", json!({"name": "Path 1", "layerName": "Shape", "fill": "#cc3333"})).unwrap()
            } else {
                app.run("shape.create", json!({"kind": "rect", "rect": [500, 400, 100, 100], "fill": "#cc3333", "name": "Shape"})).unwrap()
            };
            let shape = photocraft_doc::LayerId(info["layer"].as_u64().unwrap());
            app.ui.selected_path = None;
            app.ui.vector_mask_target = false;
            let tag = format!("{key:?}, from a drawn path: {from_path}");
            assert_eq!(app.session.active().unwrap().active_layer, Some(shape), "{tag}: the shape layer is active");
            let (count, n) = (layers(&app), steps(&app));
            press(&mut app, key);
            let st = app.session.active().unwrap();
            assert_eq!(layers(&app), count - 1, "{tag}: one layer less");
            assert!(st.doc.layer(shape).is_none(), "{tag}: the shape layer is deleted");
            assert!(st.doc.layer(red).is_some(), "{tag}: the Red layer stays");
            assert!(path1(&app).is_some(), "{tag}: the saved path stays");
            assert_eq!((steps(&app), last_step(&app).as_deref()), (n + 1, Some("Delete Layer")), "{tag}");
            app.run("edit.undo", json!({})).unwrap();
            assert!(app.session.active().unwrap().doc.layer(shape).is_some(), "{tag}: Undo brings the shape layer back");
        }
    }
}

#[test]
fn without_a_targeted_path_delete_keeps_its_usual_route() {
    let mut app = app();
    app.ui.selected_path = None;
    app.run("path.delete", json!({"name": "Path 1"})).unwrap();
    let count = layers(&app);
    press(&mut app, egui::Key::Delete);
    assert_eq!(layers(&app), count - 1, "no path: Delete still deletes the active layer");
}

/// #27026: a marquee leaves the keyboard on the canvas, not on an anchor, so Delete reaches the app's key
/// route; it removes the marqueed anchors there too, never the document's only layer.
#[test]
fn delete_after_a_marquee_removes_the_anchors_it_selected() {
    for key in [egui::Key::Delete, egui::Key::Backspace] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.session.execute("file.new", json!({"width": 800, "height": 600, "background": "transparent"})).unwrap();
        app.sync_views();
        let line = json!({"subpaths": [{"closed": false, "knots": [[100, 300], [300, 300], [400, 320], [600, 300]]}]});
        app.run("path.set", json!({"path": line})).unwrap();
        app.ui.tool = Tool::DirectSelection;
        let (count, before) = (layers(&app), app.session.active().unwrap().doc.work_path.clone());
        marquee(&mut app, [250.0, 250.0], [450.0, 350.0]);
        assert_eq!(app.ui.direct_selection.anchors, vec![[0, 1], [0, 2]], "{key:?}: the marquee selects the two middle anchors");
        press(&mut app, key);
        assert_eq!(layers(&app), count, "{key:?}: the only layer stays");
        let after = app.session.active().unwrap().doc.work_path.clone().unwrap();
        let left: Vec<[f64; 2]> = (0..after.subpaths.len()).flat_map(|s| anchors(&after, s).0).collect();
        assert_eq!(left, vec![[100.0, 300.0], [600.0, 300.0]], "{key:?}: only the marqueed anchors go, with their segments");
        assert!(!app.ui.status_error, "{key:?}: {}", app.ui.status);
        while app.session.active().unwrap().doc.work_path != before && app.session.undo() {}
        assert_eq!(app.session.active().unwrap().doc.work_path, before, "{key:?}: Undo brings the anchors back");
    }
}

/// #27026: the first deletion opens a closed subpath and renumbers its anchors, and still the marqueed ones go and no
/// others, in one step. A pixel selection keeps its pixels.
#[test]
fn delete_after_a_marquee_on_a_closed_subpath_removes_only_its_anchors() {
    let mut app = app();
    app.run("select.all", json!({})).unwrap();
    let (before, layers_before, n) = (path1(&app), app.session.active().unwrap().doc.layers.clone(), steps(&app));
    marquee(&mut app, [250.0, 250.0], [350.0, 550.0]);
    assert_eq!(app.ui.direct_selection.anchors, vec![[0, 1], [0, 2]], "the marquee selects the right edge");
    press(&mut app, egui::Key::Delete);
    assert_eq!(anchors(&path1(&app).unwrap(), 0), (vec![[100.0, 500.0], [100.0, 300.0]], false), "the left edge stays");
    assert_eq!(app.session.active().unwrap().doc.layers, layers_before, "no layer and no pixel changes");
    assert_eq!((steps(&app), last_step(&app).as_deref()), (n + 1, Some("Delete Anchor Point")));
    assert!(app.session.undo());
    assert_eq!(path1(&app), before, "one Undo brings the anchors back");
}

/// #27026: a live shape asks first, and Yes deletes every marqueed anchor, not only the one the question names.
#[test]
fn delete_after_a_marquee_on_a_live_shape_removes_every_anchor_after_yes() {
    let mut app = app();
    let info = app.run("shape.create", json!({"kind": "rect", "rect": [500, 400, 100, 100], "fill": "#cc3333"})).unwrap();
    let shape = photocraft_doc::LayerId(info["layer"].as_u64().unwrap());
    app.ui.selected_path = None;
    let n = steps(&app);
    marquee(&mut app, [580.0, 380.0], [620.0, 520.0]);
    assert_eq!(app.ui.direct_selection.anchors.len(), 2, "the marquee selects the right edge");
    press(&mut app, egui::Key::Delete);
    assert_eq!(steps(&app), n, "nothing changes before the answer");
    let ctx = app.ctx().clone();
    let id = crate::dialogs::live_shape_prompt::open_question(&app).expect("the question is open");
    app.framework.dialogs.set_json_field(&ctx, id, "choice", json!("proceed")).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    let st = app.session.active().unwrap();
    let photocraft_doc::LayerContent::Shape(left) = &st.doc.layer(shape).unwrap().content else { panic!("still a shape layer") };
    assert_eq!(anchors(&left.path, 0), (vec![[500.0, 500.0], [500.0, 400.0]], false), "the left edge stays");
    assert_eq!(steps(&app), n + 1, "one step");
}

/// #33084: every anchor of a Work Path of two lines is selected. The first line goes; the engine refuses to empty the
/// path with the second. The anchors the refusal left stay selected, so the person sees what is still there, and the
/// refusal is reported.
#[test]
fn a_refused_deletion_after_one_that_went_through_keeps_the_rest_selected() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 800, "height": 600, "background": "transparent"})).unwrap();
    app.sync_views();
    let lines = json!({"subpaths": [
        {"closed": false, "knots": [[100, 300], [300, 300]]},
        {"closed": false, "knots": [[400, 300], [600, 300]]},
    ]});
    app.run("path.set", json!({"path": lines})).unwrap();
    app.ui.tool = Tool::DirectSelection;
    marquee(&mut app, [50.0, 250.0], [650.0, 350.0]);
    assert_eq!(app.ui.direct_selection.anchors, vec![[0, 0], [0, 1], [1, 0], [1, 1]], "the marquee selects every anchor");
    let n = steps(&app);
    press(&mut app, egui::Key::Delete);
    let path = app.session.active().unwrap().doc.work_path.clone().unwrap();
    assert_eq!((path.subpaths.len(), anchors(&path, 0).0), (1, vec![[100.0, 300.0], [300.0, 300.0]]), "the second line went, the first stays");
    assert_eq!(steps(&app), n + 1, "one step for what went through");
    assert!(app.ui.status_error, "the refusal is reported: {}", app.ui.status);
    let ds = &app.ui.direct_selection;
    assert_eq!((&ds.anchors, &ds.shown), (&vec![[0, 0], [0, 1]], &Some(vec![0])), "the line that stays is still selected");
}

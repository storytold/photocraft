//! #790: paths can be reshaped after they're drawn, as in Photoshop: the Direct Selection tool
//! (A), and the Pen with ⌘/Ctrl (Direct Selection) or ⌥/Alt (Convert Point). #3204: Convert Point
//! is a tool of its own, in the Pen's flyout.

use craft::draw::ui::shape::VectorMode;
use egui::Modifiers;
use photocraft_doc::vector::Path;
use photocraft_geom::Point;
use serde_json::json;

use super::{PathRef, editing};
use crate::PhotocraftApp;
use crate::canvas::testing::{self, click};
use crate::state::Tool;

fn app(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 200, "height": 200})).unwrap();
    app.sync_views();
    app.ui.tool = tool;
    app
}

/// A square work path; knot 1 at (120, 40) is smooth with horizontal handles.
fn with_path(app: &mut PhotocraftApp) {
    let path = json!({"subpaths": [{"closed": true, "knots": [
        [40, 40],
        {"anchor": [120, 40], "in": [100, 40], "out": [140, 40], "smooth": true},
        [120, 120],
        [40, 120],
    ]}]});
    app.run("path.set", json!({"name": "work", "path": path})).unwrap();
}

fn work(app: &PhotocraftApp) -> Path {
    app.session.active().unwrap().doc.work_path.clone().unwrap()
}

fn anchor(app: &PhotocraftApp, k: usize) -> Point {
    work(app).subpaths[0].knots[k].anchor
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.entries().len()
}

/// The number of anchors of the Pen path being drawn, if one is.
fn draft_len(app: &PhotocraftApp) -> Option<usize> {
    app.ui.pen.as_ref().map(|p| p.draft.knots.len())
}

fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], mods: Modifiers) {
    testing::press(app, from, mods);
    let mid = [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0];
    testing::move_to(app, mid, mods);
    testing::move_to(app, to, mods);
    testing::release(app, to, mods);
}

#[test]
fn pen_draft_arrows_leave_unselected_anchors_and_undo_alone() {
    for mode in [VectorMode::Shape, VectorMode::Path] {
        let mut app = app(Tool::Pen);
        app.ui.tool_options.vector_mode = mode;
        for at in [[30.0, 30.0], [100.0, 80.0], [150.0, 140.0]] {
            click(&mut app, at, Modifiers::NONE);
        }
        let before = app.ui.pen.as_ref().unwrap().triples();
        let history = steps(&app);
        for mods in [Modifiers::COMMAND, Modifiers::COMMAND | Modifiers::SHIFT] {
            testing::key(&mut app, egui::Key::ArrowDown, mods);
            assert_eq!(app.ui.pen.as_ref().unwrap().triples(), before, "{mode:?} {mods:?}");
            assert_eq!(steps(&app), history);
        }
        testing::key(&mut app, egui::Key::Z, Modifiers::COMMAND);
        assert_eq!(draft_len(&app), Some(2), "{mode:?}: undo retracts one anchor and keeps drawing");
    }
}

#[test]
fn pen_draft_arrows_move_only_the_explicitly_picked_anchor() {
    for mode in [VectorMode::Path, VectorMode::Shape] {
        let mut app = app(Tool::Pen);
        app.ui.tool_options.vector_mode = mode;
        for at in [[30.0, 30.0], [100.0, 80.0], [150.0, 140.0]] {
            click(&mut app, at, Modifiers::NONE);
        }
        click(&mut app, [30.0, 30.0], Modifiers::COMMAND);
        let before = app.ui.pen.as_ref().unwrap().triples();
        testing::key(&mut app, egui::Key::ArrowDown, Modifiers::COMMAND);
        let after = app.ui.pen.as_ref().unwrap().triples();
        assert!(after[0][0][1] > before[0][0][1], "{mode:?}");
        assert_eq!(after[1..], before[1..], "{mode:?}");
    }
}

#[test]
fn pen_draft_visible_handles_still_drag_after_selecting_another_anchor() {
    for mode in [VectorMode::Path, VectorMode::Shape] {
        for (index, from) in [(1, [110.0, 80.0]), (2, [170.0, 140.0])] {
            let mut app = app(Tool::Pen);
            app.ui.tool_options.vector_mode = mode;
            click(&mut app, [30.0, 30.0], Modifiers::NONE);
            drag(&mut app, [90.0, 80.0], [110.0, 80.0], Modifiers::NONE);
            drag(&mut app, [150.0, 140.0], [170.0, 140.0], Modifiers::NONE);
            click(&mut app, [30.0, 30.0], Modifiers::COMMAND);
            let to = [from[0], from[1] + 20.0];
            drag(&mut app, from, to, Modifiers::COMMAND);
            let knots = app.ui.pen.as_ref().expect("still drawing after the handle drag").triples();
            assert_eq!(knots[index][2], to, "{mode:?}");
            assert_eq!(knots[0][0], [30.0, 30.0]);
        }
    }
}

#[test]
fn dragging_an_anchor_moves_it_in_one_undoable_step() {
    let mut app = app(Tool::DirectSelection);
    with_path(&mut app);
    let (before, n) = (work(&app), steps(&app));
    drag(&mut app, [40.5, 120.5], [50.5, 130.5], Modifiers::NONE);
    assert_eq!(anchor(&app, 3), Point::new(50.0, 130.0));
    assert_eq!(anchor(&app, 0), Point::new(40.0, 40.0), "only the dragged anchor moved");
    assert_eq!(steps(&app), n + 1, "one history step for the whole drag");
    assert_eq!((app.ui.direct_selection.target, app.ui.direct_selection.anchors.clone()), (Some(PathRef::Work), vec![[0, 3]]));
    assert!(app.session.undo());
    assert_eq!(work(&app), before);
}

#[test]
fn pen_with_command_ends_the_path_being_drawn_when_pressed_off_it() {
    let mut app = app(Tool::Pen);
    for p in [[30.0, 30.0], [90.0, 30.0]] {
        click(&mut app, p, Modifiers::NONE);
    }
    assert_eq!(draft_len(&app), Some(2));
    // ⌘-click (Ctrl-click off the Mac) on empty canvas: the path is finished, open.
    click(&mut app, [170.0, 170.0], Modifiers::COMMAND);
    assert!(app.ui.pen.is_none());
    assert_eq!(app.ui.tool, Tool::Pen, "the Pen stays the tool");
    assert!(!work(&app).subpaths[0].closed);
    // ⌘-drag then edits the finished path.
    drag(&mut app, [90.0, 30.0], [90.0, 70.0], Modifiers::COMMAND);
    assert_eq!(anchor(&app, 1), Point::new(90.0, 70.0));
    // Without ⌘ the Pen draws again.
    click(&mut app, [150.0, 150.0], Modifiers::NONE);
    assert_eq!(draft_len(&app), Some(1));
}

/// #4022: ⌘/Ctrl-dragging an anchor of the path being drawn moves it in place, and the Pen carries
/// on from its last anchor. #12890: the path being drawn is the Work Path, so the drag is a step of
/// its own, "Drag Anchor Point".
#[test]
fn pen_with_command_edits_the_path_being_drawn_in_place() {
    let mut app = app(Tool::Pen);
    for p in [[30.0, 30.0], [90.0, 30.0]] {
        click(&mut app, p, Modifiers::NONE);
    }
    let before = steps(&app);
    drag(&mut app, [90.0, 30.0], [90.0, 70.0], Modifiers::COMMAND);
    let pen = app.ui.pen.clone().expect("still drawing");
    let triples = pen.triples();
    assert_eq!(triples.len(), 2);
    assert_eq!(triples[1][0], [90.0, 70.0], "the anchor moved");
    assert_eq!(triples[0][0], [30.0, 30.0]);
    let drawing = work(&app);
    assert_eq!(drawing.subpaths[0].knots[1].anchor, Point::new(90.0, 70.0), "the Work Path is the path being drawn");
    assert_eq!(steps(&app), before + 1, "the drag is one step");
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Drag Anchor Point"));
    // Let go of ⌘: the next click adds an anchor after the moved one.
    click(&mut app, [150.0, 150.0], Modifiers::NONE);
    assert_eq!(draft_len(&app), Some(3));
    crate::vector_ui::pen_commit(&mut app, false);
    let wp = work(&app);
    assert_eq!(wp.subpaths[0].knots.len(), 3);
    assert_eq!(wp.subpaths[0].knots[1].anchor, Point::new(90.0, 70.0));
    assert_eq!(app.ui.direct_selection.target, None, "the Pen selection is gone with the Pen path");
}

#[test]
fn shape_layer_paths_are_edited_too() {
    let mut app = app(Tool::DirectSelection);
    let id = app.run("shape.create", json!({"kind": "rect", "rect": [20, 20, 60, 60], "fill": "#3070c0"})).unwrap()["layer"].as_u64().unwrap();
    // A live shape asks first (#13216, `live_shape_warning_tests`): this test is about the path edit
    // itself, so the layer starts converted.
    let path = app.run("shape.info", json!({"layer": id})).unwrap()["path"].clone();
    app.run("shape.edit", json!({"layer": id, "path": path})).unwrap();
    drag(&mut app, [80.0, 80.0], [100.0, 90.0], Modifiers::NONE);
    assert_eq!(app.ui.direct_selection.target, Some(PathRef::Layer(id)));
    let info = app.run("shape.info", json!({"layer": id})).unwrap();
    assert_eq!(info["path"]["subpaths"][0]["knots"][2]["anchor"], json!([100.0, 90.0]));
    let b: [i64; 4] = serde_json::from_value(info["bounds"].clone()).unwrap();
    assert!(b[0] + b[2] >= 100 && b[1] + b[3] >= 90, "the shape re-rendered: {b:?}");
}

#[test]
fn the_convert_point_tool_converts_points_without_a_modifier() {
    let mut app = app(Tool::ConvertPoint);
    with_path(&mut app);
    let n = steps(&app);
    click(&mut app, [120.0, 40.0], Modifiers::NONE);
    assert_eq!(work(&app).subpaths[0].knots[1], photocraft_doc::Knot::corner(120.0, 40.0), "a click makes a corner");
    assert_eq!(steps(&app), n + 1);
    assert_eq!(app.ui.direct_selection.anchors, vec![[0, 1]], "the converted anchor is selected");
    drag(&mut app, [40.0, 120.0], [40.0, 140.0], Modifiers::NONE);
    let k = work(&app).subpaths[0].knots[3];
    assert_eq!((k.in_ctrl, k.out_ctrl, k.smooth), (Point::new(40.0, 100.0), Point::new(40.0, 140.0), true), "a drag pulls out smooth handles");
    assert_eq!(steps(&app), n + 2, "one history step per press");
    assert_eq!(app.ui.direct_selection.anchors, vec![[0, 3]]);
    assert!(app.ui.pen.is_none(), "the tool never starts a pen path");
    assert_eq!(app.ui.tool, Tool::ConvertPoint);
    assert!(app.session.undo() && app.session.undo());
    assert!(work(&app).subpaths[0].knots[1].smooth, "undo restores the smooth point");
}

#[test]
fn the_curvature_pen_drags_an_anchor_of_the_active_path_without_a_modifier() {
    // As in Photoshop: with no path being drawn, pressing an anchor and dragging moves it.
    let mut app = app(Tool::CurvaturePen);
    with_path(&mut app);
    let (before, n) = (work(&app), steps(&app));
    drag(&mut app, [40.5, 120.5], [50.5, 130.5], Modifiers::NONE);
    assert_eq!(anchor(&app, 3), Point::new(50.0, 130.0));
    assert_eq!(anchor(&app, 0), Point::new(40.0, 40.0), "only the dragged anchor moved");
    assert_eq!(work(&app).subpaths.len(), 1, "no new path was started");
    assert!(app.ui.pen.is_none(), "nor is one being drawn");
    assert_eq!(steps(&app), n + 1, "one history step for the whole drag");
    assert!(app.session.undo());
    assert_eq!(work(&app), before);
}

#[test]
fn the_curvature_pen_off_an_anchor_still_draws_and_edits_its_own_path() {
    let mut app = app(Tool::CurvaturePen);
    with_path(&mut app);
    let before = work(&app);
    // A press on empty canvas starts a new path, as before (a segment would get an anchor).
    click(&mut app, [80.0, 170.0], Modifiers::NONE);
    click(&mut app, [170.0, 170.0], Modifiers::NONE);
    assert_eq!(draft_len(&app), Some(2));
    // While drawing, a press on an anchor of the path being drawn moves that one, not the work path's.
    drag(&mut app, [170.0, 170.0], [180.0, 160.0], Modifiers::NONE);
    assert_eq!(app.ui.pen.as_ref().and_then(|p| p.triples().get(1).map(|k| k[0])), Some([180.0, 160.0]));
    // Nothing is selected in the Paths panel, so the new path took the old one's place with its first anchor (#12752).
    assert_ne!(work(&app), before);
    assert_eq!((work(&app).subpaths.len(), anchor(&app, 1)), (1, Point::new(180.0, 160.0)));
}

#[test]
fn a_closed_curvature_pen_path_stays_editable_with_the_curvature_pen() {
    let mut app = app(Tool::CurvaturePen);
    app.ui.tool_options.vector_mode = VectorMode::Path;
    for p in [[40.0, 40.0], [160.0, 40.0], [100.0, 160.0], [40.0, 40.0]] {
        click(&mut app, p, Modifiers::NONE);
    }
    assert!(app.ui.pen.is_none(), "clicking the first anchor closed the path");
    assert!(work(&app).subpaths[0].closed);
    let n = steps(&app);
    testing::press(&mut app, [100.0, 160.0], Modifiers::NONE);
    testing::move_to(&mut app, [100.0, 180.0], Modifiers::NONE);
    testing::release(&mut app, [100.0, 180.0], Modifiers::NONE);
    assert_eq!((work(&app).subpaths.len(), steps(&app)), (1, n + 1));
    // The whole loop reflows through the moved anchor, as the Curvature Pen drew it.
    let pts = [[40.0, 40.0], [160.0, 40.0], [100.0, 180.0]];
    let want = photocraft_vector::edit::curvature_knots(&pts, &[false; 3], true);
    for (k, w) in work(&app).subpaths[0].knots.iter().zip(want) {
        assert_eq!([[k.anchor.x, k.anchor.y], [k.in_ctrl.x, k.in_ctrl.y], [k.out_ctrl.x, k.out_ctrl.y]], w);
    }
}

/// A Pen-drawn work path: a closed square of corners (40, 40)–(160, 160).
fn with_corner_square(app: &mut PhotocraftApp) {
    let path = json!({"subpaths": [{"closed": true, "knots": [[40, 40], [160, 40], [160, 160], [40, 160]]}]});
    app.run("path.set", json!({"name": "work", "path": path})).unwrap();
}

#[test]
fn the_curvature_pen_adds_an_anchor_on_a_segment_and_drags_it_in_one_step() {
    let mut app = app(Tool::CurvaturePen);
    with_corner_square(&mut app);
    let n = steps(&app);
    // A press on the top edge adds an anchor there; the drag pulls it up.
    drag(&mut app, [100.0, 40.0], [100.0, 10.0], Modifiers::NONE);
    let sp = &work(&app).subpaths[0];
    assert_eq!(sp.knots.len(), 5, "one anchor added");
    assert_eq!(sp.knots[1].anchor, Point::new(100.0, 10.0));
    assert!(app.ui.pen.is_none(), "no new path was started");
    assert_eq!(steps(&app), n + 1, "adding and dragging the anchor is one history step");
    assert!(app.session.undo());
    assert_eq!(work(&app).subpaths[0].knots.len(), 4);
    // A click on a segment just adds the anchor.
    click(&mut app, [160.0, 100.0], Modifiers::NONE);
    assert_eq!(work(&app).subpaths[0].knots.len(), 5);
}

/// The real canvas: a Curvature Pen double-click on a Pen corner of the active path rounds it.
#[test]
fn a_curvature_pen_double_click_through_the_canvas_rounds_a_corner() {
    use egui::{PointerButton, vec2};
    use egui_kittest::Harness;
    let mut app = app(Tool::CurvaturePen);
    with_corner_square(&mut app);
    app.ui.extras.rulers = false;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1000.0, 700.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    h.run_steps(4);
    let v = &mut h.state_mut().ui.views[0];
    v.zoom = 1.0;
    v.center = [100.0, 100.0];
    v.clear_pending();
    h.run_steps(2);
    let p = testing::to_screen(h.state_mut(), [160.0, 40.0]);
    for _ in 0..2 {
        h.event(egui::Event::PointerMoved(p));
        h.run_steps(1);
        for down in [true, false] {
            h.event(egui::Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: down, modifiers: Modifiers::NONE });
            h.run_steps(1);
        }
    }
    h.run_steps(1);
    let k = work(h.state()).subpaths[0].knots[1];
    assert!(k.smooth && k.in_ctrl != k.anchor, "the double-clicked corner is smooth: {k:?}");
    assert!(h.state().ui.pen.is_none(), "and no path was started");
}

/// Type on the open work path (100,20)–(100,180), its layer id. The text's range ends short of the
/// last anchor: a marker on an anchor takes the drag instead (see `type_path_placement`).
pub(super) fn type_on_a_path(app: &mut PhotocraftApp) -> u64 {
    app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": false, "knots": [[100, 20], [100, 180]]}]}})).unwrap();
    let id = app.run("type.create", json!({"x": 20, "y": 70, "text": "On a path", "size": 24})).unwrap()["layer"].as_u64().unwrap();
    app.run("type.attachToPath", json!({})).unwrap();
    app.run("type.setPathPlacement", json!({"end": 120})).unwrap();
    id
}

/// #9114: with type on a path selected, Direct Selection reshapes the type's own path (in front of
/// the work path it was made from) and the type follows, in one undoable step. The text's range
/// ends short of the last anchor: a marker on an anchor takes the drag instead (see
/// `type_path_placement`).
#[test]
fn dragging_an_anchor_of_type_on_a_path_moves_the_type() {
    let mut app = app(Tool::DirectSelection);
    let id = type_on_a_path(&mut app);
    let type_path = |app: &PhotocraftApp| match &app.session.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap().content {
        photocraft_doc::LayerContent::Text(t) => photocraft_engine::type_extra_cmds::type_path(t).unwrap(),
        _ => panic!("not a type layer"),
    };
    let n = steps(&app);
    drag(&mut app, [100.2, 180.2], [160.2, 180.2], Modifiers::NONE);
    assert_eq!(app.ui.direct_selection.target, Some(PathRef::TypePath(id)), "the type path, in front of the work path");
    let end = type_path(&app).subpaths[0].knots[1].anchor;
    assert!((end.x - 160.0).abs() < 1e-6 && (end.y - 180.0).abs() < 1e-6, "{end:?}");
    assert_eq!(work(&app).subpaths[0].knots[1].anchor, Point::new(100.0, 180.0), "the work path stays");
    assert_eq!(steps(&app), n + 1);
    assert!(app.session.undo());
    assert_eq!(type_path(&app).subpaths[0].knots[1].anchor.x.round(), 100.0);
}

/// #9114: with a type-on-a-path layer's vector mask targeted, Direct Selection edits the mask, not
/// the Type Path; untargeted, it edits the Type Path and the mask stays.
#[test]
fn a_targeted_vector_mask_on_type_on_a_path_is_edited_not_the_type_path() {
    let mut app = app(Tool::DirectSelection);
    let id = type_on_a_path(&mut app);
    let rect = json!({"subpaths": [{"closed": true, "knots": [[20, 20], [180, 20], [180, 160], [20, 160]]}]});
    app.run("layer.vectorMask.add", json!({"layer": id, "path": rect})).unwrap();
    app.ui.vector_mask_target = true;
    let layer = |app: &PhotocraftApp| app.session.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap().clone();
    let type_path = |app: &PhotocraftApp| match &layer(app).content {
        photocraft_doc::LayerContent::Text(t) => photocraft_engine::type_extra_cmds::type_path(t).unwrap(),
        _ => panic!("not a type layer"),
    };
    let before = type_path(&app);
    drag(&mut app, [20.2, 20.2], [40.2, 30.2], Modifiers::NONE);
    assert_eq!(app.ui.direct_selection.target, Some(PathRef::Layer(id)));
    assert_eq!(layer(&app).vector_mask.unwrap().path.subpaths[0].knots[0].anchor, Point::new(40.0, 30.0), "the mask's corner moved");
    assert_eq!(type_path(&app), before, "the Type Path stays");
    // With the mask no longer targeted, the Type Path is in front again and the mask stays.
    app.ui.vector_mask_target = false;
    drag(&mut app, [100.2, 180.2], [160.2, 180.2], Modifiers::NONE);
    assert_eq!(app.ui.direct_selection.target, Some(PathRef::TypePath(id)));
    assert!((type_path(&app).subpaths[0].knots[1].anchor.x - 160.0).abs() < 1e-6);
    assert_eq!(layer(&app).vector_mask.unwrap().path.subpaths[0].knots[0].anchor, Point::new(40.0, 30.0));
}

/// #12313: area type made from the selected work path has a Type Path too, in front of that work
/// path. Direct Selection reshapes it and the text wraps inside the new shape, in one undoable
/// step; the work path stays.
#[test]
fn dragging_an_anchor_of_area_type_reshapes_its_area() {
    let mut app = app(Tool::DirectSelection);
    with_path(&mut app);
    app.ui.selected_path = Some("work".into());
    let id = app.run("type.create", json!({"x": 50, "y": 60, "text": "Text in a shape", "size": 12})).unwrap()["layer"].as_u64().unwrap();
    app.run("type.fillPath", json!({})).unwrap();
    let area = |app: &PhotocraftApp| match &app.session.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap().content {
        photocraft_doc::LayerContent::Text(t) => {
            assert!(matches!(t.shape, photocraft_doc::text::TextShape::Area { .. }), "still area type");
            photocraft_engine::type_extra_cmds::type_path(t).expect("area type has a Type Path")
        }
        _ => panic!("not a type layer"),
    };
    let n = steps(&app);
    drag(&mut app, [40.2, 120.2], [20.2, 160.2], Modifiers::NONE);
    assert_eq!(app.ui.direct_selection.target, Some(PathRef::TypePath(id)), "the Type Path, in front of the work path");
    let corner = area(&app).subpaths[0].knots[3].anchor;
    assert!((corner.x - 20.0).abs() < 1e-6 && (corner.y - 160.0).abs() < 1e-6, "{corner:?}");
    assert_eq!(anchor(&app, 3), Point::new(40.0, 120.0), "the work path stays");
    assert_eq!(steps(&app), n + 1);
    assert!(app.session.undo());
    assert_eq!(area(&app).subpaths[0].knots[3].anchor.y.round(), 120.0);
}

fn save_path(app: &mut PhotocraftApp) {
    let path = photocraft_engine::vector_cmds::path_json(&work(app));
    app.run("path.set", json!({"name": "Saved", "path": path})).unwrap();
}

fn saved(app: &PhotocraftApp) -> Path {
    app.session.active().unwrap().doc.paths.iter().find(|path| path.name == "Saved").unwrap().path.clone()
}

#[test]
fn selected_saved_and_work_paths_win_overlapping_shape_hits() {
    for name in ["Saved", "work"] {
        let mut app = app(Tool::DirectSelection);
        app.ui.extras.snap = false; // This case isolates hit priority and exact anchor movement.
        let id = app.run("shape.create", json!({"kind":"rect", "rect":[40,40,80,80]})).unwrap()["layer"].as_u64().unwrap();
        with_path(&mut app);
        save_path(&mut app);
        app.ui.selected_path = Some(name.into());
        let (before_work, before_saved, n) = (work(&app), saved(&app), steps(&app));
        let before_shape = app.run("shape.info", json!({"layer":id})).unwrap()["path"].clone();
        drag(&mut app, [40.0, 120.0], [55.0, 130.0], Modifiers::NONE);
        let (actual, unchanged, target) = if name == "Saved" { (saved(&app), work(&app), PathRef::Saved(0)) } else { (work(&app), saved(&app), PathRef::Work) };
        assert_eq!(actual.subpaths[0].knots[3].anchor, Point::new(55.0, 130.0));
        assert_eq!(unchanged, if name == "Saved" { before_work.clone() } else { before_saved.clone() });
        assert_eq!(app.ui.direct_selection.target.as_ref(), Some(&target));
        assert_eq!(steps(&app), n + 1);
        assert_eq!(app.run("shape.info", json!({"layer":id})).unwrap()["path"], before_shape);
        assert!(app.session.undo());
        assert_eq!(work(&app), before_work);
        assert_eq!(saved(&app), before_saved);
        app.sync_views();
        assert!(app.ui.direct_selection.anchors.is_empty(), "undo invalidates runtime anchor ownership");
    }
}

/// ⌘ presses an anchor of the work path and moves it, which leaves an edit in flight.
fn start_command_drag(app: &mut PhotocraftApp) {
    testing::press(app, [40.0, 120.0], Modifiers::COMMAND);
    testing::move_to(app, [50.0, 130.0], Modifiers::COMMAND);
    assert!(editing(app));
}

/// What a drag the app already cancelled still delivers: a move and a release, which change nothing.
fn consume_stale_drag(app: &mut PhotocraftApp) {
    testing::move_to(app, [60.0, 140.0], Modifiers::NONE);
    testing::release(app, [60.0, 140.0], Modifiers::NONE);
    assert!(!editing(app));
    assert!(app.ui.direct_selection.anchors.is_empty());
}

#[test]
fn direct_selection_cannot_apply_to_another_document_or_a_reopened_identity() {
    for reopen in [false, true] {
        let mut app = app(Tool::Pen);
        with_path(&mut app);
        let source = app.session.active().unwrap().doc.clone();
        let revision = app.session.active().unwrap().revision;
        start_command_drag(&mut app);
        if reopen {
            app.session.close(0).unwrap();
        }
        app.session.add_document((*source).clone(), None);
        app.session.active_mut().unwrap().revision = revision;
        let (before, n) = (work(&app), steps(&app));
        if !reopen {
            assert_ne!(source.id, app.session.active().unwrap().doc.id);
        } else {
            assert_eq!(source.id, app.session.active().unwrap().doc.id, "a reopened document may preserve its ID");
        }
        // The frame hook may cancel before the old pointer event arrives.
        app.sync_views();
        consume_stale_drag(&mut app);
        assert_eq!(work(&app), before);
        assert_eq!(steps(&app), n);
        assert!(app.ui.pen.is_none(), "an old release must not start a new Pen draft");
        if !reopen {
            assert_eq!(app.session.documents()[0].doc.work_path.as_ref(), source.work_path.as_ref());
        }
    }
}

#[test]
fn layer_path_and_tool_changes_cancel_the_owned_edit() {
    for change in ["layer", "path", "vectorMask", "tool"] {
        let mut app = app(Tool::Pen);
        with_path(&mut app);
        save_path(&mut app);
        let first = app.session.active().unwrap().active_layer.unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        let second = app.session.active().unwrap().active_layer.unwrap();
        app.run("layer.select", json!({"layer":first.0})).unwrap();
        start_command_drag(&mut app);
        match change {
            "layer" => {
                app.session.execute("layer.select", json!({"layer":second.0})).unwrap();
            }
            "path" => app.ui.selected_path = Some("Saved".into()),
            "vectorMask" => app.ui.vector_mask_target = true,
            "tool" => app.ui.tool = Tool::Brush,
            _ => panic!("unknown target-change fixture: {change}"),
        }
        let (before_work, before_saved, n) = (work(&app), saved(&app), steps(&app));
        consume_stale_drag(&mut app);
        assert_eq!(work(&app), before_work, "{change}");
        assert_eq!(saved(&app), before_saved, "{change}");
        assert_eq!(steps(&app), n, "{change}");
        assert!(app.ui.pen.is_none());
    }
}

#[test]
fn serialized_anchor_selection_has_no_runtime_ownership_and_is_not_restored() {
    let mut app = app(Tool::DirectSelection);
    with_path(&mut app);
    click(&mut app, [40.0, 120.0], Modifiers::NONE);
    let serialized = serde_json::to_value(&app.ui.direct_selection).unwrap();
    assert!(serialized.get("owner").is_none());
    app.ui.direct_selection = serde_json::from_value(serialized).unwrap();
    assert!(app.ui.direct_selection.owner.is_none());
    super::cancel_stale(&mut app);
    assert!(app.ui.direct_selection.anchors.is_empty());
    assert!(app.ui.direct_selection.target.is_none());
}

#[test]
fn command_drag_after_failed_pen_commit_preserves_draft_and_existing_work_path() {
    let mut app = app(Tool::Pen);
    with_path(&mut app);
    app.ui.extras.snap = false;
    for p in [[20.0, 20.0], [40.0, 120.0]] {
        click(&mut app, p, Modifiers::NONE);
    }
    // A press cannot reach a point outside the canvas, so the draft's first anchor is moved there directly: the
    // engine refuses a path with it.
    let far = craft::behavior::kurbo::Point::new(1e40, 0.0);
    let first = &mut app.ui.pen.as_mut().unwrap().draft.knots[0];
    (first.anchor, first.in_ctrl, first.out_ctrl) = (far, far, far);
    let before_draft = app.ui.pen.as_ref().unwrap().triples();
    let (before_work, n, revision) = (work(&app), steps(&app), app.session.active().unwrap().revision);
    // ⌘ off the draft ends it (a press on it would edit it in place, #4022); here that fails.
    testing::press(&mut app, [40.0, 40.0], Modifiers::COMMAND);
    assert!(app.ui.pen.as_ref().unwrap().commit_failed);
    assert!(!editing(&app), "the press must not go on to edit the old work path");
    testing::move_to(&mut app, [60.0, 140.0], Modifiers::COMMAND);
    testing::release(&mut app, [60.0, 140.0], Modifiers::COMMAND);
    assert_eq!(app.ui.pen.as_ref().unwrap().triples(), before_draft);
    assert_eq!(work(&app), before_work);
    assert_eq!(steps(&app), n);
    assert_eq!(app.session.active().unwrap().revision, revision);
    assert!(app.ui.status_error);
    assert!(!editing(&app));
}

#[test]
fn the_convert_point_tool_edits_selected_saved_paths_without_changing_the_work_path() {
    let mut app = app(Tool::ConvertPoint);
    with_path(&mut app);
    save_path(&mut app);
    app.ui.selected_path = Some("Saved".into());
    let (before_work, before_saved, n) = (work(&app), saved(&app), steps(&app));
    click(&mut app, [120.0, 40.0], Modifiers::NONE);
    assert_eq!(saved(&app).subpaths[0].knots[1], photocraft_doc::Knot::corner(120.0, 40.0));
    assert_eq!(work(&app), before_work);
    assert_eq!(steps(&app), n + 1);
    assert_eq!(app.ui.direct_selection.target, Some(PathRef::Saved(0)));
    assert!(app.session.undo());
    assert_eq!(saved(&app), before_saved);
}

#[test]
fn pen_with_command_drag_on_a_visible_handle_keeps_drawing() {
    for mode in [VectorMode::Path, VectorMode::Shape] {
        for (index, side, from) in [(1, 2, [130.0, 80.0]), (1, 1, [70.0, 80.0]), (0, 2, [50.0, 30.0])] {
            let mut app = app(Tool::Pen);
            app.ui.tool_options.vector_mode = mode;
            drag(&mut app, [30.0, 30.0], [50.0, 30.0], Modifiers::NONE);
            drag(&mut app, [100.0, 80.0], [130.0, 80.0], Modifiers::NONE);
            let to = [from[0], from[1] + 25.0];
            drag(&mut app, from, to, Modifiers::COMMAND);
            click(&mut app, [160.0, 150.0], Modifiers::NONE);
            let knots = app.ui.pen.as_ref().expect("still drawing").triples();
            assert_eq!(knots.len(), 3, "{mode:?} from {from:?}");
            assert_eq!(knots[index][side], to);
            assert_eq!(knots[2][0], [160.0, 150.0]);
        }
    }
}

#[test]
fn pen_shift_drag_moves_only_the_pressed_anchor() {
    for mode in [VectorMode::Path, VectorMode::Shape] {
        for index in [0, 1] {
            let mut app = app(Tool::Pen);
            app.ui.tool_options.vector_mode = mode;
            drag(&mut app, [30.0, 30.0], [50.0, 30.0], Modifiers::NONE);
            drag(&mut app, [100.0, 80.0], [130.0, 80.0], Modifiers::NONE);
            let anchors = [[30.0, 30.0], [100.0, 80.0]];
            let from = anchors[index];
            let to = [from[0], from[1] + 40.0];
            drag(&mut app, from, to, Modifiers::COMMAND | Modifiers::SHIFT);
            let knots = app.ui.pen.as_ref().unwrap().triples();
            assert_eq!(knots[index][0], to, "{mode:?}");
            assert_eq!(knots[1 - index][0], anchors[1 - index], "{mode:?}");
        }
    }
}

#[test]
fn pen_shift_drag_on_a_visible_handle_keeps_drawing_without_selecting_the_endpoint() {
    for mode in [VectorMode::Path, VectorMode::Shape] {
        let mut app = app(Tool::Pen);
        app.ui.tool_options.vector_mode = mode;
        drag(&mut app, [30.0, 30.0], [50.0, 30.0], Modifiers::NONE);
        drag(&mut app, [100.0, 80.0], [130.0, 80.0], Modifiers::NONE);
        drag(&mut app, [130.0, 80.0], [130.0, 105.0], Modifiers::COMMAND | Modifiers::SHIFT);
        let knots = app.ui.pen.as_ref().expect("still drawing").triples();
        assert_eq!(knots.len(), 2, "{mode:?}");
        assert_ne!(knots[1][2], [130.0, 80.0], "{mode:?}: Shift turns the handle");
        assert_eq!(knots[1][0], [100.0, 80.0], "{mode:?}");
    }
}

#[test]
fn pen_can_drag_a_new_handle_after_bending_a_segment() {
    let mut app = app(Tool::Pen);
    app.ui.tool_options.vector_mode = VectorMode::Path;
    drag(&mut app, [30.0, 30.0], [50.0, 30.0], Modifiers::NONE);
    drag(&mut app, [100.0, 80.0], [130.0, 80.0], Modifiers::NONE);
    drag(&mut app, [61.0, 55.0], [61.0, 75.0], Modifiers::COMMAND);
    assert!(app.ui.direct_selection.segment.is_some());
    drag(&mut app, [140.0, 130.0], [170.0, 130.0], Modifiers::NONE);
    drag(&mut app, [170.0, 130.0], [170.0, 155.0], Modifiers::COMMAND);
    assert_eq!(app.ui.pen.as_ref().expect("still drawing").triples()[2][2], [170.0, 155.0]);
}

#[test]
fn pen_command_click_on_the_last_anchor_selects_it_for_a_following_shift_gesture() {
    for mode in [VectorMode::Path, VectorMode::Shape] {
        let draw = |mode| {
            let mut app = app(Tool::Pen);
            app.ui.tool_options.vector_mode = mode;
            drag(&mut app, [30.0, 30.0], [50.0, 30.0], Modifiers::NONE);
            drag(&mut app, [100.0, 80.0], [130.0, 80.0], Modifiers::NONE);
            click(&mut app, [100.0, 80.0], Modifiers::COMMAND);
            app
        };
        let mut app = draw(mode);
        assert_eq!(app.ui.direct_selection.anchors, vec![[0, 1]], "{mode:?}");
        drag(&mut app, [30.0, 30.0], [30.0, 60.0], Modifiers::COMMAND | Modifiers::SHIFT);
        let knots = app.ui.pen.as_ref().expect("still drawing").triples();
        assert_eq!(knots[0][0], [30.0, 60.0], "{mode:?}");
        assert_eq!(knots[1][0], [100.0, 110.0], "{mode:?}");

        let mut app = draw(mode);
        drag(&mut app, [130.0, 80.0], [130.0, 105.0], Modifiers::COMMAND | Modifiers::SHIFT);
        let knots = app.ui.pen.as_ref().expect("still drawing").triples();
        assert_eq!(knots.len(), 2, "{mode:?}");
        assert_ne!(knots[1][2], [130.0, 80.0], "{mode:?}: Shift turns the handle");
    }
}

#[test]
fn pen_endpoint_press_belongs_to_the_frontmost_surface() {
    use egui::{Event, PointerButton, vec2};
    use egui_kittest::Harness;
    for (covered, quick) in [(true, false), (false, false), (true, true), (false, true)] {
        let mut app = app(Tool::Pen);
        app.ui.tool_options.vector_mode = VectorMode::Path;
        drag(&mut app, [30.0, 30.0], [50.0, 30.0], Modifiers::NONE);
        drag(&mut app, [100.0, 80.0], [130.0, 80.0], Modifiers::NONE);
        let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1000.0, 700.0)).build_ui_state(
            move |ui, app: &mut Box<PhotocraftApp>| {
                egui::CentralPanel::default().show(ui, |ui| testing::document_area(app, ui));
                if covered {
                    let pos = testing::to_screen(app, [100.0, 80.0]);
                    egui::Area::new(egui::Id::unique("pen-endpoint-cover")).order(egui::Order::Foreground).fixed_pos(pos - vec2(20.0, 20.0)).show(
                        ui.ctx(),
                        |ui| {
                            ui.allocate_response(vec2(40.0, 40.0), egui::Sense::click());
                        },
                    );
                }
            },
            app,
        );
        h.run_steps(4);
        let pos = testing::to_screen(h.state(), [100.0, 80.0]);
        h.event(Event::ModifiersChanged(Modifiers::COMMAND));
        h.event(Event::PointerMoved(pos));
        h.run_steps(2);
        assert!(h.state().ui.direct_selection.anchors.is_empty());
        let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::COMMAND };
        h.input_mut().events.push(button(true));
        if quick {
            h.input_mut().events.push(button(false));
        }
        h.run_steps(1);
        let expected = if covered { vec![] } else { vec![[0, 1]] };
        assert_eq!(h.state().ui.direct_selection.anchors, expected, "covered={covered}, quick={quick}");
    }
}

#[test]
fn pen_command_drag_on_a_visible_handle_survives_a_key_press() {
    for mode in [VectorMode::Path, VectorMode::Shape] {
        for key in [egui::Key::Space, egui::Key::ArrowDown] {
            let mut app = app(Tool::Pen);
            app.ui.tool_options.vector_mode = mode;
            click(&mut app, [30.0, 30.0], Modifiers::NONE);
            drag(&mut app, [90.0, 80.0], [110.0, 80.0], Modifiers::NONE);
            drag(&mut app, [150.0, 140.0], [170.0, 140.0], Modifiers::NONE);
            let before = app.ui.pen.as_ref().unwrap().triples();
            let to = [170.0, 165.0];
            testing::press(&mut app, [170.0, 140.0], Modifiers::COMMAND);
            testing::move_to(&mut app, [170.0, 150.0], Modifiers::COMMAND);
            testing::key(&mut app, key, Modifiers::COMMAND);
            testing::move_to(&mut app, to, Modifiers::COMMAND);
            testing::release(&mut app, to, Modifiers::COMMAND);
            let knots = app.ui.pen.as_ref().expect("still drawing").triples();
            assert_eq!(knots[2][2], to, "{mode:?} {key:?}");
            assert_eq!(knots[2][0], before[2][0], "{mode:?} {key:?}: the anchor stays");
        }
    }
}

#[test]
fn pen_command_drag_on_a_visible_handle_survives_a_key_in_the_release_pass() {
    use egui::{Event, PointerButton, vec2};
    use egui_kittest::Harness;
    for mode in [VectorMode::Path, VectorMode::Shape] {
        for repeat in [false, true] {
            let mut app = app(Tool::Pen);
            app.ui.tool_options.vector_mode = mode;
            click(&mut app, [30.0, 30.0], Modifiers::NONE);
            drag(&mut app, [90.0, 80.0], [110.0, 80.0], Modifiers::NONE);
            drag(&mut app, [150.0, 140.0], [170.0, 140.0], Modifiers::NONE);
            let before = app.ui.pen.as_ref().unwrap().triples();
            let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1000.0, 700.0)).build_ui_state(
                move |ui, app: &mut Box<PhotocraftApp>| {
                    egui::CentralPanel::default().show(ui, |ui| testing::document_area(app, ui));
                },
                app,
            );
            h.run_steps(4);
            let from = testing::to_screen(h.state(), [170.0, 140.0]);
            let to = testing::to_screen(h.state(), [170.0, 165.0]);
            let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::COMMAND };
            h.event(Event::ModifiersChanged(Modifiers::COMMAND));
            h.event(Event::PointerMoved(from));
            h.run_steps(2);
            h.input_mut().events.push(button(from, true));
            h.run_steps(1);
            h.event(Event::PointerMoved((from + to.to_vec2()) / 2.0));
            h.run_steps(2);
            h.event(Event::PointerMoved(to));
            h.run_steps(2);
            let key = Event::Key { key: egui::Key::Space, physical_key: None, pressed: true, repeat, modifiers: Modifiers::COMMAND };
            h.input_mut().events.push(key);
            h.input_mut().events.push(button(to, false));
            h.run_steps(1);
            h.run_steps(2);
            let knots = h.state().ui.pen.as_ref().expect("still drawing").triples();
            assert_eq!(knots[2][2], [170.0, 165.0], "{mode:?} repeat={repeat}");
            assert_eq!(knots[2][0], before[2][0], "{mode:?} repeat={repeat}: the anchor stays");
        }
    }
}

/// How many times the overlay of `app`'s active document holds an anchor at `at`, over all its paths.
fn anchors_at(app: &PhotocraftApp, at: [f64; 2]) -> usize {
    let doc = app.session.active().unwrap().doc.id;
    crate::vector_ui::overlay::overlay_paths(app, doc)
        .iter()
        .flat_map(|(_, path, _)| path.subpaths.iter().flat_map(|sub| sub.knots.iter()))
        .filter(|knot| (knot.anchor.x - at[0]).abs() < 1e-9 && (knot.anchor.y - at[1]).abs() < 1e-9)
        .count()
}

/// Direct Selection picked while the Pen's path is still open: the Work Path already holds that path's subpath
/// (#12890), and the overlay showed it twice, the Work Path's copy and the draft, so a drag of the draft left the old
/// outline beside the moved one. The subpath now shows once, as the draft; the Work Path's other subpath still shows.
#[test]
fn the_open_pen_path_shows_once_under_direct_selection() {
    let mut app = app(Tool::Pen);
    app.ui.tool_options.vector_mode = craft::draw::ui::shape::VectorMode::Path;
    for at in [[20.0, 20.0], [120.0, 20.0]] {
        click(&mut app, at, Modifiers::NONE);
    }
    testing::key(&mut app, egui::Key::Escape, Modifiers::NONE);
    for at in [[30.0, 100.0], [150.0, 100.0], [150.0, 160.0]] {
        click(&mut app, at, Modifiers::NONE);
    }
    assert_eq!(work(&app).subpaths.len(), 2, "the open path is the Work Path's second subpath");
    app.ui.group_tools = vec![Tool::DirectSelection];
    testing::key(&mut app, egui::Key::A, Modifiers::NONE);
    assert_eq!(app.ui.tool, Tool::DirectSelection);
    assert!(app.ui.pen.is_some(), "the path is still open");
    for at in [[30.0, 100.0], [150.0, 100.0], [150.0, 160.0]] {
        assert_eq!(anchors_at(&app, at), 1, "the open path's anchor at {at:?} shows once");
    }
    for at in [[20.0, 20.0], [120.0, 20.0]] {
        assert_eq!(anchors_at(&app, at), 1, "the finished subpath's anchor at {at:?} still shows");
    }
    // A drag of the draft's anchor edits the draft, and the Work Path follows on release.
    drag(&mut app, [150.0, 100.0], [170.0, 90.0], Modifiers::NONE);
    assert_eq!(work(&app).subpaths[1].knots[1].anchor, Point::new(170.0, 90.0), "{:?}", work(&app));
    assert_eq!(work(&app).subpaths[0].knots[1].anchor, Point::new(120.0, 20.0));
}

/// #33489: a click on another layer's shape, on its path or inside it, makes that layer active without a History step and
/// takes over from a targeted saved path. Empty canvas, a marquee and a drag keep the active layer.
#[test]
fn a_click_on_another_layers_shape_makes_its_layer_active() {
    let mut app = app(Tool::DirectSelection);
    let shape = |app: &mut PhotocraftApp, x: f64| {
        app.run("shape.create", json!({"kind": "rect", "rect": [x, 20, 60, 60], "fill": "#000000"})).unwrap();
        app.session.active().unwrap().active_layer.unwrap()
    };
    let (left, right) = (shape(&mut app, 20.0), shape(&mut app, 120.0));
    app.run("path.set", json!({"name": "Saved", "path": {"subpaths": [{"knots": [[20, 150], [180, 150]]}]}})).unwrap();
    app.ui.selected_path = Some("Saved".into());
    let active = |app: &PhotocraftApp| app.session.active().unwrap().active_layer;
    let n = steps(&app);

    app.ui.tool_options.path_select_all_layers = false;
    click(&mut app, [20.0, 40.0], Modifiers::NONE);
    assert_eq!(active(&app), Some(right), "Select: Active Layers");
    app.ui.tool_options.path_select_all_layers = true;
    click(&mut app, [20.0, 40.0], Modifiers::NONE);
    assert_eq!(active(&app), Some(left), "on the side of the shape");
    assert_eq!(app.ui.selected_path, None, "the shape's path is the target now");
    assert_eq!(app.ui.direct_selection.target, Some(PathRef::Layer(left.0)));
    assert!(app.ui.direct_selection.segment.is_some() && super::still_valid(&app, &app.ui.direct_selection), "the clicked segment stays selected");

    click(&mut app, [150.0, 50.0], Modifiers::NONE);
    assert_eq!(active(&app), Some(right), "inside the shape");
    click(&mut app, [100.0, 110.0], Modifiers::NONE);
    assert_eq!(active(&app), Some(right), "empty canvas");

    drag(&mut app, [10.0, 10.0], [30.0, 30.0], Modifiers::NONE);
    assert_eq!((app.ui.direct_selection.target, active(&app)), (Some(PathRef::Layer(left.0)), Some(right)), "a marquee");
    click(&mut app, [20.0, 20.0], Modifiers::NONE);
    assert_eq!(active(&app), Some(left), "an anchor that is selected already");
    assert_eq!(app.ui.direct_selection.anchors, [[0, 0]], "and stays selected");
    assert_eq!(steps(&app), n, "no History step");

    app.run("path.moveAnchors", json!({"name": "layer", "layer": right.0, "anchors": [[0, 0]], "move": [0, 5]})).unwrap();
    let n = steps(&app);
    drag(&mut app, [180.0, 20.0], [190.0, 10.0], Modifiers::NONE);
    assert_eq!((steps(&app), active(&app)), (n + 1, Some(left)), "a drag edits the shape: {}", app.ui.status);
}

mod delete_key_several_paths_tests;

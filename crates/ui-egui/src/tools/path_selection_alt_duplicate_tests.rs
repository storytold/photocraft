//! #13280: Path Selection's ⌥-drag on a component appends a copy of it, moved by the drag, to the same path (a shape
//! layer's copy stays in that layer), selects the copy and leaves the source alone: one History step "Duplicate Paths".
//! Measured in the reference on "Path 1" (square A 100,300-300,500 and triangle B, both Exclude): ⌥-dragging A by
//! (+50,+30) adds sub 2 at 150,330-350,530 with Exclude. On a rectangle shape layer (550,50-750,200) ⌥-dragging by
//! (+50,+50) adds the copy at 600,100-800,250 with Combine, in the same layer. A plain drag still moves; ⌥⇧ (not
//! measured) keeps today's move.

use egui::Modifiers;
use photocraft_doc::vector::{Path, PathOp};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::direct_select::PathRef;
use crate::state::Tool;

const SQUARE: [[i32; 2]; 4] = [[100, 300], [300, 300], [300, 500], [100, 500]];
const TRIANGLE: [[i32; 2]; 3] = [[400, 300], [600, 300], [500, 500]];
const ALT: Modifiers = Modifiers { alt: true, ..Modifiers::NONE };

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::PathSelection;
    // Measured offsets: View › Snap To would pull the dragged outline onto the canvas's guides.
    app.ui.extras.snap = false;
    app
}

/// The issue's "Path 1": square A and triangle B, both Exclude Overlapping Shapes.
fn path_1() -> serde_json::Value {
    json!({"subpaths": [
        {"closed": true, "op": "exclude", "knots": SQUARE},
        {"closed": true, "op": "exclude", "knots": TRIANGLE},
    ]})
}

fn saved(app: &PhotocraftApp) -> Path {
    app.session.active().unwrap().doc.paths[0].path.clone()
}

fn anchors(path: &Path, sub: usize) -> Vec<[f64; 2]> {
    path.subpaths[sub].knots.iter().map(|k| [k.anchor.x, k.anchor.y]).collect()
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.entries().len()
}

fn last_step(app: &PhotocraftApp) -> Option<String> {
    app.session.active().unwrap().history.entries().last().map(ToString::to_string)
}

fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], mods: Modifiers) {
    testing::press(app, from, mods);
    let mid = [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0];
    testing::move_to(app, mid, mods);
    testing::move_to(app, to, mods);
    testing::release(app, to, mods);
}

fn selected_anchors(sub: usize, knots: usize) -> Vec<[usize; 2]> {
    (0..knots).map(|k| [sub, k]).collect()
}

fn with_path_1(app: &mut PhotocraftApp) {
    app.run("path.set", json!({"name": "Path 1", "path": path_1()})).unwrap();
    app.ui.selected_path = Some("Path 1".into());
}

#[test]
fn alt_drag_duplicates_a_component_of_a_saved_path() {
    let mut app = app();
    with_path_1(&mut app);
    let (before, n) = (saved(&app), steps(&app));
    drag(&mut app, [200.0, 400.0], [250.0, 430.0], ALT);
    let after = saved(&app);
    assert_eq!(after.subpaths.len(), 3, "a copy was appended");
    assert_eq!(after.subpaths[..2], before.subpaths[..], "A and B stay where they were");
    assert_eq!(anchors(&after, 2), vec![[150.0, 330.0], [350.0, 330.0], [350.0, 530.0], [150.0, 530.0]]);
    assert_eq!(after.subpaths[2].op, PathOp::Exclude, "the copy keeps A's operation");
    assert_eq!(steps(&app), n + 1, "one History step");
    assert_eq!(last_step(&app).as_deref(), Some("Duplicate Paths"));
    assert_eq!(app.ui.direct_selection.target, Some(PathRef::Saved(0)));
    assert_eq!(app.ui.direct_selection.anchors, selected_anchors(2, 4), "the copy is the selected component");
    assert_eq!(crate::path_components::selected(&app).map(|(.., heads)| heads), Some(vec![2]));
    assert!(app.session.undo());
    assert_eq!(saved(&app), before, "one undo removes the copy");
}

#[test]
fn alt_drag_duplicates_a_shape_layer_component_inside_the_layer() {
    let mut app = app();
    let id = app.run("shape.create", json!({"kind": "rect", "rect": [550, 50, 200, 150], "fill": "#000000"})).unwrap()["layer"].as_u64().unwrap();
    let layers = app.session.active().unwrap().doc.layers.len();
    let shape = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        let photocraft_doc::LayerContent::Shape(sh) = &st.doc.layer(photocraft_doc::LayerId(id)).unwrap().content else { panic!("shape") };
        sh.path.clone()
    };
    let (before, n) = (shape(&app), steps(&app));
    drag(&mut app, [650.0, 125.0], [700.0, 175.0], ALT);
    let after = shape(&app);
    assert_eq!(app.session.active().unwrap().doc.layers.len(), layers, "no new layer");
    assert_eq!(after.subpaths.len(), 2, "the copy is in the same shape layer");
    assert_eq!(after.subpaths[0], before.subpaths[0], "the rectangle stays");
    let mut copy = anchors(&after, 1);
    copy.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_eq!(copy, vec![[600.0, 100.0], [600.0, 250.0], [800.0, 100.0], [800.0, 250.0]]);
    assert_eq!(after.effective_op(1), PathOp::Combine, "the copy combines like its source");
    assert_eq!(steps(&app), n + 1);
    assert_eq!(last_step(&app).as_deref(), Some("Duplicate Paths"));
    assert_eq!(app.ui.direct_selection.target, Some(PathRef::Layer(id)));
    assert_eq!(app.ui.direct_selection.anchors, selected_anchors(1, before.subpaths[0].knots.len()));
    assert!(app.session.undo());
    assert_eq!(shape(&app), before);
}

#[test]
fn alt_drag_duplicates_a_component_of_the_work_path() {
    let mut app = app();
    app.run("path.set", json!({"name": "work", "path": path_1()})).unwrap();
    let work = |app: &PhotocraftApp| app.session.active().unwrap().doc.work_path.clone().unwrap();
    let before = work(&app);
    drag(&mut app, [500.0, 350.0], [500.0, 400.0], ALT);
    let after = work(&app);
    assert_eq!(after.subpaths.len(), 3);
    assert_eq!(after.subpaths[..2], before.subpaths[..]);
    assert_eq!(anchors(&after, 2), vec![[400.0, 350.0], [600.0, 350.0], [500.0, 550.0]], "B's copy moved by (0, +50)");
    assert_eq!(last_step(&app).as_deref(), Some("Duplicate Paths"));
    assert_eq!(app.ui.direct_selection.anchors, selected_anchors(2, 3));
}

#[test]
fn alt_drag_duplicates_a_component_of_a_vector_mask() {
    let mut app = app();
    let id = app.session.active().unwrap().active_layer.unwrap().0;
    app.run("layer.vectorMask.add", json!({"layer": id, "path": path_1()})).unwrap();
    app.ui.vector_mask_target = true;
    let mask = |app: &PhotocraftApp| app.session.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap().vector_mask.as_ref().unwrap().path.clone();
    let before = mask(&app);
    drag(&mut app, [200.0, 400.0], [250.0, 430.0], ALT);
    let after = mask(&app);
    assert_eq!(after.subpaths.len(), 3);
    assert_eq!(after.subpaths[..2], before.subpaths[..]);
    assert_eq!(anchors(&after, 2), vec![[150.0, 330.0], [350.0, 330.0], [350.0, 530.0], [150.0, 530.0]]);
    assert_eq!(last_step(&app).as_deref(), Some("Duplicate Paths"));
}

#[test]
fn a_plain_drag_still_moves_the_component() {
    let mut app = app();
    with_path_1(&mut app);
    let (before, n) = (saved(&app), steps(&app));
    drag(&mut app, [200.0, 400.0], [250.0, 430.0], Modifiers::NONE);
    let after = saved(&app);
    assert_eq!(after.subpaths.len(), 2, "no copy");
    assert_eq!(anchors(&after, 0), vec![[150.0, 330.0], [350.0, 330.0], [350.0, 530.0], [150.0, 530.0]], "A moved");
    assert_eq!(after.subpaths[1], before.subpaths[1]);
    assert_eq!(steps(&app), n + 1);
    assert_ne!(last_step(&app).as_deref(), Some("Duplicate Paths"));
}

/// Not measured in the reference: ⌥⇧-drag and an ⌥-click keep today's behaviour.
#[test]
fn alt_shift_drag_and_alt_click_keep_todays_behaviour() {
    let mut app = app();
    with_path_1(&mut app);
    drag(&mut app, [200.0, 400.0], [250.0, 430.0], Modifiers { shift: true, ..ALT });
    let after = saved(&app);
    assert_eq!(after.subpaths.len(), 2, "⌥⇧ makes no copy");
    assert_eq!(anchors(&after, 0)[0], [150.0, 330.0], "⌥⇧ moves A as today");
    let n = steps(&app);
    testing::click(&mut app, [500.0, 350.0], ALT);
    assert_eq!(saved(&app).subpaths.len(), 2, "an ⌥-click makes no copy");
    assert_eq!(steps(&app), n, "and no History step");
}

/// Shift-click selects A and B; ⌥-drag copies both, in order, and selects both copies.
#[test]
fn alt_drag_duplicates_every_selected_component() {
    let mut app = app();
    with_path_1(&mut app);
    testing::click(&mut app, [200.0, 400.0], Modifiers::NONE);
    testing::click(&mut app, [500.0, 350.0], Modifiers::SHIFT);
    assert_eq!(crate::path_components::selected(&app).map(|(.., heads)| heads), Some(vec![0, 1]));
    let before = saved(&app);
    drag(&mut app, [200.0, 400.0], [200.0, 410.0], ALT);
    let after = saved(&app);
    assert_eq!(after.subpaths.len(), 4);
    assert_eq!(after.subpaths[..2], before.subpaths[..]);
    assert_eq!(anchors(&after, 2)[0], [100.0, 310.0]);
    assert_eq!(anchors(&after, 3)[0], [400.0, 310.0]);
    assert_eq!(crate::path_components::selected(&app).map(|(.., heads)| heads), Some(vec![2, 3]));
    assert_eq!(last_step(&app).as_deref(), Some("Duplicate Paths"));
}

/// A component made of a subpath and its joined hole is copied whole: the copy keeps its hole.
#[test]
fn a_joined_component_is_copied_with_its_hole() {
    let mut app = app();
    app.run(
        "path.set",
        json!({"name": "Path 1", "path": {"subpaths": [
            {"closed": true, "knots": [[100, 100], [300, 100], [300, 300], [100, 300]]},
            {"closed": true, "op": "join", "knots": [[150, 150], [150, 250], [250, 250], [250, 150]]},
            {"closed": true, "op": "exclude", "knots": TRIANGLE},
        ]}}),
    )
    .unwrap();
    app.ui.selected_path = Some("Path 1".into());
    drag(&mut app, [120.0, 120.0], [120.0, 520.0], ALT);
    let after = saved(&app);
    assert_eq!(after.subpaths.len(), 5);
    assert_eq!(after.components(), vec![0..2, 2..3, 3..5], "the copy is one component: the square and its hole");
    assert_eq!((after.subpaths[3].op, after.subpaths[4].op), (PathOp::Combine, PathOp::Join));
    assert_eq!(anchors(&after, 4)[0], [150.0, 550.0]);
    assert_eq!(crate::path_components::selected(&app).map(|(.., heads)| heads), Some(vec![3]));
}

/// `path.moveAnchors` with `duplicate` copies whole subpaths only, and `stepName` takes "Duplicate Paths".
#[test]
fn duplicate_params_are_checked_without_an_edit() {
    let mut app = app();
    with_path_1(&mut app);
    let (before, n) = (saved(&app), steps(&app));
    let square = [[0, 0], [0, 1], [0, 2], [0, 3]];
    for p in [
        json!({"name": "Path 1", "anchors": [[0, 0], [0, 1], [0, 2], [0, 3], [1, 0]], "move": [1, 1], "duplicate": true}),
        json!({"name": "Path 1", "anchors": [[0, 0], [0, 1], [0, 2], [0, 3], [5, 0]], "move": [1, 1], "duplicate": true}),
        json!({"name": "Path 1", "anchors": square, "move": [1, 1], "duplicate": true, "stepName": "Duplicate Path"}),
        json!({"name": "Path 1", "anchors": square, "move": [1, 1], "duplicate": true, "stepName": 3}),
        json!({"name": "Path 1", "anchors": square, "move": [f64::MAX, 1], "duplicate": true}),
    ] {
        assert!(app.run("path.moveAnchors", p.clone()).is_err(), "{p}");
    }
    assert_eq!((saved(&app), steps(&app)), (before, n), "nothing changed");
    let both = [[0, 0], [0, 1], [0, 2], [0, 3], [1, 0], [1, 1], [1, 2]];
    app.run("path.moveAnchors", json!({"name": "Path 1", "anchors": both, "move": [0, 10], "duplicate": true, "stepName": "Duplicate Paths"})).unwrap();
    assert_eq!(saved(&app).subpaths.len(), 4);
    assert_eq!(last_step(&app).as_deref(), Some("Duplicate Paths"));
}

/// While the ⌥-drag runs the document is untouched; the preview's path holds the source and the moved copy.
#[test]
fn the_drag_preview_shows_the_copy_beside_the_source() {
    let mut app = app();
    with_path_1(&mut app);
    let before = saved(&app);
    testing::press(&mut app, [200.0, 400.0], ALT);
    testing::move_to(&mut app, [250.0, 430.0], ALT);
    assert_eq!(saved(&app), before, "nothing changes before the release");
    let (r, preview) = crate::path_components::duplicated_selected(&app, [50.0, 30.0]).expect("A is selected");
    assert_eq!(r, PathRef::Saved(0));
    assert_eq!(preview.subpaths[..2], before.subpaths[..]);
    assert_eq!(anchors(&preview, 2)[0], [150.0, 330.0]);
    testing::release(&mut app, [250.0, 430.0], ALT);
    assert_eq!(saved(&app), preview, "the release commits what the preview showed");
}

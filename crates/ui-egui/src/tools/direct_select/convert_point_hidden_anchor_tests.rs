//! #12743: with the Convert Point tool a drag from an anchor that is not drawn moves it, as in the reference; once the
//! anchors are drawn a drag converts. A click on empty canvas hides them.

use craft::draw::ui::pen::AnchorsShown;
use egui::{Key, Modifiers};
use photocraft_doc::Knot;
use serde_json::json;

use super::PathRef;
use super::convert_point_history_tests::{added, click, drag};
use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::direct_select::edits::delete_anchor_targeted_path_tests::{select_layer, setup};
use crate::state::Tool;
use crate::vector_ui::overlay::overlay_paths;

const EMPTY: [f64; 2] = [550.0, 560.0];

/// The first subpath's knot `k` of `target`, and whether its handles are pulled out.
fn knot(app: &PhotocraftApp, target: PathRef, k: usize) -> (Knot, bool) {
    let knot = super::path_of(app, &target).unwrap().subpaths[0].knots[k];
    (knot, knot.out_ctrl != knot.anchor || knot.in_ctrl != knot.anchor)
}

#[track_caller]
fn assert_moved_to(app: &PhotocraftApp, target: PathRef, k: usize, to: [f64; 2]) {
    let (knot, _) = knot(app, target, k);
    for p in [knot.anchor, knot.in_ctrl, knot.out_ctrl] {
        assert!((p.x - to[0]).abs() < 1e-3 && (p.y - to[1]).abs() < 1e-3, "{knot:?} is not a corner at {to:?}");
    }
}

fn anchors_drawn(app: &PhotocraftApp, target: PathRef) -> bool {
    let doc = app.session.active().unwrap().doc.id;
    overlay_paths(app, doc).into_iter().any(|(path, _, anchors)| path == target && anchors == AnchorsShown::All)
}

#[test]
fn a_click_on_empty_canvas_hides_the_anchors_and_the_next_drag_moves_one() {
    let (mut app, _) = setup(Tool::ConvertPoint);
    let square = json!({"subpaths": [{"closed": true, "knots": [[100, 300], [300, 300], [300, 500], [100, 500]]}]});
    app.run("path.set", json!({"name": "Path 1", "path": square})).unwrap();
    app.ui.selected_path = Some("Path 1".into());
    let path = PathRef::Saved(0);
    assert!(anchors_drawn(&app, path));

    assert!(added(&mut app, |a| click(a, EMPTY, Modifiers::NONE)).is_empty(), "no History step");
    assert_eq!(app.ui.selected_path.as_deref(), Some("Path 1"), "the path stays targeted");
    assert!(!anchors_drawn(&app, path));

    assert_eq!(added(&mut app, |a| drag(a, [300.0, 300.0], [360.0, 325.0], Modifiers::NONE)), ["Drag Anchor Point"]);
    assert_moved_to(&app, path, 1, [360.0, 325.0]);
    assert!(anchors_drawn(&app, path));

    assert_eq!(added(&mut app, |a| drag(a, [360.0, 325.0], [400.0, 300.0], Modifiers::NONE)), ["Change Anchor Point"]);
    assert!(knot(&app, path, 1).1, "a drawn anchor converts");

    click(&mut app, EMPTY, Modifiers::NONE);
    assert_eq!(added(&mut app, |a| click(a, [360.0, 325.0], Modifiers::NONE)), ["Change Anchor Point"]);
    assert_moved_to(&app, path, 1, [360.0, 325.0]);

    // Hidden anchors stay hidden through an undo, and Escape then leaves the path.
    click(&mut app, EMPTY, Modifiers::NONE);
    assert!(app.session.undo());
    testing::modifiers(&mut app, Modifiers::NONE);
    assert!(!anchors_drawn(&app, path));
    testing::key(&mut app, Key::Escape, Modifiers::NONE);
    assert_eq!(app.ui.selected_path, None);
}

#[test]
fn the_first_drag_on_a_shape_layer_moves_its_corner_and_the_next_converts() {
    let (mut app, shape) = setup(Tool::ConvertPoint);
    select_layer(&mut app, shape);
    let path = PathRef::Layer(shape);
    let (from, to) = ([650.0, 100.0], [690.0, 70.0]);
    let corner = (0..4).find(|&k| knot(&app, path, k).0.anchor == photocraft_geom::Point::new(from[0], from[1])).unwrap();
    assert!(!anchors_drawn(&app, path));

    assert_eq!(added(&mut app, |a| drag(a, from, to, Modifiers::NONE)), ["Drag Anchor Point"]);
    assert_moved_to(&app, path, corner, to);
    assert!(anchors_drawn(&app, path));

    // An undo drops the anchor selection, not the drawn anchors.
    assert!(app.session.undo());
    assert_eq!(added(&mut app, |a| drag(a, from, to, Modifiers::NONE)), ["Change Anchor Point"]);
    assert!(knot(&app, path, corner).1, "a drawn anchor converts");
}

/// With several shape layers selected a drag converts (#33381), also after a click on empty canvas: the click hides
/// nothing there.
#[test]
fn with_two_shape_layers_selected_an_empty_click_leaves_the_next_drag_converting() {
    let (mut app, upper) = setup(Tool::ConvertPoint);
    let lower = app.run("shape.create", json!({"kind": "rect", "rect": [450, 300, 200, 100]})).unwrap()["layer"].as_u64().unwrap();
    app.run("layer.select", json!({"layers": [upper, lower]})).unwrap();
    let active = app.session.active().unwrap().active_layer.unwrap().0;
    let (from, to) = if active == upper { ([450.0, 100.0], [490.0, 70.0]) } else { ([450.0, 300.0], [490.0, 270.0]) };
    let path = PathRef::Layer(active);
    let corner = (0..4).find(|&k| knot(&app, path, k).0.anchor == photocraft_geom::Point::new(from[0], from[1])).unwrap();

    assert!(added(&mut app, |a| click(a, EMPTY, Modifiers::NONE)).is_empty(), "no History step");
    assert!(anchors_drawn(&app, path), "the click hides no anchors");
    assert_eq!(added(&mut app, |a| drag(a, from, to, Modifiers::NONE)), ["Change Anchor Point"]);
    assert!(knot(&app, path, corner).1, "the drag pulled the handles out");
}

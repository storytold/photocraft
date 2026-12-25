//! #27727: with the Pen and no anchor selected, a right-click on a corner of the active shape
//! layer offers Add Anchor Point, which adds one anchor beside the corner.

use egui::Modifiers;
use egui_kittest::kittest::Queryable as _;
use photocraft_doc::vector::Path;
use serde_json::json;

use super::delete_anchor_menu_tests::{assert_top_entry, steps};
use super::tests::{harness, right_click, screen_of};
use crate::PhotocraftApp;
use crate::direct_select::PathRef;
use crate::state::Tool;

/// 800 x 600 with an active rectangle shape layer (450,100)-(650,250) and the Pen.
fn setup() -> (Box<PhotocraftApp>, u64) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    let shape = app.run("shape.create", json!({"kind": "rect", "rect": [450, 100, 200, 150], "fill": "#3070c0"})).unwrap()["layer"].as_u64().unwrap();
    app.run("layer.select", json!({"layer": shape})).unwrap();
    app.ui.tool = Tool::Pen;
    (app, shape)
}

fn shape_path(app: &PhotocraftApp, layer: u64) -> Path {
    crate::direct_select::path_of(app, &PathRef::Layer(layer)).unwrap().into_owned()
}

#[test]
fn pen_right_click_on_a_shape_corner_adds_an_anchor_beside_it() {
    let (app, shape) = setup();
    let mut h = harness(app);
    let before = steps(h.state());
    let original = shape_path(h.state(), shape);
    let p = screen_of(h.state(), [650.0, 250.0]);
    right_click(&mut h, p, Modifiers::NONE);
    assert_top_entry(&h, Tool::Pen, "Add Anchor Point");
    assert_eq!(steps(h.state()), before, "opening the menu records no history step");
    assert!(h.state().ui.direct_selection.anchors.is_empty(), "and selects no anchor");
    h.get_by_label("Add Anchor Point").click();
    h.run_steps(2);
    let path = shape_path(h.state(), shape);
    let knots = &path.subpaths[0].knots;
    assert_eq!(knots.len(), 5);
    let corner = knots.iter().position(|k| (k.anchor.x, k.anchor.y) == (650.0, 250.0)).expect("the corner stays");
    let added = &knots[(corner + 4) % 5].anchor;
    assert!((added.x - 650.0).abs() < 3.0 && (added.y - 250.0).abs() < 3.0, "beside the corner: {added:?}");
    assert!(original.subpaths[0].knots.iter().all(|k| k.anchor != *added), "a new anchor");
    assert_eq!(steps(h.state()), before + 1);
    assert_eq!(h.state().session.active().unwrap().history.undo_label(), Some("Add Anchor Point"));
}

#[test]
fn pen_right_click_on_a_shape_corner_with_a_selected_anchor_still_offers_delete() {
    let (mut app, shape) = setup();
    super::select_right_clicked_anchor(&mut app, PathRef::Layer(shape), [0, 0]);
    assert_eq!(app.ui.direct_selection.anchors.len(), 1);
    let mut h = harness(app);
    let p = screen_of(h.state(), [650.0, 250.0]);
    right_click(&mut h, p, Modifiers::NONE);
    assert_top_entry(&h, Tool::Pen, "Delete Anchor Point");
}

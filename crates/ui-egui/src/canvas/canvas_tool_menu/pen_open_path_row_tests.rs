//! #27734: the Pen's right-click on an open path heads the path menu with Delete Anchor Point on
//! an end anchor, and Add Anchor Point on an inner anchor or a segment.

use egui::Modifiers;
use egui_kittest::kittest::Queryable as _;
use photocraft_doc::vector::Knot;
use serde_json::json;

use super::delete_anchor_menu_tests::{assert_top_entry, saved, steps};
use super::tests::{harness, right_click, screen_of};
use crate::PhotocraftApp;
use crate::state::Tool;

/// The Pen (Path mode, Auto Add/Delete on) with a targeted **Path 1** of one open subpath.
fn open_path() -> Box<PhotocraftApp> {
    open_path_through(json!([[100, 100], [400, 100], [400, 300]]))
}

/// [`open_path`] with the open subpath of **Path 1** through `knots`.
fn open_path_through(knots: serde_json::Value) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    let path = json!({"subpaths": [{"closed": false, "knots": knots}]});
    app.run("path.set", json!({"name": "Path 1", "path": path})).unwrap();
    app.ui.selected_path = Some("Path 1".into());
    app.ui.tool = Tool::Pen;
    app.ui.tool_options.vector_mode = craft::draw::ui::VectorMode::Path;
    app.ui.tool_options.pen_auto_add_delete = true;
    app
}

fn right_clicked(at: [f32; 2]) -> egui_kittest::Harness<'static, Box<PhotocraftApp>> {
    let mut h = harness(open_path());
    let p = screen_of(h.state(), at);
    right_click(&mut h, p, Modifiers::NONE);
    h
}

#[test]
fn either_end_offers_delete_anchor_point_and_the_path_stays_open() {
    for (at, left) in [([100.0, 100.0], [(400.0, 100.0), (400.0, 300.0)]), ([400.0, 300.0], [(100.0, 100.0), (400.0, 100.0)])] {
        let mut h = right_clicked(at);
        assert_top_entry(&h, Tool::Pen, "Delete Anchor Point");
        let before = steps(h.state());
        h.get_by_label("Delete Anchor Point").click();
        h.run_steps(2);
        let path = saved(h.state());
        assert!(!path.subpaths[0].closed);
        let anchors: Vec<_> = path.subpaths[0].knots.iter().map(|k| (k.anchor.x, k.anchor.y)).collect();
        assert_eq!(anchors, left);
        assert_eq!(steps(h.state()), before + 1);
        assert_eq!(h.state().session.active().unwrap().history.undo_label(), Some("Delete Anchor Point"));
    }
}

#[test]
fn an_inner_anchor_adds_an_anchor_just_before_it() {
    let mut h = right_clicked([400.0, 100.0]);
    assert_top_entry(&h, Tool::Pen, "Add Anchor Point");
    let before = steps(h.state());
    h.get_by_label("Add Anchor Point").click();
    h.run_steps(2);
    let knots = saved(h.state()).subpaths[0].knots.clone();
    assert_eq!(knots.len(), 4);
    assert_eq!((knots[2].anchor.x, knots[2].anchor.y), (400.0, 100.0), "the clicked anchor stays");
    let added = &knots[1].anchor;
    assert!(added.x < 400.0 && 400.0 - added.x <= 1.0 && (added.y - 100.0).abs() < 1e-6, "{added:?}");
    assert_eq!(steps(h.state()), before + 1);
    assert_eq!(h.state().session.active().unwrap().history.undo_label(), Some("Add Anchor Point"));
}

/// The preceding segment is 0.3 px long, shorter than the half-pixel step back: Add Anchor Point
/// still heads the menu and splits that segment in the middle; the clicked anchor stays.
#[test]
fn an_inner_anchor_after_a_short_segment_adds_an_anchor_in_the_middle_of_it() {
    let mut h = harness(open_path_through(json!([[100, 100], [100.3, 100], [400, 100]])));
    let p = screen_of(h.state(), [100.3, 100.0]);
    right_click(&mut h, p, Modifiers::NONE);
    assert_top_entry(&h, Tool::Pen, "Add Anchor Point");
    let before = steps(h.state());
    h.get_by_label("Add Anchor Point").click();
    h.run_steps(2);
    let knots = saved(h.state()).subpaths[0].knots.clone();
    assert_eq!(knots.len(), 4);
    assert_eq!((knots[0].anchor.x, knots[0].anchor.y), (100.0, 100.0));
    assert!((knots[1].anchor.x - 100.15).abs() < 1e-6 && (knots[1].anchor.y - 100.0).abs() < 1e-6, "{:?}", knots[1].anchor);
    assert_eq!((knots[2].anchor.x, knots[2].anchor.y), (100.3, 100.0), "the clicked anchor stays");
    assert_eq!(steps(h.state()), before + 1);
    assert_eq!(h.state().session.active().unwrap().history.undo_label(), Some("Add Anchor Point"));
}

#[test]
fn an_open_path_with_a_selected_anchor_keeps_the_plain_list() {
    let mut h = harness(open_path());
    let owner = crate::direct_select::Owner::current(h.state());
    h.state_mut().ui.direct_selection =
        crate::direct_select::DirectSelection { target: Some(crate::direct_select::PathRef::Saved(0)), anchors: vec![[0, 0]], owner, ..Default::default() };
    let p = screen_of(h.state(), [250.0, 100.0]);
    right_click(&mut h, p, Modifiers::NONE);
    assert!(h.state().ui.canvas_tool_menu.is_some(), "the path menu is open");
    assert!(h.query_by_label("Add Anchor Point").is_none() && h.query_by_label("Delete Anchor Point").is_none());
}

/// A Pen right-click at `at` opens the path menu with no anchor row on top.
fn assert_plain_list(app: Box<PhotocraftApp>, at: [f32; 2]) {
    let mut h = harness(app);
    let p = screen_of(h.state(), at);
    right_click(&mut h, p, Modifiers::NONE);
    assert!(h.state().ui.canvas_tool_menu.is_some(), "the path menu is open");
    assert!(h.query_by_label("Add Anchor Point").is_none() && h.query_by_label("Delete Anchor Point").is_none());
}

/// [`open_path`] with a Work Path of one open subpath through `knots`.
fn with_work_path(knots: serde_json::Value) -> Box<PhotocraftApp> {
    let mut app = open_path();
    app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": false, "knots": knots}]}})).unwrap();
    app.ui.selected_path = Some("Path 1".into());
    app
}

#[test]
fn a_hidden_work_paths_end_keeps_the_plain_list() {
    let mut app = with_work_path(json!([[100, 400], [300, 400]]));
    let doc = &app.session.active().unwrap().doc;
    let hidden = doc.work_path.clone().map(|path| (doc.id.0, path));
    app.ui.hidden_work_path = hidden;
    assert_plain_list(app, [100.0, 400.0]);
}

#[test]
fn an_open_paths_end_keeps_the_plain_list_with_target_path_off() {
    let mut app = open_path();
    app.ui.view.show.target_path = false;
    assert_plain_list(app, [100.0, 100.0]);
}

#[test]
fn the_work_paths_only_anchor_gets_no_delete_row() {
    let mut app = with_work_path(json!([[100, 400]]));
    app.ui.selected_path = Some("work".into());
    assert_plain_list(app, [100.0, 400.0]);
}

#[test]
fn an_end_is_looked_up_in_the_view_that_was_clicked() {
    let mut h = harness(open_path());
    let mut view = crate::canvas::document_display::active_view(h.state()).unwrap();
    view.center.x += 60.0;
    let at = view.to_screen(craft::behavior::kurbo::Point::new(100.0, 100.0));
    let asked = super::Clicked { source: craft::ui::canvas::ContextSource::Pointer, zoom: view.zoom, view: Some(view) };
    assert!(super::open_at_from(h.state_mut(), Tool::Pen, craft::keymap::Mods::NONE, at, [100.0, 100.0], None, asked));
    let point = h.state().ui.canvas_tool_menu.as_ref().and_then(|menu| menu.point.as_ref());
    assert!(point.is_some_and(|(command, params, _)| command == "path.deleteAnchor" && params["knot"] == 0), "{point:?}");
}

#[test]
fn a_segment_shorter_than_the_step_back_is_split_in_the_middle() {
    let (a, b) = (Knot::corner(100.0, 100.0), Knot::corner(100.3, 100.0));
    assert_eq!(super::just_before_end(&a, &b), 0.5);
    // Close anchors with a long bulge between them are not a short segment.
    let (mut a, mut b) = (a, b);
    a.out_ctrl.y = 140.0;
    b.in_ctrl.y = 140.0;
    let t = super::just_before_end(&a, &b);
    assert!(t > 0.9 && t < 1.0, "{t}");
}

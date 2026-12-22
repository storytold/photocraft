//! #27734: the Pen's right-click on an open path heads the path menu with Delete Anchor Point on
//! an end anchor, and Add Anchor Point on an inner anchor or a segment.

use egui::Modifiers;
use egui_kittest::kittest::Queryable as _;
use serde_json::json;

use super::delete_anchor_menu_tests::{assert_top_entry, saved, steps};
use super::tests::{harness, right_click, screen_of};
use crate::PhotocraftApp;
use crate::state::Tool;

/// The Pen (Path mode, Auto Add/Delete on) with a targeted **Path 1** of one open subpath.
fn open_path() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    let path = json!({"subpaths": [{"closed": false, "knots": [[100, 100], [400, 100], [400, 300]]}]});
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

#[test]
fn an_open_path_with_a_selected_anchor_keeps_the_plain_list() {
    let mut h = harness(open_path());
    let owner = crate::direct_select::Owner::current(h.state());
    h.state_mut().ui.direct_selection = crate::direct_select::DirectSelection {
        target: Some(crate::direct_select::PathRef::Saved(0)),
        anchors: vec![[0, 0]],
        owner,
        ..Default::default()
    };
    let p = screen_of(h.state(), [250.0, 100.0]);
    right_click(&mut h, p, Modifiers::NONE);
    assert!(h.state().ui.canvas_tool_menu.is_some(), "the path menu is open");
    assert!(h.query_by_label("Add Anchor Point").is_none() && h.query_by_label("Delete Anchor Point").is_none());
}

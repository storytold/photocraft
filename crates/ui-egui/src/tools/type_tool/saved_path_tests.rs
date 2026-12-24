//! A Type tool click uses the saved path selected in the Paths panel, and a work path that the
//! canvas doesn't draw catches no click (#12704).

use egui::Modifiers;
use photocraft_doc::text::TextShape;
use photocraft_doc::{LayerId, Path, Subpath};
use serde_json::json;

use super::{PathClick, PathSource, path_target, text_layer};
use crate::PhotocraftApp;
use crate::canvas::testing::{ToolEvent, tool_event};

fn rectangle() -> Path {
    Path::new(vec![Subpath::polygon(&[(200.0, 150.0), (600.0, 150.0), (600.0, 450.0), (200.0, 450.0)])])
}

fn app_with_saved_path() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.sync_views();
    app.ui.extras.rulers = false;
    app.ui.tool = crate::state::Tool::Type;
    set_path(&mut app, "Path 1");
    app.ui.selected_path = Some("Path 1".into());
    app
}

fn set_path(app: &mut PhotocraftApp, name: &str) {
    app.run("path.set", json!({"name": name, "path": photocraft_engine::vector_cmds::path_json(&rectangle())})).unwrap();
}

fn click(app: &mut PhotocraftApp, x: f64, y: f64) -> TextShape {
    tool_event(app, ToolEvent::Down { x, y, pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x, y }, Modifiers::NONE);
    let id = LayerId(app.ui.text_edit.as_ref().expect("editing").layer);
    text_layer(&app.session.active().unwrap().doc, id).unwrap().shape.clone()
}

fn saved() -> PathSource {
    PathSource::Saved("Path 1".into())
}

#[test]
fn a_click_on_a_selected_saved_paths_outline_puts_type_on_it_in_one_step() {
    let mut app = app_with_saved_path();
    assert!(matches!(path_target(&app, 400.0, 151.0), Some(PathClick::OnPath { source, subpath: 0, .. }) if source == saved()));
    let before = app.session.active().unwrap().history.entries().len();
    assert!(matches!(click(&mut app, 400.0, 151.0), TextShape::Path { .. }));
    assert_eq!(app.session.active().unwrap().history.entries().len(), before + 1, "create + attach is one step");
}

#[test]
fn a_click_inside_a_selected_saved_path_makes_area_type() {
    let mut app = app_with_saved_path();
    assert_eq!(path_target(&app, 400.0, 300.0), Some(PathClick::Area { source: saved() }));
    assert!(matches!(click(&mut app, 400.0, 300.0), TextShape::Area { .. }));
}

#[test]
fn an_unselected_saved_path_is_no_target() {
    let mut app = app_with_saved_path();
    app.ui.selected_path = None;
    assert_eq!(path_target(&app, 400.0, 151.0), None);
    assert_eq!(path_target(&app, 400.0, 300.0), None);
}

#[test]
fn vertical_type_keeps_point_text_on_a_selected_saved_path() {
    let mut app = app_with_saved_path();
    app.ui.tool = crate::state::Tool::VerticalType;
    assert_eq!(path_target(&app, 400.0, 300.0), None);
    assert_eq!(click(&mut app, 400.0, 300.0), TextShape::Point);
}

#[test]
fn a_hidden_work_paths_outline_makes_point_text() {
    let mut app = app_with_saved_path();
    app.ui.selected_path = None;
    set_path(&mut app, "work");
    app.ui.selected_path = None;
    assert_eq!(path_target(&app, 400.0, 151.0), None);
    assert_eq!(click(&mut app, 400.0, 151.0), TextShape::Point);
}

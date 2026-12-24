//! #29911: with several paths selected in the Paths panel, Path Selection presses and drags any of them, not only the
//! target path.

use craft::draw::ui::paths::PathsEvent;
use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::direct_select::PathRef;
use crate::state::Tool;

/// 800 x 600 on white, pixel layer Red active, saved paths "A" (a closed square, 100,100 to 300,300) and "B" (a closed
/// square, 100,350 to 300,550), both selected in the Paths panel with A the target, Path Selection on.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.sync_views();
    app.run("layer.new.layer", json!({"name": "Red"})).unwrap();
    for (name, top) in [("A", 100), ("B", 350)] {
        let knots = json!([[100, top], [300, top], [300, top + 200], [100, top + 200]]);
        app.run("path.set", json!({"name": name, "path": {"subpaths": [{"closed": true, "knots": knots}]}})).unwrap();
    }
    app.sync_views();
    crate::vector_ui::apply_paths_event(&mut app, PathsEvent::select_several(vec![PathRef::Saved(0), PathRef::Saved(1)], None));
    app.ui.tool = Tool::PathSelection;
    app
}

fn path(app: &PhotocraftApp, name: &str) -> Option<photocraft_doc::vector::Path> {
    app.session.active().unwrap().doc.paths.iter().find(|p| p.name == name).map(|p| p.path.clone())
}

#[test]
fn a_drag_of_another_selected_path_moves_that_path_alone() {
    let mut app = app();
    let (a, b, n) = (path(&app, "A"), path(&app, "B"), app.session.active().unwrap().history.past_len());
    testing::press(&mut app, [100.0, 450.0], Modifiers::NONE);
    assert_eq!(app.ui.direct_selection.target, Some(PathRef::Saved(1)), "the press selects B's component");
    testing::move_to(&mut app, [150.0, 480.0], Modifiers::NONE);
    testing::release(&mut app, [150.0, 480.0], Modifiers::NONE);
    assert_eq!(path(&app, "A"), a, "A did not move");
    let moved = path(&app, "B").unwrap();
    assert_ne!(Some(moved.clone()), b, "B moved");
    assert_eq!(moved.subpaths[0].knots[0].anchor, photocraft_geom::Point::new(150.0, 380.0));
    assert_eq!(app.session.active().unwrap().history.past_len(), n + 1, "one step");
}

#[test]
fn a_press_off_every_selected_path_selects_nothing() {
    let mut app = app();
    testing::press(&mut app, [600.0, 300.0], Modifiers::NONE);
    assert_eq!(app.ui.direct_selection.target, None);
}

/// "A" and "B" as in [`app`], B with a second square (400,350 to 600,550), and a work path (500,100 to 700,300).
fn app_with_work_path() -> Box<PhotocraftApp> {
    let mut app = app();
    let square = |x: i32, y: i32, w: i32| json!({"closed": true, "knots": [[x, y], [x + w, y], [x + w, y + w], [x, y + w]]});
    app.run("path.set", json!({"name": "B", "path": {"subpaths": [square(100, 350, 200), square(400, 350, 200)]}})).unwrap();
    app.run("path.set", json!({"name": "work", "path": {"subpaths": [square(500, 100, 200)]}})).unwrap();
    app.sync_views();
    app
}

fn layers(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().doc.layers.len()
}

fn delete(app: &mut PhotocraftApp) {
    testing::key(app, egui::Key::Delete, Modifiers::NONE);
}

/// With the work path the target, Delete on a component of a saved path selected beside it deletes that component, and
/// the next Delete that path, not the work path and never the layer.
#[test]
fn delete_on_a_component_of_a_saved_path_beside_the_work_path_edits_that_path() {
    let mut app = app_with_work_path();
    crate::vector_ui::apply_paths_event(&mut app, PathsEvent::select_several(vec![PathRef::Work, PathRef::Saved(1)], None));
    let count = layers(&app);
    testing::press(&mut app, [100.0, 450.0], Modifiers::NONE);
    testing::release(&mut app, [100.0, 450.0], Modifiers::NONE);
    assert_eq!(app.ui.direct_selection.target, Some(PathRef::Saved(1)));
    delete(&mut app);
    assert_eq!(path(&app, "B").unwrap().subpaths.len(), 1, "one square of B is gone");
    assert!(app.session.active().unwrap().doc.work_path.is_some(), "the work path stays");
    delete(&mut app);
    assert!(path(&app, "B").is_none(), "B is deleted");
    assert!(app.session.active().unwrap().doc.work_path.is_some(), "the work path stays");
    assert_eq!(layers(&app), count, "every layer is still there");
}

/// With a saved path the target, Delete on a component of the work path selected beside it deletes the work path, never
/// the layer or its pixels.
#[test]
fn delete_on_a_component_of_the_work_path_beside_a_saved_path_deletes_the_work_path() {
    let mut app = app_with_work_path();
    crate::vector_ui::apply_paths_event(&mut app, PathsEvent::select_several(vec![PathRef::Saved(0), PathRef::Work], None));
    let count = layers(&app);
    testing::press(&mut app, [500.0, 200.0], Modifiers::NONE);
    testing::release(&mut app, [500.0, 200.0], Modifiers::NONE);
    assert_eq!(app.ui.direct_selection.target, Some(PathRef::Work));
    delete(&mut app);
    assert!(app.session.active().unwrap().doc.work_path.is_none(), "the work path is deleted");
    assert!(path(&app, "A").is_some() && path(&app, "B").is_some(), "the saved paths stay");
    assert_eq!(layers(&app), count, "every layer is still there");
}

/// Esc deselects components selected on another selected path and keeps the paths selected; Enter does the same without
/// untargeting the target path.
#[test]
fn escape_and_enter_deselect_the_components_of_another_selected_path() {
    for key in [egui::Key::Escape, egui::Key::Enter] {
        let mut app = app();
        testing::press(&mut app, [100.0, 450.0], Modifiers::NONE);
        testing::release(&mut app, [100.0, 450.0], Modifiers::NONE);
        assert_eq!(app.ui.direct_selection.target, Some(PathRef::Saved(1)), "{key:?}");
        testing::key(&mut app, key, Modifiers::NONE);
        assert_eq!(app.ui.direct_selection.target, None, "{key:?}: nothing is selected");
        assert_eq!(app.ui.selected_path.as_deref(), Some("A"), "{key:?}: A stays the target");
    }
}

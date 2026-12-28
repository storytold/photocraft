//! #29911: Direct Selection edits every path selected together in the Paths panel, not only the target path. Delete
//! and Free Transform follow the selection to the path it is on, and never touch the active layer.

use craft::draw::ui::paths::PathsEvent;
use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::direct_select::PathRef;
use crate::state::Tool;

/// 800 x 600 on white, pixel layer Red active, saved path "A" (an open line at y = 100) and "B" (a closed square,
/// 100,300 to 300,500), both selected in the Paths panel with A the target, Direct Selection on.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.sync_views();
    app.run("layer.new.layer", json!({"name": "Red"})).unwrap();
    app.run("path.set", json!({"name": "A", "path": {"subpaths": [{"closed": false, "knots": [[100, 100], [300, 100], [500, 100]]}]}})).unwrap();
    app.run("path.set", json!({"name": "B", "path": {"subpaths": [{"closed": true, "knots": [[100, 300], [300, 300], [300, 500], [100, 500]]}]}})).unwrap();
    app.sync_views();
    crate::vector_ui::apply_paths_event(&mut app, PathsEvent::select_several(vec![PathRef::Saved(0), PathRef::Saved(1)], None));
    app.ui.tool = Tool::DirectSelection;
    app
}

fn path(app: &PhotocraftApp, name: &str) -> Option<photocraft_doc::vector::Path> {
    app.session.active().unwrap().doc.paths.iter().find(|p| p.name == name).map(|p| p.path.clone())
}

fn layers(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().doc.layers.len()
}

fn delete(app: &mut PhotocraftApp) {
    testing::key(app, egui::Key::Delete, Modifiers::NONE);
}

#[test]
fn delete_on_a_segment_of_another_selected_path_edits_that_path_and_keeps_the_layer() {
    let mut app = app();
    let (a, b, count) = (path(&app, "A"), path(&app, "B"), layers(&app));
    testing::click(&mut app, [200.0, 300.0], Modifiers::NONE);
    assert_eq!((app.ui.direct_selection.target, app.ui.direct_selection.segment), (Some(PathRef::Saved(1)), Some([0, 0])), "the segment of B");
    delete(&mut app);
    assert_eq!(layers(&app), count, "every layer is still there");
    assert_eq!(path(&app, "A"), a, "A is untouched");
    assert_ne!(path(&app, "B"), b, "the segment of B is gone");
    assert!(app.session.undo());
    assert_eq!(path(&app, "B"), b, "Undo brings it back");
}

/// A segment selected on a path taken out of the selection is no longer one the keys act on.
#[test]
fn a_selection_on_a_path_taken_out_of_the_selection_is_dropped() {
    for plain_click in [false, true] {
        let mut app = app();
        app.run("path.set", json!({"name": "C", "path": {"subpaths": [{"closed": false, "knots": [[600, 300], [700, 300]]}]}})).unwrap();
        app.sync_views();
        testing::click(&mut app, [200.0, 300.0], Modifiers::NONE);
        assert_eq!(app.ui.direct_selection.target, Some(PathRef::Saved(1)));
        let event = if plain_click {
            PathsEvent::Select(Some(PathRef::Saved(0)))
        } else {
            PathsEvent::select_several(vec![PathRef::Saved(0), PathRef::Saved(2)], None)
        };
        crate::vector_ui::apply_paths_event(&mut app, event);
        assert_eq!(app.ui.direct_selection.target, None, "plain click: {plain_click}");
    }
}

/// Delete pressed again and again stays on "B": the rest of its subpath goes first, as with one path selected (#33483),
/// then the empty path. The target path "A" and the layers are never touched.
fn delete_twice_more(app: &mut PhotocraftApp) {
    let (a, count) = (path(app, "A"), layers(app));
    delete(app);
    assert!(path(app, "B").is_some_and(|b| b.subpaths.is_empty()), "the rest of B's subpath is gone: {}", app.ui.status);
    delete(app);
    assert!(path(app, "B").is_none(), "B is deleted: {}", app.ui.status);
    assert_eq!(path(app, "A"), a, "A stays");
    assert_eq!(layers(app), count, "every layer is still there");
}

#[test]
fn deletes_after_an_anchor_stay_on_the_path_it_was_deleted_from() {
    let mut app = app();
    testing::click(&mut app, [300.0, 300.0], Modifiers::NONE);
    assert_eq!((app.ui.direct_selection.target, app.ui.direct_selection.anchors.clone()), (Some(PathRef::Saved(1)), vec![[0, 1]]));
    delete(&mut app);
    assert_eq!(path(&app, "B").unwrap().subpaths[0].knots.len(), 3, "an anchor of B is gone");
    delete_twice_more(&mut app);
}

/// With the components of the other path deleted, the selection stays on that path for the next ⌫ / Delete, but it holds
/// nothing a box could transform: Free Transform takes the target path again.
#[test]
fn free_transform_takes_the_target_path_once_the_components_of_the_other_path_are_deleted() {
    let mut app = app();
    // B's second square, so that the path is still there with one of them gone.
    let square = |x: i32, w: i32| json!({"closed": true, "knots": [[x, 300], [x + w, 300], [x + w, 300 + w], [x, 300 + w]]});
    app.run("path.set", json!({"name": "B", "path": {"subpaths": [square(100, 200), square(400, 200)]}})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::PathSelection;
    testing::press(&mut app, [100.0, 400.0], Modifiers::NONE);
    testing::release(&mut app, [100.0, 400.0], Modifiers::NONE);
    delete(&mut app);
    assert_eq!(path(&app, "B").unwrap().subpaths.len(), 1, "one square of B is gone");
    assert_eq!(app.ui.direct_selection.target, Some(PathRef::Saved(1)), "the selection stays on B");
    assert!(app.ui.direct_selection.anchors.is_empty() && app.ui.direct_selection.segment.is_none());
    let (params, _) = crate::vector_ui::free_transform_path(&app).expect("a path to transform");
    assert_eq!(params["name"], json!("A"));
}

/// A component selected on a path selected with the target path belongs to that path: once a document edit removes it
/// or an unselected path before it, the paths shift and the component selection is gone, not on the path that took
/// its place (#29911).
#[test]
fn components_selected_on_another_path_do_not_move_to_the_path_that_takes_its_place() {
    for removed in ["B", "Before"] {
        let mut app = app();
        // "Before" is not selected and comes first; "C" is selected with A and B and has the geometry of B.
        let square = json!({"subpaths": [{"closed": true, "knots": [[100, 300], [300, 300], [300, 500], [100, 500]]}]});
        app.run("path.set", json!({"name": "C", "path": square})).unwrap();
        app.run("path.set", json!({"name": "Before", "path": {"subpaths": [{"knots": [[500, 500], [600, 500]]}]}})).unwrap();
        app.session
            .edit("Reorder", |doc, _| {
                doc.paths.rotate_right(1);
                Ok(())
            })
            .unwrap();
        app.sync_views();
        let index = |app: &PhotocraftApp, name: &str| app.session.active().unwrap().doc.paths.iter().position(|p| p.name == name).unwrap();
        let rows = vec![PathRef::Saved(index(&app, "A")), PathRef::Saved(index(&app, "B")), PathRef::Saved(index(&app, "C"))];
        crate::vector_ui::apply_paths_event(&mut app, PathsEvent::select_several(rows, None));
        app.ui.tool = Tool::PathSelection;
        testing::press(&mut app, [100.0, 400.0], Modifiers::NONE);
        testing::release(&mut app, [100.0, 400.0], Modifiers::NONE);
        let picked = app.ui.direct_selection.target;
        assert_eq!(picked, Some(PathRef::Saved(index(&app, "B"))), "{removed}: the component of B is selected");
        app.session
            .edit("Remove", |doc, _| {
                doc.paths.retain(|p| p.name != removed);
                Ok(())
            })
            .unwrap();
        app.sync_views();
        // B and C share their geometry: with B gone C sits at its index, and with "Before" gone both moved down one.
        let selected = crate::path_components::selected(&app);
        assert!(selected.is_none(), "{removed}: no component is selected on the path now at that index: {selected:?}");
    }
}

/// The first Esc of the Add, Delete and Convert Point tools clears the anchors selected on a path selected with the
/// target path, then the next one deselects the path, as with one path.
#[test]
fn escape_with_an_anchor_tool_clears_the_anchors_selected_on_another_selected_path() {
    for tool in [Tool::AddAnchorPoint, Tool::DeleteAnchorPoint, Tool::ConvertPoint] {
        let mut app = app();
        testing::click(&mut app, [300.0, 300.0], Modifiers::NONE);
        assert_eq!((app.ui.direct_selection.target, app.ui.direct_selection.anchors.clone()), (Some(PathRef::Saved(1)), vec![[0, 1]]));
        app.ui.tool = tool;
        testing::key(&mut app, egui::Key::Escape, Modifiers::NONE);
        assert!(app.ui.direct_selection.anchors.is_empty(), "{tool:?}: the anchors of B are deselected");
        assert_eq!(app.ui.selected_path.as_deref(), Some("A"), "{tool:?}: the paths stay selected");
        assert!(crate::vector_ui::also_editable_paths(&app).any(|(r, _)| r == PathRef::Saved(1)), "{tool:?}: B stays selected with A");
        testing::key(&mut app, egui::Key::Escape, Modifiers::NONE);
        assert_eq!(app.ui.selected_path, None, "{tool:?}: the next Esc deselects");
    }
}

/// Free Transform Points frames and transforms the anchors selected on the other path.
#[test]
fn free_transform_takes_the_path_the_anchors_are_selected_on() {
    let mut app = app();
    testing::click(&mut app, [300.0, 300.0], Modifiers::NONE);
    assert_eq!(app.ui.direct_selection.anchors, vec![[0, 1]]);
    assert!(crate::vector_ui::free_transform_points(&app), "the anchors on B make it Free Transform Points");
    let (params, path) = crate::vector_ui::free_transform_path(&app).expect("a path to transform");
    assert_eq!(params["name"], json!("B"));
    assert_eq!(crate::vector_ui::free_transform_point_anchors(&params), Some(vec![[0, 1]]));
    assert_eq!(path.subpaths[0].knots.len(), 4, "B's, not A's");
}

#[test]
fn deletes_after_a_segment_stay_on_the_path_it_was_deleted_from() {
    let mut app = app();
    testing::click(&mut app, [200.0, 300.0], Modifiers::NONE);
    delete(&mut app);
    assert!(path(&app, "B").is_some_and(|b| !b.subpaths[0].closed), "B's segment is gone");
    delete_twice_more(&mut app);
}

/// The single-path commands name a saved path "Work Path" as the work path, so such a path selected beside another is
/// not edited by the tools: its edits would change the real work path.
#[test]
fn a_saved_path_the_commands_read_as_the_work_path_is_not_edited_beside_another() {
    let mut app = app();
    app.session
        .edit("Import", |doc, _| {
            doc.paths[1].name = "Work Path".into();
            Ok(())
        })
        .unwrap();
    app.sync_views();
    crate::vector_ui::apply_paths_event(&mut app, PathsEvent::select_several(vec![PathRef::Saved(0), PathRef::Saved(1)], None));
    let before = path(&app, "Work Path");
    testing::click(&mut app, [200.0, 300.0], Modifiers::NONE);
    assert_eq!(app.ui.direct_selection.target, None, "its segment is not picked");
    assert_eq!(path(&app, "Work Path"), before);
}

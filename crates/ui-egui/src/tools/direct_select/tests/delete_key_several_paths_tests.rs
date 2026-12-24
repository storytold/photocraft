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

/// The second Delete, with no anchor left on the path an anchor was deleted from, deletes that path, not the target.
#[test]
fn a_second_delete_deletes_the_path_the_anchor_was_deleted_from() {
    let mut app = app();
    let count = layers(&app);
    testing::click(&mut app, [300.0, 300.0], Modifiers::NONE);
    assert_eq!((app.ui.direct_selection.target, app.ui.direct_selection.anchors.clone()), (Some(PathRef::Saved(1)), vec![[0, 1]]));
    delete(&mut app);
    assert_eq!(path(&app, "B").unwrap().subpaths[0].knots.len(), 3, "an anchor of B is gone");
    delete(&mut app);
    assert!(path(&app, "B").is_none(), "B is deleted");
    assert!(path(&app, "A").is_some(), "A stays");
    assert_eq!(layers(&app), count, "every layer is still there");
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

/// A segment's delete leaves the selection on the path it was made on, so the next Delete deletes that path and not the
/// target path.
#[test]
fn a_second_delete_after_a_segment_deletes_the_path_the_segment_was_deleted_from() {
    let mut app = app();
    let count = layers(&app);
    testing::click(&mut app, [200.0, 300.0], Modifiers::NONE);
    delete(&mut app);
    assert!(path(&app, "B").is_some_and(|b| !b.subpaths[0].closed), "B's segment is gone");
    delete(&mut app);
    assert!(path(&app, "B").is_none(), "B is deleted");
    assert!(path(&app, "A").is_some(), "A stays");
    assert_eq!(layers(&app), count, "every layer is still there");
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

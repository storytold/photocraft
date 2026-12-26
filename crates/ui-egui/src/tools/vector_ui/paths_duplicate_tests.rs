//! #31588: Duplicate Path on the saved path "Path 1" makes "Path 1 copy", targets it, and records one History state
//! named "Duplicate Path". A second duplicate takes a free name and leaves the first copy as it is.

use craft::draw::ui::paths::{PathsCommands, PathsEvent};

use super::paths_panel::apply;
use super::*;
use crate::direct_select::PathRef;

/// A document with one saved path, "Path 1".
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 200, "height": 200})).unwrap();
    app.session.execute("path.set", json!({"name": "Path 1", "path": {"subpaths": [{"knots": [[20, 20], [120, 160]]}]}})).unwrap();
    app.sync_views();
    app
}

fn names(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().doc.paths.iter().map(|p| p.name.clone()).collect()
}

/// Duplicates "Path 1" from its row and returns the steps it added and the name of the last.
fn duplicate(app: &mut PhotocraftApp) -> (usize, Option<String>) {
    let before = app.session.active().unwrap().history.past_len();
    apply(app, PathsEvent::command(PathsCommands::DuplicatePath, Some(PathRef::Saved(0))));
    let d = app.session.active().unwrap();
    (d.history.past_len() - before, d.history.undo_label().map(str::to_owned))
}

#[test]
fn duplicate_path_makes_a_targeted_copy_in_one_duplicate_path_state() {
    let mut app = app();
    assert_eq!(duplicate(&mut app), (1, Some("Duplicate Path".to_owned())));
    assert_eq!(names(&app), ["Path 1", "Path 1 copy"]);
    assert_eq!(app.ui.selected_path.as_deref(), Some("Path 1 copy"), "the copy is the target");

    assert_eq!(duplicate(&mut app), (1, Some("Duplicate Path".to_owned())));
    assert_eq!(names(&app), ["Path 1", "Path 1 copy", "Path 1 copy 2"], "the first copy is not overwritten");
    assert_eq!(app.ui.selected_path.as_deref(), Some("Path 1 copy 2"));
}

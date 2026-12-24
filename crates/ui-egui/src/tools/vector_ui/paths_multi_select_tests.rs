//! #29911: several paths selected in the Paths panel: which path is the target, what the selection forgets, and the
//! trash button's one step.

use craft::draw::ui::paths::{PathsEvent, PathsFooterButton};

use super::paths_panel::apply;
use super::several_paths::also_selected;
use super::*;
use crate::direct_select::PathRef;

/// Saved paths "A", "B" and "C", a work path, and a layer with a vector mask active.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
    let path = json!({"subpaths": [{"knots": [[20, 20], [120, 160]]}]});
    for name in ["A", "B", "C", "work"] {
        app.run("path.set", json!({"name": name, "path": path})).unwrap();
    }
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("layer.vectorMask.add", json!({"path": path})).unwrap();
    app.sync_views();
    app.ui.selected_path = None;
    app
}

fn layer(app: &PhotocraftApp) -> PathRef {
    PathRef::Layer(app.session.active().unwrap().active_layer.unwrap().0)
}

/// The target path and the paths selected with it.
fn selected(app: &PhotocraftApp) -> (Option<&str>, Vec<PathRef>) {
    (app.ui.selected_path.as_deref(), also_selected(app).map(|(key, _)| key).collect())
}

fn names(app: &PhotocraftApp) -> Vec<String> {
    let doc = &app.session.active().unwrap().doc;
    doc.paths.iter().map(|p| p.name.clone()).chain(doc.work_path.is_some().then(|| "work".to_owned())).collect()
}

#[test]
fn the_first_selected_path_stays_the_target_until_it_is_taken_out() {
    let mut app = app();
    apply(&mut app, PathsEvent::Select(Some(PathRef::Saved(1))));
    apply(&mut app, PathsEvent::SelectSeveral(vec![PathRef::Saved(0), PathRef::Saved(1)]));
    apply(&mut app, PathsEvent::SelectSeveral(vec![PathRef::Saved(0), PathRef::Saved(1), PathRef::Work]));
    assert_eq!(selected(&app), (Some("B"), vec![PathRef::Saved(0), PathRef::Work]));
    apply(&mut app, PathsEvent::SelectSeveral(vec![PathRef::Saved(0), PathRef::Work]));
    assert_eq!(selected(&app), (Some("A"), vec![PathRef::Work]), "the first of the rest takes over");
}

/// The others belong to their target: once anything else was the target they do not come back with it.
#[test]
fn another_target_forgets_the_other_selected_paths() {
    let mut app = app();
    apply(&mut app, PathsEvent::SelectSeveral(vec![PathRef::Saved(0), PathRef::Saved(1)]));
    app.ui.selected_path = Some("C".into());
    assert_eq!(selected(&app), (Some("C"), vec![]));
    app.sync_views();
    app.ui.selected_path = Some("A".into());
    assert_eq!(selected(&app), (Some("A"), vec![]));
}

/// A layer's own path is selected alone when it is clicked in addition, and left out of a range.
#[test]
fn a_layers_own_path_is_never_selected_with_others() {
    let mut app = app();
    let mask = layer(&app);
    apply(&mut app, PathsEvent::Select(Some(PathRef::Saved(2))));
    apply(&mut app, PathsEvent::SelectSeveral(vec![PathRef::Saved(2), PathRef::Work, mask]));
    assert_eq!(selected(&app), (Some("C"), vec![PathRef::Work]), "the range leaves it out");
    apply(&mut app, PathsEvent::SelectSeveral(vec![PathRef::Saved(2), PathRef::Work, mask]));
    assert_eq!(selected(&app), (Some("layer"), vec![]), "clicked in addition it is alone");
    apply(&mut app, PathsEvent::SelectSeveral(vec![PathRef::Saved(0), mask]));
    assert_eq!(selected(&app), (Some("A"), vec![]), "and a path clicked in addition to it is alone too");
}

#[test]
fn the_trash_button_deletes_all_selected_paths_in_one_step() {
    let mut app = app();
    let (before, steps) = (names(&app), app.session.active().unwrap().history.past_len());
    let rows = vec![PathRef::Saved(0), PathRef::Saved(2), PathRef::Work];
    apply(&mut app, PathsEvent::SelectSeveral(rows.clone()));
    apply(&mut app, PathsEvent::footer(PathsFooterButton::Delete, rows, Default::default()));
    assert_eq!(names(&app), ["B"], "{}", app.ui.status);
    let history = &app.session.active().unwrap().history;
    assert_eq!((history.past_len(), history.undo_label()), (steps + 1, Some("Delete Path Set")));
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(names(&app), before, "one undo brings all back");
}

/// A button that acts on one path takes the target path, not the topmost selected row.
#[test]
fn a_one_path_button_takes_the_target_path() {
    let mut app = app();
    app.run("path.set", json!({"name": "C", "path": {"subpaths": [{"closed": true, "knots": [[100, 100], [150, 100], [150, 150], [100, 150]]}]}})).unwrap();
    apply(&mut app, PathsEvent::Select(Some(PathRef::Saved(2))));
    let rows = vec![PathRef::Saved(0), PathRef::Saved(2)];
    apply(&mut app, PathsEvent::SelectSeveral(rows.clone()));
    apply(&mut app, PathsEvent::footer(PathsFooterButton::Load, rows, Default::default()));
    let selection = app.session.active().unwrap().doc.selection.as_ref().expect("a selection");
    assert!(selection.bounds().x0 >= 99, "the selection is C's square: {:?}", selection.bounds());
}

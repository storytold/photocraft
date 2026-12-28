//! #29911: several paths selected in the Paths panel: which path is the target, what the selection forgets, and the
//! trash button's one step.

use craft::draw::ui::paths::{PathsCommands, PathsEvent, PathsFooterButton};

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
    apply(&mut app, PathsEvent::select_several(vec![PathRef::Saved(0), PathRef::Saved(1)], None));
    apply(&mut app, PathsEvent::select_several(vec![PathRef::Saved(0), PathRef::Saved(1), PathRef::Work], None));
    assert_eq!(selected(&app), (Some("B"), vec![PathRef::Saved(0), PathRef::Work]));
    apply(&mut app, PathsEvent::select_several(vec![PathRef::Saved(0), PathRef::Work], None));
    assert_eq!(selected(&app), (Some("A"), vec![PathRef::Work]), "the first of the rest takes over");
}

/// The others belong to their target: once anything else was the target they do not come back with it.
#[test]
fn another_target_forgets_the_other_selected_paths() {
    let mut app = app();
    apply(&mut app, PathsEvent::select_several(vec![PathRef::Saved(0), PathRef::Saved(1)], None));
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
    apply(&mut app, PathsEvent::select_several(vec![PathRef::Saved(2), PathRef::Work, mask], None));
    assert_eq!(selected(&app), (Some("C"), vec![PathRef::Work]), "the range leaves it out");
    apply(&mut app, PathsEvent::select_several(vec![PathRef::Saved(2), PathRef::Work, mask], Some(mask)));
    assert_eq!(selected(&app), (Some("layer"), vec![]), "clicked in addition it is alone");
    apply(&mut app, PathsEvent::select_several(vec![PathRef::Saved(0), mask], None));
    assert_eq!(selected(&app), (Some("A"), vec![]), "and a path clicked in addition to it is alone too");
    apply(&mut app, PathsEvent::Select(Some(PathRef::Work)));
    apply(&mut app, PathsEvent::select_several(vec![PathRef::Work, mask], None));
    assert_eq!(selected(&app), (Some("work"), vec![]), "a range of a path and the layer's keeps the path");
}

#[test]
fn the_trash_button_deletes_all_selected_paths_in_one_step() {
    let mut app = app();
    let (before, steps) = (names(&app), app.session.active().unwrap().history.past_len());
    let rows = vec![PathRef::Saved(0), PathRef::Saved(2), PathRef::Work];
    apply(&mut app, PathsEvent::select_several(rows.clone(), None));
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
    apply(&mut app, PathsEvent::select_several(rows.clone(), None));
    apply(&mut app, PathsEvent::footer(PathsFooterButton::Load, rows, Default::default()));
    let bounds = app.run("document.inspect", json!({})).unwrap()["selectionBounds"].clone();
    assert_eq!(bounds, json!([100, 100, 50, 50]), "the selection is C's square");
}

/// New paths take the names of deleted ones, and are not selected in their place.
#[test]
fn deleted_paths_are_not_selected_again_through_new_ones_with_their_names() {
    let mut app = app();
    let path = json!({"subpaths": [{"knots": [[20, 20], [120, 160]]}]});
    let rows = vec![PathRef::Saved(0), PathRef::Saved(1), PathRef::Saved(2)];
    apply(&mut app, PathsEvent::select_several(rows.clone(), None));
    app.run("path.delete", json!({"name": "B"})).unwrap();
    app.sync_views();
    app.run("path.set", json!({"name": "B", "path": path})).unwrap();
    assert_eq!(selected(&app), (Some("A"), vec![PathRef::Saved(1)]), "C is still selected with A, the new B is not");

    apply(&mut app, PathsEvent::footer(PathsFooterButton::Delete, vec![PathRef::Saved(0), PathRef::Saved(1)], Default::default()));
    app.sync_views();
    for name in ["A", "C"] {
        app.run("path.set", json!({"name": name, "path": path})).unwrap();
    }
    app.ui.selected_path = Some("A".into());
    assert_eq!(selected(&app), (Some("A"), vec![]));
}

/// Every tool that shows the target path shows the paths selected with it.
#[test]
fn all_selected_paths_show_with_the_path_tools() {
    let mut app = app();
    apply(&mut app, PathsEvent::select_several(vec![PathRef::Saved(0), PathRef::Saved(2)], None));
    let doc = app.session.active().unwrap().doc.id;
    let tools = [Tool::Move, Tool::PathSelection, Tool::DirectSelection, Tool::ConvertPoint, Tool::AddAnchorPoint, Tool::DeleteAnchorPoint, Tool::Pen];
    for tool in tools {
        app.ui.tool = tool;
        let shown: Vec<PathRef> = super::overlay::overlay_paths(&app, doc).into_iter().map(|(key, ..)| key).collect();
        let has = |i| shown.contains(&PathRef::Saved(i));
        assert!(has(0) && has(2) && !has(1), "{tool:?}: {shown:?}");
    }
}

/// Renaming one of the selected paths, or saving the work path, keeps all of them selected with the same target.
#[test]
fn a_rename_keeps_the_paths_selected_together() {
    for (renamed, target) in [(PathRef::Saved(0), "New"), (PathRef::Saved(2), "A"), (PathRef::Work, "A")] {
        let mut app = app();
        apply(&mut app, PathsEvent::select_several(vec![PathRef::Saved(0), PathRef::Saved(2), PathRef::Work], None));
        apply(&mut app, PathsEvent::rename(renamed, "New"));
        app.sync_views();
        // The saved work path is the last of the saved paths.
        let work = if renamed == PathRef::Work { PathRef::Saved(3) } else { PathRef::Work };
        assert!(names(&app).contains(&"New".to_owned()), "{renamed:?}: {}", app.ui.status);
        assert_eq!(selected(&app), (Some(target), vec![PathRef::Saved(2), work]), "{renamed:?}");
    }
}

/// A saved path called like the work path is renamed as the work path by the command of one path: the rename saves the
/// real work path, so the paths selected together are not carried over to the path it made.
#[test]
fn a_rename_of_a_saved_path_called_like_the_work_path_does_not_carry_the_selection_over() {
    let mut app = app();
    app.session
        .edit("Import", |doc, _| {
            doc.paths[0].name = "WORK".into();
            Ok(())
        })
        .unwrap();
    app.sync_views();
    apply(&mut app, PathsEvent::select_several(vec![PathRef::Saved(0), PathRef::Saved(2)], None));
    assert_eq!(selected(&app), (Some("WORK"), vec![PathRef::Saved(2)]));
    apply(&mut app, PathsEvent::rename(PathRef::Saved(0), "New"));
    app.sync_views();
    let doc = &app.session.active().unwrap().doc;
    assert!(doc.paths[0].name == "WORK" && doc.work_path.is_none(), "the real work path was saved, not the row");
    assert!(also_selected(&app).next().is_none(), "the paths selected together are not moved onto the path it made");
}

/// Save Path, the panel menu's own command for the work path, keeps the paths selected with it as a rename does.
#[test]
fn saving_the_work_path_keeps_the_paths_selected_together() {
    for work_first in [true, false] {
        let mut app = app();
        let rows =
            if work_first { vec![PathRef::Work, PathRef::Saved(0), PathRef::Saved(2)] } else { vec![PathRef::Saved(0), PathRef::Saved(2), PathRef::Work] };
        apply(&mut app, PathsEvent::select_several(rows, None));
        apply(&mut app, PathsEvent::command(PathsCommands::SavePath, Some(PathRef::Work)));
        app.sync_views();
        // The saved work path is the last of the saved paths.
        let saved = names(&app).get(3).cloned().expect("the work path was saved");
        let expected = if work_first {
            (Some(saved.as_str()), vec![PathRef::Saved(0), PathRef::Saved(2)])
        } else {
            (Some("A"), vec![PathRef::Saved(2), PathRef::Saved(3)])
        };
        assert_eq!(selected(&app), expected, "work path first: {work_first}: {}", app.ui.status);
    }
}

/// Make Work Path selects the new work path alone, also when the work path was the target of several.
#[test]
fn make_work_path_selects_the_new_work_path_alone() {
    let mut app = app();
    apply(&mut app, PathsEvent::select_several(vec![PathRef::Work, PathRef::Saved(0)], None));
    assert_eq!(selected(&app), (Some("work"), vec![PathRef::Saved(0)]));
    app.run("select.rect", json!({"x": 50, "y": 50, "width": 20, "height": 20})).unwrap();
    app.run("select.toWorkPath", json!({"tolerance": 2.0})).unwrap();
    assert_eq!(selected(&app), (Some("work"), vec![]));
}

/// With Path Selection and a component selected on another of the selected paths, Merge Shape Components merges that
/// path, not the target path.
#[test]
fn merge_shape_components_takes_the_selected_component_of_another_selected_path() {
    let mut app = app();
    let square = |x: i32| json!({"closed": true, "knots": [[x, 20], [x + 30, 20], [x + 30, 50], [x, 50]]});
    app.run("path.set", json!({"name": "B", "path": {"subpaths": [square(130), square(165)]}})).unwrap();
    app.sync_views();
    apply(&mut app, PathsEvent::select_several(vec![PathRef::Saved(0), PathRef::Saved(1)], None));
    app.ui.tool = Tool::PathSelection;
    crate::path_components::press(&mut app, [130.0, 35.0], false);
    assert_eq!(app.ui.direct_selection.target, Some(PathRef::Saved(1)));
    let (_, params, _) = super::pen::merge_target(&app).expect("a path to merge");
    assert_eq!(params["name"], json!("B"));
}

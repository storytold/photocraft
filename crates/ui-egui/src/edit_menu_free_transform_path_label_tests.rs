//! #19685: Edit › Free Transform reads Free Transform Path while it would transform a selected
//! Work Path, keeping its command id and shortcut; with no path it stays Free Transform. The
//! label is read from `ui.menu.list`, the menu tree the automation interface reports.

use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

/// #19686: the image task bar's Free Transform icon on a path, beside this menu row's label.
#[path = "task_bar_free_transform_path_target_tests.rs"]
mod task_bar_free_transform_path_target_tests;

/// #28377: the same icon on a path that is active in the Paths panel but was not clicked.
#[path = "task_bar_free_transform_unclicked_path_tests.rs"]
mod task_bar_free_transform_unclicked_path_tests;

/// The Edit › Free Transform row from `ui.menu.list`: `(label, shortcut)`.
fn free_transform_row(app: &mut PhotocraftApp) -> (String, Option<String>) {
    let ctx = egui::Context::default();
    let (req, _rx) = crate::control::ControlRequest::new("ui.menu.list", json!({}));
    let crate::control::Reply::Done(reply) = crate::control::handle(app, &ctx, &req) else {
        panic!("ui.menu.list: expected an immediate reply");
    };
    let rows = reply["result"].as_array().expect("ui.menu.list returns an array");
    let row = rows.iter().find(|r| r["id"] == "edit.freeTransform").expect("Edit › Free Transform is listed");
    (row["label"].as_str().unwrap_or_default().to_string(), row["shortcut"].as_str().map(str::to_string))
}

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
    app
}

#[test]
fn a_selected_work_path_names_the_row_free_transform_path() {
    let mut app = app();
    let (plain, shortcut) = free_transform_row(&mut app);
    assert_eq!(plain, "Free Transform", "a pixel layer with no path");

    app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": false, "knots": [[10.0, 20.0], [90.0, 60.0]]}]}})).unwrap();
    app.ui.tool = Tool::PathSelection;
    app.ui.selected_path = Some("work".into());
    assert!(crate::vector_ui::free_transform_path(&app).is_some(), "Ctrl+T transforms the path");
    assert_eq!(free_transform_row(&mut app), ("Free Transform Path".to_string(), shortcut.clone()), "same shortcut, path label");

    app.ui.tool = Tool::Move;
    assert_eq!(free_transform_row(&mut app), ("Free Transform Path".to_string(), shortcut), "the path selected in the panel, any tool (#29673)");
}

/// Any anchor Direct Selection has selected is the Free Transform Points case (#13209, #19684), even one
/// straight anchor whose frame has no area, so the row reads Free Transform Points (#16902), not Free Transform Path.
/// One context throughout: the cached menu model follows the targeted path and the anchors selected on it.
#[test]
fn a_selected_anchor_names_the_row_free_transform_points() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.session.execute("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.sync_views();
    app.run("path.set", json!({"name": "Path 1", "path": {"subpaths": [{"closed": true, "knots": [[100, 300], [300, 300], [300, 500], [100, 500]]}]}}))
        .unwrap();
    app.ui.tool = Tool::DirectSelection;
    let ctx = egui::Context::default();
    let label = |app: &mut PhotocraftApp| {
        let (req, _rx) = crate::control::ControlRequest::new("ui.menu.list", json!({}));
        let crate::control::Reply::Done(reply) = crate::control::handle(app, &ctx, &req) else { panic!("ui.menu.list: expected an immediate reply") };
        let rows = reply["result"].as_array().expect("ui.menu.list returns an array").clone();
        rows.iter().find(|r| r["id"] == "edit.freeTransform").and_then(|r| r["label"].as_str()).unwrap_or_default().to_string()
    };
    assert_eq!(label(&mut app), "Free Transform", "no path targeted");
    app.ui.selected_path = Some("Path 1".into());
    assert_eq!(label(&mut app), "Free Transform Path", "the saved path targeted, no anchor selected");

    crate::canvas::testing::click(&mut app, [300.0, 300.0], egui::Modifiers::NONE);
    assert_eq!(app.ui.direct_selection.anchors, vec![[0, 1]], "one straight anchor is selected");
    // The row names the point transform it opens (#16902), not the path.
    assert_eq!(label(&mut app), "Free Transform Points", "one anchor selected");
}

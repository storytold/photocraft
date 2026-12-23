//! #29331: Stroke Subpath… on one subpath selected with Path Selection opens a dialog titled "Stroke Subpath". The whole
//! path, several subpaths and Direct Selection keep "Stroke Path", which also stays the History step.

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::super::tests::{open_here, pick};
use crate::PhotocraftApp;
use crate::state::Tool;

/// A pixel layer and a targeted saved path "Path 1" of two closed squares, one per subpath.
fn app(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 120})).unwrap();
    app.run("layer.new.layer", json!({"name": "Paint"})).unwrap();
    let square = |x: i32| json!({"closed": true, "knots": [[x, 20], [x + 40, 20], [x + 40, 60], [x, 60]]});
    app.run("path.set", json!({"name": "Path 1", "path": {"subpaths": [square(20), square(100)]}})).unwrap();
    app.ui.selected_path = Some("Path 1".into());
    app.ui.tool = tool;
    app
}

/// Draws the open Stroke Path dialog, presses OK, and returns which titles it showed and the History step it added.
fn titles_and_step(app: Box<PhotocraftApp>) -> (bool, bool, String) {
    let ctx = app.ctx().clone();
    let mut h = Harness::builder()
        .with_size(egui::vec2(900.0, 700.0))
        .with_context(ctx)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    let subpath = h.query_all_by_label("Stroke Subpath").next().is_some();
    let path = h.query_all_by_label("Stroke Path").next().is_some();
    h.get_by_label("OK").click();
    h.run_steps(4);
    let step = h.state().session.active().unwrap().history.entries().last().map(|e| e.to_string()).unwrap_or_default();
    (subpath, path, step)
}

#[test]
fn one_subpath_from_the_path_selection_menu_is_titled_stroke_subpath() {
    let mut app = app(Tool::PathSelection);
    crate::path_components::press(&mut app, [40.0, 40.0], false);
    assert!(open_here(&mut app, Tool::PathSelection, [40.0, 40.0]));
    pick(&mut app, "path.stroke");
    assert_eq!(titles_and_step(app), (true, false, "Stroke Path".to_string()));
}

#[test]
fn other_strokes_stay_titled_stroke_path() {
    let cases: [(Tool, Option<&[usize]>); 3] = [(Tool::PathSelection, None), (Tool::PathSelection, Some(&[0, 1])), (Tool::DirectSelection, Some(&[1]))];
    for (tool, subpaths) in cases {
        let mut app = app(tool);
        match subpaths {
            Some(subpaths) => super::open_subpaths(&mut app, "path.stroke", "Path 1", subpaths, false),
            None => super::open(&mut app, "path.stroke", "Path 1"),
        }
        assert_eq!(titles_and_step(app), (false, true, "Stroke Path".to_string()), "{tool:?} {subpaths:?}");
    }
}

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

use craft::draw::ui::pen::AnchorsShown;
use craft::ui::shell::ScreenMode;
use egui::{Key, Modifiers};
use photocraft_doc::vector::Path;
use serde_json::json;

use super::PathRef;
use super::convert_point_history_tests::{click, drag};
use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::direct_select::edits::delete_anchor_targeted_path_tests::steps;
use crate::state::Tool;
use crate::vector_ui::overlay::overlay_paths;

const ANCHOR: [f64; 2] = [300.0, 500.0];

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    let path = json!({"subpaths": [{"closed": true, "knots": [[100, 300], [300, 300],
        {"anchor": [300, 500], "in": [300, 470], "out": [300, 530], "smooth": true}, [100, 500]]}]});
    app.run("path.set", json!({"name": "Path 1", "path": path})).unwrap();
    app.ui.tool = Tool::ConvertPoint;
    app.ui.selected_path = Some("Path 1".into());
    app
}

fn escape(app: &mut PhotocraftApp) {
    testing::key(app, Key::Escape, Modifiers::NONE);
}

fn shown(app: &PhotocraftApp, path: PathRef) -> Option<AnchorsShown> {
    let doc = app.session.active().unwrap().doc.id;
    overlay_paths(app, doc).into_iter().find(|(target, ..)| *target == path).map(|(_, _, anchors)| anchors)
}

fn saved(app: &PhotocraftApp) -> Path {
    app.session.active().unwrap().doc.paths[0].path.clone()
}

#[test]
fn convert_point_escape_hides_saved_anchors_then_untargets_the_path() {
    let mut app = app();
    let original = saved(&app);
    let n = steps(&app);
    assert_eq!(shown(&app, PathRef::Saved(0)), Some(AnchorsShown::All));

    escape(&mut app);
    assert_eq!(app.ui.selected_path.as_deref(), Some("Path 1"));
    assert_eq!(shown(&app, PathRef::Saved(0)), Some(AnchorsShown::Hidden));

    escape(&mut app);
    assert_eq!(app.ui.selected_path, None);
    assert_eq!(shown(&app, PathRef::Saved(0)), None);
    click(&mut app, ANCHOR, Modifiers::NONE);
    drag(&mut app, ANCHOR, [340.0, 525.0], Modifiers::NONE);
    assert_eq!(saved(&app), original);
    assert_eq!(steps(&app), n);
}

#[test]
fn convert_point_escape_restarts_after_switching_saved_paths() {
    let mut app = app();
    let path = json!({"subpaths": [{"knots": [[400, 160], [520, 160]]}]});
    app.run("path.set", json!({"name": "Path 2", "path": path})).unwrap();
    app.ui.selected_path = Some("Path 1".into());
    let n = steps(&app);

    escape(&mut app);
    assert_eq!(shown(&app, PathRef::Saved(0)), Some(AnchorsShown::Hidden));

    app.ui.selected_path = Some("Path 2".into());
    testing::frame(&mut app);
    assert_eq!(shown(&app, PathRef::Saved(1)), Some(AnchorsShown::All));

    app.ui.selected_path = Some("Path 1".into());
    testing::frame(&mut app);
    assert_eq!(shown(&app, PathRef::Saved(0)), Some(AnchorsShown::All));
    escape(&mut app);
    assert_eq!(app.ui.selected_path.as_deref(), Some("Path 1"));
    assert_eq!(shown(&app, PathRef::Saved(0)), Some(AnchorsShown::Hidden));

    escape(&mut app);
    assert_eq!(app.ui.selected_path, None);
    assert_eq!(steps(&app), n);
}

#[test]
fn convert_point_escape_keeps_the_work_path_and_the_saved_anchor_hit() {
    let mut app = app();
    let line = json!({"subpaths": [{"knots": [[500, 100], [650, 100]]}]});
    app.run("path.set", json!({"name": "work", "path": line})).unwrap();
    click(&mut app, [500.0, 100.0], Modifiers::COMMAND);
    assert_eq!(app.ui.direct_selection.target, Some(PathRef::Work));
    let selected = app.ui.direct_selection.anchors.clone();
    assert_eq!(selected, [[0, 0]]);
    app.ui.selected_path = Some("Path 1".into());
    let original = saved(&app);
    let n = steps(&app);

    escape(&mut app);
    assert_eq!(shown(&app, PathRef::Saved(0)), Some(AnchorsShown::Hidden));
    assert_eq!(shown(&app, PathRef::Work), Some(AnchorsShown::All));
    assert_eq!(app.ui.direct_selection.target, Some(PathRef::Work));
    assert_eq!(app.ui.direct_selection.anchors, selected);
    assert_eq!(steps(&app), n);

    click(&mut app, ANCHOR, Modifiers::NONE);
    assert_ne!(saved(&app), original, "a click between the two Escape presses still reaches the saved anchor");
    assert_eq!(steps(&app), n + 1);
}

#[test]
fn convert_point_escape_keeps_screen_and_pixel_selection_behavior_without_a_target() {
    let mut app = app();
    app.ui.selected_path = None;
    app.ui.view.screen_mode = ScreenMode::FullScreen;
    escape(&mut app);
    assert_eq!(app.ui.view.screen_mode, ScreenMode::Standard);

    app.run("select.all", json!({})).unwrap();
    escape(&mut app);
    assert!(app.session.active().unwrap().doc.selection.is_none());
}

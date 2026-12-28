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

/// #12745: the active shape layer's path and the Work Path go away too, not only a saved path.
#[test]
fn convert_point_escape_puts_the_shape_path_and_the_work_path_away() {
    let mut app = app();
    app.ui.selected_path = None;
    let square = |x: i32, y: i32| json!({"subpaths": [{"closed": true, "knots": [[x, y], [x + 200, y], [x + 200, y + 150], [x, y + 150]]}]});
    let id = app.run("path.toShape", json!({"path": square(450, 100), "fill": "#0000ff"})).unwrap()["layer"].as_u64().unwrap();
    app.run("path.set", json!({"name": "work", "path": square(100, 100)})).unwrap();
    app.sync_views();
    app.ui.selected_path = Some("work".into());
    let paths = [PathRef::Layer(id), PathRef::Work];
    let corners = [[450.0, 100.0], [100.0, 100.0]];
    let n = steps(&app);
    assert!(paths.iter().all(|path| shown(&app, *path).is_some()));

    // With an anchor picked the first Escape only deselects it.
    click(&mut app, corners[1], Modifiers::COMMAND);
    assert!(!app.ui.direct_selection.anchors.is_empty());
    escape(&mut app);
    assert!(app.ui.direct_selection.anchors.is_empty() && paths.iter().all(|path| shown(&app, *path).is_some()));
    escape(&mut app);
    assert!(paths.iter().all(|path| shown(&app, *path).is_none()), "both outlines are hidden");
    assert_eq!(app.ui.selected_path, None);
    assert_eq!(crate::vector_ui::active_path_name(&app), None, "the path commands of the menus reach neither");
    for [x, y] in corners {
        drag(&mut app, [x, y], [x + 40.0, y - 30.0], Modifiers::NONE);
    }
    assert_eq!(steps(&app), n, "a drag from either corner changes nothing");

    // Another tool brings both back.
    crate::tool_memory::select(&mut app, Tool::DirectSelection);
    assert!(paths.iter().all(|path| shown(&app, *path).is_some()));
    crate::tool_memory::select(&mut app, Tool::ConvertPoint);
    assert!(paths.iter().all(|path| shown(&app, *path).is_some()));

    // A change to the shape's path (an Undo of a conversion, say) brings its outline back; the Work Path stays away.
    escape(&mut app);
    assert!(paths.iter().all(|path| shown(&app, *path).is_none()));
    app.run("shape.edit", json!({"layer": id, "path": square(460, 110)})).unwrap();
    app.sync_views();
    assert!(shown(&app, PathRef::Layer(id)).is_some(), "the changed shape path is shown again");
    assert!(shown(&app, PathRef::Work).is_none());
    assert_eq!(crate::vector_ui::active_path_name(&app).as_deref(), Some("layer"));
    let n = steps(&app);

    // So does selecting the Work Path in the Paths panel, and it converts again.
    crate::vector_ui::apply_paths_event(&mut app, craft::draw::ui::paths::PathsEvent::Select(Some(PathRef::Work)));
    drag(&mut app, corners[1], [140.0, 70.0], Modifiers::NONE);
    assert_eq!(steps(&app), n + 1);

    // And so does selecting a saved path, also one called like the layer's own path.
    app.run("path.set", json!({"name": "layer", "saved": true, "path": square(100, 400)})).unwrap();
    app.ui.selected_path = None;
    escape(&mut app);
    escape(&mut app);
    assert!(!crate::vector_ui::work_path_shown(&app));
    let index = app.session.active().unwrap().doc.paths.iter().position(|p| p.name == "layer").unwrap();
    crate::vector_ui::apply_paths_event(&mut app, craft::draw::ui::paths::PathsEvent::Select(Some(PathRef::Saved(index))));
    assert_eq!(crate::vector_ui::selected_saved_path_index(&app).map(|(i, _)| i), Some(index));
    assert!(crate::vector_ui::work_path_shown(&app));
}

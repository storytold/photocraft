//! #27197: the Core Tools workspace has a small toolbar of its own, and the user's toolbar comes back after it.

use photocraft_engine::prefs::{SavedPrefsExt, ToolbarLayout};
use serde_json::{Value, json};

use crate::{PhotocraftApp, menus};

fn app() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default())
}

fn invoke(app: &mut PhotocraftApp, id: &str, params: Value) {
    let ctx = app.ctx().clone();
    menus::invoke(app, &ctx, id, params).unwrap();
}

fn choose(app: &mut PhotocraftApp, id: &str) {
    invoke(app, &format!("window.workspace.{id}"), json!({}));
}

fn layout(app: &PhotocraftApp) -> ToolbarLayout {
    app.session.prefs().toolbar.layout()
}

/// Moves `tool` alone to Extra Tools of an otherwise default toolbar.
fn customize(app: &mut PhotocraftApp, tool: &str) -> ToolbarLayout {
    app.run("edit.toolbar", json!({"reset": true, "extras": [[tool]]})).unwrap();
    layout(app)
}

fn restarted(app: &PhotocraftApp) -> Box<PhotocraftApp> {
    let mut session = photocraft_engine::Session::new();
    session.load_prefs_json(&app.session.prefs_to_json()).unwrap();
    PhotocraftApp::new(session, crate::Services::default())
}

#[test]
fn core_tools_shows_its_toolbar_and_essentials_gets_the_users_back() {
    let mut app = app();
    assert_eq!(app.workspaces.set.current, "essentials", "a first launch is in the default workspace");
    let mine = customize(&mut app, "Frame");
    choose(&mut app, "coreTools");
    let core = layout(&app);
    assert!(core.toolbar.len() < mine.toolbar.len(), "a reduced toolbar: {core:?}");
    let count = |layout: &ToolbarLayout| layout.toolbar.iter().chain(&layout.extras).flatten().count();
    assert_eq!(count(&core), count(&mine), "every other tool is in Extra Tools");
    assert!(core.extras.iter().flatten().any(|tool| tool == "Eraser"));

    // Its own changes stay with it, over other workspaces and a restart.
    let edited = customize(&mut app, "Crop");
    choose(&mut app, "coreTools");
    assert_eq!(layout(&app), edited, "choosing the current workspace again changes nothing");
    let mut app = restarted(&app);
    choose(&mut app, "painting");
    assert_eq!(layout(&app), mine, "Painting shares the toolbar of Essentials");
    choose(&mut app, "essentials");
    assert_eq!(layout(&app), mine);
    choose(&mut app, "coreTools");
    assert_eq!(layout(&app), edited);

    invoke(&mut app, "workspace.reset", json!({}));
    assert_eq!(layout(&app), core, "Reset brings its own toolbar back");
    choose(&mut app, "essentials");
    assert_eq!(layout(&app), mine);
}

#[test]
fn a_workspace_saved_from_core_tools_leaves_the_users_toolbar_alone() {
    for captures in [false, true] {
        let mut app = app();
        let mine = customize(&mut app, "Frame");
        choose(&mut app, "coreTools");
        let core = layout(&app);
        invoke(&mut app, "workspace.new", json!({"name": "Small", "toolbar": captures}));
        assert_eq!(layout(&app), if captures { core.clone() } else { mine.clone() }, "captures: {captures}");
        choose(&mut app, "coreTools");
        assert_eq!(layout(&app), core, "captures: {captures}");
        choose(&mut app, "small");
        choose(&mut app, "essentials");
        assert_eq!(layout(&app), mine, "captures: {captures}");
    }
}

//! #27197: the Core Tools workspace has a small toolbar of its own, and the user's toolbar comes back after it.

use std::sync::Arc;

use craft::settings::testing::MemoryFiles;
use photocraft_engine::prefs::{SavedPrefsExt, ToolbarCustomization, ToolbarLayout};
use serde_json::{Value, json};

use crate::{PhotocraftApp, menus, workspace_ui};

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

#[test]
fn a_restart_after_a_reset_on_quit_keeps_the_toolbar_of_core_tools() {
    let mut app = app();
    choose(&mut app, "coreTools");
    let edited = customize(&mut app, "Crop");
    assert_ne!(edited, layout_of_core_tools());
    // The frames and the exit keep the toolbar of Core Tools; Reset Preferences On Quit then resets the toolbar and
    // keeps the saved workspace settings.
    workspace_ui::sync_own_toolbar(&mut app);
    app.session.prefs.edit(|p| p.toolbar = ToolbarCustomization::default());
    let mut app = restarted(&app);
    assert_eq!(app.workspaces.set.current, "coreTools");
    assert_eq!(layout(&app), edited, "the toolbar Core Tools had comes back");
    choose(&mut app, "essentials");
    choose(&mut app, "coreTools");
    assert_eq!(layout(&app), edited, "leaving Core Tools does not store the default toolbar as its own");
}

#[test]
fn a_reset_on_quit_without_a_kept_toolbar_gives_core_tools_its_own() {
    let mut app = app();
    choose(&mut app, "coreTools");
    let core = layout(&app);
    app.session.prefs.edit(|p| p.toolbar = ToolbarCustomization::default());
    let app = restarted(&app);
    assert_eq!(layout(&app), core);
}

#[test]
fn a_default_toolbar_the_user_chose_in_core_tools_lasts_across_a_restart() {
    let mut app = app();
    choose(&mut app, "coreTools");
    let edited = customize(&mut app, "Crop");
    workspace_ui::sync_own_toolbar(&mut app);
    app.run("edit.toolbar", json!({"reset": true})).unwrap();
    let all_tools = layout(&app);
    assert_ne!(all_tools, edited);
    workspace_ui::sync_own_toolbar(&mut app);
    let mut app = restarted(&app);
    assert_eq!(layout(&app), all_tools, "Restore Defaults in Customize Toolbar stays");
    choose(&mut app, "essentials");
    choose(&mut app, "coreTools");
    assert_eq!(layout(&app), all_tools);
}

fn stored_app(files: &Arc<MemoryFiles>) -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), crate::testing::services_over(files))
}

#[test]
fn an_immediate_save_keeps_the_default_toolbar_chosen_in_core_tools() {
    let files = Arc::new(MemoryFiles::new());
    let mut app = stored_app(&files);
    choose(&mut app, "coreTools");
    customize(&mut app, "Crop");
    crate::prefs_ui::save_preferences(&mut app).unwrap();
    app.run("edit.toolbar", json!({"reset": true})).unwrap();
    let all_tools = layout(&app);
    // Done in Customize Toolbar saves at once, and the app may stop before another frame runs.
    crate::prefs_ui::save_preferences(&mut app).unwrap();
    drop(app);
    assert_eq!(layout(&stored_app(&files)), all_tools);
}

/// A change of another setting, so that the save has something to write and merges the file.
fn save_a_change(app: &mut PhotocraftApp) {
    app.session.prefs.edit(|p| p.interface.show_tooltips = !p.interface.show_tooltips);
    crate::prefs_ui::save_preferences(app).unwrap();
}

#[test]
fn two_windows_keep_the_toolbars_of_their_own_workspaces() {
    let files = Arc::new(MemoryFiles::new());
    let mut core = stored_app(&files);
    choose(&mut core, "coreTools");
    let edited = customize(&mut core, "Crop");
    crate::prefs_ui::save_preferences(&mut core).unwrap();
    let mut shared = stored_app(&files);
    choose(&mut shared, "essentials");
    let mine = customize(&mut shared, "Frame");
    crate::prefs_ui::save_preferences(&mut shared).unwrap();

    // The window in Core Tools merges the toolbar of Essentials.
    save_a_change(&mut core);
    assert_eq!(layout(&core), edited, "Core Tools keeps its toolbar");
    assert_eq!(layout(&stored_app(&files)), edited, "also in the file");
    // The window in Essentials merges the toolbar of Core Tools.
    save_a_change(&mut shared);
    assert_eq!(layout(&shared), mine, "Essentials keeps the shared toolbar");

    for app in [&mut core, &mut shared] {
        choose(app, "coreTools");
        assert_eq!(layout(app), edited);
        choose(app, "essentials");
        assert_eq!(layout(app), mine);
    }
}

#[test]
fn core_tools_deleted_in_another_window_keeps_its_toolbar_until_it_is_left() {
    let files = Arc::new(MemoryFiles::new());
    let mut core = stored_app(&files);
    let mine = layout(&core);
    choose(&mut core, "coreTools");
    let edited = customize(&mut core, "Crop");
    crate::prefs_ui::save_preferences(&mut core).unwrap();
    let mut other = stored_app(&files);
    choose(&mut other, "essentials");
    invoke(&mut other, "window.workspace.deleteWorkspace", json!({"name": "Core Tools"}));
    crate::prefs_ui::save_preferences(&mut other).unwrap();

    save_a_change(&mut core);
    assert_eq!(layout(&core), edited);
    save_a_change(&mut other);
    assert_eq!(layout(&other), mine, "the other window keeps the shared toolbar");
    choose(&mut core, "essentials");
    assert_eq!(layout(&core), mine, "the shared toolbar comes back");
}

#[test]
fn a_shared_toolbar_saved_over_core_tools_waits_for_essentials_at_the_next_launch() {
    let mut app = app();
    choose(&mut app, "coreTools");
    let core = layout(&app);
    workspace_ui::sync_own_toolbar(&mut app);
    // An earlier build falls back to Essentials and leaves the workspace id as it is.
    let mine = customize(&mut app, "Frame");
    let mut app = restarted(&app);
    assert_eq!(layout(&app), core);
    choose(&mut app, "essentials");
    assert_eq!(layout(&app), mine);
}

#[test]
fn the_exit_with_a_reset_on_quit_keeps_the_toolbar_of_core_tools() {
    let files = Arc::new(MemoryFiles::new());
    let mut app = stored_app(&files);
    choose(&mut app, "coreTools");
    let edited = customize(&mut app, "Crop");
    app.run(photocraft_engine::prefs::RESET_ON_QUIT, json!({})).unwrap();
    // No frame runs: the exit keeps the toolbar, resets the preferences and writes them.
    eframe::App::on_exit(app.as_mut());
    drop(app);
    assert_eq!(layout(&stored_app(&files)), edited);
}

fn layout_of_core_tools() -> ToolbarLayout {
    let mut app = app();
    choose(&mut app, "coreTools");
    layout(&app)
}

#[test]
fn a_saved_workspace_named_core_tools_keeps_working_after_the_built_in_took_the_name() {
    let mut app = app();
    invoke(&mut app, "workspace.new", json!({"name": "Mine"}));
    let id = app.workspaces.set.current.clone();
    let mut stored = app.session.prefs().workspace_set.clone();
    stored["saved"][0]["name"] = json!("Core Tools");
    app.session.prefs.edit(|p| p.workspace_set = stored);
    let mut app = restarted(&app);
    assert_eq!(app.workspaces.set.current, id, "it is still the current workspace");
    let saved = app.workspaces.set.find(&id).unwrap();
    assert_eq!(saved.name, "Core Tools (2)");
    choose(&mut app, "coreTools");
    assert_eq!(app.workspaces.set.current, "coreTools", "the name Core Tools is the built-in's");
    invoke(&mut app, "window.workspace.select", json!({"name": "Core Tools (2)"}));
    assert_eq!(app.workspaces.set.current, id, "the saved workspace is reached by its new name");
    invoke(&mut app, "workspace.new", json!({"name": "Core Tools (2)"}));
    assert_eq!(app.workspaces.set.current, id, "and saved over under it");
}

#[test]
fn the_earlier_format_keeps_workspaces_named_core_tools_and_core_tools_2() {
    let mut app = app();
    let entry = |shortcut: &str| json!({"shortcuts": {"probe": shortcut}});
    app.session.prefs.edit(|p| {
        p.workspaces.insert("Core Tools".to_owned(), entry("a"));
        p.workspaces.insert("Core Tools (2)".to_owned(), entry("b"));
        p.workspaces.insert("Core Tools (3)".to_owned(), entry("c"));
        p.workspace_set = Value::Null;
    });
    workspace_ui::load(&mut app);
    let mut names: Vec<_> = app.workspaces.set.saved.iter().map(|w| w.name.clone()).collect();
    names.sort();
    assert_eq!(names.len(), 3, "no workspace was saved over another: {names:?}");
    assert!(names.contains(&"Core Tools (2)".to_owned()) && names.contains(&"Core Tools (3)".to_owned()), "{names:?}");
    assert!(names.contains(&"Core Tools (4)".to_owned()), "the built-in's name moved past the taken ones: {names:?}");
}

//! Each workspace keeps for itself whether its options bar shows.

use serde_json::{Value, json};

use crate::PhotocraftApp;

fn app() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default())
}

fn invoke(app: &mut PhotocraftApp, id: &str, params: Value) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, params).unwrap();
}

/// Runs the Window › Workspace command `id` and says whether the options bar shows after it.
fn shown_after(app: &mut PhotocraftApp, id: &str) -> bool {
    invoke(app, id, json!({}));
    app.ui.panels.options_bar
}

#[test]
fn hiding_the_bar_counts_only_for_its_own_workspace() {
    let mut app = app();
    invoke(&mut app, "window.workspace.essentials", json!({}));
    invoke(&mut app, "window.panel.options", json!({}));
    assert!(!shown_after(&mut app, "window.workspace.essentials"), "choosing the current workspace again changes nothing");

    assert!(shown_after(&mut app, "window.workspace.photography"), "Photography has its own bar");
    assert!(shown_after(&mut app, "window.workspace.painting"), "Painting too");
    assert!(!shown_after(&mut app, "window.workspace.essentials"), "Essentials was left without it");

    // Reset shows the bar, and it stays shown when the workspace is left and chosen again.
    assert!(shown_after(&mut app, "workspace.reset"));
    invoke(&mut app, "window.workspace.photography", json!({}));
    assert!(shown_after(&mut app, "window.workspace.essentials"));
}

#[test]
fn a_saved_workspace_comes_back_as_it_was_saved_also_after_a_restart() {
    let mut app = app();
    invoke(&mut app, "window.panel.options", json!({}));
    invoke(&mut app, "workspace.new", json!({"name": "No Bar"}));
    let saved = format!("window.workspace.{}", app.workspaces.set.current);
    assert!(!app.ui.panels.options_bar, "saving leaves the bar as it is");
    assert!(shown_after(&mut app, "window.workspace.photography"));

    let prefs = app.session.prefs().clone();
    let mut restarted = self::app();
    restarted.session.prefs.edit(|p| *p = prefs);
    crate::workspace_ui::load(&mut restarted);
    assert!(!shown_after(&mut restarted, &saved), "the workspace was saved without the bar");
    assert!(!shown_after(&mut restarted, "window.workspace.essentials"), "the workspace it was saved from was left without it");
    assert!(shown_after(&mut restarted, "window.workspace.photography"));
}

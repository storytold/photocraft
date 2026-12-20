//! #15545: on the default workspace, Window › Character opens a group of two tabs, Character (in front) and
//! Paragraph, as the reference application does; Window › Paragraph opens the same group with Paragraph in front. The
//! default workspace closes the two panels together, so opening either brings the other back as a tab of its group,
//! also after a relaunch reads the remembered workspace.

use serde_json::{Value, json};

use super::probe::group_of;
use super::{is_front, is_shown};
use crate::PhotocraftApp;

/// A fresh app: the default workspace, as a first launch shows it.
fn app() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default())
}

/// Runs `id` as the Window menu does.
fn invoke(app: &mut PhotocraftApp, id: &str, params: Value) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, params).unwrap_or_else(|e| panic!("{id}: {e}"));
}

/// Runs Window › `panel` on `app`, whose Character and Paragraph panels are closed, and checks that `panel` fronts a
/// group that holds both of them, with `other` behind it.
fn opens_the_pair(app: &mut PhotocraftApp, panel: &str, other: &str) {
    assert!(!is_shown(app, "character") && !is_shown(app, "paragraph"), "Character and Paragraph start closed");
    invoke(app, &format!("window.panel.{panel}"), json!({}));
    assert!(is_front(app, panel), "Window › {panel} brings {panel} to the front");
    let group = group_of(app, panel);
    assert!(group.iter().any(|member| member == other), "{other} is a tab of {panel}'s group: {group:?}");
    assert_eq!(group_of(app, other), group, "{panel} and {other} share one group");
    assert!(is_shown(app, other) && !is_front(app, other), "{other} sits behind {panel}");
}

#[test]
fn window_character_opens_character_with_its_paragraph_tab() {
    opens_the_pair(&mut app(), "character", "paragraph");
}

#[test]
fn window_paragraph_opens_the_same_group_with_paragraph_in_front() {
    opens_the_pair(&mut app(), "paragraph", "character");
}

/// A launch that reads the remembered default workspace keeps the pair together.
#[test]
fn a_relaunch_on_the_remembered_workspace_keeps_the_pair_together() {
    let remembered = crate::dock::snapshot(&app());
    let mut relaunched = app();
    relaunched.session.prefs.remember(|prefs| {
        prefs.workspace.remember_workspace_changes = true;
        prefs.panel_layout = remembered;
    });
    crate::dock::restore(&mut relaunched);
    opens_the_pair(&mut relaunched, "character", "paragraph");
}

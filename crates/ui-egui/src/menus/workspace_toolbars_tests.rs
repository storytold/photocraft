//! #31114: Graphic and Web, Motion, Painting and Photography each have a toolbar of their own, and the user's toolbar
//! waits for Essentials.

use photocraft_engine::prefs::{SavedPrefsExt, ToolbarLayout};
use serde_json::{Value, json};

use crate::{PhotocraftApp, menus};

fn app() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default())
}

fn invoke(app: &mut PhotocraftApp, id: &str) {
    let ctx = app.ctx().clone();
    menus::invoke(app, &ctx, id, json!({})).unwrap();
}

fn layout(app: &PhotocraftApp) -> ToolbarLayout {
    app.session.prefs().toolbar.layout()
}

/// Moves `tool` alone to Extra Tools of an otherwise default toolbar.
fn customize(app: &mut PhotocraftApp, tool: &str) -> ToolbarLayout {
    app.run("edit.toolbar", json!({"reset": true, "extras": [[tool]]})).unwrap();
    layout(app)
}

fn all_tools(layout: &ToolbarLayout) -> Vec<&String> {
    let mut tools: Vec<_> = layout.toolbar.iter().chain(&layout.extras).flatten().collect();
    tools.sort();
    tools
}

#[test]
fn each_of_the_four_workspaces_has_its_own_toolbar_and_essentials_keeps_the_users() {
    let mut app = app();
    let mine = customize(&mut app, "Frame");
    let mut seen = vec![mine.clone()];
    for id in ["graphicAndWeb", "motion", "painting", "photography"] {
        invoke(&mut app, &format!("window.workspace.{id}"));
        let own = layout(&app);
        assert!(!seen.contains(&own), "{id} has a toolbar of its own");
        // A misspelt name in a slot list would drop out of its slot, and the tool would land behind the grouped extras.
        assert_eq!(all_tools(&own), all_tools(&mine), "{id}: every other tool is in Extra Tools");
        let beside_bucket = |groups: &[Vec<String>]| groups.iter().any(|g| ["PaintBucket", "OutlineFill"].iter().all(|t| g.iter().any(|tool| tool == t)));
        assert!(beside_bucket(&own.toolbar) || beside_bucket(&own.extras), "{id}: Outline Fill goes with Paint Bucket");

        customize(&mut app, "Crop");
        invoke(&mut app, "workspace.reset");
        assert_eq!(layout(&app), own, "Reset brings the slots of {id} back");
        seen.push(own);
    }
    invoke(&mut app, "window.workspace.essentials");
    assert_eq!(layout(&app), mine);
    invoke(&mut app, "workspace.reset");
    assert_eq!(layout(&app), mine, "Reset on Essentials keeps a customised toolbar");
}

/// Preferences of a build in which Painting used the toolbar of Essentials name Painting as the current workspace, and
/// no toolbar waits in them.
#[test]
fn preferences_saved_in_painting_by_an_earlier_build_keep_the_users_toolbar_for_essentials() {
    for customized in [false, true] {
        let mut old = app();
        let mine = if customized { customize(&mut old, "Frame") } else { layout(&old) };
        let toolbar = old.session.prefs().toolbar.clone();
        invoke(&mut old, "window.workspace.painting");
        let painting = layout(&old);
        old.session.prefs.edit(|p| {
            p.toolbar = toolbar;
            p.workspace_extras.clear();
        });
        let mut session = photocraft_engine::Session::new();
        session.load_prefs_json(&old.session.prefs_to_json()).unwrap();
        let mut app = PhotocraftApp::new(session, crate::Services::default());
        assert_eq!(app.workspaces.set.current, "painting");
        assert_eq!(layout(&app), if customized { mine.clone() } else { painting.clone() }, "customized: {customized}");
        invoke(&mut app, "workspace.reset");
        assert_eq!(layout(&app), painting, "customized: {customized}");
        invoke(&mut app, "window.workspace.essentials");
        assert_eq!(layout(&app), mine, "customized: {customized}");
    }
}

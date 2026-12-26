//! #29138: a workspace that captured shortcuts or menus keeps the edits made to them while it is active, and all others
//! share one general set.

use std::sync::Arc;

use craft::settings::testing::MemoryFiles;
use craft::settings::{Location, OpenOptions, SettingsStore};
use photocraft_engine::Session;
use photocraft_engine::prefs::{SavedPrefs, WorkspaceSets};
use serde_json::{Value, json};

use crate::{PhotocraftApp, Services, menus};

const PLAY: &str = "actions.play:Sepia";

fn invoke(app: &mut PhotocraftApp, id: &str, params: Value) {
    let ctx = app.ctx().clone();
    menus::invoke(app, &ctx, id, params).unwrap();
}

/// Gives the brush the key `key` and Edit › Fill the menu colour `color`, each saved as a set of that name.
fn edit(app: &mut PhotocraftApp, key: &str, color: &str) {
    app.run("prefs.set", json!({"values": {"shortcuts.tools.select.brush": key, "menus.colors.edit.fill": color}})).unwrap();
    app.run("edit.keyboardShortcuts", json!({"saveSet": key})).unwrap();
    app.run("edit.menus", json!({"saveSet": color})).unwrap();
}

/// The brush's key and the colour of Edit › Fill ("" for none). The names of the sets in use must go with them.
fn now(app: &PhotocraftApp) -> (String, String) {
    let p = app.session.prefs();
    let shown = (p.shortcuts.get("tools.select.brush").cloned().unwrap_or_default(), p.menus.colors.get("edit.fill").cloned().unwrap_or_default());
    assert_eq!((&p.shortcut_set, &p.menu_set), (&shown.0, &shown.1), "the sets in use");
    shown
}

fn pair(key: &str, color: &str) -> (String, String) {
    (key.to_owned(), color.to_owned())
}

#[test]
fn edits_stay_with_the_workspace_that_captured_the_set() {
    // One box ticked alone leaves the other set general.
    for (keys, colors) in [(true, true), (true, false), (false, true)] {
        let of = |own: (&str, &str), general: (&str, &str)| pair(if keys { own.0 } else { general.0 }, if colors { own.1 } else { general.1 });
        let files = Arc::new(MemoryFiles::new());
        let open_app = || {
            let options = OpenOptions::new(Location::Dir("/memory/photocraft".into())).files(files.clone());
            let services = Services { settings: Some(SettingsStore::<SavedPrefs>::open_with(options)), ..Default::default() };
            PhotocraftApp::new(Session::new(), services)
        };
        let mut app = open_app();
        edit(&mut app, "N", "red");
        invoke(&mut app, "workspace.new", json!({"name": "Retouch", "keyboardShortcuts": keys, "menus": colors}));
        edit(&mut app, "U", "blue");
        // An action's function key belongs to the action, not to the workspace.
        app.session.prefs.edit(|p| p.shortcuts.insert(PLAY.into(), "F2".into()));

        // A restart in Retouch keeps its edits apart from the general sets.
        crate::prefs_ui::save_preferences(&mut app).unwrap();
        drop(app);
        let mut app = open_app();

        // What Retouch captured is the general set as it was; what it did not capture is general and was edited.
        invoke(&mut app, "window.workspace.painting", json!({}));
        let general = of(("N", "red"), ("U", "blue"));
        assert_eq!(now(&app), general, "general after a visit, {keys} {colors}");
        crate::prefs_ui::save_preferences(&mut app).unwrap();
        drop(app);

        let mut app = open_app();
        invoke(&mut app, "window.workspace.retouch", json!({}));
        assert_eq!(now(&app), pair("U", "blue"), "chosen again after a restart, {keys} {colors}");
        invoke(&mut app, "workspace.reset", json!({}));
        assert_eq!(now(&app), of(("N", "red"), ("U", "blue")), "reset, {keys} {colors}");

        // A workspace made from Retouch without the boxes starts with the general sets.
        edit(&mut app, "I", "green");
        let general = of((&general.0, &general.1), ("I", "green"));
        invoke(&mut app, "workspace.new", json!({"name": "Plain"}));
        assert_eq!(now(&app), general, "new without a capture, {keys} {colors}");
        assert_eq!(app.session.prefs().shortcuts.get(PLAY).map(String::as_str), Some("F2"));
    }
}

#[test]
fn sets_in_use_before_there_was_a_general_one_are_kept_and_a_reset_clears_it() {
    let mut app = PhotocraftApp::new(Session::new(), Services::default());
    for name in ["First", "Second"] {
        edit(&mut app, "N", "red");
        invoke(&mut app, "workspace.new", json!({"name": name, "keyboardShortcuts": true, "menus": true}));
    }
    // An earlier version left the edits only in the live settings; they become general as the app starts.
    edit(&mut app, "U", "blue");
    app.session.prefs.edit(|p| p.workspace_general = WorkspaceSets::default());
    crate::workspace_ui::load(&mut app);
    edit(&mut app, "I", "green");
    invoke(&mut app, "window.workspace.first", json!({}));
    invoke(&mut app, "window.workspace.painting", json!({}));
    assert_eq!(now(&app), pair("U", "blue"), "general after the update");

    // Reset All Preferences in a capturing workspace resets the general sets too, and the edits kept with Second.
    invoke(&mut app, "window.workspace.first", json!({}));
    app.run("prefs.reset", json!({})).unwrap();
    edit(&mut app, "N", "red");
    invoke(&mut app, "window.workspace.painting", json!({}));
    assert_eq!(now(&app), pair("", ""));
    invoke(&mut app, "window.workspace.second", json!({}));
    assert_eq!(now(&app), pair("N", "red"), "as captured");
}

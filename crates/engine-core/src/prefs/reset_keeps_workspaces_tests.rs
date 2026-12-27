use super::{SavedPrefsExt, Session};
use serde_json::json;

fn with_saved_workspace() -> Session {
    let mut session = crate::session();
    session.execute("edit.toolbar", json!({"extras": [["Frame"]]})).unwrap();
    session.execute("prefs.set", json!({"path": "shortcuts.tools.select.brush", "value": "F8"})).unwrap();
    session.edit_prefs(|prefs| {
        prefs.workspace_set = json!({
            "saved": [{
                "id": "retouch", "name": "Retouch",
                "layout": {"version": 4, "layout": {"root": null, "floating": []}, "hidden": []},
                "chrome": {"menu_bar": true, "tool_rail": true, "options_bar": true, "status_bar": true},
                "keeps_toolbar": true, "keeps_shortcuts": true, "keeps_menus": true
            }],
            "current": "retouch"
        });
        prefs.deleted_workspaces.insert("motion".into(), true);
        prefs
            .workspace_extras
            .insert("retouch".into(), json!({"toolbar": prefs.toolbar, "shortcuts": prefs.shortcuts, "menus": {"colors": {"edit.fill": "red"}}}));
    });
    session
}

#[test]
fn full_reset_keeps_saved_workspaces_and_captures_after_reload() {
    let mut session = with_saved_workspace();
    let before = session.execute("prefs.get", json!({})).unwrap();
    let mut reloaded = crate::session();
    let defaults = reloaded.execute("prefs.get", json!({})).unwrap();
    assert_ne!(before["toolbar"], defaults["toolbar"]);
    assert_ne!(before["shortcuts"], defaults["shortcuts"]);

    let reset = session.execute("prefs.reset", json!({})).unwrap();
    assert_eq!(reset["toolbar"], defaults["toolbar"]);
    assert_eq!(reset["shortcuts"], defaults["shortcuts"]);
    assert_eq!(reset["workspaceSet"], before["workspaceSet"]);
    assert_eq!(reset["deletedWorkspaces"], json!({"motion": true}));
    assert_eq!(reset["workspaceExtras"], before["workspaceExtras"]);

    reloaded.load_prefs_json(&session.prefs_to_json()).unwrap();
    let saved = reloaded.execute("prefs.get", json!({})).unwrap();
    assert_eq!(saved["workspaceSet"], before["workspaceSet"]);
    assert_eq!(saved["workspaceExtras"], before["workspaceExtras"]);
    assert_eq!(saved["toolbar"], defaults["toolbar"]);
    assert_eq!(saved["shortcuts"], defaults["shortcuts"]);
}

#[test]
fn toolbar_only_reset_keeps_shortcuts_and_saved_workspace_captures() {
    let mut session = with_saved_workspace();
    let mut defaults = crate::session();
    let toolbar = defaults.execute("prefs.get", json!({"path": "toolbar"})).unwrap();
    let before = session.execute("prefs.get", json!({})).unwrap();

    assert_eq!(session.execute("prefs.reset", json!({"path": "toolbar"})).unwrap(), toolbar);
    let after = session.execute("prefs.get", json!({})).unwrap();
    assert_eq!(after["shortcuts"], before["shortcuts"]);
    assert_eq!(after["workspaceSet"], before["workspaceSet"]);
    assert_eq!(after["workspaceExtras"], before["workspaceExtras"]);
}

#[test]
fn full_reset_keeps_legacy_workspaces_pending_migration() {
    let mut session = crate::session();
    session.load_prefs_json(r#"{"workspaces":{"Retouch":{"toolbar":{"extras":[["Frame"]]}}}}"#).unwrap();
    let before = session.prefs().workspaces.clone();
    assert!(!before.is_empty());

    session.execute("prefs.reset", json!({})).unwrap();
    assert_eq!(session.prefs().workspaces, before);
}

#[test]
fn prefs_set_and_reset_cannot_change_the_deleted_workspaces() {
    let mut s = with_saved_workspace();
    for (path, value) in
        [("deletedWorkspaces", json!({"motion": false})), ("deletedWorkspaces.motion", json!(false)), ("", json!({"deletedWorkspaces": {"motion": false}}))]
    {
        assert!(s.execute("prefs.set", json!({"path": path, "value": value})).is_err(), "{path}");
    }
    assert!(s.execute("prefs.reset", json!({"path": "deletedWorkspaces"})).is_err());
    assert_eq!(s.prefs().deleted_workspaces.get("motion"), Some(&true));
}

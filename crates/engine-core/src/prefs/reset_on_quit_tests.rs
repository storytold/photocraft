use super::{RESET_ON_QUIT, RawWorkflowPreset, SavedPrefsExt, finish_preferences_on_quit};
use crate::color_cmds::ColorExt;
use serde_json::json;
use std::sync::Arc;

#[test]
fn reset_on_quit_only_changes_saved_settings_after_the_mark() {
    let mut session = crate::session();
    session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    session.execute("layer.new.layer", json!({"name": "Keep this layer"})).unwrap();
    session.execute("prefs.set", json!({"values": {"general.beepWhenDone": true, "performance.historyStates": 12}})).unwrap();
    session.execute("document.presets.save", json!({"name": "Test Canvas", "settings": {"width": 64, "height": 32, "resolution": 72}})).unwrap();
    session.color_mut().settings.ask_on_missing = !session.color().settings.ask_on_missing;
    session.edit_prefs(|p| {
        p.file_handling.recent_files.push("example.psd".into());
        p.file_handling.recent_opened.insert("example.psd".into(), 1234);
        p.shortcut_sets.insert("Custom Keys".into(), Default::default());
        p.menu_sets.insert("Custom Menus".into(), Default::default());
        p.workspace_extras.insert("Custom Workspace".into(), json!({"toolbar": p.toolbar}));
        p.raw_defaults.workflow_presets.push(RawWorkflowPreset { name: "Custom RAW".into(), ..Default::default() });
    });

    let before = session.saved_prefs();
    let doc = session.active().unwrap().doc.clone();
    let history_len = session.active().unwrap().history.entries().len();
    assert!(session.execute(RESET_ON_QUIT, json!({"now": true})).is_err());
    assert!(!finish_preferences_on_quit(&mut session).unwrap());
    assert_eq!(session.execute(RESET_ON_QUIT, json!({})).unwrap()["scheduled"], true);
    assert_eq!(session.saved_prefs(), before);
    assert!(!session.prefs_to_json().contains("resetOnQuit"));

    // The frontend's final tool snapshot can arrive after the mark.
    session.prefs.remember(|p| p.selected_tool = json!("eraser"));
    assert!(finish_preferences_on_quit(&mut session).unwrap());
    let mut expected = crate::session().saved_prefs();
    expected.prefs.file_handling.recent_files = before.prefs.file_handling.recent_files;
    expected.prefs.file_handling.recent_opened = before.prefs.file_handling.recent_opened;
    expected.prefs.shortcut_sets = before.prefs.shortcut_sets;
    expected.prefs.menu_sets = before.prefs.menu_sets;
    expected.prefs.workspace_extras = before.prefs.workspace_extras;
    expected.prefs.raw_defaults.workflow_presets = before.prefs.raw_defaults.workflow_presets;
    expected.presets = before.presets;
    assert_eq!(session.saved_prefs(), expected);
    assert!(Arc::ptr_eq(&session.active().unwrap().doc, &doc));
    assert_eq!(session.active().unwrap().history.entries().len(), history_len);
    assert!(!finish_preferences_on_quit(&mut session).unwrap());
}

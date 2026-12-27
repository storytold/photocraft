use super::{
    PIXEL_ASPECT_RATIOS_COPY_SECTION, PIXEL_ASPECT_RATIOS_SECTION, RESET_ON_QUIT, RawWorkflowPreset, SavedPrefsExt, finish_preferences_on_quit, reset_saved,
};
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
        p.sections.insert(PIXEL_ASPECT_RATIOS_SECTION.into(), json!({"deleted": [], "saved": [{"name": "Cinema", "ratio": 1.5}]}));
        p.sections.insert(PIXEL_ASPECT_RATIOS_COPY_SECTION.into(), json!({"deleted": [], "saved": [{"name": "Cinema", "ratio": 1.5}]}));
        p.sections.insert("test.dialog".into(), json!({"width": 300}));
        p.shortcut_sets.insert("Custom Keys".into(), Default::default());
        p.user_dictionary.push("Photocraft".into());
        p.menu_sets.insert("Custom Menus".into(), Default::default());
        p.workspace_extras.insert("Custom Workspace".into(), json!({"toolbar": p.toolbar}));
        p.raw_defaults.workflow_presets.push(RawWorkflowPreset { name: "Custom RAW".into(), ..Default::default() });
    });

    let before = session.saved_prefs();
    let mut at_startup = before.clone();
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
    expected.prefs.user_dictionary = before.prefs.user_dictionary;
    expected.prefs.workspace_extras = before.prefs.workspace_extras;
    expected.prefs.raw_defaults.workflow_presets = before.prefs.raw_defaults.workflow_presets;
    for key in [PIXEL_ASPECT_RATIOS_SECTION, PIXEL_ASPECT_RATIOS_COPY_SECTION] {
        expected.prefs.sections.insert(key.into(), before.prefs.sections[key].clone());
    }
    expected.presets = before.presets;
    assert_eq!(session.saved_prefs(), expected);
    // A reset at startup, from the file alone, leaves the same settings.
    reset_saved(&mut at_startup).unwrap();
    assert_eq!(at_startup, expected);
    assert!(Arc::ptr_eq(&session.active().unwrap().doc, &doc));
    assert_eq!(session.active().unwrap().history.entries().len(), history_len);
    assert!(!finish_preferences_on_quit(&mut session).unwrap());
}

#[test]
fn the_recent_file_limit_resets_only_when_the_kept_list_fits_the_default() {
    let default = crate::session().prefs().file_handling.recent_file_count;
    let raised = default + 10;
    let after = |files: u32| {
        let mut session = crate::session();
        session.edit_prefs(|p| {
            p.file_handling.recent_file_count = raised;
            p.file_handling.recent_files = (0..files).map(|n| format!("{n}.psd")).collect();
        });
        session.execute(RESET_ON_QUIT, json!({})).unwrap();
        assert!(finish_preferences_on_quit(&mut session).unwrap());
        assert_eq!(session.prefs().file_handling.recent_files.len(), files as usize);
        session.prefs().file_handling.recent_file_count
    };
    assert_eq!(after(default), default);
    assert_eq!(after(default + 1), raised);
}

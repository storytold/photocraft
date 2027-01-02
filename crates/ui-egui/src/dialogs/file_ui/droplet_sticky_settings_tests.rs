//! #13716: Create Droplet remembers only successful form settings, keeping panel Set/Action defaults.

use crate::PhotocraftApp;
use craft::automation::actions::{Action, ActionStep};
use craft::automation::ui::actions::ActionSelection;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog};
use craft::ui::runtime::memory::{SaveKey, set_saved_value};
use photocraft_engine::actions_cmds::ActionsExt;
use serde_json::{Value, json};

const COMMAND: &str = "file.automate.createDroplet";

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    for (name, set) in [("First action", "First set"), ("Second action", "Second set")] {
        let mut action = Action::new(name, vec![ActionStep::new("image.adjustments.invert", json!({}))]);
        action.set = Some(set.into());
        app.session.actions_mut().list.push(action).unwrap();
    }
    app.ui.actions.panel.selected = Some(ActionSelection::Action(0));
    app
}

fn open(app: &mut PhotocraftApp) -> DialogId {
    let id = crate::dialogs::file_forms::open_create_droplet(app).unwrap();
    for _ in 0..3 {
        crate::dialogs::testing::show(app);
    }
    id
}

fn field(app: &PhotocraftApp, id: DialogId, key: &str) -> Value {
    serde_json::to_value(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields()).unwrap().get(key).cloned().unwrap_or(Value::Null)
}

fn set(app: &mut PhotocraftApp, id: DialogId, key: &str, value: Value) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, key, value).unwrap();
}

fn saved_settings(path: &std::path::Path, output: &std::path::Path) -> Value {
    json!({"path": path.to_string_lossy(), "name": "Saved droplet", "output": output.to_string_lossy(), "errors": "log", "errorLog": path.with_extension("log").to_string_lossy(),
        "format": "png", "destination": "folder", "overrideSaveAs": true,
        "overrideOpen": true, "includeSubfolders": true, "suppressOpenOptions": true, "suppressWarnings": true})
}

fn save(app: &mut PhotocraftApp, values: &Value) {
    let id = open(app);
    for key in ["destination", "errors"] {
        if let Some(value) = values.get(key) {
            set(app, id, key, value.clone());
        }
    }
    for (key, value) in values.as_object().unwrap() {
        if !matches!(key.as_str(), "destination" | "errors") {
            set(app, id, key, value.clone());
        }
    }
    crate::dialogs::testing::confirm(app, id).unwrap();
    assert!(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).is_none(), "successful OK closes Create Droplet");
    // A bare test executable can save the droplet and still warn that no CLI is installed.
    // Accept only that notice, and clear it before the test opens the next form.
    for dialog in app.framework.dialogs.open_dialogs() {
        let message = dialog.fields.as_ref().and_then(|fields| fields.get("message")).and_then(Value::as_str);
        assert!(
            dialog.key.as_deref() == Some("alert") && message.is_some_and(|message| message.contains("was not found beside this program")),
            "unexpected dialog after saving Create Droplet: {message:?}",
        );
        crate::dialogs::testing::confirm(app, dialog.id).unwrap();
    }
    assert!(std::path::Path::new(values["path"].as_str().unwrap()).is_file(), "the command actually saved the droplet");
}

fn assert_settings(app: &PhotocraftApp, id: DialogId, values: &Value) {
    for (key, value) in values.as_object().unwrap() {
        assert_eq!(&field(app, id, key), value, "remembered {key}");
    }
}

#[test]
fn successful_ok_remembers_name_and_settings_but_set_and_action_follow_the_panel() {
    let dir = tempfile::tempdir().unwrap();
    let values = saved_settings(&dir.path().join("saved.pcdroplet"), &dir.path().join("output"));
    let mut app = app();
    save(&mut app, &values);
    let written: Value = serde_json::from_slice(&std::fs::read(values["path"].as_str().unwrap()).unwrap()).unwrap();
    assert_eq!(written["name"], values["name"]);
    let id = open(&mut app);
    assert_settings(&app, id, &values);
    crate::dialogs::testing::cancel(&mut app, id).unwrap();
    app.ui.actions.panel.selected = Some(ActionSelection::Action(1));
    let id = open(&mut app);
    assert_settings(&app, id, &values);
    assert_eq!(field(&app, id, "name"), values["name"]);
    assert_eq!(field(&app, id, "set"), json!("Second set"));
    assert_eq!(field(&app, id, "action"), json!("Second action"));
}

#[test]
fn cancel_keeps_the_last_successful_settings() {
    let dir = tempfile::tempdir().unwrap();
    let values = saved_settings(&dir.path().join("saved.pcdroplet"), &dir.path().join("output"));
    let mut app = app();
    save(&mut app, &values);
    let id = open(&mut app);
    set(&mut app, id, "path", json!(dir.path().join("cancelled.pcdroplet").to_string_lossy()));
    set(&mut app, id, "name", json!("Cancelled name"));
    set(&mut app, id, "errorLog", json!(dir.path().join("cancelled.log").to_string_lossy()));
    set(&mut app, id, "errors", json!("stop"));
    set(&mut app, id, "output", json!("cancelled-output"));
    set(&mut app, id, "format", json!("jpg"));
    set(&mut app, id, "overrideOpen", json!(false));
    crate::dialogs::testing::cancel(&mut app, id).unwrap();
    let id = open(&mut app);
    assert_settings(&app, id, &values);
    assert_eq!(field(&app, id, "name"), values["name"]);
    assert!(!dir.path().join("cancelled.pcdroplet").exists());
    assert!(!dir.path().join("cancelled.log").exists());
}

#[test]
fn cancel_before_ok_and_wrong_typed_memory_keep_field_defaults() {
    let mut app = app();
    let id = open(&mut app);
    let defaults: Vec<_> = ["path", "name", "output", "format", "destination", "overrideOpen"].map(|key| (key, field(&app, id, key))).into();
    set(&mut app, id, "path", json!("cancelled.pcdroplet"));
    crate::dialogs::testing::cancel(&mut app, id).unwrap();
    let id = open(&mut app);
    for (key, value) in &defaults {
        assert_eq!(field(&app, id, key), *value, "Cancel preserves default {key}");
    }
    crate::dialogs::testing::cancel(&mut app, id).unwrap();
    let corrupt: DialogFields = serde_json::from_value(json!({"path": true, "name": 12, "output": [1,2,3], "format": "missing-format", "destination": false, "overrideOpen": "true", "set": "Second set", "action": "Second action"})).unwrap();
    set_saved_value::<Option<DialogFields>>(app.ctx(), &SaveKey::named(crate::dialogs::params::memory_scope(COMMAND)), Some(corrupt));
    let id = open(&mut app);
    for (key, value) in &defaults {
        assert_eq!(field(&app, id, key), *value, "wrong type defaults {key}");
    }
    assert_eq!(field(&app, id, "set"), json!("First set"));
    assert_eq!(field(&app, id, "action"), json!("First action"));
}

#[test]
fn switching_actions_requires_fresh_consent_to_replace_the_remembered_droplet() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("first.pcdroplet");
    let values = saved_settings(&path, &dir.path().join("output"));
    let mut app = app();
    save(&mut app, &values);
    let original = std::fs::read(&path).unwrap();
    app.ui.actions.panel.selected = Some(ActionSelection::Action(1));
    let id = open(&mut app);
    assert_settings(&app, id, &values);
    set(&mut app, id, "name", json!("Second droplet"));
    assert!(crate::dialogs::testing::confirm(&mut app, id).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), original);
    set(&mut app, id, "replaceDroplet", json!(true));
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    let replaced: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(replaced["name"], json!("Second droplet"));

    let id = open(&mut app);
    assert!(crate::dialogs::testing::confirm(&mut app, id).is_err(), "replacement consent is never remembered");
    let other = dir.path().join("other.pcdroplet");
    set(&mut app, id, "path", json!(other.to_string_lossy()));
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    assert!(other.is_file(), "a different path needs no replacement consent");
}

#[test]
fn replacement_consent_is_cleared_when_path_changes_away_and_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("saved.pcdroplet");
    let other = dir.path().join("other.pcdroplet");
    let values = saved_settings(&path, &dir.path().join("output"));
    let mut app = app();
    save(&mut app, &values);
    let original = std::fs::read(&path).unwrap();
    let id = open(&mut app);

    set(&mut app, id, "replaceDroplet", json!(true));
    set(&mut app, id, "path", json!(other.to_string_lossy()));
    assert_ne!(field(&app, id, "replaceDroplet"), json!(true));
    set(&mut app, id, "path", json!(path.to_string_lossy()));
    assert_ne!(field(&app, id, "replaceDroplet"), json!(true));
    assert!(crate::dialogs::testing::confirm(&mut app, id).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), original);

    // Actual native picker answers go through HostRequests, not the automation setter.
    set(&mut app, id, "replaceDroplet", json!(true));
    for chosen in [&other, &path] {
        app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id).unwrap().answer_path("path", chosen.clone());
        for _ in 0..3 {
            crate::dialogs::testing::show(&mut app);
        }
        assert_eq!(field(&app, id, "path"), json!(chosen.to_string_lossy()));
        assert_ne!(field(&app, id, "replaceDroplet"), json!(true));
    }
    assert!(crate::dialogs::testing::confirm(&mut app, id).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), original);
    assert!(!other.exists());

    // Changing the action selection also retires the confirmation of the prior selection.
    set(&mut app, id, "replaceDroplet", json!(true));
    set(&mut app, id, "set", json!("Second set"));
    for _ in 0..3 {
        crate::dialogs::testing::show(&mut app);
    }
    assert_eq!(field(&app, id, "action"), json!("Second action"));
    assert_ne!(field(&app, id, "replaceDroplet"), json!(true));
    assert!(crate::dialogs::testing::confirm(&mut app, id).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), original);

    set(&mut app, id, "name", json!("Replacement"));
    set(&mut app, id, "replaceDroplet", json!(true));
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    let replaced: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(replaced["name"], json!("Replacement"));
}

#[test]
fn form_history_cannot_restore_replacement_consent_after_path_or_action_changes() {
    use crate::canvas::testing::{frame, key};
    use egui::{Key, Modifiers};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("saved.pcdroplet");
    let other = dir.path().join("other.pcdroplet");
    let values = saved_settings(&path, &dir.path().join("output"));
    let mut app = app();

    // Keep whole-form Undo/Redo for a fresh form with no replacement consent to restore.
    let id = open(&mut app);
    frame(&mut app);
    assert_eq!(field(&app, id, "includeSubfolders"), json!(false));
    set(&mut app, id, "includeSubfolders", json!(true));
    frame(&mut app);
    key(&mut app, Key::Z, Modifiers::COMMAND);
    assert_eq!(field(&app, id, "includeSubfolders"), json!(false));
    key(&mut app, Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
    assert_eq!(field(&app, id, "includeSubfolders"), json!(true));
    crate::dialogs::testing::cancel(&mut app, id).unwrap();

    save(&mut app, &values);
    let original = std::fs::read(&path).unwrap();
    let id = open(&mut app);
    frame(&mut app);
    set(&mut app, id, "replaceDroplet", json!(true));
    frame(&mut app);
    set(&mut app, id, "path", json!(other.to_string_lossy()));
    frame(&mut app);
    assert_ne!(field(&app, id, "replaceDroplet"), json!(true));
    for modifiers in [Modifiers::COMMAND, Modifiers::COMMAND | Modifiers::SHIFT] {
        key(&mut app, Key::Z, modifiers);
        assert_eq!(field(&app, id, "path"), json!(other.to_string_lossy()));
        assert_ne!(field(&app, id, "replaceDroplet"), json!(true));
    }
    set(&mut app, id, "path", json!(path.to_string_lossy()));
    frame(&mut app);
    assert!(crate::dialogs::testing::confirm(&mut app, id).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), original);
    assert!(!other.exists());

    // An Undo/Redo attempt after changing the action cannot restore the old permission either.
    set(&mut app, id, "replaceDroplet", json!(true));
    frame(&mut app);
    set(&mut app, id, "set", json!("Second set"));
    frame(&mut app);
    assert_eq!(field(&app, id, "action"), json!("Second action"));
    for modifiers in [Modifiers::COMMAND, Modifiers::COMMAND | Modifiers::SHIFT] {
        key(&mut app, Key::Z, modifiers);
        assert_eq!(field(&app, id, "action"), json!("Second action"));
        assert_ne!(field(&app, id, "replaceDroplet"), json!(true));
    }
    assert!(crate::dialogs::testing::confirm(&mut app, id).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), original);
    set(&mut app, id, "replaceDroplet", json!(true));
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
}

#[test]
fn explicit_and_implicit_droplet_suffixes_require_the_same_replacement_consent() {
    let dir = tempfile::tempdir().unwrap();
    let bare = dir.path().join("example");
    let actual = bare.with_extension("pcdroplet");
    let mut app = app();
    let id = open(&mut app);
    set(&mut app, id, "path", json!(bare.to_string_lossy()));
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    let original = std::fs::read(&actual).unwrap();
    let id = open(&mut app);
    set(&mut app, id, "name", json!("Replacement"));
    for alias in [actual.clone(), dir.path().join(".").join("example.pcdroplet")] {
        set(&mut app, id, "path", json!(alias.to_string_lossy()));
        assert!(crate::dialogs::testing::confirm(&mut app, id).is_err());
        assert_eq!(std::fs::read(&actual).unwrap(), original);
    }
    // The checkbox must be available for the same aliases that prevent unconfirmed OK.
    set(&mut app, id, "path", json!(actual.to_string_lossy()));
    set(&mut app, id, "replaceDroplet", json!(true));
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    let replacement: Value = serde_json::from_slice(&std::fs::read(&actual).unwrap()).unwrap();
    assert_eq!(replacement["name"], json!("Replacement"));

    let id = open(&mut app);
    set(&mut app, id, "path", json!(bare.to_string_lossy()));
    assert!(crate::dialogs::testing::confirm(&mut app, id).is_err(), "dropping the suffix cannot bypass consent either");
    let other = bare.with_extension("json");
    set(&mut app, id, "path", json!(other.to_string_lossy()));
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    assert!(other.is_file(), "an explicit JSON destination keeps its own extension");
}

#[test]
fn an_uppercase_save_picker_suffix_cannot_bypass_replacement_consent() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("chosen.PCDROPLET");
    let values = saved_settings(&path, &dir.path().join("output"));
    let mut app = app();
    save(&mut app, &values);
    let original = std::fs::read(&path).unwrap();
    let alias = dir.path().join("alias.PCDROPLET");
    std::fs::hard_link(&path, &alias).unwrap();
    let id = open(&mut app);
    set(&mut app, id, "path", json!(alias.to_string_lossy()));
    set(&mut app, id, "name", json!("Replacement"));
    assert!(crate::dialogs::testing::confirm(&mut app, id).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), original);
}

#[test]
fn legacy_paths_are_restored_until_a_successful_save_supersedes_them() {
    let dir = tempfile::tempdir().unwrap();
    let legacy = dir.path().join("legacy.pcdroplet");
    let current = dir.path().join("current.pcdroplet");
    let old_output = dir.path().join("legacy-output");
    let new_output = dir.path().join("current-output");
    std::fs::write(&legacy, b"unchanged legacy fixture").unwrap();
    let mut app = app();
    let scope = SaveKey::named(crate::dialogs::params::memory_scope(COMMAND));
    let legacy_memory: DialogFields = serde_json::from_value(json!({"path": legacy.to_string_lossy(), "output": old_output.to_string_lossy()})).unwrap();
    set_saved_value(app.ctx(), &scope, Some(legacy_memory.clone()));

    let id = open(&mut app);
    assert_eq!(field(&app, id, "path"), json!(legacy.to_string_lossy()));
    assert_eq!(field(&app, id, "output"), json!(old_output.to_string_lossy()));
    assert!(crate::dialogs::testing::confirm(&mut app, id).is_err(), "legacy recall requires replacement consent");
    assert_eq!(std::fs::read(&legacy).unwrap(), b"unchanged legacy fixture");
    set(&mut app, id, "path", json!(current.to_string_lossy()));
    set(&mut app, id, "destination", json!("folder"));
    set(&mut app, id, "output", json!(new_output.to_string_lossy()));
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    assert!(current.is_file());

    // Even if old SDK memory survives separately, it cannot supersede a real save.
    set_saved_value(app.ctx(), &scope, Some(legacy_memory));
    let id = open(&mut app);
    assert_eq!(field(&app, id, "path"), json!(current.to_string_lossy()));
    assert_eq!(field(&app, id, "output"), json!(new_output.to_string_lossy()));
    assert!(crate::dialogs::testing::confirm(&mut app, id).is_err());
    set(&mut app, id, "path", json!(""));
    assert_eq!(field(&app, id, "path"), "");
    assert!(crate::dialogs::testing::confirm(&mut app, id).is_err());
    crate::dialogs::testing::cancel(&mut app, id).unwrap();
    let reopened = open(&mut app);
    assert_eq!(field(&app, reopened, "path"), json!(current.to_string_lossy()));
    assert_eq!(std::fs::read(&legacy).unwrap(), b"unchanged legacy fixture");
}

//! Find and Replace Text remembers Find What and Change To across openings and restarts (#18271). The framework's
//! remembered values never hold a text row, so these two live in a scope of their own.

use craft::settings::Remembered;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog};
use photocraft_engine::Session;
use serde_json::{Value, json};

use crate::PhotocraftApp;

use super::{open, params};

const COMMAND: &str = "edit.findAndReplaceText";

fn app_with_type() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.run("type.create", json!({"text": "hello", "x": 8.0, "y": 24.0})).unwrap();
    app
}

#[test]
fn find_and_replace_text_params_are_remembered() {
    let mut app = app_with_type();
    let spec = photocraft_engine::commands::find(COMMAND).expect("command is registered");
    let rows = params(&mut app, COMMAND, spec.params);
    let find = rows.iter().find(|p| p.key == "find").expect("Find What");
    let replace = rows.iter().find(|p| p.key == "replace").expect("Change To");
    assert!(find.is_remembered(), "Find What stays across openings");
    assert!(replace.is_remembered(), "Change To stays across openings");
}

#[test]
fn other_command_text_params_stay_not_remembered() {
    let mut app = app_with_type();
    let spec = photocraft_engine::commands::find("edit.defineBrushPreset").expect("command is registered");
    let rows = params(&mut app, "edit.defineBrushPreset", spec.params);
    for row in rows.iter().filter(|p| matches!(p.kind, craft::ui::patterns::form_dialogs::ParamKind::Text { .. })) {
        assert!(!row.is_remembered(), "{} must not be remembered", row.key);
    }
}

fn field_json(app: &PhotocraftApp, id: DialogId, key: &str) -> Value {
    let fields: DialogFields = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open dialog").fields().clone();
    serde_json::to_value(fields).expect("fields serialize").get(key).cloned().unwrap_or(Value::Null)
}

fn passes(app: &mut PhotocraftApp, n: usize) {
    let ctx = app.ctx().clone();
    for _ in 0..n {
        crate::testing::run_ui(&ctx, Default::default(), |ui| crate::dialogs::run(app, ui));
    }
}

/// Opens the dialog and runs the passes in which a hosted form loads its remembered values.
fn open_shown(app: &mut PhotocraftApp) -> DialogId {
    let id = open(app, COMMAND).expect("dialog opens");
    passes(app, 2);
    id
}

/// OK with "Cat" and "Dog" over a document that holds a "Cat" text layer.
fn ok_with_cat_and_dog(app: &mut PhotocraftApp) {
    let id = open_shown(app);
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "find", json!("Cat")).unwrap();
    app.framework.dialogs.set_json_field(&ctx, id, "replace", json!("Dog")).unwrap();
    let _ = crate::dialogs::confirm(app, &ctx, id);
    passes(app, 3);
    assert!(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).is_none(), "OK closes the dialog");
}

fn app_with_cat() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.run("type.create", json!({"text": "Cat", "x": 8.0, "y": 24.0})).unwrap();
    app
}

/// Reopening in the same session shows the texts of the last OK (#18271).
#[test]
fn find_and_replace_text_reopens_with_the_last_ok_texts() {
    let mut app = app_with_cat();
    ok_with_cat_and_dog(&mut app);
    let id = open_shown(&mut app);
    assert_eq!(field_json(&app, id, "find"), json!("Cat"));
    assert_eq!(field_json(&app, id, "replace"), json!("Dog"));
}

/// Fresh settings open both fields empty.
#[test]
fn find_and_replace_text_opens_empty_with_fresh_settings() {
    let mut app = app_with_cat();
    let id = open_shown(&mut app);
    for key in ["find", "replace"] {
        let value = field_json(&app, id, key);
        assert!(value.is_null() || value == json!(""), "{key} holds {value}");
    }
}

/// What the settings file keeps carries both texts, and an app started on those settings shows them.
#[test]
fn find_and_replace_text_texts_survive_a_restart() {
    let mut app = app_with_cat();
    ok_with_cat_and_dog(&mut app);
    let scope = format!("{}.text", crate::dialogs::params::memory_scope(COMMAND));
    let stored = Remembered::<toml::Table>::new(scope.clone()).recall(app.framework.host()).expect("the OK stored the dialog values");
    assert_eq!(stored.get("find").and_then(|v| v.as_str()), Some("Cat"));
    assert_eq!(stored.get("replace").and_then(|v| v.as_str()), Some("Dog"));

    let mut restarted = app_with_cat();
    Remembered::<toml::Table>::new(scope).store(restarted.framework.host(), &stored);
    let id = open_shown(&mut restarted);
    assert_eq!(field_json(&restarted, id, "find"), json!("Cat"));
    assert_eq!(field_json(&restarted, id, "replace"), json!("Dog"));
}

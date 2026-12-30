use serde_json::{Value, json};

use crate::{PhotocraftApp, Services, menus};

fn app() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), Services::default())
}

fn invoke(app: &mut PhotocraftApp, id: &str, params: Value) -> Result<Value, String> {
    let ctx = app.ctx().clone();
    menus::invoke(app, &ctx, id, params)
}

/// The wrong New Workspace fields, each with a value.
fn wrong_fields() -> [(&'static str, Value); 6] {
    [("name", json!(42)), ("name", json!(null)), ("keyboardShortcuts", json!("x")), ("menus", json!(1)), ("toolbar", json!(null)), ("panels", json!(true))]
}

fn with_field(field: &str, value: Value) -> Value {
    let mut params = json!({"name": "Retouch"});
    params[field] = value;
    params
}

#[test]
fn new_workspace_refuses_wrong_params_and_saves_nothing() {
    let mut app = app();
    for (field, value) in wrong_fields() {
        let error = invoke(&mut app, "window.workspace.newWorkspace", with_field(field, value)).unwrap_err();
        assert!(error.contains(field), "{error}");
        assert!(app.workspaces.set.saved.is_empty(), "{field}");
    }
}

#[test]
fn delete_workspace_refuses_a_name_that_is_not_a_string() {
    let mut app = app();
    for name in [json!(42), json!(null)] {
        let error = invoke(&mut app, "window.workspace.deleteWorkspace", json!({"name": name})).unwrap_err();
        assert!(error.contains("name"), "{error}");
    }
}

#[test]
fn params_that_are_not_an_object_are_refused_and_open_no_dialog() {
    for id in ["window.workspace.newWorkspace", "window.workspace.deleteWorkspace"] {
        let mut app = app();
        for params in [json!("Retouch"), json!(["Retouch"])] {
            let error = invoke(&mut app, id, params).unwrap_err();
            assert!(error.contains("object"), "{id}: {error}");
        }
        assert!(invoke(&mut app, id, Value::Null).is_ok(), "{id} without params asks");
    }
}

/// The menu id answers with the refusal; fired from its menu row or shortcut, it is the status message.
#[test]
fn the_menu_id_shows_the_refusal_in_the_status_and_saves_nothing() {
    let mut app = app();
    let ctx = app.ctx().clone();
    for (field, value) in wrong_fields() {
        app.ui.status.clear();
        app.ui.status_error = false;
        let error = invoke(&mut app, "workspace.new", with_field(field, value.clone())).unwrap_err();
        assert!(error.contains(field), "{error}");
        let command = craft::keymap::CommandRef::with_params("workspace.new", with_field(field, value));
        assert!(crate::app::framework::run_command(&mut app, &ctx, &command), "{field}");
        assert!(app.ui.status_error, "{field}");
        assert!(app.ui.status.contains(field), "{}", app.ui.status);
        assert!(app.workspaces.set.saved.is_empty(), "{field}");
    }
}

#[test]
fn documented_workspace_commands_run() {
    let mut app = app();
    invoke(&mut app, "window.workspace.newWorkspace", json!({"name": "Retouch", "keyboardShortcuts": true, "menus": false, "toolbar": true})).unwrap();
    invoke(&mut app, "window.workspace.resetWorkspace", json!({})).unwrap();
    invoke(&mut app, "window.workspace.select", json!({"name": "painting"})).unwrap();
    assert_eq!(app.workspaces.set.current, "painting");
    invoke(&mut app, "window.workspace.deleteWorkspace", json!({"name": "Retouch"})).unwrap();
    assert!(app.workspaces.set.saved.is_empty());
    invoke(&mut app, "workspace.new", json!({"name": "Retouch"})).unwrap();
    assert_eq!(app.workspaces.set.saved.len(), 1);
    invoke(&mut app, "window.workspace.painting", json!({})).unwrap();
    invoke(&mut app, "workspace.delete", json!({"name": "Retouch"})).unwrap();
    assert!(app.workspaces.set.saved.is_empty());
    assert_eq!(invoke(&mut app, "window.workspace.lockWorkspace", json!({})).unwrap(), json!({"locked": true}));
    invoke(&mut app, "workspace.lock", json!({})).unwrap();
    assert!(!app.workspaces.set.locked);
}

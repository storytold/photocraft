//! #28123: Delete Workspace… offers All Saved Workspaces, which deletes every saved workspace except the current one.

use craft::behavior::dock::WorkspaceKeeps;
use photocraft_engine::prefs::SavedPrefsExt as _;
use serde_json::{Value, json};

use super::{save_keeping, select};
use crate::control::{ControlRequest, Reply, handle};
use crate::{PhotocraftApp, Services, menus};

/// An app with these saved workspaces, each with captured shortcuts, the last one current.
fn app(names: &[&str]) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    for name in names {
        save_keeping(&mut app, name, WorkspaceKeeps::new(true, false, false)).unwrap();
    }
    app
}

fn invoke(app: &mut PhotocraftApp, params: Value) -> Result<Value, String> {
    let ctx = app.ctx().clone();
    menus::invoke(app, &ctx, "window.workspace.deleteWorkspace", params)
}

/// Sends a control request; an error reply is `Err`.
fn control(app: &mut PhotocraftApp, method: &str, params: Value) -> Result<Value, Value> {
    let ctx = app.ctx().clone();
    let (request, _reply) = ControlRequest::new(method, params);
    let Reply::Done(reply) = handle(app, &ctx, &request) else { panic!("{method} should reply immediately") };
    if reply["ok"] == true { Ok(reply["result"].clone()) } else { Err(reply) }
}

fn saved(app: &PhotocraftApp) -> Vec<&str> {
    app.workspaces.set.saved.iter().map(|w| w.name.as_str()).collect()
}

#[test]
fn all_saved_workspaces_go_after_yes_except_the_current_one() {
    let mut app = app(&["First", "Second", "Current"]);
    let dialog = invoke(&mut app, json!({})).unwrap()["dialog"].clone();
    control(&mut app, "ui.dialog.set", json!({"dialog": dialog, "field": "all", "value": true})).unwrap();
    let question = control(&mut app, "ui.dialog.confirm", json!({"dialog": dialog})).unwrap()["dialog"].clone();
    assert_eq!(saved(&app).len(), 3, "nothing is deleted before the answer");
    // No returns to the list with the entry still chosen.
    let reopened = control(&mut app, "ui.dialog.confirm", json!({"dialog": question, "choice": "no"})).unwrap()["dialog"].clone();
    assert_eq!(saved(&app).len(), 3);
    let question = control(&mut app, "ui.dialog.confirm", json!({"dialog": reopened})).unwrap()["dialog"].clone();
    let layout = app.ui.docking.layout().clone();
    let builtin = app.workspaces.set.builtin.len();
    control(&mut app, "ui.dialog.confirm", json!({"dialog": question, "choice": "yes"})).unwrap();
    assert_eq!(saved(&app), ["Current"]);
    assert_eq!((app.workspaces.listed_builtin().count(), app.ui.docking.layout()), (builtin, &layout));
    // What the deleted ones captured is gone too, and all of it stays gone after a restart.
    let kept: Vec<&String> = app.session.prefs().workspace_extras.keys().collect();
    assert_eq!(kept, [&app.workspaces.set.current]);
    let mut session = photocraft_engine::Session::new();
    session.load_prefs_json(&app.session.prefs_to_json()).unwrap();
    assert_eq!(saved(&PhotocraftApp::new(session, Services::default())), ["Current"]);
}

#[test]
fn the_entry_needs_a_saved_workspace_other_than_the_current_one() {
    let mut app = app(&["Current"]);
    // The built-in workspaces can still be deleted, so the list opens.
    let dialog = invoke(&mut app, json!({})).unwrap()["dialog"].clone();
    // The field is there only while the list has the entry; greyed, it cannot be picked.
    let all = |app: &PhotocraftApp| app.framework.dialogs.open_dialogs()[0].fields.as_ref().and_then(|fields| fields.get("all").cloned());
    assert_eq!(all(&app), Some(json!(false)));
    assert!(control(&mut app, "ui.dialog.set", json!({"dialog": dialog, "field": "all", "value": true})).is_err());
    assert_eq!(all(&app), Some(json!(false)));
}

/// Confirms Delete Workspace… with All Saved Workspaces picked.
fn confirm_all(app: &mut PhotocraftApp) -> Result<Value, Value> {
    let dialog = invoke(app, json!({})).unwrap()["dialog"].clone();
    control(app, "ui.dialog.set", json!({"dialog": dialog, "field": "all", "value": true})).unwrap();
    control(app, "ui.dialog.confirm", json!({"dialog": dialog})).map(|reply| reply["dialog"].clone())
}

#[test]
fn yes_keeps_the_workspace_that_was_current_when_the_question_opened() {
    let mut app = app(&["First", "Current"]);
    let question = confirm_all(&mut app).unwrap();
    select(&mut app, "essentials").unwrap();
    control(&mut app, "ui.dialog.confirm", json!({"dialog": question, "choice": "yes"})).unwrap();
    assert_eq!(saved(&app), ["Current"]);
}

#[test]
fn the_policy_judges_ok_and_yes_as_deleting_all() {
    let mut app = app(&["First", "Current"]);
    let question = confirm_all(&mut app).unwrap();
    app.services.automation_command = Some(Box::new(|command, params| {
        let judged = command == "window.workspace.deleteWorkspace" && params == &json!({"all": true});
        if judged { Err(photocraft_engine::EngineError::Other("denied".into())) } else { Ok(()) }
    }));
    assert!(control(&mut app, "ui.dialog.confirm", json!({"dialog": question, "choice": "yes"})).is_err());
    control(&mut app, "ui.dialog.cancel", json!({"dialog": question})).unwrap();
    assert!(confirm_all(&mut app).is_err());
    assert_eq!(saved(&app).len(), 2);
}

#[test]
fn the_command_deletes_all_without_a_question() {
    let mut app = app(&["First", "Second", "Current"]);
    for refused in [json!({"all": "yes"}), json!({"all": true, "name": "First"}), json!({"all": true, "name": ""})] {
        assert!(invoke(&mut app, refused).is_err());
    }
    assert_eq!(saved(&app).len(), 3);
    assert_eq!(invoke(&mut app, json!({"all": true})), Ok(json!({"deleted": ["First", "Second"]})));
    assert!(invoke(&mut app, json!({"all": true})).is_err(), "nothing is left to delete");
    assert_eq!(saved(&app), ["Current"]);
}

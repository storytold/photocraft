//! #28123: Delete Workspace… offers All Saved Workspaces, which deletes every saved workspace except the current one.

use craft::behavior::dock::WorkspaceKeeps;
use photocraft_engine::prefs::SavedPrefsExt as _;
use serde_json::{Value, json};

use super::save_keeping;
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
    assert!(control(&mut app, "ui.dialog.set", json!({"dialog": dialog, "field": "all", "value": true})).is_err());
}

#[test]
fn the_command_deletes_all_without_a_question() {
    let mut app = app(&["First", "Second", "Current"]);
    for refused in [json!({"all": "yes"}), json!({"all": true, "name": "First"})] {
        assert!(invoke(&mut app, refused).is_err());
    }
    assert_eq!(saved(&app).len(), 3);
    assert_eq!(invoke(&mut app, json!({"all": true})), Ok(json!({"deleted": ["First", "Second"]})));
    assert_eq!(saved(&app), ["Current"]);
}

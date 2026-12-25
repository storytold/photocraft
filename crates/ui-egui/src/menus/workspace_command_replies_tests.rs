//! #31115: the four short workspace command ids (`workspace.new`, `workspace.delete`,
//! `workspace.lock`, `workspace.reset`) answer the same results as their `window.workspace.*`
//! names, and deleting an unknown or the current workspace errors instead of answering `null`.

use craft::keymap::CommandRef;
use serde_json::{Value, json};

use crate::menus::workspace_ui::{save, select};
use crate::{PhotocraftApp, Services, menus};

fn app() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), Services::default())
}

fn call(app: &mut PhotocraftApp, id: &str, params: Value) -> Result<Value, String> {
    let ctx = app.ctx().clone();
    menus::invoke(app, &ctx, id, params)
}

/// Runs `id` on a fresh app and returns its reply and the resulting saved workspace ids and current.
fn run_fresh(id: &str, params: Value, setup: impl FnOnce(&mut PhotocraftApp)) -> (Result<Value, String>, Vec<String>, String) {
    let mut app = app();
    setup(&mut app);
    let result = call(&mut app, id, params);
    let saved: Vec<String> = app.workspaces.set.saved.iter().map(|w| w.name.clone()).collect();
    (result, saved, app.workspaces.set.current.clone())
}

#[test]
fn deleting_an_unknown_workspace_errors_and_deletes_nothing() {
    let mut app = app();
    save(&mut app, "Keep").unwrap();
    let before = app.workspaces.set.saved.clone();
    let error = call(&mut app, "workspace.delete", json!({"name": "nope"})).expect_err("an unknown name errors");
    assert_eq!(error, "no saved workspace \"nope\"", "the error says why");
    assert_eq!(app.workspaces.set.saved, before, "nothing was deleted");
}

#[test]
fn deleting_the_active_saved_workspace_errors_and_keeps_it() {
    let mut app = app();
    let id = save(&mut app, "Mine").unwrap();
    assert_eq!(app.workspaces.set.current, id, "the new workspace is current");
    let error = call(&mut app, "workspace.delete", json!({"name": "Mine"})).expect_err("the current workspace cannot be deleted");
    assert_eq!(error, "CurrentCannotBeDeleted", "the error says why");
    assert!(app.workspaces.set.saved.iter().any(|w| w.name == "Mine"), "the workspace stays");
}

#[test]
fn the_short_ids_answer_the_same_as_their_window_names() {
    // New with a name: both answer {"workspace": id} and add the workspace.
    let (short, short_saved, _) = run_fresh("workspace.new", json!({"name": "Tall Layers"}), |_| {});
    let (long, long_saved, _) = run_fresh("window.workspace.newWorkspace", json!({"name": "Tall Layers"}), |_| {});
    assert!(short.is_ok(), "workspace.new with a name: {short:?}");
    assert_eq!(short.map(|v| v.get("workspace").is_some()), long.map(|v| v.get("workspace").is_some()));
    assert_eq!(short_saved, ["Tall Layers"]);
    assert_eq!(long_saved, ["Tall Layers"]);

    // Lock: both answer {"locked": bool}.
    let (short, _, _) = run_fresh("workspace.lock", json!({}), |_| {});
    let (long, _, _) = run_fresh("window.workspace.lockWorkspace", json!({}), |_| {});
    assert_eq!(short, Ok(json!({"locked": true})), "workspace.lock answers the lock state");
    assert_eq!(short, long, "the same result as window.workspace.lockWorkspace");

    // Reset: both answer {"workspace": current}.
    let (short, _, _) = run_fresh("workspace.reset", json!({}), |_| {});
    let (long, _, _) = run_fresh("window.workspace.resetWorkspace", json!({}), |_| {});
    assert_eq!(short.as_ref().map(|v| v.get("workspace").is_some()), Ok(true));
    assert_eq!(short, long, "the same result as window.workspace.resetWorkspace");

    // Delete with an unknown name: both error with the same text; with a real non-current name
    // both answer {"deleted": name} and delete it.
    let (short, _, _) = run_fresh("workspace.delete", json!({"name": "nope"}), |_| {});
    let (long, _, _) = run_fresh("window.workspace.deleteWorkspace", json!({"name": "nope"}), |_| {});
    assert!(short.is_err(), "workspace.delete with an unknown name errors");
    assert_eq!(short, long, "the same error as window.workspace.deleteWorkspace");

    let setup = |app: &mut PhotocraftApp| {
        let first = save(app, "First").unwrap();
        save(app, "Second").unwrap();
        select(app, &first).unwrap();
    };
    let (short, short_saved, _) = run_fresh("workspace.delete", json!({"name": "Second"}), setup);
    let (long, long_saved, _) = run_fresh("window.workspace.deleteWorkspace", json!({"name": "Second"}), setup);
    assert_eq!(short, Ok(json!({"deleted": "Second"})));
    assert_eq!(short, long, "the same result as window.workspace.deleteWorkspace");
    assert_eq!(short_saved, ["First"]);
    assert_eq!(long_saved, ["First"]);
}

#[test]
fn menu_and_shortcut_paths_still_show_a_refusal_in_the_status_bar() {
    let mut app = app();
    let ctx = app.ctx().clone();
    // The source path a fired menu row or shortcut takes: `run_fired` drops the reply and shows
    // the refusal in the status bar.
    let ran = crate::app::framework::run_command(&mut app, &ctx, &CommandRef::with_params("workspace.delete", json!({"name": "nope"})));
    assert!(ran, "the workspace source owns workspace.delete");
    assert_eq!(app.ui.status, "no saved workspace \"nope\"");
    assert!(app.ui.status_error, "the status is an error");
    // The reply is still not lost through the short id.
    let error = call(&mut app, "workspace.delete", json!({"name": "nope"})).expect_err("still an error");
    assert_eq!(error, "no saved workspace \"nope\"");
}

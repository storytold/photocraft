//! #28125: Delete Workspace… with nothing to delete says so instead of opening an empty list.

use craft::ui::patterns::dock::HostedDeleteWorkspace;
use craft::ui::runtime::commands::CommandState;
use serde_json::json;

use super::{CommandRef, WorkspaceCommands, save, states};
use crate::dialogs::alerts::alerts;
use crate::{PhotocraftApp, Services, menus};

fn app() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), Services::default())
}

/// Runs `id` without params and says whether it opened the list and whether it showed a message.
fn run(app: &mut PhotocraftApp, id: &str) -> (bool, bool) {
    let ctx = app.ctx().clone();
    menus::invoke(app, &ctx, id, json!({})).unwrap();
    (app.framework.dialogs.get::<HostedDeleteWorkspace<String>>().is_some(), !alerts(app).is_empty())
}

fn delete_enabled(app: &PhotocraftApp) -> bool {
    let delete = CommandRef::from(WorkspaceCommands::Delete);
    states(app).into_iter().any(|(command, state)| command == delete && state == CommandState::new())
}

#[test]
fn with_nothing_to_delete_a_message_opens_instead_of_the_list() {
    for saved in [false, true] {
        for id in ["workspace.delete", "window.workspace.deleteWorkspace"] {
            let mut app = app();
            let builtin: Vec<String> = app.workspaces.set.builtin.iter().map(|w| w.id.clone()).filter(|id| id != "essentials").collect();
            for id in &builtin {
                super::delete(&mut app, id).unwrap();
            }
            if saved {
                // The only saved workspace is the current one.
                save(&mut app, "Only").unwrap();
                // Essentials can go once another workspace is current.
                super::delete(&mut app, "essentials").unwrap();
            }
            assert!(delete_enabled(&app), "saved: {saved}");
            assert_eq!(run(&mut app, id), (false, true), "{id}, saved: {saved}");
        }
    }
}

#[test]
fn with_a_workspace_to_delete_the_list_opens() {
    let mut app = app();
    save(&mut app, "First").unwrap();
    save(&mut app, "Second").unwrap();
    assert!(delete_enabled(&app));
    assert_eq!(run(&mut app, "workspace.delete"), (true, false));
}

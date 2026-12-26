//! #28119: Delete Workspace… asks Yes or No before it deletes a saved workspace.

use craft::ui::dialog::StackDialog as _;
use craft::ui::patterns::dock::HostedDeleteWorkspace;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use serde_json::{Value, json};

use super::{DeleteAsk, SwitcherPick, save};
use crate::dialogs::alerts;
use crate::{PhotocraftApp, Services, menus};

type H = Harness<'static, Box<PhotocraftApp>>;

fn invoke(h: &mut H, id: &str, params: Value) -> Result<Value, String> {
    let ctx = h.ctx.clone();
    menus::invoke(h.state_mut(), &ctx, id, params)
}

fn saved(h: &H) -> Vec<&str> {
    h.state().workspaces.set.saved.iter().map(|w| w.name.as_str()).collect()
}

/// The workspace Delete Workspace… has chosen; `None` while it is closed.
fn chosen(h: &H) -> Option<Value> {
    h.state().framework.dialogs.get::<HostedDeleteWorkspace<String>>().and_then(|dialog| dialog.json_fields())
}

fn asked(h: &H) -> bool {
    alerts::prompt_tagged::<DeleteAsk>(h.state()).is_some()
}

#[test]
fn a_saved_workspace_is_deleted_only_after_yes() {
    let mut h: H = Harness::builder().with_size(egui::vec2(1600.0, 1000.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Services::default());
        app.background_jobs = false;
        app
    });
    for name in ["Comics", "Retouch", "Script"] {
        save(h.state_mut(), name).unwrap();
    }
    invoke(&mut h, "window.workspace.essentials", json!({})).unwrap();
    // A command that names the workspace asks nothing.
    invoke(&mut h, "window.workspace.deleteWorkspace", json!({"name": "Script"})).unwrap();
    assert!(!asked(&h));
    assert_eq!(saved(&h), ["Comics", "Retouch"]);

    // The row of the options bar's switcher; the menu row runs the same command.
    invoke(&mut h, &SwitcherPick::Delete.command(), json!({})).unwrap();
    let ctx = h.ctx.clone();
    // Not the workspace the dialog opens on.
    let dialog = h.state_mut().framework.dialogs.get_mut::<HostedDeleteWorkspace<String>>().unwrap();
    dialog.set_json_field(&ctx, "name", json!("Retouch")).unwrap();
    h.run_steps(4);
    for answer in [egui::Key::N, egui::Key::Escape, egui::Key::Enter] {
        h.get_by_role_and_label(Role::Button, "OK").click();
        h.run_steps(4);
        assert!(asked(&h), "{answer:?}");
        assert_eq!(saved(&h), ["Comics", "Retouch"], "{answer:?}: nothing is deleted before the answer");
        h.key_press(answer);
        h.run_steps(4);
        assert!(!asked(&h), "{answer:?}");
        if answer != egui::Key::Enter {
            assert_eq!(saved(&h), ["Comics", "Retouch"], "{answer:?}");
            assert_eq!(chosen(&h), Some(json!({"name": "Retouch"})), "{answer:?}");
        }
    }
    // Yes is the default button.
    assert_eq!(saved(&h), ["Comics"]);
    assert_eq!(chosen(&h), None, "both windows closed");
    assert_eq!(h.state().workspaces.set.current, "essentials");
}

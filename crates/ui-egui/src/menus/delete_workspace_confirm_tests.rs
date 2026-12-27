//! #28119: Delete Workspace… asks Yes or No before it deletes a saved workspace.

use craft::ui::dialog::StackDialog as _;
use craft::ui::patterns::dock::HostedDeleteWorkspace;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use serde_json::{Value, json};

use super::{DeleteAsk, SwitcherPick, save};
use crate::control::{ControlRequest, Reply, handle};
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

/// The reply of the control request `method`, after a frame.
fn control(h: &mut H, method: &str, params: Value) -> Value {
    let ctx = h.ctx.clone();
    let (request, _reply) = ControlRequest::new(method, params);
    let Reply::Done(reply) = handle(h.state_mut(), &ctx, &request) else { panic!("{method} should reply immediately") };
    h.run_steps(4);
    reply
}

/// The app with the saved workspaces `names`; the built-in Essentials is active.
fn harness(names: &[&str]) -> H {
    let mut h: H = Harness::builder().with_size(egui::vec2(1600.0, 1000.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Services::default());
        app.background_jobs = false;
        app
    });
    for name in names {
        save(h.state_mut(), name).unwrap();
    }
    invoke(&mut h, "window.workspace.essentials", json!({})).unwrap();
    h
}

#[test]
fn a_saved_workspace_is_deleted_only_after_yes() {
    let mut h = harness(&["Comics", "Retouch", "Script"]);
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
        // The dialog's default button: "Delete" in newer craft-libs, "OK" in older ones.
        let button = h.query_by_role_and_label(Role::Button, "Delete").unwrap_or_else(|| h.get_by_role_and_label(Role::Button, "OK"));
        button.click();
        h.run_steps(4);
        assert!(asked(&h), "{answer:?}");
        assert!(h.query_all_by_label_contains("“Retouch”? This cannot be undone.").next().is_some(), "{answer:?}");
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

#[test]
fn automation_gets_the_question_and_a_refusal_once_the_workspace_is_gone() {
    let mut h = harness(&["Comics", "Retouch"]);
    let named = |h: &mut H| invoke(h, "window.workspace.deleteWorkspace", json!({"name": "Comics"})).unwrap();
    let dialog = control(&mut h, "ui.menu.invoke", json!({"id": "window.workspace.deleteWorkspace"}))["result"]["dialog"].clone();
    control(&mut h, "ui.dialog.set", json!({"dialog": dialog, "field": "name", "value": "Comics"}));
    let question = control(&mut h, "ui.dialog.confirm", json!({"dialog": dialog}))["result"]["dialog"].clone();
    assert!(question.is_string() && saved(&h) == ["Comics", "Retouch"], "{question}");
    named(&mut h);
    let late = control(&mut h, "ui.dialog.confirm", json!({"dialog": question, "choice": "yes"}));
    assert!(late["ok"] == false && asked(&h), "{late}");
    // The same for the dialog itself: the reopened one starts on Retouch, which then becomes the active workspace.
    let dialog = control(&mut h, "ui.dialog.cancel", json!({"dialog": question}))["result"]["dialog"].clone();
    assert_eq!(chosen(&h), Some(json!({"name": "Retouch"})));
    invoke(&mut h, "window.workspace.select", json!({"name": "Retouch"})).unwrap();
    let late = control(&mut h, "ui.dialog.confirm", json!({"dialog": dialog}));
    assert!(late["ok"] == false && chosen(&h).is_some(), "{late}");
}

#[test]
fn no_with_nothing_left_to_delete_names_the_message_it_opens() {
    let mut h = harness(&["Comics"]);
    let builtin: Vec<String> = h.state().workspaces.set.builtin.iter().map(|w| w.name.clone()).filter(|name| name != "Essentials").collect();
    let dialog = control(&mut h, "ui.menu.invoke", json!({"id": "window.workspace.deleteWorkspace"}))["result"]["dialog"].clone();
    let question = control(&mut h, "ui.dialog.confirm", json!({"dialog": dialog}))["result"]["dialog"].clone();
    for name in builtin.iter().map(String::as_str).chain(["Comics"]) {
        invoke(&mut h, "window.workspace.deleteWorkspace", json!({"name": name})).unwrap();
    }
    let message = control(&mut h, "ui.dialog.confirm", json!({"dialog": question, "choice": "no"}))["result"]["dialog"].clone();
    let open: Vec<Value> = alerts::alerts(h.state()).iter().map(|id| json!(id.value().to_string())).collect();
    assert_eq!(open, [message]);
}

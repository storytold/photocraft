//! #29126: New Workspace… asks Yes or No before it replaces a saved workspace.

use craft::ui::dialog::StackDialog as _;
use craft::ui::patterns::dock::HostedNewWorkspace;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use serde_json::{Value, json};

use super::{ReplaceAsk, save};
use crate::control::{ControlRequest, Reply, handle};
use crate::dialogs::alerts;
use crate::{PhotocraftApp, Services};

type H = Harness<'static, Box<PhotocraftApp>>;

/// The reply of the control request `method`, after a few frames.
fn control(h: &mut H, method: &str, params: Value) -> Value {
    let ctx = h.ctx.clone();
    let (request, _reply) = ControlRequest::new(method, params);
    let Reply::Done(reply) = handle(h.state_mut(), &ctx, &request) else { panic!("{method} should reply immediately") };
    h.run_steps(4);
    reply
}

/// The values of the open New Workspace…; `None` while it is closed.
fn fields(h: &H) -> Option<Value> {
    h.state().framework.dialogs.get::<HostedNewWorkspace<String>>().and_then(|dialog| dialog.json_fields())
}

fn asked(h: &H) -> bool {
    alerts::prompt_tagged::<ReplaceAsk>(h.state()).is_some()
}

fn saved(h: &H) -> Vec<(&str, bool)> {
    h.state().workspaces.set.saved.iter().map(|w| (w.name.as_str(), w.keeps.toolbar)).collect()
}

#[test]
fn a_control_yes_is_judged_once() {
    let mut h: H = Harness::builder().with_size(egui::vec2(1600.0, 1000.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Services::default());
        app.background_jobs = false;
        app
    });
    save(h.state_mut(), "mmm").unwrap();
    let opened = control(&mut h, "ui.menu.invoke", json!({"id": "window.workspace.newWorkspace"}));
    let dialog = opened["result"]["dialog"].clone();
    control(&mut h, "ui.dialog.set", json!({"dialog": dialog, "field": "name", "value": "MMM"}));
    let question = control(&mut h, "ui.dialog.confirm", json!({"dialog": dialog}))["result"]["dialog"].clone();
    assert!(asked(&h), "{question}");
    // A policy that accepts only its first judgment of Yes: a second one would send the dialog back unsaved.
    let judged = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = judged.clone();
    h.state_mut().services.automation_command = Some(Box::new(move |_, _| {
        if counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 { Ok(()) } else { Err(photocraft_engine::EngineError::Other("judged twice".into())) }
    }));
    let reply = control(&mut h, "ui.dialog.confirm", json!({"dialog": question, "choice": "yes"}));
    h.state_mut().services.automation_command = None;
    assert_eq!(judged.load(std::sync::atomic::Ordering::SeqCst), 1, "{reply}");
    assert!(!asked(&h) && fields(&h).is_none(), "{reply}");
    assert_eq!(saved(&h), [("MMM", false)]);
}

#[test]
fn a_taken_name_replaces_the_workspace_only_after_yes() {
    let mut h: H = Harness::builder().with_size(egui::vec2(1600.0, 1000.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Services::default());
        app.background_jobs = false;
        app
    });
    save(h.state_mut(), "mmm").unwrap();
    let before = h.state().workspaces.set.saved[0].layout.layout().clone();
    control(&mut h, "ui.menu.invoke", json!({"id": "window.workspace.painting"}));
    let opened = control(&mut h, "ui.menu.invoke", json!({"id": "window.workspace.newWorkspace"}));
    let dialog = opened["result"]["dialog"].clone();
    for (field, value) in [("name", json!("MMM")), ("toolbar", json!(true))] {
        control(&mut h, "ui.dialog.set", json!({"dialog": dialog, "field": field, "value": value}));
    }
    let filled = fields(&h);

    // Automation: OK replies with the question, and No brings the dialog back as it was.
    let question = control(&mut h, "ui.dialog.confirm", json!({"dialog": dialog}))["result"]["dialog"].clone();
    assert!(question.is_string() && asked(&h), "{question}");
    let listed = control(&mut h, "ui.inspect", json!({}))["result"]["dialogs"].as_array().and_then(|dialogs| dialogs.last().cloned()).unwrap();
    assert_eq!((&listed["id"], &listed["title"]), (&question, &json!("New Workspace")));
    assert!(listed["message"].as_str().is_some_and(|text| text.contains("“MMM”")), "{listed}");
    // The automation policy judges Yes as the save: refused, the question stays open.
    h.state_mut().services.automation_command = Some(Box::new(|id, _| {
        assert_eq!(id, "window.workspace.newWorkspace");
        Err(photocraft_engine::EngineError::Other("refused".into()))
    }));
    let refused = control(&mut h, "ui.dialog.confirm", json!({"dialog": question, "choice": "yes"}));
    assert!(refused["ok"] == false && asked(&h) && saved(&h) == [("mmm", false)], "{refused}");
    h.state_mut().services.automation_command = None;
    let reply = control(&mut h, "ui.dialog.confirm", json!({"dialog": question, "choice": "no"}));
    assert!(reply["result"]["dialog"].is_string() && !asked(&h), "{reply}");
    assert_eq!(fields(&h), filled);

    // Keyboard: Escape is No, and the name comes back selected, so typing it again replaces it.
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(4);
    assert!(h.query_all_by_label_contains("“MMM”").next().is_some(), "the question shows the name as typed");
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert_eq!(saved(&h), [("mmm", false)], "nothing is saved before Yes");
    h.event(egui::Event::Text("Mmm".into()));
    h.run_steps(4);
    assert_eq!(fields(&h).unwrap()["name"], "Mmm");

    // Enter is OK, then Yes.
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!(asked(&h));
    assert_eq!(saved(&h), [("mmm", false)]);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!(!asked(&h) && fields(&h).is_none(), "both windows closed");
    assert_eq!(saved(&h), [("Mmm", true)]);
    let set = &h.state().workspaces.set;
    assert_eq!(set.current, set.saved[0].id);
    assert!(set.saved[0].layout.layout() != &before, "the new layout is saved");
}

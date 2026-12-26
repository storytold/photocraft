//! #30181: Alt held at the click on the OK of Delete Workspace… deletes without the question.

use craft::ui::dialog::StackDialog as _;
use craft::ui::patterns::dock::HostedDeleteWorkspace;
use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use serde_json::{Value, json};

use super::{DeleteAsk, SwitcherPick, save};
use crate::control::{ControlRequest, Reply, handle};
use crate::dialogs::alerts;
use crate::{PhotocraftApp, Services, menus};

type H = Harness<'static, Box<PhotocraftApp>>;

/// The app with four saved workspaces, the last one current.
fn harness() -> H {
    let mut h: H = Harness::builder().with_size(egui::vec2(1600.0, 1000.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Services::default());
        app.background_jobs = false;
        app
    });
    for name in ["Comics", "Retouch", "Script", "Current"] {
        save(h.state_mut(), name).unwrap();
    }
    h
}

/// Opens Delete Workspace… with the command of the workspace switcher's row and sets `field`; where its OK is.
fn open(h: &mut H, field: &str, value: Value) -> egui::Pos2 {
    let ctx = h.ctx.clone();
    menus::invoke(h.state_mut(), &ctx, &SwitcherPick::Delete.command(), json!({})).unwrap();
    let dialog = h.state_mut().framework.dialogs.get_mut::<HostedDeleteWorkspace<String>>().unwrap();
    dialog.set_json_field(&ctx, field, value).unwrap();
    h.run_steps(4);
    h.get_by_role_and_label(Role::Button, "OK").rect().center()
}

/// Opens the dialog as [`open`] does and clicks OK with `modifiers` held.
fn click_ok(h: &mut H, field: &str, value: Value, modifiers: Modifiers) {
    let pos = open(h, field, value);
    h.event_modifiers(Event::PointerMoved(pos), modifiers);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event_modifiers(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers }, modifiers);
        h.run_steps(1);
    }
    h.run_steps(4);
}

/// The saved workspaces, whether the question is open, and whether the dialog is.
fn state(h: &H) -> (Vec<&str>, bool, bool) {
    let app = h.state();
    let saved = app.workspaces.set.saved.iter().map(|w| w.name.as_str()).collect();
    (saved, alerts::prompt_tagged::<DeleteAsk>(app).is_some(), app.framework.dialogs.is_open::<HostedDeleteWorkspace<String>>())
}

#[test]
fn alt_at_the_click_on_ok_deletes_without_the_question() {
    let mut h = harness();
    click_ok(&mut h, "name", json!("Retouch"), Modifiers::ALT);
    assert_eq!(state(&h), (vec!["Comics", "Script", "Current"], false, false));
    click_ok(&mut h, "all", json!(true), Modifiers::ALT);
    assert_eq!(state(&h), (vec!["Current"], false, false), "all but the active one");
    // The next click without Alt asks again.
    click_ok(&mut h, "name", json!("Motion"), Modifiers::NONE);
    assert!(state(&h).1);
}

#[test]
fn an_alt_click_by_automation_deletes_only_where_the_policy_allows_it() {
    for allowed in [true, false] {
        let mut h = harness();
        let pos = open(&mut h, "name", json!("Retouch"));
        h.state_mut().services.automation_command = Some(Box::new(move |command, _| {
            let denied = command == "window.workspace.deleteWorkspace" && !allowed;
            if denied { Err(photocraft_engine::EngineError::Other("denied".into())) } else { Ok(()) }
        }));
        let ctx = h.ctx.clone();
        let (request, _reply) = ControlRequest::new("ui.click", json!({"x": pos.x, "y": pos.y, "alt": true}));
        assert!(matches!(handle(h.state_mut(), &ctx, &request), Reply::AfterInput));
        h.run_steps(8);
        let left = if allowed { vec!["Comics", "Script", "Current"] } else { vec!["Comics", "Retouch", "Script", "Current"] };
        assert_eq!(state(&h), (left, !allowed, false), "allowed: {allowed}");
    }
}

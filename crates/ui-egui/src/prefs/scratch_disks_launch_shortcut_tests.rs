//! #25984: Ctrl+Alt held at launch opens Scratch Disk Preferences before the start goes on, and the Scratch Disks page
//! of Preferences says so.
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_engine::prefs::{SavedPrefsExt as _, ScratchDisk};
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const TITLE: &str = "Scratch Disk Preferences";
const HINT: &str = "You can also change your scratch disks by holding control-alt when launching PhotoCraft.";

/// A launch with two stored scratch folders. `held` is what the desktop app read of the keys. The flag turns true once
/// crash recovery ran.
fn launch(held: Option<bool>) -> (H, Arc<AtomicBool>) {
    let recovered = Arc::new(AtomicBool::new(false));
    let ran = recovered.clone();
    let files = Arc::new(craft::settings::testing::MemoryFiles::new());
    let mut stored = photocraft_engine::Session::new();
    stored
        .execute(
            "prefs.set",
            json!({"values": {"interface.language": "en", "scratchDisks.disks": [
                {"enabled": true, "path": "/scratch/alpha"},
                {"enabled": true, "path": "/scratch/bravo"},
            ]}}),
        )
        .unwrap();
    let mut services = crate::testing::services_over(&files);
    if let Some((store, _)) = services.settings.as_mut() {
        let saved = stored.saved_prefs();
        store.update(|p| *p = saved);
    }
    services.scratch_disk_keys_held = held;
    services.recover = Some(Box::new(move || {
        ran.store(true, Ordering::Relaxed);
        Vec::new()
    }));
    let mut h = Harness::builder().with_size(egui::vec2(1600.0, 1000.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), services);
        app.background_jobs = false;
        app
    });
    h.run_steps(5);
    (h, recovered)
}

fn open(h: &H) -> bool {
    h.query_all_by_label(TITLE).next().is_some()
}

fn click(h: &mut H, role: Role, name: &str) {
    h.get_by_role_and_label(role, name).click();
    h.run_steps(4);
}

fn saved(h: &H) -> Vec<String> {
    h.state().session.prefs().scratch_disks.disks.iter().map(|disk| disk.path.clone()).collect()
}

#[test]
fn only_the_held_keys_open_the_window() {
    assert!(open(&launch(Some(true)).0));
    for held in [Some(false), None] {
        let (h, recovered) = launch(held);
        assert!(!open(&h), "{held:?}");
        assert!(recovered.load(Ordering::Relaxed), "the start goes on at once");
    }
}

#[test]
fn the_start_waits_for_the_window_and_cancel_keeps_the_disks() {
    let (mut h, recovered) = launch(Some(true));
    let before = saved(&h);
    let missing = "no-such-file-25984.psd";
    h.state_mut().open_paths(&[missing.to_string()]);
    click(&mut h, Role::RadioButton, "2");
    click(&mut h, Role::Button, "Move selected Scratch Disk up");
    assert!(!recovered.load(Ordering::Relaxed), "recovery waits");
    assert!(h.query_by_label_contains(missing).is_none(), "and so does the file the launch was given");
    click(&mut h, Role::Button, "Cancel");
    assert!(!open(&h));
    assert_eq!(saved(&h), before);
    assert!(recovered.load(Ordering::Relaxed), "the start goes on");
    assert!(h.query_by_label_contains(missing).is_some(), "the file was opened, which reports that it is missing");
}

#[test]
fn ok_stores_the_changed_disks_and_the_start_goes_on() {
    let (mut h, recovered) = launch(Some(true));
    click(&mut h, Role::RadioButton, "2");
    click(&mut h, Role::Button, "Move selected Scratch Disk up");
    click(&mut h, Role::Button, "OK");
    assert!(!open(&h));
    assert_eq!(saved(&h), ["/scratch/bravo", "/scratch/alpha"]);
    let (store, _) = h.state().services.settings.as_ref().unwrap();
    let stored: Vec<_> = store.get().prefs.scratch_disks.disks.iter().map(|disk| disk.path.as_str()).collect();
    assert_eq!(stored, ["/scratch/bravo", "/scratch/alpha"], "the next launch reads them from the store");
    assert!(recovered.load(Ordering::Relaxed));
}

/// Alt is still down from the launch, and elsewhere it turns a dialog's Cancel into Reset.
#[test]
fn cancel_stays_cancel_while_alt_is_held() {
    let (mut h, _) = launch(Some(true));
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::CTRL | egui::Modifiers::COMMAND | egui::Modifiers::ALT));
    h.run_steps(3);
    assert!(h.query_by_label("Reset").is_none(), "Alt does not turn Cancel into Reset");
    click(&mut h, Role::Button, "Cancel");
    assert!(!open(&h));
}

#[test]
fn a_control_client_edits_the_list_but_cannot_switch_every_disk_off() {
    let (mut h, _) = launch(Some(true));
    let ctx = h.ctx.clone();
    let app = h.state_mut();
    let id = app.top_dialog().expect("the window is open");
    let set = |app: &mut PhotocraftApp, disks: &[ScratchDisk]| app.framework.dialogs.set_json_field(&ctx, id, "disks", json!(disks));
    let disk = |enabled| ScratchDisk { path: "/scratch/charlie".into(), enabled };
    assert!(set(app, &[disk(false)]).is_err());
    set(app, &[disk(true)]).unwrap();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
    assert_eq!(saved(&h), ["/scratch/charlie"]);
}

/// A refused change is reported to the client and leaves the window open, instead of closing it as if it were stored.
#[test]
fn a_control_client_is_told_when_the_policy_refuses_the_disks() {
    let (mut h, recovered) = launch(Some(true));
    let before = saved(&h);
    let ctx = h.ctx.clone();
    let app = h.state_mut();
    app.services.automation_command =
        Some(Box::new(|id, _| if id == "prefs.set" { Err(photocraft_engine::EngineError::Other("preference changes denied".into())) } else { Ok(()) }));
    let id = app.top_dialog().expect("the window is open");
    app.framework.dialogs.set_json_field(&ctx, id, "disks", json!([{"enabled": true, "path": "/scratch/charlie"}])).unwrap();
    app.automation_input = true;
    let refused = crate::dialogs::confirm(app, &ctx, id);
    app.automation_input = false;
    assert!(refused.is_err_and(|error| error.contains("denied")));
    h.run_steps(3);
    assert!(open(&h));
    assert_eq!(saved(&h), before);
    assert!(!recovered.load(Ordering::Relaxed), "the start still waits");
}

/// Over `ui.dialog.confirm` the policy's refusal keeps its code, as for the dialogs that carry a key.
#[test]
fn the_control_confirm_replies_with_the_policys_error_code() {
    let (mut h, recovered) = launch(Some(true));
    let before = saved(&h);
    let ctx = h.ctx.clone();
    let app = h.state_mut();
    app.services.automation_command = Some(Box::new(|id, _| {
        if id == "prefs.set" {
            Err(photocraft_engine::EngineError::Automation {
                code: photocraft_engine::error::AutomationErrorCode::PathNotAuthorized,
                message: "scratch disks are not authorized".into(),
            })
        } else {
            Ok(())
        }
    }));
    let id = app.top_dialog().expect("the window is open");
    app.framework.dialogs.set_json_field(&ctx, id, "disks", json!([{"enabled": true, "path": "/scratch/charlie"}])).unwrap();
    let (request, _rx) = crate::control::ControlRequest::new("ui.dialog.confirm", json!({"dialog": id.value().to_string()}));
    let crate::control::Reply::Done(reply) = crate::control::handle(app, &ctx, &request) else { panic!("ui.dialog.confirm replies at once") };
    assert_eq!(reply["ok"], false, "{reply}");
    assert_eq!(reply["errorCode"], "path_not_authorized", "{reply}");
    h.run_steps(3);
    assert!(open(&h));
    assert_eq!(saved(&h), before);
    assert!(!recovered.load(Ordering::Relaxed), "the start still waits");
}

/// A click an automation client injected on OK is judged when the answer is taken, after the window closed: the window
/// opens again with the client's list and the start keeps waiting.
#[test]
fn an_injected_ok_the_policy_refuses_leaves_the_window_open() {
    fn refuse(id: &str, _: &serde_json::Value) -> photocraft_engine::Result<()> {
        if id == "prefs.set" { Err(photocraft_engine::EngineError::Other("scratch disks denied".into())) } else { Ok(()) }
    }
    let (mut h, recovered) = launch(Some(true));
    let before = saved(&h);
    let ctx = h.ctx.clone();
    let app = h.state_mut();
    app.services.automation_authorize = Some(refuse);
    let id = app.top_dialog().expect("the window is open");
    app.framework.dialogs.set_json_field(&ctx, id, "disks", json!([{"enabled": true, "path": "/scratch/charlie"}])).unwrap();
    app.automation_input = true;
    crate::dialogs::confirm(app, &ctx, id).unwrap();
    app.automation_input = false;
    assert!(crate::prefs_ui::scratch_launch_waiting(app));
    let fields = app.framework.dialogs.open_dialogs().into_iter().find_map(|d| d.fields).expect("the window is open again");
    assert_eq!(fields["disks"], json!([{"enabled": true, "path": "/scratch/charlie"}]));
    h.run_steps(3);
    assert!(open(&h));
    assert_eq!(saved(&h), before);
    assert!(!recovered.load(Ordering::Relaxed), "the start still waits");
}

#[test]
fn the_page_mentions_the_keys_only_where_they_can_be_read() {
    for (held, shown) in [(Some(false), true), (None, false)] {
        let (mut h, _) = launch(held);
        crate::prefs_ui::open_preferences(h.state_mut(), "scratchDisks");
        h.run_steps(5);
        assert_eq!(h.query_by_label(HINT).is_some(), shown, "{held:?}");
    }
}

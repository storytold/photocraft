//! #13710: Create Droplet starts with no droplet file chosen and picks one through a save dialog that suggests
//! `Untitled.pcdroplet` and offers the droplet file type. The control channel and MCP still set `path` directly.

use craft::automation::actions::{Action, ActionStep};
use craft::automation::ui::actions::ActionSelection;
use craft::ui::patterns::form_dialogs::HostedParamDialog;

use photocraft_engine::actions_cmds::ActionsExt;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::file_forms::open_create_droplet;

fn app_with_action() -> Box<PhotocraftApp> {
    app_with_action_using(crate::Services::default())
}

fn app_with_action_using(services: crate::Services) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 4, "height": 4})).unwrap();
    app.session.actions_mut().list.push(Action::new("Invert", vec![ActionStep::new("image.adjustments.invert", json!({}))])).unwrap();
    app.ui.actions.panel.selected = Some(ActionSelection::Action(0));
    app
}

#[test]
fn the_dialog_opens_with_no_droplet_file_chosen() {
    let mut app = app_with_action();
    let id = open_create_droplet(&mut app).unwrap();
    crate::dialogs::testing::show(&mut app);
    let hosted = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap();
    assert_eq!(hosted.fields().text("path"), Some(""), "no file is chosen until the chooser returns one");
}

#[test]
fn ok_without_a_chosen_file_is_refused_and_writes_nothing() {
    let mut app = app_with_action();
    let ctx = app.ctx().clone();
    let id = open_create_droplet(&mut app).unwrap();
    app.ui.notices.clear();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert!(!app.ui.notices.is_empty(), "a droplet with no file to save to is refused with a notice, not saved somewhere unasked");
}

#[test]
fn a_path_set_directly_still_saves_the_droplet() {
    let mut app = app_with_action();
    let ctx = app.ctx().clone();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("direct.pcdroplet").to_string_lossy().into_owned();
    let id = open_create_droplet(&mut app).unwrap();
    app.framework.dialogs.set_json_field(&ctx, id, "path", json!(path)).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    let saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert!(saved["action"]["steps"].is_array(), "the droplet carries the action's steps");
}

#[test]
fn choosing_a_droplet_file_shows_its_path_and_confirm_saves_it() {
    use craft::host::{PickKind, Picked, ScriptedFiles};
    use egui::accesskit::Role;
    use egui_kittest::{Harness, kittest::Queryable};
    use std::sync::Arc;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("My Droplet.pcdroplet");
    let other = dir.path().join("Other Droplet.pcdroplet");
    let files = Arc::new(ScriptedFiles::held());
    let mut app = app_with_action_using(crate::Services { files: Some(files.clone()), ..Default::default() });
    let id = open_create_droplet(&mut app).unwrap();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);

    assert!(h.query_by_role_and_label(Role::TextInput, "Path").is_none(), "the dialog has no editable path");
    let section = h.get_by_role_and_label(Role::Heading, "Save Droplet In").rect();
    let choose = h.get_by_role_and_label(Role::Button, "Choose...").rect();
    let name = h.get_by_role_and_label(Role::TextInput, "Name").rect();
    assert!(section.bottom() <= choose.top() && choose.bottom() <= name.top());
    let path_label = path.to_str().unwrap();
    assert!(h.query_by_label(path_label).is_none());

    h.get_by_role_and_label(Role::Button, "Choose...").focus();
    h.run_steps(2);
    assert!(h.get_by_role_and_label(Role::Button, "Choose...").is_focused());
    h.key_press(egui::Key::Space);
    h.run_steps(4);
    let requests = files.requests();
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    assert_eq!(request.kind, PickKind::Save);
    assert_eq!(request.file_name.as_deref(), Some("Untitled.pcdroplet"));
    assert_eq!(request.filters.len(), 1);
    assert_eq!(request.filters[0].name, "Save droplet in (*.pcdroplet)");
    assert_eq!(request.filters[0].extensions, ["pcdroplet"]);
    files.answer(Picked::Cancelled).unwrap();
    h.run_steps(4);
    assert!(h.query_by_label(path_label).is_none(), "cancel leaves the path unchosen");

    h.get_by_role_and_label(Role::Button, "Choose...").click();
    h.run_steps(4);
    files.answer(Picked::Saved { path: path.clone(), file_type: None }).unwrap();
    h.run_steps(4);
    let chosen = h.get_by_role_and_label(Role::Label, path_label);
    assert!(chosen.rect().top() >= h.get_by_role_and_label(Role::Button, "Choose...").rect().bottom());
    assert!(!path.exists(), "choosing a file does not yet create the droplet");

    h.get_by_role_and_label(Role::Button, "Choose...").click();
    h.run_steps(4);
    files.answer(Picked::Cancelled).unwrap();
    h.run_steps(4);
    h.get_by_role_and_label(Role::Label, path_label);

    h.get_by_role_and_label(Role::Button, "Choose...").click();
    h.run_steps(4);
    files.answer(Picked::Saved { path: other.clone(), file_type: None }).unwrap();
    h.run_steps(4);
    assert!(h.query_by_label(path_label).is_none());
    h.get_by_role_and_label(Role::Label, other.to_str().unwrap());
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    assert!(other.is_file() && !path.exists(), "OK saves only to the latest choice");

    open_create_droplet(h.state_mut()).unwrap();
    h.run_steps(4);
    assert!(h.query_by_label(other.to_str().unwrap()).is_none(), "a fresh dialog starts unchosen");
}

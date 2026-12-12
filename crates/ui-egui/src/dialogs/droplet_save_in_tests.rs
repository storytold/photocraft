//! #13710: Create Droplet starts with no droplet file chosen and picks one through a save dialog that suggests
//! `Untitled.pcdroplet` and offers the droplet file type. The control channel and MCP still set `path` directly.

use craft::automation::actions::{Action, ActionStep};
use craft::automation::ui::actions::ActionSelection;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use craft::ui::runtime::requests::{PathKind, PathRequest};
use photocraft_engine::actions_cmds::ActionsExt;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::file_forms::{open_create_droplet, with_pick_defaults};

const KEY: &str = "file.automate.createDroplet";

fn app_with_action() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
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
    assert_eq!(hosted.fields().text("path"), Some(""), "no file is chosen until Browse picks one");
}

#[test]
fn ok_without_a_chosen_file_is_refused_and_writes_nothing() {
    let mut app = app_with_action();
    let ctx = app.ctx().clone();
    let id = open_create_droplet(&mut app).unwrap();
    app.ui.notices.clear();
    let refused = crate::dialogs::confirm(&mut app, &ctx, id);
    assert_eq!(
        refused,
        Err("You must choose a file to save the droplet in.".to_string()),
        "OK is refused: a droplet with no file to save to is not saved somewhere unasked"
    );
    let alerts: Vec<String> = app
        .framework
        .dialogs
        .open_dialogs()
        .into_iter()
        .filter(|d| d.key.as_deref() == Some("alert"))
        .filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_string))
        .collect();
    assert_eq!(alerts, ["You must choose a file to save the droplet in."], "the refusal raises one alert");
    assert!(app.ui.notices.is_empty(), "the command never ran, so no error notice");
    assert_eq!(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields().text("path"), Some(""), "the dialog stays open, path still unchosen");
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
fn the_save_dialog_suggests_an_untitled_droplet_of_the_droplet_type() {
    let asked = with_pick_defaults(Some(KEY), PathRequest::new("path", PathKind::SaveFile));
    let name = asked.file_name.expect("a suggested file name");
    assert!(name.starts_with("Untitled"), "{name}");
    assert!(name.ends_with(".pcdroplet"), "{name}");
    assert!(asked.filters.iter().any(|f| f.extensions.iter().any(|e| e == "pcdroplet")), "one file type is the droplet's: {:?}", asked.filters);
}

#[test]
fn other_save_requests_keep_their_own_defaults() {
    let other_dialog = PathRequest::new("path", PathKind::SaveFile);
    assert_eq!(with_pick_defaults(Some("file.package"), other_dialog.clone()), other_dialog);
    let other_row = PathRequest::new("output", PathKind::Folder);
    assert_eq!(with_pick_defaults(Some(KEY), other_row.clone()), other_row, "the Output folder row is not a droplet file");
    let named = PathRequest::save("path", "Mine.pcdroplet", []);
    assert_eq!(with_pick_defaults(Some(KEY), named.clone()).file_name, named.file_name, "a name already asked for is kept");
}

#[test]
fn the_path_row_has_a_browse_button() {
    use egui::accesskit::Role;
    use egui::vec2;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    let mut app = app_with_action();
    open_create_droplet(&mut app).unwrap();
    let mut h = Harness::builder()
        .with_size(vec2(1440.0, 900.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    // The Output folder row has one; the Path row adds another.
    assert!(h.query_all_by_role_and_label(Role::Button, "Browse…").count() >= 2, "the Path row offers a Browse button");
}

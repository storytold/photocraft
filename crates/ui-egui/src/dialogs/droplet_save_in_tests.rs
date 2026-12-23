//! Create Droplet starts without a file. The save picker fills a read-only path, and automation can still set it.

use std::sync::Arc;

use craft::automation::actions::{Action, ActionStep};
use craft::automation::ui::actions::ActionSelection;
use craft::host::{FileFilter, PickKind, Picked, ScriptedFiles};
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use photocraft_engine::actions_cmds::ActionsExt;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::file_forms::open_create_droplet;

fn app_with_action(files: Option<Arc<ScriptedFiles>>) -> Box<PhotocraftApp> {
    let files = files.map(|files| -> Arc<dyn craft::host::Files> { files });
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services { files, ..Default::default() });
    app.run("file.new", json!({"width": 4, "height": 4})).unwrap();
    app.session.actions_mut().list.push(Action::new("Invert", vec![ActionStep::new("image.adjustments.invert", json!({}))])).unwrap();
    app.ui.actions.panel.selected = Some(ActionSelection::Action(0));
    app
}

#[test]
fn the_dialog_opens_with_no_droplet_file_chosen() {
    let mut app = app_with_action(None);
    let id = open_create_droplet(&mut app).unwrap();
    crate::dialogs::testing::show(&mut app);
    let hosted = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap();
    assert_eq!(hosted.fields().text("path"), Some(""), "no droplet file is selected on open");
}

#[test]
fn ok_without_a_chosen_file_is_refused_and_writes_nothing() {
    let mut app = app_with_action(None);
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
    let mut app = app_with_action(None);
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
fn choose_shows_the_saved_path_without_an_editable_field() {
    use egui::accesskit::Role;
    use egui::vec2;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    fn contains_text(shape: &egui::Shape, text: &str) -> bool {
        match shape {
            egui::Shape::Text(shape) => shape.galley.text() == text,
            egui::Shape::Vec(shapes) => shapes.iter().any(|shape| contains_text(shape, text)),
            _ => false,
        }
    }

    let files = Arc::new(ScriptedFiles::held());
    let mut app = app_with_action(Some(files.clone()));
    let id = open_create_droplet(&mut app).unwrap();
    let mut h = Harness::builder()
        .with_size(vec2(1440.0, 900.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);

    assert!(h.output().shapes.iter().any(|shape| contains_text(&shape.shape, "Save Droplet In")));
    assert_eq!(h.query_all_by_role_and_label(Role::TextInput, "Path").count(), 0);
    h.get_by_role_and_label(Role::Button, "Choose...").click();
    h.run_steps(3);
    let requests = files.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].kind, PickKind::Save);
    assert_eq!(requests[0].file_name.as_deref(), Some("Untitled.pcdroplet"));
    assert_eq!(requests[0].filters, [FileFilter::new("Save droplet in (*.pcdroplet)", &["pcdroplet"])]);

    let dir = tempfile::tempdir().unwrap();
    let chosen = dir.path().join("selected.pcdroplet");
    files.answer(Picked::Paths(vec![chosen.clone()])).unwrap();
    h.run_steps(4);
    let path = chosen.to_string_lossy();
    assert!(h.output().shapes.iter().any(|shape| contains_text(&shape.shape, &path)));

    h.get_by_role_and_label(Role::Button, "Choose...").click();
    h.run_steps(3);
    assert_eq!(files.requests().last().unwrap().directory.as_deref(), Some(dir.path()));
    files.answer(Picked::Cancelled).unwrap();
    h.run_steps(4);
    let hosted = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap();
    assert_eq!(hosted.fields().text("path"), Some(path.as_ref()));
    assert!(h.output().shapes.iter().any(|shape| contains_text(&shape.shape, &path)));
}

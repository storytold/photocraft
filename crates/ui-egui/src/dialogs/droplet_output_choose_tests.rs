//! #15872: Create Droplet's Destination Folder is a Choose… button (greyed unless Destination is
//! Folder) that opens the folder picker titled "Choose a folder for the droplet's output...", and
//! the chosen folder shows under it as a path label ending in a path separator. Nothing shows
//! before a folder is chosen; OK without one keeps today's default output folder (not measured).

use std::path::MAIN_SEPARATOR;
use std::sync::Arc;

use craft::automation::actions::{Action, ActionStep};
use craft::automation::ui::actions::ActionSelection;
use craft::host::{PickKind, Picked, ScriptedFiles};
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use photocraft_engine::actions_cmds::ActionsExt;
use serde_json::{Value, json};

use crate::{PhotocraftApp, Services};

type H = Harness<'static, Box<PhotocraftApp>>;

const TITLE: &str = "Choose a folder for the droplet's output...";

/// Create Droplet open over an app with one selected action, drawn as the window draws it.
fn opened(files: Option<Arc<ScriptedFiles>>) -> (H, DialogId) {
    let services = Services { files: files.map(|f| f as _), ..Default::default() };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 120, "height": 80})).unwrap();
    app.session.actions_mut().list.push(Action::new("Invert", vec![ActionStep::new("image.adjustments.invert", json!({}))])).unwrap();
    app.ui.actions.panel.selected = Some(ActionSelection::Action(0));
    let mut h = Harness::builder().with_size(egui::vec2(1000.0, 900.0)).with_max_steps(64).with_context(app.ctx().clone()).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            if ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                crate::dialogs::run(app, ui);
            }
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    let id = super::open_create_droplet(h.state_mut()).unwrap();
    h.run_steps(4);
    (h, id)
}

fn field(h: &H, id: DialogId, key: &str) -> Value {
    h.state()
        .framework
        .dialogs
        .get_by_id::<HostedParamDialog>(id)
        .and_then(|d| d.fields().get(key).and_then(|v| serde_json::to_value(v).ok()))
        .unwrap_or(Value::Null)
}

fn set(h: &mut H, id: DialogId, key: &str, value: Value) {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value).unwrap_or_else(|e| panic!("{key}: {e}"));
    h.run_steps(4);
}

fn choose_disabled(h: &H) -> bool {
    h.get_by_label("Choose…").accesskit_node().is_disabled()
}

#[test]
fn choose_is_greyed_until_folder_and_nothing_shows_before_a_pick() {
    let (mut h, id) = opened(None);
    assert_eq!(h.query_all_by_label("Browse…").count(), 1, "only Errors' Save As… has Browse…: Save Droplet In has Choose... and Output Choose… (#15872)");
    assert!(choose_disabled(&h), "greyed with Destination None");
    set(&mut h, id, "destination", json!("saveAndClose"));
    assert!(choose_disabled(&h), "greyed with Save and Close (not measured to enable it)");
    set(&mut h, id, "destination", json!("folder"));
    assert!(!choose_disabled(&h), "live with Folder");
    assert!(h.query_by_label_contains("droplet-output").is_none(), "no folder is shown before one is chosen");
}

#[test]
fn choose_opens_the_titled_folder_picker_and_shows_the_chosen_folder() {
    let files = Arc::new(ScriptedFiles::held());
    let (mut h, id) = opened(Some(files.clone()));
    set(&mut h, id, "destination", json!("folder"));
    h.get_by_label("Choose…").click();
    h.run_steps(4);
    let request = files.requests().last().unwrap().clone();
    assert_eq!(request.kind, PickKind::Folder);
    assert_eq!(request.title.as_deref(), Some(TITLE));

    let folder = std::env::temp_dir().join("droplet-picked");
    files.answer(Picked::Paths(vec![folder.clone()])).unwrap();
    h.state_mut().poll_file_dialog();
    h.run_steps(4);
    let folder = folder.to_string_lossy().into_owned();
    assert_eq!(field(&h, id, "output"), json!(folder), "the pick is the command's output folder");
    let label = format!("{folder}{MAIN_SEPARATOR}");
    assert!(h.query_by_label(&label).is_some(), "the folder shows as a path label ending in a separator: {label}");

    // Cancel keeps the chosen folder.
    h.get_by_label("Choose…").click();
    h.run_steps(4);
    files.answer(Picked::Cancelled).unwrap();
    h.state_mut().poll_file_dialog();
    h.run_steps(4);
    assert_eq!(field(&h, id, "output"), json!(folder));
}

/// Choose… picking the folder the row opens on still shows it: the pick is explicit.
#[test]
fn choosing_the_default_folder_shows_it() {
    let files = Arc::new(ScriptedFiles::held());
    let (mut h, id) = opened(Some(files.clone()));
    set(&mut h, id, "destination", json!("folder"));
    let default = field(&h, id, "output").as_str().unwrap().to_owned();
    h.get_by_label("Choose…").click();
    h.run_steps(4);
    files.answer(Picked::Paths(vec![std::path::PathBuf::from(&default)])).unwrap();
    h.state_mut().poll_file_dialog();
    h.run_steps(4);
    let label = format!("{default}{MAIN_SEPARATOR}");
    assert!(h.query_by_label(&label).is_some(), "the chosen default shows: {label}");
    // A new open has no folder chosen.
    let ctx = h.ctx.clone();
    crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);
    let id = super::open_create_droplet(h.state_mut()).unwrap();
    h.run_steps(4);
    set(&mut h, id, "destination", json!("folder"));
    assert!(h.query_by_label(&label).is_none(), "nothing shows before a pick in a new open");
}

/// Automation still sets `output` directly, and the row shows it as a chosen folder.
#[test]
fn automation_sets_the_output_folder() {
    let (mut h, id) = opened(None);
    set(&mut h, id, "destination", json!("folder"));
    set(&mut h, id, "output", json!("out/dir/"));
    assert!(h.query_by_label("out/dir/").is_some(), "a path already ending in a separator keeps one");
    let ctx = h.ctx.clone();
    assert!(h.state_mut().framework.dialogs.set_json_field(&ctx, id, "output", json!(3)).is_err());
    assert_eq!(field(&h, id, "output"), json!("out/dir/"));
}

/// Not measured: OK with Folder and no folder chosen keeps today's default, `<folder>/droplet-output`.
#[test]
fn ok_without_a_chosen_folder_keeps_the_default_output() {
    let (mut h, id) = opened(None);
    let output = field(&h, id, "output");
    assert!(output.as_str().is_some_and(|o| o.ends_with("/droplet-output")), "{output}");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("d.pcdroplet");
    set(&mut h, id, "path", json!(path.to_string_lossy()));
    set(&mut h, id, "destination", json!("folder"));
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    let saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved["options"]["output"], output);
}

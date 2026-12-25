//! #26530: Script Events Manager's Script control is a dropdown whose last entry, Browse…, opens a file picker for the
//! script files PhotoCraft runs. A picked file shows by its file name and OK carries its full path; a cancelled picker
//! changes nothing. A read-only description box sits under the dropdown, and automation still sets the path directly.

use std::sync::Arc;

use craft::host::{PickKind, Picked, ScriptedFiles};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};

use super::*;

type H = Harness<'static, Box<PhotocraftApp>>;

/// Script Events Manager open over an app whose file service answers when the test says, drawn as the window draws it.
fn opened(files: Arc<ScriptedFiles>) -> (H, DialogId) {
    let services = crate::Services { files: Some(files as Arc<dyn craft::host::Files>), ..Default::default() };
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(900.0, 1000.0))
        .with_max_steps(64)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    let id = open_script_events(h.state_mut());
    h.run_steps(4);
    (h, id)
}

fn script(h: &H, id: DialogId) -> String {
    h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).and_then(|d| d.fields().text("script").map(str::to_owned)).unwrap_or_default()
}

fn shown(h: &H) -> Option<String> {
    h.get_by_role_and_label(Role::ComboBox, tl!("Script")).accesskit_node().value().map(|v| v.to_string())
}

/// Opens the Script dropdown and picks its last entry, Browse….
fn browse(h: &mut H) {
    h.get_by_role_and_label(Role::ComboBox, tl!("Script")).click();
    h.run_steps(3);
    let options: Vec<_> = h.query_all_by_role(Role::ListBoxOption).map(|n| n.accesskit_node().label().unwrap_or_default()).collect();
    assert_eq!(options.last().map(String::as_str), Some(tl!("Browse…")), "Browse… is the dropdown's last entry: {options:?}");
    h.get_by_role_and_label(Role::ListBoxOption, tl!("Browse…")).click();
    h.run_steps(4);
}

/// The parameters OK would run the command with.
fn ok_params(h: &mut H, id: DialogId) -> Value {
    crate::control::dialogs::hosted_command(h.state_mut(), id).map(|(_, params)| params).unwrap_or(Value::Null)
}

#[test]
fn browse_opens_the_script_picker_and_ok_carries_the_picked_file() {
    let files = Arc::new(ScriptedFiles::held());
    let (mut h, id) = opened(files.clone());
    assert_eq!(h.query_all_by_role_and_label(Role::TextInput, tl!("Script")).count(), 0, "the script is not typed by hand");

    browse(&mut h);
    let request = files.requests().last().cloned().expect("Browse… opens a file picker");
    assert_eq!(request.kind, PickKind::Open);
    let offered: Vec<String> = request.filters.iter().flat_map(|f| f.extensions.clone()).collect();
    let runs: Vec<String> = crate::dialogs::file_ui::SCRIPT_EXTENSIONS.iter().map(|e| (*e).to_owned()).collect();
    assert_eq!(offered, runs, "the same script files as File > Scripts > Browse…");
    assert_eq!(request.title.as_deref(), Some(tl!("Load")), "titled as File > Scripts > Browse… titles its picker");
    assert_eq!(request.filters.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), [tl!("Script Files")], "one filter, named as there");

    let dir = tempfile::tempdir().unwrap();
    let picked = dir.path().join("on save.json");
    files.answer(Picked::Paths(vec![picked.clone()])).unwrap();
    h.state_mut().poll_file_dialog();
    h.run_steps(4);
    let full = picked.to_string_lossy().into_owned();
    assert_eq!(script(&h, id), full, "the row holds the full path");
    assert_eq!(shown(&h).as_deref(), Some("on save.json"), "the dropdown shows the file name with its extension");

    let params = ok_params(&mut h, id);
    assert_eq!(params["script"], json!(full), "OK runs the command with the file's full path");
    assert!(params.get("description").is_none(), "the description is no parameter of the command: {params}");
}

#[test]
fn cancelling_the_picker_changes_nothing() {
    let files = Arc::new(ScriptedFiles::held());
    let (mut h, id) = opened(files.clone());
    browse(&mut h);
    files.answer(Picked::Cancelled).unwrap();
    h.state_mut().poll_file_dialog();
    h.run_steps(4);
    assert_eq!(script(&h, id), "", "a cancelled first pick leaves no script");
    assert!(h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).is_some(), "the dialog stays open");

    let dir = tempfile::tempdir().unwrap();
    let picked = dir.path().join("first.js");
    browse(&mut h);
    files.answer(Picked::Paths(vec![picked.clone()])).unwrap();
    h.state_mut().poll_file_dialog();
    h.run_steps(4);
    let before = (script(&h, id), shown(&h));
    browse(&mut h);
    files.answer(Picked::Cancelled).unwrap();
    h.state_mut().poll_file_dialog();
    h.run_steps(4);
    assert_eq!((script(&h, id), shown(&h)), before, "a cancelled pick leaves the dropdown as it was");
    assert_eq!(before.0, picked.to_string_lossy());
}

/// The two ways to choose a script share one folder: Browse… here starts where File > Scripts > Browse… starts, and a
/// pick here is where that one starts next. With a script in the row, the picker starts beside it.
#[test]
fn browse_shares_the_scripts_folder_with_file_scripts_browse() {
    let files = Arc::new(ScriptedFiles::held());
    let (mut h, id) = opened(files.clone());
    let remembered = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let last = remembered.path().join("last.json");
    h.state_mut().remember_scripts_folder(&last.to_string_lossy());

    browse(&mut h);
    let request = files.requests().last().cloned().unwrap();
    assert_eq!(request.directory.as_deref(), Some(remembered.path()), "an empty row starts in the remembered scripts folder");
    files.answer(Picked::Paths(vec![elsewhere.path().join("on open.json")])).unwrap();
    h.state_mut().poll_file_dialog();
    h.run_steps(4);
    assert_eq!(h.state().scripts_start_dir().as_deref(), elsewhere.path().to_str(), "File > Scripts > Browse… starts where this pick was");

    h.state_mut().remember_scripts_folder(&last.to_string_lossy());
    browse(&mut h);
    let request = files.requests().last().cloned().unwrap();
    assert_eq!(request.directory.as_deref(), Some(elsewhere.path()), "with a script in the row, the picker starts in its folder");
    files.answer(Picked::Cancelled).unwrap();
    h.state_mut().poll_file_dialog();
    h.run_steps(4);
    assert_eq!(h.state().scripts_start_dir().as_deref(), remembered.path().to_str(), "a cancelled picker remembers nothing");
    assert_eq!(script(&h, id), elsewhere.path().join("on open.json").to_string_lossy());
}

/// The help line names only what this form has: a script file and Browse…, no Add or Remove.
#[test]
fn a_read_only_description_sits_under_the_dropdown() {
    let (h, _) = opened(Arc::new(ScriptedFiles::held()));
    let line = "Choose the script file that runs when the event happens. Browse… opens a file picker for script files.";
    let node = h.query_by_label_contains(tl!(line)).or_else(|| h.query_by_value(tl!(line))).expect("the description shows its help line");
    assert!(node.rect().top() > h.get_by_role_and_label(Role::ComboBox, tl!("Script")).rect().top(), "the description is under the Script dropdown");
    assert_eq!(h.query_all_by_role_and_label(Role::TextInput, tl!("Description")).count(), 0, "the description is not editable");
    assert_eq!(h.query_all_by_role_and_label(Role::MultilineTextInput, tl!("Description")).count(), 0, "the description is not editable");
}

#[test]
fn automation_still_sets_the_script_path() {
    let (mut h, id) = opened(Arc::new(ScriptedFiles::held()));
    let ctx = h.ctx.clone();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("typed.json").to_string_lossy().into_owned();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "script", json!(path)).unwrap();
    h.run_steps(3);
    assert_eq!(shown(&h).as_deref(), Some("typed.json"), "a path set by automation shows by its file name");
    assert_eq!(ok_params(&mut h, id)["script"], json!(path), "OK runs the command with the path automation set");
}

/// The dropdown is never blank while the row holds a path, and `\` splits a file name only where the platform says so.
#[test]
fn the_shown_name_follows_the_platforms_path_rules() {
    let (mut h, id) = opened(Arc::new(ScriptedFiles::held()));
    let ctx = h.ctx.clone();
    let dir = tempfile::tempdir().unwrap();
    let folder = format!("{}{}", dir.path().to_string_lossy(), std::path::MAIN_SEPARATOR);
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "script", json!(folder)).unwrap();
    h.run_steps(3);
    assert!(shown(&h).is_some_and(|name| !name.is_empty()), "a path ending in a separator still shows something");

    if !std::path::is_separator('\\') {
        let path = dir.path().join("on\\save.json").to_string_lossy().into_owned();
        h.state_mut().framework.dialogs.set_json_field(&ctx, id, "script", json!(path)).unwrap();
        h.run_steps(3);
        assert_eq!(shown(&h).as_deref(), Some("on\\save.json"), "a backslash is part of the file name here");
    }
}

/// A picker answer belongs to the opening that asked: after that dialog closed, or closed and opened again under the
/// same id, the answer sets no script and leaves the folder File > Scripts > Browse… starts in alone.
#[test]
fn an_answer_after_the_dialog_closed_is_dropped() {
    let files = Arc::new(ScriptedFiles::held());
    let (mut h, id) = opened(files.clone());
    let ctx = h.ctx.clone();
    let remembered = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    h.state_mut().remember_scripts_folder(&remembered.path().join("last.json").to_string_lossy());

    browse(&mut h);
    assert!(h.state_mut().framework.dialogs.cancel_by_id(&ctx, id), "the dialog was open");
    h.run_steps(3);
    let again = open_script_events(h.state_mut());
    h.run_steps(3);
    files.answer(Picked::Paths(vec![elsewhere.path().join("late.json")])).unwrap();
    h.state_mut().poll_file_dialog();
    h.run_steps(4);
    assert_eq!(script(&h, again), "", "the new opening's script is not the old opening's pick");
    assert_eq!(h.state().scripts_start_dir().as_deref(), remembered.path().to_str(), "a dropped answer remembers no folder");
}

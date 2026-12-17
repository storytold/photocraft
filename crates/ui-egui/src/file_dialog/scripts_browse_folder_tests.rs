//! #13848: File › Scripts › Browse… opens again in the folder of the script picked last, also
//! after a restart; a cancelled picker changes nothing, and the other pickers keep their folders.
//! The requests are read from a scripted file service, so no dialog opens.

use std::path::PathBuf;
use std::sync::Arc;

use craft::host::{Picked, ScriptedFiles};
use photocraft_engine::prefs::SavedPrefsExt;
use serde_json::json;

use crate::{PhotocraftApp, Services, menus};

/// An app whose file dialogs wait for the test's answer.
fn new_app() -> (Box<PhotocraftApp>, Arc<ScriptedFiles>) {
    let files = Arc::new(ScriptedFiles::held());
    let services = Services { files: Some(files.clone()), ..Default::default() };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 4, "height": 4})).unwrap();
    (app, files)
}

/// Opens `command`'s picker and returns where it starts.
fn start_dir(app: &mut PhotocraftApp, files: &ScriptedFiles, command: &str) -> Option<String> {
    let _ = menus::invoke(app, &egui::Context::default(), command, json!({}));
    let request = files.requests().pop().unwrap_or_else(|| panic!("{command} asked for no file"));
    request.directory.map(|d| d.to_string_lossy().into_owned())
}

/// Answers the open picker with `file` (`None`: Cancel) and lets the app take it.
fn answer(app: &mut PhotocraftApp, files: &ScriptedFiles, file: Option<&str>) {
    let picked = file.map_or(Picked::Cancelled, |f| Picked::Paths(vec![PathBuf::from(f)]));
    files.answer(picked).expect("a picker is open");
    app.poll_file_dialog();
}

/// A script file in a new folder `name` under `root`.
fn script(root: &std::path::Path, name: &str) -> (String, String) {
    let dir = root.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("tidy-layers.jsx");
    std::fs::write(&file, "// an example script\n").unwrap();
    (dir.to_string_lossy().into_owned(), file.to_string_lossy().into_owned())
}

#[test]
fn the_next_browse_opens_in_the_folder_of_the_script_picked_last() {
    let root = tempfile::tempdir().unwrap();
    let (mut app, files) = new_app();
    let before = start_dir(&mut app, &files, "file.scripts.browse");
    assert_eq!(before, super::last_used_dir(&app.ui.recent_files), "today's start folder before any pick");
    let (dir, file) = script(root.path(), "scripts");
    answer(&mut app, &files, Some(&file));
    assert_eq!(app.session.prefs().file_handling.scripts_folder, dir);
    assert_eq!(start_dir(&mut app, &files, "file.scripts.browse"), Some(dir.clone()));
    // A pick in another folder moves it there.
    answer(&mut app, &files, None);
    let (other, file) = script(root.path(), "more scripts");
    start_dir(&mut app, &files, "file.scripts.browse");
    answer(&mut app, &files, Some(&file));
    assert_eq!(start_dir(&mut app, &files, "file.scripts.browse"), Some(other));
}

#[test]
fn a_cancelled_picker_keeps_the_remembered_folder() {
    let root = tempfile::tempdir().unwrap();
    let (mut app, files) = new_app();
    let (dir, file) = script(root.path(), "scripts");
    start_dir(&mut app, &files, "file.scripts.browse");
    answer(&mut app, &files, Some(&file));
    let rev = app.session.prefs.rev();
    start_dir(&mut app, &files, "file.scripts.browse");
    answer(&mut app, &files, None);
    assert_eq!(app.session.prefs().file_handling.scripts_folder, dir);
    assert_eq!(app.session.prefs.rev(), rev, "Cancel changes no preference");
    assert_eq!(start_dir(&mut app, &files, "file.scripts.browse"), Some(dir));
}

#[test]
fn the_folder_is_kept_across_a_restart_and_older_settings_still_load() {
    let root = tempfile::tempdir().unwrap();
    let (mut app, files) = new_app();
    let (dir, file) = script(root.path(), "scripts");
    start_dir(&mut app, &files, "file.scripts.browse");
    answer(&mut app, &files, Some(&file));
    let saved = app.session.prefs_value().to_string();
    // A restart: a new app loading the saved preferences.
    let (mut again, files) = new_app();
    again.session.load_prefs_json(&saved).unwrap();
    assert_eq!(start_dir(&mut again, &files, "file.scripts.browse"), Some(dir));
    // A preferences file from before has no such key: today's start folder.
    let mut older: serde_json::Value = serde_json::from_str(&saved).unwrap();
    older["fileHandling"].as_object_mut().unwrap().remove("scriptsFolder");
    let (mut old, files) = new_app();
    assert!(old.session.load_prefs_json(&older.to_string()).unwrap().is_empty(), "nothing invalid");
    assert_eq!(old.session.prefs().file_handling.scripts_folder, "");
    assert_eq!(start_dir(&mut old, &files, "file.scripts.browse"), super::last_used_dir(&old.ui.recent_files));
}

#[test]
fn a_folder_that_is_gone_and_the_other_pickers_keep_todays_start() {
    let root = tempfile::tempdir().unwrap();
    let (mut app, files) = new_app();
    let (dir, file) = script(root.path(), "scripts");
    start_dir(&mut app, &files, "file.scripts.browse");
    answer(&mut app, &files, Some(&file));
    // File › Open doesn't start in the scripts folder.
    let open = start_dir(&mut app, &files, "file.open");
    assert_ne!(open, Some(dir.clone()));
    assert_eq!(open, super::last_used_dir(&app.ui.recent_files));
    answer(&mut app, &files, None);
    // A removed scripts folder isn't offered.
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(start_dir(&mut app, &files, "file.scripts.browse"), super::last_used_dir(&app.ui.recent_files));
}

/// CodeRabbit on #15114: the folder is remembered when the pick is made, before the file is read, so a script
/// that has gone or cannot be read still moves the next Browse… to its folder; a cancelled picker changes nothing.
#[test]
fn an_unreadable_pick_still_remembers_its_folder() {
    let root = tempfile::tempdir().unwrap();
    let (mut app, files) = new_app();
    let (dir, _) = script(root.path(), "gone-soon");
    let missing = std::path::Path::new(&dir).join("removed.jsx").to_string_lossy().into_owned();
    let _ = start_dir(&mut app, &files, "file.scripts.browse");
    answer(&mut app, &files, Some(&missing));
    assert_eq!(app.session.prefs().file_handling.scripts_folder, dir, "remembered although the file could not be read");
    assert_eq!(start_dir(&mut app, &files, "file.scripts.browse"), Some(dir));
    let before = app.session.prefs().file_handling.scripts_folder.clone();
    answer(&mut app, &files, None);
    assert_eq!(app.session.prefs().file_handling.scripts_folder, before, "a cancelled picker changes nothing");
}

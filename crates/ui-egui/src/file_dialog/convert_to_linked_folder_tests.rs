//! #26922: Convert to Linked opens in the folder it was used with last, the first time in Documents, wherever the document is
//! saved, and does not move where the document's own Save As starts.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use craft::host::{Picked, ScriptedFiles};
use photocraft_engine::prefs::SavedPrefsExt;
use serde_json::json;

use crate::{PhotocraftApp, Services, menus};

const COMMAND: &str = "layer.smartObjects.convertToLinked";

/// An app whose file dialogs wait for the test's answer.
fn new_app() -> (Box<PhotocraftApp>, Arc<ScriptedFiles>) {
    let files = Arc::new(ScriptedFiles::held());
    let services = Services { files: Some(files.clone()), ..Default::default() };
    (PhotocraftApp::new(photocraft_engine::Session::new(), services), files)
}

/// A document saved in `folder`, with an embedded smart object on the active layer.
fn document(app: &mut PhotocraftApp, folder: &Path) {
    app.run("file.new", json!({"width": 4, "height": 4})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#3060c0"})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.session.active_mut().unwrap().path = Some(folder.join("work.pcraft").to_string_lossy().into_owned());
}

/// Opens the dialog of `command` and returns the folder it starts in.
fn start(app: &mut PhotocraftApp, files: &ScriptedFiles, command: &str) -> Option<PathBuf> {
    menus::invoke(app, &egui::Context::default(), command, json!({})).unwrap();
    files.requests().pop().unwrap_or_else(|| panic!("{command} asked for no file")).directory
}

fn answer(app: &mut PhotocraftApp, files: &ScriptedFiles, file: Option<PathBuf>) {
    files.answer(file.map_or(Picked::Cancelled, |file| Picked::Paths(vec![file]))).expect("a dialog is open");
    app.poll_file_dialog();
}

#[test]
fn it_opens_in_documents_first_and_then_in_its_own_last_folder() {
    let root = tempfile::tempdir().unwrap();
    let [a, b] = ["a", "b"].map(|name| {
        let folder = root.path().join(name);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    });
    let (mut app, files) = new_app();
    document(&mut app, &b);
    assert_eq!(start(&mut app, &files, COMMAND), photocraft_engine::web_cmds::documents_dir(), "the first time");
    answer(&mut app, &files, Some(a.join("one.pcraft")));
    assert!(a.join("one.pcraft").exists(), "{}", app.ui.status);
    // The document's own Save As still starts beside the document.
    assert_eq!(start(&mut app, &files, "file.saveAs"), Some(b.clone()));
    answer(&mut app, &files, None);

    // Another document in folder B, also after a restart.
    document(&mut app, &b);
    assert_eq!(start(&mut app, &files, COMMAND), Some(a.clone()));
    answer(&mut app, &files, None);
    let (mut restarted, restarted_files) = new_app();
    restarted.session.load_prefs_json(&app.session.prefs_value().to_string()).unwrap();
    document(&mut restarted, &b);
    assert_eq!(start(&mut restarted, &restarted_files, COMMAND), Some(a));
}

/// A conversion that fails does not move where the next one starts.
#[test]
fn a_failed_conversion_does_not_move_the_folder() {
    let root = tempfile::tempdir().unwrap();
    let (mut app, files) = new_app();
    document(&mut app, root.path());
    start(&mut app, &files, COMMAND);
    // The document is closed while the dialog is open.
    app.run("file.close", json!({"save": false})).unwrap();
    answer(&mut app, &files, Some(root.path().join("one.pcraft")));
    assert!(!root.path().join("one.pcraft").exists());
    assert_eq!(app.session.prefs().file_handling.linked_folder, "");
}

/// Not measured: a folder that is gone counts as none.
#[test]
fn a_folder_that_is_gone_is_not_used() {
    let root = tempfile::tempdir().unwrap();
    let (mut app, files) = new_app();
    app.session.prefs.edit(|prefs| prefs.file_handling.linked_folder = root.path().join("gone").to_string_lossy().into_owned());
    document(&mut app, root.path());
    assert_eq!(start(&mut app, &files, COMMAND), photocraft_engine::web_cmds::documents_dir());
}

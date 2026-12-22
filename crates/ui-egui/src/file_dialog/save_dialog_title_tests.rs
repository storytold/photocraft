//! #26070: the Save As and Save a Copy dialogs are titled with the command's name, through the
//! app's translations, on every desktop OS (not only macOS, where the panel has no title bar).
//! The export dialogs keep the system's own title. The requests are read from a scripted file
//! service, so no dialog opens.

use std::sync::Arc;

use craft::host::target::Os;
use craft::host::{PickRequest, Picked, ScriptedFiles};
use serde_json::{Value, json};

use crate::{PhotocraftApp, Services, menus};

/// An app on `os` with an untitled document, over a file service that keeps its dialogs open.
fn app(os: Os) -> (Box<PhotocraftApp>, Arc<ScriptedFiles>) {
    let files = Arc::new(ScriptedFiles::held());
    let services = Services { files: Some(files.clone()), ..Default::default() };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    craft::ui::testing::windows::set_os(app.ctx(), os);
    app.run("file.new", json!({"width": 4, "height": 4})).unwrap();
    (app, files)
}

fn last_request(files: &ScriptedFiles) -> PickRequest {
    files.requests().pop().expect("a dialog is open")
}

/// Runs `command` from the menu, reads its dialog's title and cancels it.
fn title_of(app: &mut PhotocraftApp, files: &ScriptedFiles, command: &str) -> Option<String> {
    let ctx = app.ctx().clone();
    menus::invoke(app, &ctx, command, json!({})).unwrap();
    let title = last_request(files).title;
    files.answer(Picked::Cancelled).expect("a dialog is open");
    app.poll_file_dialog();
    title
}

#[test]
fn save_as_and_save_a_copy_are_titled_on_every_os() {
    for os in [Os::Windows, Os::Linux, Os::Mac] {
        let (mut app, files) = app(os);
        assert_eq!(title_of(&mut app, &files, "file.saveAs").as_deref(), Some("Save As"), "Save As on {os:?}");
        assert_eq!(title_of(&mut app, &files, "file.saveACopy").as_deref(), Some("Save a Copy"), "Save a Copy on {os:?}");
    }
}

#[test]
fn the_title_is_the_translated_command_label() {
    let (mut app, files) = app(Os::Windows);
    assert_eq!(title_of(&mut app, &files, "file.saveAs").as_deref(), Some(tl!("Save As").as_ref()));
    assert_eq!(title_of(&mut app, &files, "file.saveACopy").as_deref(), Some(tl!("Save a Copy").as_ref()));
}

#[test]
fn export_dialogs_keep_the_system_title() {
    // Not measured: the export dialogs pass no title, on every OS.
    for os in [Os::Windows, Os::Linux, Os::Mac] {
        let (mut app, files) = app(os);
        app.pick_export("Untitled-1.png", |_, _| Ok(Value::Null)).unwrap();
        assert_eq!(last_request(&files).title, None, "export on {os:?}");
    }
}

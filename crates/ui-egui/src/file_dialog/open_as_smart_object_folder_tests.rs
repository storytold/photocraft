//! #28407: File › Open as Smart Object starts in the folder of its last confirmed open, and the first Save As of
//! the document it made starts there too, with the document's name. It still adds nothing to Open Recent.

use std::path::PathBuf;
use std::sync::Arc;

use craft::host::ScriptedFiles;
use serde_json::json;

use super::*;
use crate::{Services, menus};

/// Folders of real PNG files. Open Recent's newest entry is in `a`.
struct Folders {
    root: tempfile::TempDir,
}

impl Folders {
    fn new() -> Self {
        let folders = Self { root: tempfile::tempdir().unwrap() };
        for (dir, name) in [("a", "layered.png"), ("b", "layered.png"), ("b", "other.png"), ("c", "third.png")] {
            std::fs::create_dir_all(folders.dir(dir)).unwrap();
            std::fs::write(folders.dir(dir).join(name), png()).unwrap();
        }
        folders
    }

    fn dir(&self, name: &str) -> PathBuf {
        // A temporary folder can be a link (macOS): the app keeps the path it was given.
        self.root.path().join(name)
    }

    fn file(&self, dir: &str, name: &str) -> PathBuf {
        self.dir(dir).join(name)
    }

    fn recent(&self) -> String {
        self.file("a", "layered.png").to_string_lossy().into_owned()
    }
}

/// PNG bytes of a small white document, without a colour profile.
fn png() -> Vec<u8> {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 6, "height": 5, "background": "white"})).unwrap();
    let mut options = photocraft_io::ExportOptions::default();
    options.encode.embed_icc = false;
    photocraft_io::export(&s.active().unwrap().doc, "shot.png", &options).unwrap().bytes
}

fn app(recent: &[String]) -> (Box<PhotocraftApp>, Arc<ScriptedFiles>) {
    let files = Arc::new(ScriptedFiles::held());
    let services = Services { files: Some(files.clone()), ..Default::default() };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    *app.ui.recent_files = recent.to_vec();
    (app, files)
}

/// Invokes `command` from the menu and returns what its dialog asked for, the dialog still open.
fn ask(app: &mut PhotocraftApp, files: &ScriptedFiles, command: &str) -> PickRequest {
    let ctx = app.ctx().clone();
    let _ = menus::invoke(app, &ctx, command, json!({}));
    assert_eq!(files.open(), 1, "{command} opens its dialog: {}", app.ui.status);
    files.requests().pop().unwrap()
}

fn answer(app: &mut PhotocraftApp, files: &ScriptedFiles, picked: Picked) {
    files.answer(picked).expect("a dialog is open");
    app.poll_file_dialog();
}

/// The folder `command`'s dialog starts in; the dialog is cancelled.
fn starts_in(app: &mut PhotocraftApp, files: &ScriptedFiles, command: &str) -> Option<PathBuf> {
    let request = ask(app, files, command);
    answer(app, files, Picked::Cancelled);
    request.directory
}

/// Opens `chosen` with File › Open as Smart Object.
fn open_as_smart_object(app: &mut PhotocraftApp, files: &ScriptedFiles, chosen: &[PathBuf]) {
    let ctx = app.ctx().clone();
    let want = app.session.documents().len() + chosen.len();
    ask(app, files, "file.openAsSmartObject");
    answer(app, files, Picked::Paths(chosen.to_vec()));
    for _ in 0..500 {
        crate::jobs_ui::tick(app, &ctx);
        if app.session.documents().len() >= want {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(app.session.documents().len(), want, "{}", app.ui.status);
}

#[test]
fn the_dialog_and_the_first_save_start_in_the_folder_of_the_source() {
    for background in [false, true] {
        let folders = Folders::new();
        for recent in [vec![folders.recent()], Vec::new()] {
            let (mut app, files) = app(&recent);
            app.background_jobs = background;
            open_as_smart_object(&mut app, &files, &[folders.file("b", "layered.png")]);

            assert_eq!(starts_in(&mut app, &files, "file.openAsSmartObject"), Some(folders.dir("b")));
            for command in ["file.save", "file.saveAs"] {
                let request = ask(&mut app, &files, command);
                answer(&mut app, &files, Picked::Cancelled);
                assert_eq!(request.directory, Some(folders.dir("b")), "{command}");
                let name = request.file_name.expect("a suggested name");
                assert_eq!(name, format!("{}.psd", app.session.active().unwrap().doc.name), "{command}: the document's name");
                assert_eq!(name, "layered-1.psd", "{command}: not the source's name");
            }
            assert_eq!(*app.ui.recent_files, recent, "Open Recent is not changed");
            assert!(app.session.active().unwrap().path.is_none(), "the source is not the save target");
        }
    }
}

#[test]
fn cancel_changes_nothing() {
    let folders = Folders::new();
    let (mut app, files) = app(&[folders.recent()]);
    assert_eq!(starts_in(&mut app, &files, "file.openAsSmartObject"), Some(folders.dir("a")));
    assert_eq!(starts_in(&mut app, &files, "file.openAsSmartObject"), Some(folders.dir("a")));
    open_as_smart_object(&mut app, &files, &[folders.file("b", "layered.png")]);
    let documents = app.session.documents().len();
    // Cancelled once more after an open: the folder of that open stays.
    assert_eq!(starts_in(&mut app, &files, "file.openAsSmartObject"), Some(folders.dir("b")));
    assert_eq!(starts_in(&mut app, &files, "file.openAsSmartObject"), Some(folders.dir("b")));
    assert_eq!((app.session.documents().len(), app.ui.recent_files.to_vec()), (documents, vec![folders.recent()]));
}

#[test]
fn a_folder_that_is_gone_leaves_both_dialogs_where_they_started_before() {
    let folders = Folders::new();
    let (mut app, files) = app(&[folders.recent()]);
    open_as_smart_object(&mut app, &files, &[folders.file("b", "layered.png")]);
    std::fs::rename(folders.dir("b"), folders.dir("moved")).unwrap();
    for command in ["file.openAsSmartObject", "file.saveAs"] {
        assert_eq!(starts_in(&mut app, &files, command), Some(folders.dir("a")), "{command}");
    }
}

/// Each document starts in its own source's folder, and an untitled document made another way in the newest Open Recent
/// entry's, also with a file placed in it.
#[test]
fn only_the_documents_the_command_made_save_beside_their_source() {
    let folders = Folders::new();
    let (mut app, files) = app(&[folders.recent()]);
    open_as_smart_object(&mut app, &files, &[folders.file("b", "layered.png"), folders.file("b", "other.png")]);
    open_as_smart_object(&mut app, &files, &[folders.file("c", "third.png")]);
    app.run("file.new", json!({"width": 20, "height": 20})).unwrap();
    // A file the command opened too, so its folder is known.
    app.run("file.placeEmbedded", json!({"path": folders.file("b", "layered.png").to_string_lossy()})).unwrap();
    for (document, folder) in ["b", "b", "c", "a"].into_iter().enumerate() {
        app.session.set_active(document);
        assert_eq!(starts_in(&mut app, &files, "file.saveAs"), Some(folders.dir(folder)), "document {document}");
    }
}

/// Not measured in the reference application, so as before: a file opened or saved in between puts both dialogs in its folder.
#[test]
fn a_file_opened_in_between_decides_the_folder_again() {
    let folders = Folders::new();
    let (mut app, files) = app(&[]);
    open_as_smart_object(&mut app, &files, &[folders.file("b", "layered.png")]);
    app.push_recent(&folders.recent());
    for command in ["file.openAsSmartObject", "file.saveAs"] {
        assert_eq!(starts_in(&mut app, &files, command), Some(folders.dir("a")), "{command}");
    }
    open_as_smart_object(&mut app, &files, &[folders.file("c", "third.png")]);
    assert_eq!(starts_in(&mut app, &files, "file.openAsSmartObject"), Some(folders.dir("c")));
}

/// The newest entry opened or saved again in the same second counts as well, although the list looks the same.
#[test]
fn the_newest_file_opened_again_decides_the_folder_again() {
    let folders = Folders::new();
    let (mut app, files) = app(&[]);
    app.push_recent(&folders.recent());
    open_as_smart_object(&mut app, &files, &[folders.file("b", "layered.png")]);
    app.push_recent(&folders.recent());
    for command in ["file.openAsSmartObject", "file.saveAs"] {
        assert_eq!(starts_in(&mut app, &files, command), Some(folders.dir("a")), "{command}");
    }
}

/// Opens the chosen file, and another one before the command has made its document: that document saves in the newest Open
/// Recent entry's folder, also once its source is chosen again.
#[test]
fn a_document_that_finishes_after_another_open_saves_beside_that_one() {
    for (again_before_it_finishes, asks_for_a_profile) in [(false, false), (true, false), (false, true), (true, true)] {
        let case = format!("again before it finishes: {again_before_it_finishes}, asks for a profile: {asks_for_a_profile}");
        let folders = Folders::new();
        let source = folders.file("b", "layered.png");
        let (mut app, files) = app(&[]);
        app.background_jobs = true;
        if asks_for_a_profile {
            app.run("edit.colorSettings", json!({"askOnMissing": true})).unwrap();
        }
        let choose = |app: &mut PhotocraftApp| {
            ask(app, &files, "file.openAsSmartObject");
            answer(app, &files, Picked::Paths(vec![source.clone()]));
        };
        choose(&mut app);
        app.push_recent(&folders.recent());
        if again_before_it_finishes {
            choose(&mut app);
            finish_opening(&mut app, 2, asks_for_a_profile);
        } else {
            finish_opening(&mut app, 1, asks_for_a_profile);
            choose(&mut app);
            finish_opening(&mut app, 2, asks_for_a_profile);
        }
        for (document, folder) in ["a", "b"].into_iter().enumerate() {
            app.session.set_active(document);
            assert_eq!(starts_in(&mut app, &files, "file.saveAs"), Some(folders.dir(folder)), "document {document}, {case}");
        }
    }
}

/// Runs the open jobs until `documents` are open, answering the question about a missing profile for each of them.
fn finish_opening(app: &mut PhotocraftApp, documents: usize, asks_for_a_profile: bool) {
    let ctx = app.ctx().clone();
    let mut asked = false;
    for _ in 0..500 {
        crate::jobs_ui::tick(app, &ctx);
        if crate::open_prompt::waiting(app) {
            asked = true;
            crate::open_prompt::answer(app, Some("assignWorking")).unwrap();
        }
        if app.session.documents().len() >= documents {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!((app.session.documents().len(), asked), (documents, asks_for_a_profile), "{}", app.ui.status);
}

/// Clearing the list is no open: the folder stays, but one that another open replaced doesn't come back.
#[test]
fn a_cleared_recent_list_neither_forgets_nor_revives_the_folder() {
    let folders = Folders::new();
    for (opened_after, folder) in [(false, Some(folders.dir("b"))), (true, None)] {
        let (mut app, files) = app(&[folders.recent()]);
        open_as_smart_object(&mut app, &files, &[folders.file("b", "layered.png")]);
        if opened_after {
            app.push_recent(&folders.file("c", "third.png").to_string_lossy());
        }
        app.clear_recent();
        for command in ["file.openAsSmartObject", "file.saveAs"] {
            assert_eq!(starts_in(&mut app, &files, command), folder, "{command}, opened after: {opened_after}");
        }
    }
}

/// The source must not be offered as the file to write, also with a dot in its name.
#[test]
fn the_first_save_never_suggests_the_source_file() {
    let folders = Folders::new();
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 6, "height": 5, "background": "white"})).unwrap();
    let psd = photocraft_io::export(&s.active().unwrap().doc, "poster.psd", &Default::default()).unwrap().bytes;
    for (source, suggested) in [("poster.psd", "poster-1.psd"), ("poster.v2.psd", "poster.v2-1.psd")] {
        let path = folders.file("b", source);
        std::fs::write(&path, &psd).unwrap();
        let (mut app, files) = app(&[folders.recent()]);
        open_as_smart_object(&mut app, &files, &[path]);
        let request = ask(&mut app, &files, "file.save");
        assert_eq!((request.file_name.as_deref(), request.directory), (Some(suggested), Some(folders.dir("b"))), "{source}");
    }
}

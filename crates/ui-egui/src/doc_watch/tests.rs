//! Open documents whose own file another app changes: a clean document reloads in place, one with
//! unsaved changes asks first, and a rewrite of the same bytes is not a change.

use serde_json::json;

use super::ReloadAsk;
use crate::dialogs::{alerts, testing};
use crate::{PhotocraftApp, Services};

/// PNG bytes of a white `w`×`h` image.
fn png(w: u32, h: u32) -> Vec<u8> {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": w, "height": h, "background": "white"})).unwrap();
    photocraft_io::export(&s.active().unwrap().doc, "p.png", &Default::default()).unwrap().bytes
}

/// Another app writes `file`: its modification time moves on by two seconds, so its stamp
/// changes on every file system, whatever the bytes and however soon after the last write.
fn write_elsewhere(file: &str, bytes: &[u8]) {
    let before = std::fs::metadata(file).unwrap().modified().unwrap();
    std::fs::write(file, bytes).unwrap();
    let written = std::fs::File::options().write(true).open(file).unwrap();
    written.set_modified(before + std::time::Duration::from_secs(2)).unwrap();
}

/// An app with a 16×12 `art.png` open from a new folder, which lives as long as the guard; its
/// watcher looks once a frame.
fn app() -> (Box<PhotocraftApp>, tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("art.png").to_string_lossy().into_owned();
    std::fs::write(&file, png(16, 12)).unwrap();
    let services = Services {
        import: Some(Box::new(|name: &str, bytes: &[u8], opts: &photocraft_io::ImportOptions| {
            photocraft_io::import_with_options(name, bytes, opts).map(|r| (r.document, r.warnings)).map_err(|e| e.to_string())
        })),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.doc_watch.inline();
    app.open_path(&file).unwrap();
    frames(&mut app);
    (app, dir, file)
}

/// Enough frames for a change to be seen, seen unchanged again, and compared.
fn frames(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    for _ in 0..3 {
        app.tick_doc_watch(&ctx);
    }
}

fn width(app: &PhotocraftApp) -> u32 {
    app.session.active().unwrap().doc.size.width
}

fn asking(app: &PhotocraftApp) -> Option<craft::ui::dialog::DialogId> {
    alerts::prompt_tagged::<ReloadAsk>(app)
}

#[test]
fn a_clean_document_reloads_in_place() {
    let (mut app, _dir, file) = app();
    let id = app.session.active().unwrap().doc.id;
    write_elsewhere(&file, &png(40, 12));
    frames(&mut app);
    let st = app.session.active().unwrap();
    assert!(width(&app) > 16, "the new version is shown");
    assert_eq!((st.doc.id, st.path.as_deref()), (id, Some(file.as_str())), "in the same tab");
    assert!(!st.is_dirty() && asking(&app).is_none());
    assert!(app.ui.status.contains("changed on disk"), "the status bar says why: {}", app.ui.status);
    // As File › Revert: one step, which Undo takes back.
    assert!(app.session.undo());
    assert_eq!(width(&app), 16);
}

// The watcher goes on after a reload: the next version another app writes is found too, and
// after a reload that was asked about as well.
#[test]
fn a_version_written_after_a_reload_is_found_too() {
    let (mut app, _dir, file) = app();
    write_elsewhere(&file, &png(40, 12));
    frames(&mut app);
    write_elsewhere(&file, &png(64, 12));
    frames(&mut app);
    assert_eq!(width(&app), 64, "the second version reloads");
    app.run("image.adjustments.invert", json!({})).unwrap();
    write_elsewhere(&file, &png(80, 12));
    frames(&mut app);
    let id = asking(&app).expect("the question is open");
    testing::confirm(&mut app, id).unwrap();
    assert_eq!(width(&app), 80);
    app.run("image.adjustments.invert", json!({})).unwrap();
    write_elsewhere(&file, &png(96, 12));
    frames(&mut app);
    assert!(asking(&app).is_some(), "a version written after the answered one is asked about");
}

#[test]
fn unsaved_changes_ask_first_and_reload_reads_the_new_version() {
    let (mut app, _dir, file) = app();
    app.run("image.adjustments.invert", json!({})).unwrap();
    write_elsewhere(&file, &png(40, 12));
    frames(&mut app);
    assert_eq!(width(&app), 16, "nothing is replaced before the answer");
    let id = asking(&app).expect("the question is open");
    testing::confirm(&mut app, id).unwrap();
    assert!(width(&app) > 16, "Reload reads the file again");
    assert!(!app.session.active().unwrap().is_dirty());
    // Read by PhotoCraft: no question about that version afterwards.
    frames(&mut app);
    assert!(asking(&app).is_none());
}

#[test]
fn cancel_keeps_the_unsaved_changes() {
    let (mut app, _dir, file) = app();
    app.run("image.adjustments.invert", json!({})).unwrap();
    write_elsewhere(&file, &png(40, 12));
    frames(&mut app);
    let id = asking(&app).expect("the question is open");
    testing::cancel(&mut app, id).unwrap();
    frames(&mut app);
    assert_eq!(width(&app), 16);
    assert!(app.session.active().unwrap().is_dirty() && asking(&app).is_none(), "asked once for that version");
}

#[test]
fn the_same_bytes_rewritten_are_not_a_change() {
    let (mut app, _dir, file) = app();
    let revision = app.session.active().unwrap().revision;
    // A sync tool or `touch` writes the same bytes again: the stamp moves, the contents don't.
    let bytes = std::fs::read(&file).unwrap();
    write_elsewhere(&file, &bytes);
    frames(&mut app);
    assert_eq!(app.session.active().unwrap().revision, revision, "no reload");
    assert!(asking(&app).is_none() && !app.ui.status.contains("changed on disk"), "{}", app.ui.status);
}

// A writer that replaces the file removes it for a moment. A document whose file was missing
// when the list of open documents changed is watched again once the file is back.
#[test]
fn a_file_missing_for_a_moment_is_watched_again() {
    let (mut app, _dir, file) = app();
    std::fs::remove_file(&file).unwrap();
    // Another document opens meanwhile, so the open files are listed again.
    let other = std::path::Path::new(&file).with_file_name("other.png").to_string_lossy().into_owned();
    std::fs::write(&other, png(8, 8)).unwrap();
    app.open_path(&other).unwrap();
    frames(&mut app);
    std::fs::write(&file, png(40, 12)).unwrap();
    frames(&mut app);
    write_elsewhere(&file, &png(64, 12));
    frames(&mut app);
    let st = app.session.documents().iter().find(|d| d.path.as_deref() == Some(file.as_str())).unwrap();
    assert_eq!(st.doc.size.width, 64, "the version written after the file came back is shown");
}

// A document automation opened by a path relative to its read root is not watched: a file of
// that name in the working directory is not the document's.
#[test]
fn a_relative_path_is_not_watched() {
    let (mut app, _dir, _file) = app();
    // A file that exists relative to the working directory of the tests (the crate's folder).
    assert!(std::path::Path::new("Cargo.toml").is_file());
    app.session.active_mut().unwrap().path = Some("Cargo.toml".into());
    frames(&mut app);
    assert!(app.doc_watch.files.is_empty(), "{:?}", app.doc_watch.files);
}

/// An app in which automation opened the 16×12 `art.png` of a new folder's `in` folder.
fn automation_app() -> (Box<PhotocraftApp>, tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("in")).unwrap();
    let file = dir.path().join("in").join("art.png").to_string_lossy().into_owned();
    std::fs::write(&file, png(16, 12)).unwrap();
    let on_disk = file.clone();
    let services = Services {
        import: Some(Box::new(|name: &str, bytes: &[u8], opts: &photocraft_io::ImportOptions| {
            photocraft_io::import_with_options(name, bytes, opts).map(|r| (r.document, r.warnings)).map_err(|e| e.to_string())
        })),
        automation_read: Some(Box::new(move |_: &str| {
            Ok(crate::AutomationReadResult {
                name: "art.png".into(),
                bytes: std::fs::read(&on_disk).map_err(|e| e.to_string())?,
                save_path: Some(on_disk.clone()),
            })
        })),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.doc_watch.inline();
    let ctx = app.ctx().clone();
    let (request, _reply) = crate::control::ControlRequest::new("app.open", json!({"path": "in/art.png"}));
    assert!(matches!(crate::control::handle(&mut app, &ctx, &request), crate::control::Reply::Done(_)), "app.open answers at once");
    assert_eq!(app.session.active().unwrap().path.as_deref(), Some(file.as_str()), "the document keeps its full path");
    frames(&mut app);
    (app, dir, file)
}

/// Makes `link` lead to the folder `to`: a symbolic link, or a junction on Windows, which needs
/// no privilege.
fn redirect(link: &std::path::Path, to: &std::path::Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(to, link).unwrap();
    #[cfg(windows)]
    assert!(std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(link).arg(to).output().unwrap().status.success());
}

// A document automation opened is watched like any other.
#[test]
fn a_document_automation_opened_reloads() {
    let (mut app, _dir, file) = automation_app();
    write_elsewhere(&file, &png(40, 12));
    frames(&mut app);
    assert_eq!(width(&app), 40);
}

// It was read through the automation read authority, and a reload reads with the desktop's own
// access: once its path leads to another file (here its folder became a link to a folder
// outside), nothing is read, and the status bar says so.
#[test]
fn a_document_automation_opened_is_not_reloaded_through_a_link() {
    let (mut app, dir, file) = automation_app();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("art.png"), png(64, 12)).unwrap();
    std::fs::rename(dir.path().join("in"), dir.path().join("was-in")).unwrap();
    redirect(&dir.path().join("in"), outside.path());
    write_elsewhere(&file, &png(80, 12));
    frames(&mut app);
    assert_eq!(width(&app), 16, "the file outside is not read");
    assert!(app.ui.status.contains("link"), "the status bar says why: {}", app.ui.status);
}

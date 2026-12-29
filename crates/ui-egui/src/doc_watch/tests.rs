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
    app.session.edit_prefs(|p| p.general.auto_update_open_documents = true);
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
    assert_eq!(st.history.undo_label(), Some("Update From File"));
    assert!(app.ui.status.contains("changed on disk"), "the status bar says why: {}", app.ui.status);
    // As File › Revert: one step, which Undo takes back.
    assert!(app.session.undo());
    assert_eq!(width(&app), 16);
    app.session.execute("file.revert", json!({})).unwrap();
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Revert"));
}

#[test]
fn reloading_a_native_bundle_reports_the_layer_without_pixels() {
    use photocraft_doc::{Affine, Layer, LayerContent, SmartObject, SmartSource};

    let (mut app, _dir, file) = app();
    let mut doc = (*app.session.active().unwrap().doc).clone();
    let source = SmartSource::Linked { path: "not-present.png".into() };
    doc.layers.push(Layer::new("Linked art", LayerContent::Smart(SmartObject::new(source, Affine::IDENTITY, None))));
    write_elsewhere(&file, &photocraft_format::save_to_bytes(&doc, &Default::default()).unwrap());
    frames(&mut app);
    assert!(app.ui.notices.iter().any(|notice| notice.lines.iter().any(|line| line.contains("Linked art"))));
}

#[test]
fn a_reload_names_the_step_in_the_tab_that_changed() {
    let (mut app, _dir, file) = app();
    let watched = app.session.active().unwrap().doc.id;
    app.session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    let front = app.session.active().unwrap().doc.id;
    let history = app.session.active().unwrap().history.entries();
    write_elsewhere(&file, &png(40, 12));
    frames(&mut app);
    let active = app.session.active().unwrap();
    assert_eq!(active.doc.id, front);
    assert_eq!(active.history.entries(), history);
    let reloaded = app.session.documents().iter().find(|st| st.doc.id == watched).unwrap();
    assert_eq!(reloaded.history.undo_label(), Some("Update From File"));
    assert!(!reloaded.is_dirty());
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

/// What the automation read authority of a test answers: bytes, or a refusal's message.
type Authority = std::rc::Rc<std::cell::RefCell<Result<Vec<u8>, String>>>;

/// An app in which automation opened a 16×12 `art.png` through a read authority that answers
/// what the test sets. The document keeps the full path of a real file in a new folder, which
/// the watcher looks at; nothing but the authority is to read that file's bytes.
fn automation_app() -> (Box<PhotocraftApp>, tempfile::TempDir, String, Authority) {
    let authority: Authority = std::rc::Rc::new(std::cell::RefCell::new(Ok(png(16, 12))));
    let answers = authority.clone();
    let (app, dir, file) = automation_app_reading(move |_| answers.borrow().clone());
    (app, dir, file, authority)
}

/// [`automation_app`] whose read authority runs `read` with the file's full path.
fn automation_app_reading(read: impl Fn(&str) -> Result<Vec<u8>, String> + 'static) -> (Box<PhotocraftApp>, tempfile::TempDir, String) {
    automation_app_located(true, read)
}

/// [`automation_app_reading`], with (`located`) or without a location of the file the authority reads.
fn automation_app_located(located: bool, read: impl Fn(&str) -> Result<Vec<u8>, String> + 'static) -> (Box<PhotocraftApp>, tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("art.png").to_string_lossy().into_owned();
    std::fs::write(&file, png(16, 12)).unwrap();
    let (save_path, read_location, write_location) = (file.clone(), located.then(|| file.clone()), file.clone());
    let services = Services {
        import: Some(Box::new(|name: &str, bytes: &[u8], opts: &photocraft_io::ImportOptions| {
            photocraft_io::import_with_options(name, bytes, opts).map(|r| (r.document, r.warnings)).map_err(|e| e.to_string())
        })),
        automation_read: Some(Box::new(move |_: &str| {
            read(&save_path)
                .map(|bytes| crate::AutomationReadResult { name: "art.png".into(), bytes, save_path: Some(save_path.clone()) })
                .map_err(photocraft_engine::EngineError::Other)
        })),
        automation_locate: Some(Box::new(move |_: &str| read_location.clone())),
        automation_write_location: Some(Box::new(move |_: &str| Some(write_location.clone()))),
        file_stamp: Some(Box::new(|path: &str| {
            let meta = std::fs::metadata(path).ok()?;
            Some(crate::FileStamp { len: meta.len(), modified: meta.modified().ok() })
        })),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.session.edit_prefs(|p| p.general.auto_update_open_documents = true);
    app.doc_watch.inline();
    // The setting is on before the open.
    frames(&mut app);
    let ctx = app.ctx().clone();
    let (request, _reply) = crate::control::ControlRequest::new("app.open", json!({"path": "art.png"}));
    assert!(matches!(crate::control::handle(&mut app, &ctx, &request), crate::control::Reply::Done(_)), "app.open answers at once");
    assert_eq!(app.session.active().unwrap().path.as_deref(), Some(file.as_str()), "the document keeps its full path");
    frames(&mut app);
    (app, dir, file)
}

// A document automation opened follows its file, and what it shows then is what the read
// authority answers, not what the path holds: here the two differ, as they would once the path
// led to a file outside the folders the agent was given.
#[test]
fn a_document_automation_opened_reloads_through_the_read_authority() {
    let (mut app, _dir, file, authority) = automation_app();
    *authority.borrow_mut() = Ok(png(40, 12));
    write_elsewhere(&file, &png(80, 12));
    frames(&mut app);
    assert_eq!(width(&app), 40, "the authority's bytes, not the path's");
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Update From File"));
    assert!(!app.session.active().unwrap().is_dirty());
    // And again, after a reload.
    *authority.borrow_mut() = Ok(png(64, 12));
    write_elsewhere(&file, &png(96, 12));
    frames(&mut app);
    assert_eq!(width(&app), 64);
}

// A file the read authority refuses is not read: the document stays, and the status bar says why.
#[test]
fn a_file_the_read_authority_refuses_is_not_reloaded() {
    let (mut app, _dir, file, authority) = automation_app();
    *authority.borrow_mut() = Err("art.png is outside the read root".into());
    write_elsewhere(&file, &png(80, 12));
    frames(&mut app);
    assert_eq!(width(&app), 16, "nothing is read from the path");
    assert!(app.ui.status.contains("outside the read root"), "the status bar says why: {}", app.ui.status);
}

// The same bytes again from the authority are not a change, and unsaved changes ask first.
#[test]
fn a_document_automation_opened_asks_and_ignores_the_same_bytes() {
    let (mut app, _dir, file, authority) = automation_app();
    let revision = app.session.active().unwrap().revision;
    write_elsewhere(&file, &png(16, 12));
    frames(&mut app);
    assert_eq!(app.session.active().unwrap().revision, revision, "the same bytes: no reload");
    app.run("image.adjustments.invert", json!({})).unwrap();
    *authority.borrow_mut() = Ok(png(40, 12));
    write_elsewhere(&file, &png(80, 12));
    frames(&mut app);
    assert_eq!(width(&app), 16, "nothing is replaced before the answer");
    let id = asking(&app).expect("the question is open");
    testing::confirm(&mut app, id).unwrap();
    assert_eq!(width(&app), 40, "Reload reads through the authority");
}

// After PhotoCraft saves a document automation opened, the saved bytes are what the same bytes
// again are compared with (here the save's bookkeeping is run as a save runs it).
#[test]
fn the_same_bytes_after_a_save_of_a_document_automation_opened_are_not_a_change() {
    let (mut app, _dir, file, authority) = automation_app();
    let doc = app.session.active().unwrap().doc.id;
    *authority.borrow_mut() = Ok(png(24, 12));
    write_elsewhere(&file, &png(24, 12));
    app.remember_stamp(doc, &file);
    app.automation_document_saved(doc);
    let revision = app.session.active().unwrap().revision;
    write_elsewhere(&file, &png(24, 12));
    frames(&mut app);
    assert_eq!(app.session.active().unwrap().revision, revision, "no reload");
    assert_eq!(width(&app), 16);
}

// Saved to another file, a document automation opened is not read through the path it was
// opened by any more: that path names the old file, and the authority has none for the new one.
#[test]
fn a_document_automation_opened_and_saved_elsewhere_is_not_reloaded_from_its_old_file() {
    let (mut app, dir, _file, authority) = automation_app();
    let doc = app.session.active().unwrap().doc.id;
    let other = dir.path().join("other.png").to_string_lossy().into_owned();
    std::fs::write(&other, png(16, 12)).unwrap();
    app.session.active_mut().unwrap().path = Some(other.clone());
    app.remember_stamp(doc, &other);
    app.automation_document_saved(doc);
    frames(&mut app);
    *authority.borrow_mut() = Ok(png(40, 12));
    write_elsewhere(&other, &png(80, 12));
    frames(&mut app);
    assert_eq!(width(&app), 16, "neither the old file's bytes nor the new file's are read");
    assert!(app.doc_watch.files.is_empty(), "{:?}", app.doc_watch.files);
}

// Saved under another spelling of its own path, a document automation opened is still that file.
#[test]
fn a_document_automation_opened_and_saved_under_another_spelling_is_still_watched() {
    let (mut app, dir, _file, authority) = automation_app();
    let doc = app.session.active().unwrap().doc.id;
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    let spelled = dir.path().join("sub").join("..").join("art.png").to_string_lossy().into_owned();
    app.session.active_mut().unwrap().path = Some(spelled.clone());
    app.remember_stamp(doc, &spelled);
    app.automation_document_saved(doc);
    frames(&mut app);
    *authority.borrow_mut() = Ok(png(40, 12));
    write_elsewhere(&spelled, &png(40, 12));
    frames(&mut app);
    assert_eq!(width(&app), 40);
}

// Another app writes the file between PhotoCraft's save and the read that takes the saved bytes:
// that version is a change, not the document's own.
#[test]
fn a_version_written_right_after_a_save_of_a_document_automation_opened_is_a_change() {
    let (mut app, _dir, file, authority) = automation_app();
    let doc = app.session.active().unwrap().doc.id;
    app.remember_stamp(doc, &file);
    *authority.borrow_mut() = Ok(png(40, 12));
    write_elsewhere(&file, &png(40, 12));
    app.automation_document_saved(doc);
    frames(&mut app);
    assert_eq!(width(&app), 40, "the other app's version is shown");
}

// A path the agent gave in full is treated the same: the open hands no version of the file to
// `FileWatch`, which would take a digest of it from the path.
#[test]
fn a_full_path_automation_asked_for_gets_no_digest() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("art.png").to_string_lossy().into_owned();
    std::fs::write(&file, png(16, 12)).unwrap();
    let save_path = file.clone();
    let services = Services {
        import: Some(Box::new(|name: &str, bytes: &[u8], opts: &photocraft_io::ImportOptions| {
            photocraft_io::import_with_options(name, bytes, opts).map(|r| (r.document, r.warnings)).map_err(|e| e.to_string())
        })),
        automation_read: Some(Box::new(move |_: &str| {
            Ok(crate::AutomationReadResult { name: "art.png".into(), bytes: png(16, 12), save_path: Some(save_path.clone()) })
        })),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.doc_watch.inline();
    let ctx = app.ctx().clone();
    let (request, _reply) = crate::control::ControlRequest::new("app.open", json!({"path": file}));
    assert!(matches!(crate::control::handle(&mut app, &ctx, &request), crate::control::Reply::Done(_)), "app.open answers at once");
    // `FileWatch` takes a digest of each version it is told of, and a file whose version it was
    // told of differs once it is written again. This one doesn't: it was told of none.
    let id = app.session.active().unwrap().doc.id.0;
    write_elsewhere(&file, &png(40, 12));
    assert!(!app.doc_watch.watch.disk_differs(&id, std::path::Path::new(&file), None), "no version, so no digest, of a file automation opened");
}

// Another app writes the file while the read authority reads it for `app.open`: the document shows
// the version before, so the new one is a change.
#[test]
fn a_version_written_while_automation_opens_the_file_is_found() {
    for located in [true, false] {
        let opened = std::cell::Cell::new(false);
        let (app, _dir, _file) = automation_app_located(located, move |file| {
            if opened.replace(true) {
                return Ok(png(40, 12));
            }
            write_elsewhere(file, &png(40, 12));
            Ok(png(16, 12))
        });
        assert_eq!(width(&app), 40, "read location known: {located}");
    }
}

// Saved while the setting is off, nothing is read back; once it is on, the same bytes again are
// still not a change.
#[test]
fn the_same_bytes_after_a_save_with_the_setting_off_are_not_a_change() {
    let (mut app, _dir, file, _authority) = automation_app();
    let doc = app.session.active().unwrap().doc.id;
    app.session.edit_prefs(|p| p.general.auto_update_open_documents = false);
    frames(&mut app);
    write_elsewhere(&file, &png(16, 12));
    app.remember_stamp(doc, &file);
    app.automation_document_saved(doc);
    app.session.edit_prefs(|p| p.general.auto_update_open_documents = true);
    frames(&mut app);
    let revision = app.session.active().unwrap().revision;
    write_elsewhere(&file, &png(16, 12));
    frames(&mut app);
    assert_eq!(app.session.active().unwrap().revision, revision, "no reload");
}

// Another app writes the file once more while Reload reads it: Save still asks before replacing that version.
#[test]
fn a_version_written_while_a_reload_reads_the_file_is_still_asked_about_at_save() {
    let reads = std::cell::Cell::new(0);
    let (mut app, _dir, file) = automation_app_reading(move |file| {
        reads.set(reads.get() + 1);
        match reads.get() {
            1 => Ok(png(16, 12)),
            2 => Ok(png(40, 12)),
            _ => {
                write_elsewhere(file, &png(64, 12));
                Ok(png(40, 12))
            }
        }
    });
    let doc = app.session.active().unwrap().doc.id;
    app.run("image.adjustments.invert", json!({})).unwrap();
    write_elsewhere(&file, &png(40, 12));
    frames(&mut app);
    let id = asking(&app).expect("the question is open");
    testing::confirm(&mut app, id).unwrap();
    assert_eq!(width(&app), 40, "the version that was read");
    assert!(app.changed_on_disk(doc, &file));
}

// Reload throws unsaved changes away as File › Revert does, so a policy that refuses that command to automation
// refuses the answer too. Cancel changes nothing and is not judged.
#[test]
fn automation_that_may_not_revert_may_not_answer_reload() {
    let (mut app, _dir, file) = app();
    app.services.automation_command =
        Some(Box::new(|id, _| if id == "file.revert" { Err(photocraft_engine::EngineError::Other("revert denied".into())) } else { Ok(()) }));
    app.run("image.adjustments.invert", json!({})).unwrap();
    write_elsewhere(&file, &png(40, 12));
    frames(&mut app);
    let ctx = app.ctx().clone();
    let mut answer = |choice: &str| {
        let (request, _reply) = crate::control::ControlRequest::new("ui.dialog.confirm", json!({"dialog": "top", "choice": choice}));
        match crate::control::handle(&mut app, &ctx, &request) {
            crate::control::Reply::Done(reply) => reply,
            _ => panic!("the answer comes at once"),
        }
    };
    assert_eq!(answer("reload")["error"], "revert denied");
    // A synthetic Enter or click on Reload reaches the answer without a control request.
    let id = asking(&app).expect("the question stays open");
    app.automation_input = true;
    let _ = testing::confirm(&mut app, id);
    app.automation_input = false;
    assert_eq!(width(&app), 16, "a synthetic answer is judged too");
    frames(&mut app);
    assert!(asking(&app).is_some(), "the question is asked again");
    let mut answer = |choice: &str| {
        let (request, _reply) = crate::control::ControlRequest::new("ui.dialog.confirm", json!({"dialog": "top", "choice": choice}));
        match crate::control::handle(&mut app, &ctx, &request) {
            crate::control::Reply::Done(reply) => reply,
            _ => panic!("the answer comes at once"),
        }
    };
    assert_eq!(answer("cancel")["ok"], true);
    assert_eq!(width(&app), 16);
    assert!(app.session.active().unwrap().is_dirty() && asking(&app).is_none());
}

// The pixels of an open Free Transform are only its preview, so its document counts as unmodified: a new version of the
// file waits until the box is closed.
#[test]
fn a_reload_waits_for_an_open_transform() {
    let (mut app, _dir, file) = app();
    app.run("select.all", json!({})).unwrap();
    let ctx = app.ctx().clone();
    crate::transform_tool::begin(&mut app, &ctx).unwrap();
    write_elsewhere(&file, &png(40, 12));
    frames(&mut app);
    assert!(app.ui.transform.is_some() && width(&app) == 16, "the box stays open");
    crate::transform_tool::cancel(&mut app);
    frames(&mut app);
    assert_eq!(width(&app), 40);
}

// An open that failed leaves no version behind for a later one of the same path from bytes read elsewhere.
#[test]
fn a_failed_open_leaves_no_version_for_the_next_one() {
    let (mut app, dir, _file) = app();
    let file = dir.path().join("late.png").to_string_lossy().into_owned();
    std::fs::write(&file, b"not an image").unwrap();
    assert!(app.open_path(&file).is_err());
    write_elsewhere(&file, &png(24, 12));
    app.open_file(&file, &png(24, 12)).unwrap();
    let revision = app.session.active().unwrap().revision;
    frames(&mut app);
    assert_eq!(app.session.active().unwrap().revision, revision, "no reload");
}

// The file is written once more while the question is open: Reload reads that version, and nothing is asked again.
#[test]
fn reload_reads_the_version_the_file_has_at_the_answer() {
    let (mut app, _dir, file) = app();
    app.run("image.adjustments.invert", json!({})).unwrap();
    write_elsewhere(&file, &png(40, 12));
    frames(&mut app);
    let id = asking(&app).expect("the question is open");
    write_elsewhere(&file, &png(64, 12));
    frames(&mut app);
    testing::confirm(&mut app, id).unwrap();
    assert_eq!(width(&app), 64);
    frames(&mut app);
    assert!(asking(&app).is_none() && !app.session.active().unwrap().is_dirty());
}

// Another app writes the file right after a save under another spelling of its path, before a frame ran: the watcher
// knows the saved version by the new spelling.
#[test]
fn a_version_written_right_after_a_save_under_another_spelling_is_found() {
    let (mut app, dir, _file, authority) = automation_app();
    let doc = app.session.active().unwrap().doc.id;
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    let spelled = dir.path().join("sub").join("..").join("art.png").to_string_lossy().into_owned();
    app.session.active_mut().unwrap().path = Some(spelled.clone());
    app.remember_stamp(doc, &spelled);
    app.automation_document_saved(doc);
    *authority.borrow_mut() = Ok(png(40, 12));
    write_elsewhere(&spelled, &png(40, 12));
    frames(&mut app);
    assert_eq!(width(&app), 40);
}

// A file an automation save named is not read back by the desktop: automation may have been given
// write access to it alone. A save by the user makes it the document's file again, and a save of the
// document's own file is not such a naming.
#[test]
fn a_file_an_automation_save_named_is_not_watched() {
    let (mut app, dir, file) = app();
    let doc = app.session.active().unwrap().doc.id;
    app.doc_watch.saved_by_automation(doc, &file, Some(&file));
    frames(&mut app);
    assert_eq!(app.doc_watch.files.len(), 1, "its own file, saved again");
    let named = dir.path().join("named.png").to_string_lossy().into_owned();
    std::fs::write(&named, png(16, 12)).unwrap();
    app.session.active_mut().unwrap().path = Some(named.clone());
    app.doc_watch.saved_by_automation(doc, &named, Some(&file));
    app.remember_stamp(doc, &named);
    frames(&mut app);
    assert!(app.doc_watch.files.is_empty(), "{:?}", app.doc_watch.files);
    write_elsewhere(&named, &png(80, 12));
    frames(&mut app);
    assert_eq!(width(&app), 16, "nothing is read from the file");
    // Saved again by automation, to that file: still named by automation.
    app.doc_watch.saved_by_automation(doc, &named, Some(&named));
    frames(&mut app);
    assert!(app.doc_watch.files.is_empty());
    app.doc_watch.saved_by_user(doc);
    frames(&mut app);
    assert_eq!(app.doc_watch.files.len(), 1, "the user's file");
}

// The setting was turned off by a request that ran before the next frame: a save that completes
// meanwhile reads nothing back through the authority.
#[test]
fn a_save_reads_nothing_back_once_the_setting_is_off() {
    let reads = std::rc::Rc::new(std::cell::Cell::new(0));
    let counted = reads.clone();
    let (mut app, _dir, file) = automation_app_reading(move |_| {
        counted.set(counted.get() + 1);
        Ok(png(16, 12))
    });
    let doc = app.session.active().unwrap().doc.id;
    app.session.edit_prefs(|p| p.general.auto_update_open_documents = false);
    let before = reads.get();
    app.remember_stamp(doc, &file);
    app.automation_document_saved(doc);
    assert_eq!(reads.get(), before, "no read");
}

// A version the authority refused is read again once the automation services are installed anew.
#[test]
fn a_refused_version_is_read_again_when_the_automation_services_come_back() {
    let (mut app, _dir, file, authority) = automation_app();
    *authority.borrow_mut() = Err("the agent link is off".into());
    write_elsewhere(&file, &png(80, 12));
    frames(&mut app);
    assert_eq!(width(&app), 16);
    *authority.borrow_mut() = Ok(png(40, 12));
    frames(&mut app);
    assert_eq!(width(&app), 16, "the services are the same: nothing to retry");
    app.services.automation_generation += 1;
    frames(&mut app);
    assert_eq!(width(&app), 40);
    assert!(!app.ui.status_error, "{}", app.ui.status);
}

// The path automation opened a document by names another file once the folders changed: its bytes
// are not read into the document.
#[test]
fn a_path_that_names_another_file_now_is_not_read() {
    let (mut app, _dir, file, authority) = automation_app();
    *authority.borrow_mut() = Ok(png(40, 12));
    app.services.automation_locate = Some(Box::new(|_: &str| Some("/elsewhere/art.png".into())));
    write_elsewhere(&file, &png(80, 12));
    frames(&mut app);
    assert_eq!(width(&app), 16);
    assert!(app.ui.status.contains("another file"), "{}", app.ui.status);
}

//! A background save whose destination is replaced before the worker reads a
//! version must not record the replacement as PhotoCraft's own version: the
//! writer notes the version from the staging handle, so the next Save warns.

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::json;

use crate::{PhotocraftApp, Services};

fn app_with_save(save: crate::SaveFileFn) -> Box<PhotocraftApp> {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 320, "height": 240})).unwrap();
    let services = Services {
        file_stamp: Some(Box::new(|path: &str| {
            let meta = std::fs::metadata(path).ok()?;
            Some(crate::FileStamp { len: meta.len(), modified: meta.modified().ok() })
        })),
        save_file: Some(save),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(s, services);
    app.background_jobs = true;
    app
}

fn tick_until(app: &mut PhotocraftApp, done: impl Fn(&PhotocraftApp) -> bool) {
    let (ctx, started) = (app.ctx().clone(), Instant::now());
    loop {
        crate::jobs_ui::tick(app, &ctx);
        if done(app) {
            return;
        }
        assert!(started.elapsed() < Duration::from_secs(30), "the save did not finish");
    }
}

/// A save that writes `ours`, notes the version from the file it just wrote,
/// and then lets a second writer replace the destination with same-size
/// distinct bytes before returning.
fn replacing_save(replace: bool) -> crate::SaveFileFn {
    Arc::new(move |_, path, _, ctl| {
        ctl.commit()?;
        std::fs::write(path, b"ours!").map_err(|e| e.to_string())?;
        ctl.note_written(craft::platform::watch::FileStamp::of(&std::fs::metadata(path).map_err(|e| e.to_string())?));
        if replace {
            let before = std::fs::metadata(path).unwrap().modified().unwrap();
            std::fs::write(path, b"them!").map_err(|e| e.to_string())?;
            std::fs::File::options().write(true).open(path).unwrap().set_modified(before + Duration::from_secs(2)).unwrap();
        }
        Ok(Vec::new())
    })
}

fn start(app: &mut PhotocraftApp, path: &str) {
    let st = app.session.active_mut().unwrap();
    st.path = Some(path.into());
    st.saved_revision = st.revision;
    crate::menus::invoke(app, &app.ctx().clone(), "file.save", json!({})).unwrap();
    assert!(app.saving(), "Save started the background save: {}", app.ui.status);
}

#[test]
fn a_replacement_before_the_version_read_is_not_our_version() {
    let dir = std::env::temp_dir().join(format!("photocraft-save-version-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("w.psd").to_string_lossy().into_owned();
    std::fs::write(&path, b"old").unwrap();
    let mut app = app_with_save(replacing_save(true));
    let doc = app.session.active().unwrap().doc.id;
    start(&mut app, &path);
    tick_until(&mut app, |a| !a.saving());
    assert_eq!(std::fs::read(&path).unwrap(), b"them!", "the second writer's bytes are on disk");
    assert!(!app.session.active().unwrap().is_dirty(), "the save itself is recorded");
    assert!(app.changed_on_disk(doc, &path), "the replacement is not PhotoCraft's own version, so Save warns");
}

#[test]
fn an_ordinary_save_with_a_receipt_stays_our_version() {
    let dir = std::env::temp_dir().join(format!("photocraft-save-version-ordinary-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("w.psd").to_string_lossy().into_owned();
    std::fs::write(&path, b"old").unwrap();
    let mut app = app_with_save(replacing_save(false));
    let doc = app.session.active().unwrap().doc.id;
    start(&mut app, &path);
    tick_until(&mut app, |a| !a.saving());
    assert_eq!(std::fs::read(&path).unwrap(), b"ours!");
    assert!(!app.changed_on_disk(doc, &path), "nothing replaced the file, so there is nothing to warn about");
}

/// A later ordinary `remember_stamp` after a finished background save stamps
/// the file normally: the save's recording must not leave a pending
/// unobserved-save state that the next stamp consumes and forgets.
#[test]
fn a_stamp_after_a_finished_save_stamps_normally() {
    let dir = std::env::temp_dir().join(format!("photocraft-save-version-restamp-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("w.psd").to_string_lossy().into_owned();
    std::fs::write(&path, b"old").unwrap();
    let mut app = app_with_save(replacing_save(false));
    let doc = app.session.active().unwrap().doc.id;
    start(&mut app, &path);
    tick_until(&mut app, |a| !a.saving());
    assert!(app.disk_stamps.contains_key(&doc), "the save recorded its receipt");
    // A later read/write of the same file (an open, a focus change) stamps
    // normally instead of consuming a stale pending save.
    app.remember_stamp(doc, &path);
    assert_eq!(
        app.disk_stamps.get(&doc).map(|(own, _)| own.as_str()),
        Some(path.as_str()),
        "the later stamp records this document's file"
    );
    assert!(!app.changed_on_disk(doc, &path), "the stamp is fresh, not forgotten");
    // And a real external change after it is still seen.
    let before = std::fs::metadata(&path).unwrap().modified().unwrap();
    std::fs::write(&path, b"them!").unwrap();
    std::fs::File::options().write(true).open(&path).unwrap().set_modified(before + Duration::from_secs(2)).unwrap();
    assert!(app.changed_on_disk(doc, &path), "an external change after the restamp is not our version");
}

/// PNG bytes of a `w`×`h` image in `background`, like the watcher tests'.
fn png(w: u32, h: u32, background: &str) -> Vec<u8> {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": w, "height": h, "background": background})).unwrap();
    photocraft_io::export(&s.active().unwrap().doc, "p.png", &Default::default()).unwrap().bytes
}

fn frames(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    for _ in 0..3 {
        app.tick_doc_watch(&ctx);
    }
}

/// A background save of an opened document, writing `ours`, noting its
/// receipt, then replaced by `replacement` before the worker returns.
fn opened_save_app(ours: Vec<u8>, replacement: Vec<u8>) -> (Box<PhotocraftApp>, String) {
    let dir = std::env::temp_dir().join(format!("photocraft-save-version-watch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("art.png").to_string_lossy().into_owned();
    std::fs::write(&path, png(16, 12, "white")).unwrap();
    let save: crate::SaveFileFn = Arc::new(move |_, path, _, ctl| {
        ctl.commit()?;
        std::fs::write(path, &ours).map_err(|e| e.to_string())?;
        ctl.note_written(craft::platform::watch::FileStamp::of(&std::fs::metadata(path).map_err(|e| e.to_string())?));
        let before = std::fs::metadata(path).unwrap().modified().unwrap();
        std::fs::write(path, &replacement).map_err(|e| e.to_string())?;
        std::fs::File::options().write(true).open(path).unwrap().set_modified(before + Duration::from_secs(2)).unwrap();
        Ok(Vec::new())
    });
    let services = Services {
        import: Some(Box::new(|name: &str, bytes: &[u8], opts: &photocraft_io::ImportOptions| {
            photocraft_io::import_with_options(name, bytes, opts).map(|r| (r.document, r.warnings)).map_err(|e| e.to_string())
        })),
        file_stamp: Some(Box::new(|path: &str| {
            let meta = std::fs::metadata(path).ok()?;
            Some(crate::FileStamp { len: meta.len(), modified: meta.modified().ok() })
        })),
        save_file: Some(save),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.session.edit_prefs(|p| p.general.auto_update_open_documents = true);
    app.doc_watch.inline();
    // Open synchronously first: with background jobs on, open_path returns
    // before the document exists, and frames() never ticks the job.
    app.open_path(&path).unwrap();
    app.background_jobs = true;
    frames(&mut app);
    (app, path)
}

#[test]
fn auto_update_reloads_the_replacement_not_the_save() {
    let (mut app, path) = opened_save_app(png(40, 12, "white"), png(80, 12, "black"));
    assert_eq!(app.session.active().unwrap().doc.size.width, 16);
    let doc = app.session.active().unwrap().doc.id;
    start(&mut app, &path);
    tick_until(&mut app, |a| !a.saving());
    assert!(app.changed_on_disk(doc, &path), "the next Save warns about the replacement");
    frames(&mut app);
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.size.width, 80, "the watcher reloads the replacement, not the version the save wrote");
    assert_eq!(st.history.undo_label(), Some("Update From File"));
    assert!(!st.is_dirty());
}

//! Preferences › General › Auto-Update Open File-based Documents (#25927): off by default, and off no open
//! document's file is watched or read again; on, a document whose file another program replaced is read again. What
//! the reload itself does is covered in `doc_watch/tests.rs`.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::{PhotocraftApp, Services};

const ROW: &str = "Auto-Update Open File-based Documents";

/// PNG bytes of a white image `w` pixels wide.
fn png(w: u32) -> Vec<u8> {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": w, "height": 12, "background": "white"})).unwrap();
    photocraft_io::export(&s.active().unwrap().doc, "p.png", &Default::default()).unwrap().bytes
}

/// Another program writes `file`; its modification time moves on by two seconds, so its stamp changes on every file
/// system.
fn write_elsewhere(file: &str, bytes: &[u8]) {
    let before = std::fs::metadata(file).unwrap().modified().unwrap();
    std::fs::write(file, bytes).unwrap();
    std::fs::File::options().write(true).open(file).unwrap().set_modified(before + std::time::Duration::from_secs(2)).unwrap();
}

/// An app that imports with `on_import` run after each file is read, and a 16 pixel wide `art.png` in a new folder.
fn app_importing(on_import: impl Fn(&str) + 'static) -> (Box<PhotocraftApp>, tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("art.png").to_string_lossy().into_owned();
    std::fs::write(&file, png(16)).unwrap();
    let written = file.clone();
    let services = Services {
        import: Some(Box::new(move |name: &str, bytes: &[u8], opts: &photocraft_io::ImportOptions| {
            on_import(&written);
            photocraft_io::import_with_options(name, bytes, opts).map(|r| (r.document, r.warnings)).map_err(|e| e.to_string())
        })),
        file_stamp: Some(Box::new(|path: &str| {
            let meta = std::fs::metadata(path).ok()?;
            Some(crate::FileStamp { len: meta.len(), modified: meta.modified().ok() })
        })),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.background_jobs = false;
    app.doc_watch.inline();
    (app, dir, file)
}

/// [`app_importing`] with `art.png` open.
fn app() -> (Box<PhotocraftApp>, tempfile::TempDir, String) {
    let (mut app, dir, file) = app_importing(|_| ());
    app.open_path(&file).unwrap();
    frames(&mut app);
    (app, dir, file)
}

fn set(app: &mut PhotocraftApp, on: bool) {
    app.run("prefs.set", json!({"values": {"general.autoUpdateOpenDocuments": on}})).unwrap();
}

/// Enough frames for a change to be seen, seen unchanged again, and compared.
fn frames(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    for _ in 0..4 {
        app.tick_doc_watch(&ctx);
    }
}

fn width(app: &PhotocraftApp) -> u32 {
    app.session.active().unwrap().doc.size.width
}

#[test]
fn by_default_a_changed_file_is_left_for_the_question_at_save() {
    let (mut app, _dir, file) = app();
    let doc = app.session.active().unwrap().doc.id;
    write_elsewhere(&file, &png(40));
    frames(&mut app);
    assert_eq!(width(&app), 16, "nothing is read again");
    assert!(app.changed_on_disk(doc, &file), "Save still asks");
}

#[test]
fn turned_on_a_changed_file_is_read_again_and_turned_off_no_more() {
    let (mut app, _dir, file) = app();
    let id = app.session.active().unwrap().doc.id;
    set(&mut app, true);
    frames(&mut app);
    write_elsewhere(&file, &png(40));
    frames(&mut app);
    assert_eq!(width(&app), 40);
    assert_eq!(app.session.active().unwrap().doc.id, id, "in the same tab");
    set(&mut app, false);
    frames(&mut app);
    write_elsewhere(&file, &png(64));
    frames(&mut app);
    assert_eq!(width(&app), 40, "off again: the file is not read");
}

#[test]
fn a_file_changed_while_off_is_read_once_the_setting_is_on() {
    let (mut app, _dir, file) = app();
    write_elsewhere(&file, &png(40));
    frames(&mut app);
    set(&mut app, true);
    frames(&mut app);
    assert_eq!(width(&app), 40);
}

#[test]
fn unsaved_changes_are_never_replaced_without_asking() {
    let (mut app, _dir, file) = app();
    set(&mut app, true);
    frames(&mut app);
    app.run("image.adjustments.invert", json!({})).unwrap();
    write_elsewhere(&file, &png(40));
    frames(&mut app);
    assert_eq!(width(&app), 16);
    assert!(app.session.active().unwrap().is_dirty());
    assert!(crate::dialogs::alerts::prompt_tagged::<crate::doc_watch::ReloadAsk>(&app).is_some(), "the question is open");
}

// The file is replaced after the open read it and before the document is there: the document still shows the version
// before, so the new one is a change.
#[test]
fn a_version_written_while_the_file_opens_is_found() {
    let written = std::cell::Cell::new(false);
    let (mut app, _dir, file) = app_importing(move |file| {
        if !written.replace(true) {
            write_elsewhere(file, &png(40));
        }
    });
    set(&mut app, true);
    frames(&mut app);
    app.open_path(&file).unwrap();
    assert_eq!(width(&app), 16, "the version that was read");
    frames(&mut app);
    assert_eq!(width(&app), 40, "the version written meanwhile");
}

// A question that waits for its document to come to the front survives turning the setting off and on again.
#[test]
fn a_waiting_question_is_asked_after_the_setting_was_off() {
    let (mut app, dir, file) = app();
    set(&mut app, true);
    frames(&mut app);
    app.run("image.adjustments.invert", json!({})).unwrap();
    let other = dir.path().join("other.png").to_string_lossy().into_owned();
    std::fs::write(&other, png(8)).unwrap();
    app.open_path(&other).unwrap();
    write_elsewhere(&file, &png(40));
    frames(&mut app);
    let asking = |app: &PhotocraftApp| crate::dialogs::alerts::prompt_tagged::<crate::doc_watch::ReloadAsk>(app).is_some();
    assert!(!asking(&app), "the document is not in front");
    set(&mut app, false);
    frames(&mut app);
    set(&mut app, true);
    let index = app.session.documents().iter().position(|d| d.path.as_deref() == Some(file.as_str())).unwrap();
    app.session.set_active(index);
    frames(&mut app);
    assert!(asking(&app));
}

// Another program writes the file after a background save wrote it and before the window records the save: that
// version is a change, and Save asks before replacing it.
#[test]
fn a_version_written_before_a_background_save_is_recorded_is_found() {
    let (mut app, _dir, file) = app();
    let doc = app.session.active().unwrap().doc.id;
    app.services.save_file = Some(std::sync::Arc::new(|_, path, _, ctl| {
        ctl.commit()?;
        std::fs::write(path, png(16)).map_err(|e| e.to_string())?;
        Ok(Vec::new())
    }));
    app.background_jobs = true;
    app.save_as(Some(file.clone())).unwrap();
    let worker = app.jobs.saves.first().expect("the save runs in the background").state.clone();
    let started = std::time::Instant::now();
    while !worker.finished() && started.elapsed().as_secs() < 30 {
        std::thread::yield_now();
    }
    write_elsewhere(&file, &png(40));
    let ctx = app.ctx().clone();
    while app.saving() && started.elapsed().as_secs() < 30 {
        crate::jobs_ui::tick(&mut app, &ctx);
    }
    assert!(app.changed_on_disk(doc, &file), "Save asks");
    set(&mut app, true);
    frames(&mut app);
    assert_eq!(width(&app), 40);
}

#[test]
fn the_general_page_shows_the_box_unticked_and_saves_it() {
    let mut h = Harness::builder().with_size(egui::vec2(1600.0, 1200.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Services::default());
        app.background_jobs = false;
        app.run("prefs.set", json!({"values": {"interface.language": "en"}})).unwrap();
        crate::prefs_ui::open_preferences(&mut app, "general");
        app
    });
    h.run_steps(5);
    assert!(!h.state().session.prefs().general.auto_update_open_documents, "off by default");
    h.get_by_role_and_label(Role::CheckBox, ROW).click();
    h.run_steps(3);
    h.get_by_label("OK").click();
    h.run_steps(5);
    assert!(h.state().session.prefs().general.auto_update_open_documents);
}

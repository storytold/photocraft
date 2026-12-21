//! #26062: In File › Save As, the file type chosen in the save dialog decides the written format,
//! even when the user types another extension into the filename.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use craft::host::{PickKind, PickRequest, Picked, ScriptedFiles};
use serde_json::json;

use crate::{PhotocraftApp, Services, menus};

type WrittenFiles = Rc<RefCell<Vec<(String, Vec<u8>)>>>;

/// A layered document (`one.psd`, two painted layers) with real `photocraft_io::export` wired and
/// held file dialogs so tests control the picker's `Picked::Saved` answer directly.
fn layered_app(path: &str) -> (Box<PhotocraftApp>, Arc<ScriptedFiles>, WrittenFiles) {
    let files = Arc::new(ScriptedFiles::held());
    let written: WrittenFiles = Default::default();
    let w = written.clone();
    let services = Services {
        export: Some(Box::new(|doc, target, settings| {
            let opts = settings.io_options();
            photocraft_io::export(doc, target, &opts).map(|r| (r.bytes, r.warnings)).map_err(|e| e.to_string())
        })),
        write: Some(Box::new(move |dest, bytes| {
            w.borrow_mut().push((dest.to_string(), bytes.to_vec()));
            Ok(())
        })),
        files: Some(files.clone()),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 8, "height": 8, "name": "one.psd"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    app.session.active_mut().unwrap().path = Some(path.into());
    (app, files, written)
}

fn last_request(files: &ScriptedFiles) -> PickRequest {
    files.requests().pop().expect("a save dialog is open")
}

#[test]
fn chosen_layered_type_writes_psd_to_typed_png_name_and_next_save_as_suggests_psd() {
    let (mut app, files, written) = layered_app("/pics/one.psd");
    let ctx = app.ctx().clone();
    menus::invoke(&mut app, &ctx, "file.saveAs", json!({})).unwrap();
    let request = last_request(&files);
    assert_eq!(request.kind, PickKind::Save);
    assert_eq!(request.filters[0].extensions[0], "psd");

    // Layered type (index 0: PSD) chosen, `four.png` typed as the filename.
    files.answer(Picked::Saved { path: PathBuf::from("/pics/four.png"), file_type: Some(0) }).unwrap();
    app.poll_file_dialog();

    let writes = written.borrow();
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].0, "/pics/four.png", "typed filename is kept exact");
    assert!(writes[0].1.starts_with(b"8BPS"), "written bytes follow the chosen PSD type, not .png");
    let reopened = photocraft_io::import("four.png", &writes[0].1).unwrap().document;
    assert_eq!(reopened.layers.len(), 2, "all layers are preserved in the written PSD");

    let st = app.session.active().unwrap();
    assert_eq!(st.doc.name, "four.png");
    assert_eq!(st.path.as_deref(), Some("/pics/four.png"));
    assert_eq!(st.saved_revision, st.revision, "document counts as saved, not a copy");
    assert!(app.ui.notices.is_empty(), "no flattening warning for a layered PSD save: {:?}", app.ui.notices);

    // A subsequent Save As suggests `four.psd` with the layered PSD type preselected.
    menus::invoke(&mut app, &ctx, "file.saveAs", json!({})).unwrap();
    let next = last_request(&files);
    assert_eq!(next.file_name.as_deref(), Some("four.psd"));
    assert_eq!(next.directory.as_deref(), Some(Path::new("/pics")));
    assert_eq!(next.filters[0].extensions[0], "psd");
    files.answer(Picked::Cancelled).unwrap();
    app.poll_file_dialog();
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn background_save_as_writes_chosen_layered_format_to_mismatched_filename() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("one.psd");
    let target = dir.path().join("four.png");

    let files = Arc::new(ScriptedFiles::held());
    let services = Services {
        save_file: Some(Arc::new(|doc, path, settings, ctl| {
            let opts = settings.io_options();
            let exported = photocraft_io::export(doc, path, &opts).map_err(|e| e.to_string())?;
            ctl.commit()?;
            photocraft_format::atomic_write(Path::new(path), &exported.bytes).map_err(|e| e.to_string())?;
            Ok(exported.warnings)
        })),
        files: Some(files.clone()),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.background_jobs = true;
    app.run("file.new", json!({"width": 8, "height": 8, "name": "one.psd"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#00aa44"})).unwrap();
    app.session.active_mut().unwrap().path = Some(source.to_string_lossy().into_owned());

    let ctx = app.ctx().clone();
    menus::invoke(&mut app, &ctx, "file.saveAs", json!({})).unwrap();
    files.answer(Picked::Saved { path: target.clone(), file_type: Some(0) }).unwrap();
    app.poll_file_dialog();

    let started = std::time::Instant::now();
    while app.saving() {
        assert!(started.elapsed() < std::time::Duration::from_secs(30), "background save did not finish");
        crate::jobs_ui::tick(&mut app, &ctx);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }

    let bytes = std::fs::read(&target).expect("four.png was written");
    assert!(bytes.starts_with(b"8BPS"), "background save writes chosen PSD data to four.png");
    let reopened = photocraft_io::import("four.png", &bytes).unwrap().document;
    assert_eq!(reopened.layers.len(), 2);

    let st = app.session.active().unwrap();
    assert_eq!(st.doc.name, "four.png");
    assert_eq!(st.path.as_deref(), Some(target.to_string_lossy().as_ref()));
    assert_eq!(st.saved_revision, st.revision);
}

#[test]
fn bare_name_appends_chosen_extension_and_matching_extension_stays_unchanged() {
    let (mut app, files, written) = layered_app("/pics/one.psd");
    let ctx = app.ctx().clone();

    // Name without extension gets the chosen type's extension (.psd).
    menus::invoke(&mut app, &ctx, "file.saveAs", json!({})).unwrap();
    files.answer(Picked::Saved { path: PathBuf::from("/pics/four"), file_type: Some(0) }).unwrap();
    app.poll_file_dialog();
    assert_eq!(written.borrow().last().unwrap().0, "/pics/four.psd");
    assert!(written.borrow().last().unwrap().1.starts_with(b"8BPS"));
    assert_eq!(app.session.active().unwrap().path.as_deref(), Some("/pics/four.psd"));

    // Name whose extension matches the chosen type stays unchanged (.psd and .psb alias).
    for matching in ["/pics/five.psd", "/pics/six.psb"] {
        menus::invoke(&mut app, &ctx, "file.saveAs", json!({})).unwrap();
        files.answer(Picked::Saved { path: PathBuf::from(matching), file_type: Some(0) }).unwrap();
        app.poll_file_dialog();
        let last = written.borrow();
        let (dest, bytes) = last.last().unwrap();
        assert_eq!(dest, matching);
        assert!(bytes.starts_with(b"8BPS"));
        let expected_version = if matching.ends_with(".psb") { 2u16 } else { 1u16 };
        assert_eq!(u16::from_be_bytes([bytes[4], bytes[5]]), expected_version, "{matching}");
    }
}

#[test]
fn dialog_without_reported_filter_keeps_extension_based_behaviour() {
    let (mut app, files, written) = layered_app("/pics/one.psd");
    let ctx = app.ctx().clone();

    menus::invoke(&mut app, &ctx, "file.saveAs", json!({})).unwrap();
    files.answer(Picked::Saved { path: PathBuf::from("/pics/four.png"), file_type: None }).unwrap();
    app.poll_file_dialog();

    let writes = written.borrow();
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].0, "/pics/four.png");
    assert!(writes[0].1.starts_with(b"\x89PNG"), "without a reported filter, .png still writes PNG");
    let st = app.session.active().unwrap();
    assert_eq!(st.path.as_deref(), Some("/pics/one.psd"), "flattened PNG stayed a copy");
    assert_ne!(st.saved_revision, st.revision);
}

#[test]
fn format_option_dialog_keeps_today_behaviour_for_unmeasured_mismatched_name() {
    let (mut app, files, written) = layered_app("/pics/one.psd");
    let ctx = app.ctx().clone();

    menus::invoke(&mut app, &ctx, "file.saveAs", json!({})).unwrap();
    files.answer(Picked::Saved { path: PathBuf::from("/pics/four.jpg"), file_type: Some(0) }).unwrap();
    app.poll_file_dialog();

    assert!(app.parked_save.is_some(), "JPEG Options keeps today's path-based behaviour for unmeasured pairs");
    assert!(written.borrow().is_empty());
}

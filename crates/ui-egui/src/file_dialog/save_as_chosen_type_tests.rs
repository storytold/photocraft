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

/// A single-layer plain raster document with real `photocraft_io::export` wired.
fn flat_app(path: &str) -> (Box<PhotocraftApp>, Arc<ScriptedFiles>, WrittenFiles) {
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
    app.run("file.new", json!({"width": 8, "height": 8, "name": "plain.png"})).unwrap();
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
    let host_save_called = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let called = host_save_called.clone();
    let services = Services {
        save_file: Some(Arc::new(move |doc, path, settings, ctl| {
            called.store(true, std::sync::atomic::Ordering::SeqCst);
            let opts = settings.io_options();
            let encode_path = settings.format_path.as_deref().unwrap_or(path);
            let exported = photocraft_io::export(doc, encode_path, &opts).map_err(|e| e.to_string())?;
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

    assert!(host_save_called.load(std::sync::atomic::Ordering::SeqCst), "host Services.save_file callback is invoked");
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

fn filter_index(request: &PickRequest, ext: &str) -> usize {
    request.filters.iter().position(|f| f.extensions.iter().any(|e| e.eq_ignore_ascii_case(ext))).unwrap_or_else(|| panic!("expected a save filter for .{ext}"))
}

#[test]
fn mismatched_selected_options_format_falls_back_to_destination_extension() {
    for selected_ext in ["jpg", "tif", "dds", "tga", "pdf"] {
        // `file.saveAs` omits flat types on layered documents (#26060); `file.save` on a flat-suffixed
        // layered document still opens the dialog with `Listed::All` so those types can be chosen.
        let (mut app, files, written) = layered_app("/pics/source.png");
        let ctx = app.ctx().clone();

        menus::invoke(&mut app, &ctx, "file.save", json!({})).unwrap();
        let request = last_request(&files);
        let idx = filter_index(&request, selected_ext);
        files.answer(Picked::Saved { path: PathBuf::from("/pics/four.png"), file_type: Some(idx) }).unwrap();
        app.poll_file_dialog();

        assert!(app.parked_save.is_none(), "no options dialog should open for {selected_ext} with .png");
        let writes = written.borrow();
        assert_eq!(writes.len(), 1, "save completed for {selected_ext}");
        assert_eq!(writes[0].0, "/pics/four.png");
        assert!(writes[0].1.starts_with(b"\x89PNG"), "unmeasured options format {selected_ext} falls back to destination .png");
        let (_, step) = app.session.journal.last().expect("save step recorded");
        assert!(step.get("format").is_none(), "fallback save should not record a format override for {selected_ext}");
    }
}

#[test]
fn recorded_save_as_step_preserves_chosen_format_on_replay() {
    let (mut app, files, written) = layered_app("/pics/one.psd");
    let ctx = app.ctx().clone();

    menus::invoke(&mut app, &ctx, "file.saveAs", json!({})).unwrap();
    files.answer(Picked::Saved { path: PathBuf::from("/pics/four.png"), file_type: Some(0) }).unwrap();
    app.poll_file_dialog();

    let (cmd, step) = app.session.journal.last().expect("file.saveAs step recorded").clone();
    assert_eq!(cmd, "file.saveAs");
    assert_eq!(step.get("format").and_then(|v| v.as_str()), Some("psd"));

    // Replay the recorded step onto a fresh layered document: it writes layered PSD, not flat PNG.
    written.borrow_mut().clear();
    app.run("file.new", json!({"width": 8, "height": 8, "name": "two.psd"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.replay_save("file.saveAs", &step).unwrap();

    {
        let writes = written.borrow();
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].0, "/pics/four.png");
        assert!(writes[0].1.starts_with(b"8BPS"), "replayed step honours recorded chosen format");
        let reopened = photocraft_io::import("four.png", &writes[0].1).unwrap().document;
        assert_eq!(reopened.layers.len(), 2);
        assert_eq!(app.session.active().unwrap().path.as_deref(), Some("/pics/four.png"));
    }

    // Older recorded steps without `format` stay extension-based.
    written.borrow_mut().clear();
    app.replay_save("file.saveAs", &json!({"path": "/pics/five.png"})).unwrap();
    let writes = written.borrow();
    assert_eq!(writes.len(), 1);
    assert!(writes[0].1.starts_with(b"\x89PNG"));
}

#[test]
fn lossy_copy_with_mismatched_filter_refuses_to_overwrite_layered_source() {
    // `file.saveAs` omits flat types on layered documents (#26060); exercise the same dialog-completion
    // guard directly so a mismatched PNG override can never overwrite the layered source.
    let (mut app, _files, written) = layered_app("/pics/one.psd");
    let err = app.save_picked("/pics/one.psd".into(), Some("png"), crate::FormatChoices::default());
    assert!(err.is_err(), "lossy PNG copy must be refused over layered source one.psd");

    assert!(written.borrow().is_empty(), "lossy PNG copy must not overwrite layered source one.psd");
    let st = app.session.active().unwrap();
    assert_eq!(st.path.as_deref(), Some("/pics/one.psd"));
    assert_ne!(st.saved_revision, st.revision);
    assert!(app.session.journal.iter().all(|(cmd, _)| cmd != "file.saveAs"));
}

#[test]
fn disk_change_replace_preserves_chosen_layered_format() {
    let stamp_len = Rc::new(std::cell::Cell::new(10u64));
    let (mut app, files, written) = layered_app("/pics/four.png");
    let len = stamp_len.clone();
    app.services.file_stamp = Some(Box::new(move |_| Some(crate::FileStamp { len: len.get(), modified: None })));
    let doc = app.session.active().unwrap().doc.id;
    app.remember_stamp(doc, "/pics/four.png");
    // Simulate another app modifying the file on disk.
    stamp_len.set(42);

    let ctx = app.ctx().clone();
    // File > Save on a layered document bound to a flat-suffixed path opens the Save dialog.
    menus::invoke(&mut app, &ctx, "file.save", json!({})).unwrap();
    files.answer(Picked::Saved { path: PathBuf::from("/pics/four.png"), file_type: Some(0) }).unwrap();
    app.poll_file_dialog();

    assert!(written.borrow().is_empty(), "disk-change confirmation holds the save");
    let id = crate::dialogs::alerts::prompt_tagged::<crate::disk_change_prompt::HeldSave>(&app).expect("disk-change prompt is open");
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();

    let writes = written.borrow();
    assert_eq!(writes.len(), 1, "Replace resumes the held save");
    assert_eq!(writes[0].0, "/pics/four.png");
    assert!(writes[0].1.starts_with(b"8BPS"), "Replace preserves the chosen PSD format instead of flattening to PNG");
    let reopened = photocraft_io::import("four.png", &writes[0].1).unwrap().document;
    assert_eq!(reopened.layers.len(), 2);
}

#[test]
fn plain_save_with_mismatched_chosen_format_records_file_save_and_replays_on_active_document() {
    let (mut app, files, written) = layered_app("/pics/four.png");
    let ctx = app.ctx().clone();

    // File > Save on a layered document bound to /pics/four.png opens the Save dialog;
    // confirming its own path with PSD selected records a document-relative `file.save`.
    app.run("actions.record", json!({"name": "Save PSD"})).unwrap();
    menus::invoke(&mut app, &ctx, "file.save", json!({})).unwrap();
    files.answer(Picked::Saved { path: PathBuf::from("/pics/four.png"), file_type: Some(0) }).unwrap();
    app.poll_file_dialog();
    app.run("actions.stop", json!({})).unwrap();

    let (cmd, step) = app.session.journal.last().expect("save step recorded").clone();
    assert_eq!(cmd, "file.save", "confirming own path stays a plain file.save");
    assert_eq!(step.get("format").and_then(|v| v.as_str()), Some("psd"));
    assert!(step.get("path").is_none() && step.get("folder").is_none());

    // Round-trip the recorded action through ATN export and import.
    let saved = app.run("actions.save", json!({"action": "Save PSD"})).unwrap();
    assert_eq!(saved["skipped"], json!([]));
    let data = saved["data"].as_str().expect("base64 ATN data");
    let loaded = app.run("actions.load", json!({"data": data, "set": "Reloaded", "replace": true})).unwrap();
    assert_eq!(loaded["unsupported"], json!([]));
    let reloaded_idx = loaded["indices"][0].as_u64().expect("reloaded action index");

    // Replaying the reloaded action on another layered document in another folder updates that
    // document's own file rather than writing into /pics.
    written.borrow_mut().clear();
    app.run("file.new", json!({"width": 8, "height": 8, "name": "two.png"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.session.active_mut().unwrap().path = Some("/other/two.png".into());
    let played = app.run("actions.play", json!({"action": reloaded_idx})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");

    {
        let writes = written.borrow();
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].0, "/other/two.png");
        assert!(writes[0].1.starts_with(b"8BPS"), "replayed plain save honours recorded chosen PSD format");
    }

    // Replaying a lossy format override onto a layered document is refused cleanly.
    written.borrow_mut().clear();
    assert!(app.replay_save("file.save", &json!({"format": "png"})).is_err());
    assert!(written.borrow().is_empty());
}

#[test]
fn plain_save_with_maximize_compatibility_and_chosen_format_records_file_save_and_exports() {
    let (mut app, files, _written) = layered_app("/pics/four.png");
    let ctx = app.ctx().clone();

    app.run("actions.record", json!({"name": "Save PSD Compat"})).unwrap();
    menus::invoke(&mut app, &ctx, "file.save", json!({"maximizeCompatibility": false})).unwrap();
    files.answer(Picked::Saved { path: PathBuf::from("/pics/four.png"), file_type: Some(0) }).unwrap();
    app.poll_file_dialog();
    app.run("actions.stop", json!({})).unwrap();

    let (cmd, step) = app.session.journal.last().expect("save step recorded").clone();
    assert_eq!(cmd, "file.save", "maximizeCompatibility must not prevent plain file.save recording");
    assert_eq!(step.get("format").and_then(|v| v.as_str()), Some("psd"));
    assert_eq!(step.get("maximizeCompatibility").and_then(|v| v.as_bool()), Some(false));

    let saved = app.run("actions.save", json!({"action": "Save PSD Compat"})).unwrap();
    assert_eq!(saved["skipped"], json!([]));
    let loaded = app.run("actions.load", json!({"data": saved["data"], "set": "Reloaded", "replace": true})).unwrap();
    assert_eq!(loaded["unsupported"], json!([]));
    let reloaded_idx = loaded["indices"][0].as_u64().expect("reloaded action index");

    let played = app.run("actions.play", json!({"action": reloaded_idx})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
}

#[test]
fn save_as_keeping_document_stem_with_chosen_format_replays_per_document_stem() {
    let (mut app, files, written) = layered_app("/pics/one.psd");
    let ctx = app.ctx().clone();

    app.run("actions.record", json!({"name": "Save PSD Stem"})).unwrap();
    menus::invoke(&mut app, &ctx, "file.saveAs", json!({})).unwrap();
    files.answer(Picked::Saved { path: PathBuf::from("/out/one.png"), file_type: Some(0) }).unwrap();
    app.poll_file_dialog();
    app.run("actions.stop", json!({})).unwrap();

    let (cmd, step) = app.session.journal.last().expect("saveAs step recorded").clone();
    assert_eq!(cmd, "file.saveAs");
    assert_eq!(step.get("folder").and_then(|v| v.as_str()), Some("/out"));
    assert_eq!(step.get("extension").and_then(|v| v.as_str()), Some("png"));
    assert_eq!(step.get("format").and_then(|v| v.as_str()), Some("psd"));
    assert!(step.get("path").is_none(), "keeping the document stem must not hardcode a literal path");

    // Round-trip through ATN and replay on a second layered document: each document supplies its own stem.
    let saved = app.run("actions.save", json!({"action": "Save PSD Stem"})).unwrap();
    assert_eq!(saved["skipped"], json!([]));
    let loaded = app.run("actions.load", json!({"data": saved["data"], "set": "Reloaded", "replace": true})).unwrap();
    assert_eq!(loaded["unsupported"], json!([]));
    let reloaded_idx = loaded["indices"][0].as_u64().expect("reloaded action index");

    written.borrow_mut().clear();
    app.run("file.new", json!({"width": 8, "height": 8, "name": "two.psd"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.session.active_mut().unwrap().path = Some("/pics/two.psd".into());
    let played = app.run("actions.play", json!({"action": reloaded_idx})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");

    let writes = written.borrow();
    assert_eq!(writes.len(), 1);
    assert_eq!(std::path::Path::new(&writes[0].0), std::path::Path::new("/out/two.png"));
    assert!(writes[0].1.starts_with(b"8BPS"), "replayed folder-form step writes layered PSD bytes");
}

#[test]
fn alias_filter_reordering_uses_canonical_format_and_treats_codec_aliases_as_matching() {
    let bmp_reordered = vec![craft::host::FileFilter::new("BMP", &["dib", "bmp"])];
    let mut path = "/pics/four.png".to_string();
    let picked = Picked::Saved { path: PathBuf::from(&path), file_type: Some(0) };
    let chosen = super::resolve_save_as_chosen_format(&mut path, &picked, &bmp_reordered);
    assert_eq!(path, "/pics/four.png");
    assert_eq!(chosen.as_deref(), Some("bmp"), "reordered .dib filter must report canonical bmp for ATN export");

    let fits = vec![craft::host::FileFilter::new("FITS", &["fits", "fit"])];
    let mut alias_path = "/pics/sky.fts".to_string();
    let alias_picked = Picked::Saved { path: PathBuf::from(&alias_path), file_type: Some(0) };
    let chosen = super::resolve_save_as_chosen_format(&mut alias_path, &alias_picked, &fits);
    assert_eq!(alias_path, "/pics/sky.fts");
    assert_eq!(chosen, None, "codec alias .fts matches FITS without a redundant override");
}

#[test]
fn lossy_png_save_cannot_clobber_layered_psd_stored_at_png_path() {
    let (mut app, files, written) = layered_app("/pics/four.png");
    let ctx = app.ctx().clone();

    // `file.saveAs` omits flat types on layered documents (#26060); `file.save` opens `Listed::All`.
    menus::invoke(&mut app, &ctx, "file.save", json!({})).unwrap();
    let request = last_request(&files);
    let png_idx = filter_index(&request, "png");
    files.answer(Picked::Saved { path: PathBuf::from("/pics/four.png"), file_type: Some(png_idx) }).unwrap();
    app.poll_file_dialog();

    assert!(written.borrow().is_empty(), "lossy PNG copy must not clobber layered document at four.png");
}

#[test]
fn lossy_options_format_on_own_psd_path_refuses_instead_of_silently_overwriting_as_psd() {
    // `file.saveAs` omits flat types on layered documents (#26060); exercise the same dialog-completion
    // guard directly so a mismatched JPEG override cannot silently overwrite one.psd as PSD.
    let (mut app, _files, written) = layered_app("/pics/one.psd");
    let err = app.save_picked("/pics/one.psd".into(), Some("jpg"), crate::FormatChoices::default());
    assert!(err.is_err(), "selecting JPEG onto own one.psd must be refused");

    assert!(written.borrow().is_empty(), "selecting JPEG onto own one.psd must not silently overwrite one.psd as PSD");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn windows_document_extension_policy_preserves_typed_extension_with_custom_filters_and_mismatched_type() {
    let policy = craft::dialogs::service::ExtensionPolicy { lowercase: true, add_suggested: true, picked_type: false };
    let request = craft::host::PickRequest::save("document").file_name("one.psd").suggested_extension("psd").filter("PSD Document", &["psd", "psb"]);
    // Customized Save Formats omitting PNG: typing four.png with PSD selected must stay four.png.
    let settled = craft::dialogs::service::FilePanels::settled_save_path(policy, Path::new("/pics/four.png"), &request, Some(0));
    assert_eq!(settled, PathBuf::from("/pics/four.png"));

    // Typing one.psd with PNG selected must stay one.psd (so PhotoCraft's copy guard sees it).
    let with_png = request.filter("PNG", &["png"]);
    let settled = craft::dialogs::service::FilePanels::settled_save_path(policy, Path::new("/pics/one.psd"), &with_png, Some(1));
    assert_eq!(settled, PathBuf::from("/pics/one.psd"));
}

#[test]
fn flattened_tiff_format_override_refuses_to_overwrite_own_psd() {
    let (mut app, _files, written) = layered_app("/pics/one.psd");
    let err = app.replay_save("file.saveAs", &json!({"path": "/pics/one.psd", "format": "tif", "tiffLayers": false}));
    assert!(err.is_err(), "flattened TIFF override must not overwrite the document's own PSD");
    assert!(written.borrow().is_empty());
    let st = app.session.active().unwrap();
    assert_eq!(st.path.as_deref(), Some("/pics/one.psd"));
    assert_ne!(st.saved_revision, st.revision);
}

#[test]
fn chosen_pcraft_type_with_mismatched_filename_preserves_destination_name_in_manifest() {
    let (mut app, files, written) = layered_app("/pics/one.psd");
    let ctx = app.ctx().clone();

    menus::invoke(&mut app, &ctx, "file.saveAs", json!({})).unwrap();
    let request = last_request(&files);
    let pcraft_idx = filter_index(&request, photocraft_format::EXTENSION);
    files.answer(Picked::Saved { path: PathBuf::from("/pics/four.png"), file_type: Some(pcraft_idx) }).unwrap();
    app.poll_file_dialog();

    let writes = written.borrow();
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].0, "/pics/four.png");
    let manifest_doc = photocraft_format::load_from_bytes(&writes[0].1).expect("written bytes are a valid .pcraft bundle");
    assert_eq!(manifest_doc.name, "four.png", "saved .pcraft manifest must store the actual destination name, not four.pcraft");
}

#[test]
fn plain_save_pdf_check_uses_chosen_format_extension() {
    let (mut app, _files, written) = flat_app("/pics/own.png");
    let r = app.replay_save(
        "file.save",
        &json!({
            "format": "pdf",
            "pdfStandard": "x4-2008",
            "pdfOutputProfile": "working-cmyk",
            "pdfBleedMm": 0.0,
            "pdfConvert": false
        }),
    );
    assert!(r.is_ok(), "PDF standard with format=pdf on own.png must be accepted: {r:?}");
    let writes = written.borrow();
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].0, "/pics/own.png");
    assert!(writes[0].1.starts_with(b"%PDF-"), "wrote PDF bytes");
    drop(writes);

    let (mut app, _files, written) = flat_app("/pics/own.pdf");
    let err = app.replay_save("file.save", &json!({"format": "psd", "pdfStandard": "x4-2008"}));
    assert!(err.is_err(), "PDF standard with format=psd on own.pdf must be refused rather than dropped");
    assert!(written.borrow().is_empty());
}

#[test]
fn content_credentials_mismatched_format_refuses_to_overwrite_own_pcraft() {
    let (mut app, _files, written) = layered_app("/pics/one.pcraft");
    app.run("prefs.set", json!({"path": "historyLog.contentCredentials.document", "value": "all"})).unwrap();
    app.run("file.new", json!({"width": 8, "height": 8, "name": "one.pcraft"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.session.active_mut().unwrap().path = Some("/pics/one.pcraft".into());
    assert!(app.session.active().unwrap().doc.content_credentials);

    // Direct format override (`format_path.is_some()`): refused for PSD.
    let err = app.save_picked("/pics/one.pcraft".into(), Some("psd"), crate::FormatChoices::default());
    assert!(err.is_err(), "credential-losing PSD override must not overwrite own .pcraft");
    assert!(written.borrow().is_empty());

    // Options-dialog fallback (`tif` without TIFF choices): also refused instead of falling back onto own .pcraft.
    let err = app.save_picked("/pics/one.pcraft".into(), Some("tif"), crate::FormatChoices::default());
    assert!(err.is_err(), "credential-losing TIFF override must not overwrite own .pcraft");
    assert!(written.borrow().is_empty());

    // Plain document with Content Credentials: `format=psd` still loses credentials and refuses to overwrite .pcraft.
    let (mut app, _files, written) = flat_app("/pics/plain.pcraft");
    app.run("prefs.set", json!({"path": "historyLog.contentCredentials.document", "value": "all"})).unwrap();
    app.run("file.new", json!({"width": 8, "height": 8, "name": "plain.pcraft"})).unwrap();
    app.session.active_mut().unwrap().path = Some("/pics/plain.pcraft".into());
    assert!(app.session.active().unwrap().doc.content_credentials);
    let err = app.save_picked("/pics/plain.pcraft".into(), Some("psd"), crate::FormatChoices::default());
    assert!(err.is_err(), "credential-losing PSD override must not overwrite plain .pcraft");
    assert!(written.borrow().is_empty());
}

#[test]
fn note_merged_image_tracks_chosen_format_extension() {
    let (mut app, files, written) = layered_app("/pics/one.psd");
    let ctx = app.ctx().clone();
    // Save As `/pics/four.png` with PSD format selected and Maximize Compatibility off.
    menus::invoke(&mut app, &ctx, "file.saveAs", json!({"maximizeCompatibility": false})).unwrap();
    files.answer(Picked::Saved { path: PathBuf::from("/pics/four.png"), file_type: Some(0) }).unwrap();
    app.poll_file_dialog();

    let writes = written.borrow();
    assert_eq!(writes.len(), 1);
    assert!(writes[0].1.starts_with(b"8BPS"));
    assert_eq!(app.session.active().unwrap().doc.file_encoding.psd_merged_image, Some(false), "PSD written at four.png must record its merged-image choice");
    drop(writes);

    // Overwriting four.png with non-PSD `format_path` must not clobber the recorded PSD choice.
    let doc = app.session.active().unwrap().doc.id;
    app.note_merged_image(
        doc,
        crate::app::files::SaveTarget { path: "/pics/four.psd", location: None, format_path: Some("/pics/four.png") },
        true,
        true,
        false,
    );
    assert_eq!(app.session.active().unwrap().doc.file_encoding.psd_merged_image, Some(false), "non-PSD format_path must not alter psd_merged_image");

    // Background save path preserves `settings.format_path` on `SaveJob`.
    let (mut app, _files, _written) = layered_app("/pics/one.psd");
    app.background_jobs = true;
    let save: crate::SaveFileFn = std::sync::Arc::new(|doc, path, settings, _ctl| {
        let target = settings.format_path.as_deref().unwrap_or(path);
        photocraft_io::export(doc, target, &settings.io_options()).map(|r| r.warnings).map_err(|e| e.to_string())
    });
    let settings = crate::ExportSettings { psd_maximize_compatibility: false, format_path: Some("/pics/bg.psd".into()), ..Default::default() };
    crate::jobs_ui::start_save(&mut app, "/pics/bg.png".into(), None, settings, false, save, false).unwrap();
    let ctx = app.ctx().clone();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while app.saving() && std::time::Instant::now() < deadline {
        crate::jobs_ui::tick(&mut app, &ctx);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(!app.saving(), "background save finished");
    assert_eq!(
        app.session.active().unwrap().doc.file_encoding.psd_merged_image,
        Some(false),
        "background save with format_path=.psd must record its merged-image choice"
    );
}

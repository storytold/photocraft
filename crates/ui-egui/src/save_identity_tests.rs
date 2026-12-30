//! Save identity belongs to the editable document, after a successful write only.

use crate::{ExportSettings, PhotocraftApp, Services, menus};
use photocraft_engine::Session;
use serde_json::json;
use std::{cell::RefCell, rc::Rc};

fn app() -> Box<PhotocraftApp> {
    app_over(None)
}

/// The app over the file service `files` (the framework takes it when the app is built).
fn app_over(files: Option<std::sync::Arc<dyn craft::host::Files>>) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(
        Session::new(),
        Services {
            files,
            import: Some(Box::new(|name, bytes, opts| {
                photocraft_io::import_with_options(name, bytes, opts).map(|r| (r.document, r.warnings)).map_err(|e| e.to_string())
            })),
            export: Some(Box::new(|doc, path, _| {
                photocraft_io::export(doc, path, &Default::default()).map(|r| (r.bytes, r.warnings)).map_err(|e| e.to_string())
            })),
            write: Some(Box::new(|_, _| Ok(()))),
            automation_write: Some(Box::new(|_, _| Ok(()))),
            ..Default::default()
        },
    );
    app.run("file.new", json!({"width": 4, "height": 4, "name": "Untitled-1"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app
}

fn identity(app: &PhotocraftApp) -> (String, Option<String>, u64, u64) {
    let st = app.session.active().unwrap();
    (st.doc.name.clone(), st.path.clone(), st.revision, st.saved_revision)
}

#[test]
fn save_settings_share_only_the_open_documents_native_cache() {
    let mut app = app();
    let first = app.save_settings().io_options().pcraft_cache.unwrap();
    assert_eq!(Some(&first), app.session.pcraft_cache(app.session.active().unwrap().doc.id));
    assert_eq!(first, app.save_settings().io_options().pcraft_cache.unwrap());
    app.run("file.new", json!({"width": 2, "height": 2})).unwrap();
    assert_ne!(first, app.save_settings().io_options().pcraft_cache.unwrap());
}

#[test]
fn new_document_psd_and_subsequent_save_as_adopt_the_written_file_name() {
    for depth in [8, 16, 32] {
        let mut app = app();
        app.run("file.new", json!({"width": 4, "height": 4, "depth": depth, "name": "Untitled-1"})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        let bytes = Rc::new(RefCell::new(Vec::new()));
        let written = bytes.clone();
        app.services.write = Some(Box::new(move |_, data| {
            *written.borrow_mut() = data.to_vec();
            Ok(())
        }));
        let id = app.session.active().unwrap().doc.id;
        let revision = app.session.active().unwrap().revision;
        let ctx = app.ctx().clone();
        menus::invoke(&mut app, &ctx, "file.saveAs", json!({"path": "作品/My image.PSD"})).unwrap();
        assert_eq!(identity(&app), ("My image.PSD".into(), Some("作品/My image.PSD".into()), revision, revision));
        assert_eq!(app.session.active().unwrap().doc.id, id);
        let reopened = photocraft_io::import("My image.PSD", &bytes.borrow()).unwrap();
        assert_eq!(reopened.document.size, app.session.active().unwrap().doc.size);
        assert_eq!(reopened.document.depth.bits(), depth);
        menus::invoke(&mut app, &ctx, "file.saveAs", json!({"path": "作品/次の画像.psd"})).unwrap();
        assert_eq!(app.session.active().unwrap().doc.name, "次の画像.psd");
        menus::invoke(&mut app, &ctx, "file.save", json!({})).unwrap();
        assert_eq!(app.session.active().unwrap().path.as_deref(), Some("作品/次の画像.psd"));
        app.open_bytes("existing.psd", &bytes.borrow()).unwrap();
        let id = app.active_doc_id().unwrap();
        assert_eq!(app.session.active().unwrap().doc.name, "existing.psd");
        app.save_as(Some("renamed existing.psd".into())).unwrap();
        assert_eq!(app.active_doc_id().unwrap(), id);
        assert_eq!(app.session.active().unwrap().doc.name, "renamed existing.psd");
    }
}

/// It opens with a linear profile, which the file cannot hold but its samples imply. Any other profile would be lost.
#[test]
fn an_opened_float_map_saves_over_its_own_file() {
    for (magic, channels) in [("PF", 3), ("Pf", 1)] {
        let mut app = app();
        let samples = [0.25f32, 1.5].repeat(2 * channels);
        let file = [format!("{magic}\n2 2\n-1.0\n").into_bytes(), samples.iter().flat_map(|v| v.to_le_bytes()).collect()].concat();
        app.open_bytes("map.pfm", &file).unwrap();
        let mut doc = photocraft_doc::Document::clone(&app.session.active().unwrap().doc);
        assert!(doc.icc_profile.is_some() && crate::saves_flat_in_place(&doc, "map.pfm"), "{magic}");
        doc.icc_profile = doc.icc_profile.map(|profile| std::sync::Arc::new([profile.as_slice(), &[0]].concat()));
        assert!(!crate::saves_flat_in_place(&doc, "map.pfm"), "{magic}: another profile");
    }
}

#[test]
fn byte_opened_renamed_native_file_records_its_suggested_name_portably() {
    let mut app = app();
    let bytes = Rc::new(RefCell::new(Vec::new()));
    let written = bytes.clone();
    app.services.write = Some(Box::new(move |_, data| {
        *written.borrow_mut() = data.to_vec();
        Ok(())
    }));
    app.save_as(Some("stored-title.pcraft".into())).unwrap();
    let native = bytes.borrow().clone();

    app.open_bytes("renamed-file.pcraft", &native).unwrap();
    assert_eq!(app.session.active().unwrap().doc.name, "renamed-file.pcraft", "the imported document uses the opened file name");
    assert_eq!(app.session.active().unwrap().source_filename.as_deref(), Some("renamed-file.pcraft"));
    assert_eq!(app.save_as_record("copies/renamed-file.pcraft"), json!({"folder": "copies", "extension": "pcraft"}));
    assert_eq!(app.save_as_record("copies/custom-name.pcraft"), json!({"path": "copies/custom-name.pcraft"}));
}

#[test]
fn adopted_save_replaces_byte_source_name_before_later_detachment() {
    let files = std::sync::Arc::new(craft::host::ScriptedFiles::held());
    let mut app = app_over(Some(files.clone()));
    let bytes = Rc::new(RefCell::new(Vec::new()));
    let written = bytes.clone();
    app.services.write = Some(Box::new(move |_, data| {
        *written.borrow_mut() = data.to_vec();
        Ok(())
    }));
    app.save_as(Some("seed.pcraft".into())).unwrap();
    let native = bytes.borrow().clone();
    app.open_bytes("A.pcraft", &native).unwrap();
    let first = app.active_doc_id().unwrap();
    assert_eq!(app.session.active().unwrap().source_filename.as_deref(), Some("A.pcraft"));

    app.write_document("copy.pcraft".into(), &ExportSettings::default(), true).unwrap();
    assert_eq!(app.session.active().unwrap().source_filename.as_deref(), Some("A.pcraft"), "a copy does not adopt its destination");

    app.services.write = Some(Box::new(|_, _| Err("disk full".into())));
    assert!(app.save_as(Some("B.pcraft".into())).is_err());
    assert_eq!(app.session.active().unwrap().source_filename.as_deref(), Some("A.pcraft"), "a failed save does not adopt its destination");

    let written = bytes.clone();
    app.services.write = Some(Box::new(move |_, data| {
        *written.borrow_mut() = data.to_vec();
        Ok(())
    }));
    app.save_as(Some("B.pcraft".into())).unwrap();
    assert_eq!(app.session.active().unwrap().source_filename, None);
    assert_eq!(app.session.active().unwrap().path.as_deref(), Some("B.pcraft"));

    app.run("file.new", json!({"width": 4, "height": 4, "name": "Other"})).unwrap();
    app.save_as(Some("B.pcraft".into())).unwrap();
    let first_index = app.session.documents().iter().position(|st| st.doc.id == first).unwrap();
    app.session.set_active(first_index);
    let st = app.session.active().unwrap();
    assert_eq!(st.path, None, "the other document saved over B");
    assert_eq!(st.doc.name, "B.pcraft");
    assert_eq!(st.source_filename, None);
    assert_eq!(app.save_as_record("copies/B.pcraft"), json!({"folder": "copies", "extension": "pcraft"}));

    let ctx = app.ctx().clone();
    menus::invoke(&mut app, &ctx, "file.saveAs", json!({})).unwrap();
    let request = files.requests().pop().expect("Save As picker request");
    assert_eq!(request.file_name.as_deref(), Some("B.psd"), "a detached document with a dotted name defaults to PSD");
    files.answer(craft::host::Picked::Cancelled).unwrap();
    app.poll_file_dialog();
}

#[test]
fn failed_encode_or_write_keeps_the_previous_name_path_and_dirty_state() {
    for saved_before in [false, true] {
        let mut app = app();
        if saved_before {
            app.save_as(Some("before.psd".into())).unwrap();
            app.run("layer.new.layer", json!({})).unwrap();
        }
        let before = identity(&app);
        app.services.write = Some(Box::new(|_, _| Err("disk full".into())));
        assert!(app.save_as(Some("after.psd".into())).is_err());
        assert_eq!(identity(&app), before);
        assert!(app.save_automation(Some("after.psd".into())).is_ok());
        app.run("layer.new.layer", json!({})).unwrap();
        let before = identity(&app);
        app.services.automation_write = Some(Box::new(|_, _| Err(photocraft_engine::EngineError::Other("denied".into()))));
        assert!(app.save_automation(Some("another.psd".into())).is_err());
        assert_eq!(identity(&app), before);
        app.services.export = Some(Box::new(|_, _, _| Err("cannot encode".into())));
        assert!(app.save_as(Some("after.psd".into())).is_err());
        assert_eq!(identity(&app), before);
    }
}

#[test]
fn lossy_openraster_save_as_keeps_a_plain_document_unsaved() {
    for source in [None, Some("source.png")] {
        let mut editor = app();
        editor.run("file.new", json!({"width": 4, "height": 4, "name": "Flat"})).unwrap();
        let written = Rc::new(RefCell::new(Vec::<(String, Vec<u8>)>::new()));
        let captured = written.clone();
        editor.services.write = Some(Box::new(move |path, bytes| {
            captured.borrow_mut().push((path.to_owned(), bytes.to_vec()));
            Ok(())
        }));
        if let Some(path) = source {
            editor.save_as(Some(path.into())).unwrap();
        }
        written.borrow_mut().clear();

        let st = editor.session.active().unwrap();
        assert!(crate::services::plain_raster(&st.doc).is_some(), "the source is one plain raster layer");
        assert_eq!(st.path.as_deref(), source, "the source is untitled or a flat PNG");
        std::sync::Arc::make_mut(editor.session.active_mut().unwrap().doc_mut()).guides.horizontal.push(2.0);
        editor.run("edit.fill", json!({"color": "#000000"})).unwrap();
        assert!(editor.session.active().unwrap().is_dirty(), "the document is dirty before the save");
        assert!(crate::services::plain_raster(&editor.session.active().unwrap().doc).is_some());
        let before = identity(&editor);
        let ctx = editor.ctx().clone();
        // Save As refuses the ORA that can't keep the guides (#26060); Save a Copy writes it.
        let refused = menus::invoke(&mut editor, &ctx, "file.saveAs", json!({"path": "copy.ora"})).unwrap_err();
        assert!(refused.contains("Save a Copy"), "{refused}");
        assert!(written.borrow().is_empty(), "the refused Save As writes nothing");
        assert_eq!(identity(&editor), before);
        let result = editor.replay_save("file.saveACopy", &json!({"path": "copy.ora"})).unwrap();
        assert!(result["warnings"].as_array().unwrap().iter().any(|warning| warning.as_str().is_some_and(|warning| warning.contains("guides"))));
        assert_eq!(identity(&editor), before, "a lossy ORA is an export, not the document's saved file");
        assert!(editor.session.active().unwrap().is_dirty(), "edits remain protected by the close prompt");
        let writes = written.borrow();
        assert_eq!(writes.len(), 1, "only the ORA output was captured");
        let (path, bytes) = &writes[0];
        assert_eq!(path, "copy.ora");
        let exported = photocraft_io::import("copy.ora", bytes).unwrap();
        assert!(exported.document.guides.horizontal.is_empty(), "the real ORA output omits the reported guide");
    }

    let mut lossless = app();
    lossless.run("file.new", json!({"width": 4, "height": 4, "name": "Flat"})).unwrap();
    assert!(crate::services::plain_raster(&lossless.session.active().unwrap().doc).is_some());
    // New documents carry XMP metadata, which OpenRaster cannot preserve.
    // Clear it so this control is genuinely lossless, like the engine fixture.
    std::sync::Arc::make_mut(lossless.session.active_mut().unwrap().doc_mut()).metadata.xmp = None;
    assert!(photocraft_engine::file_cmds::holds_at(&lossless.session.active().unwrap().doc, "lossless.ora"));
    let ctx = lossless.ctx().clone();
    menus::invoke(&mut lossless, &ctx, "file.saveAs", json!({"path": "lossless.ora"})).unwrap();
    let st = lossless.session.active().unwrap();
    assert_eq!(st.path.as_deref(), Some("lossless.ora"));
    assert!(!st.is_dirty(), "a lossless ORA save remains an in-place save");
}

#[test]
fn save_copy_and_export_keep_the_editable_document_identity() {
    let mut app = app();
    app.save_as(Some("original.psd".into())).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let before = identity(&app);
    app.write_document("copy.psd".into(), &ExportSettings::default(), true).unwrap();
    assert_eq!(identity(&app), before);
    crate::export_dialog::replay(&mut app, &json!({"format": "png", "scale": 100, "path": "export.png"})).unwrap();
    assert_eq!(identity(&app), before);
    assert!(app.ui.status.starts_with("Exported export.png"), "{}", app.ui.status);
}

#[test]
fn web_download_and_automation_saves_use_the_same_identity_completion() {
    let mut app = app_over(Some(std::sync::Arc::new(craft::host::ScriptedFiles::answering([craft::host::Picked::Paths(vec!["Untitled-1.psd".into()])]))));
    app.save_as(None).unwrap();
    app.poll_file_dialog();
    assert_eq!(app.session.active().unwrap().doc.name, "Untitled-1.psd");
    app.save_automation(Some("保存/agent save.psd".into())).unwrap();
    assert_eq!(app.session.active().unwrap().doc.name, "agent save.psd");
}

/// Save As to a flat format never replaces the layered original. A flat file that can't keep the
/// layers is refused (#26060); one that keeps a flat document living in a layered file is written
/// as a copy. Either way the document keeps its file, so Save still writes the layered original
/// and the edits stay unsaved (#2550).
#[test]
fn save_as_flat_keeps_the_layered_original() {
    // A layered document, and a one-layer one (the issue's case: the dialog offered a JPEG).
    for layered in [true, false] {
        let mut app = app();
        let ctx = app.ctx().clone();
        if !layered {
            app.run("file.new", json!({"width": 4, "height": 4, "name": "Untitled-2", "background": "white"})).unwrap();
        }
        let written = Rc::new(RefCell::new(Vec::new()));
        let w = written.clone();
        app.services.write = Some(Box::new(move |path, _| {
            w.borrow_mut().push(path.to_string());
            Ok(())
        }));
        menus::invoke(&mut app, &ctx, "file.saveAs", json!({"path": "art.psd"})).unwrap();
        app.run("edit.fill", json!({"color": "#000000"})).unwrap();
        let before = identity(&app);
        for flat in ["art.jpg", "art.png"] {
            // A JPEG Options answer, so the JPEG doesn't wait on the prompt.
            let saved = menus::invoke(&mut app, &ctx, "file.saveAs", json!({"path": flat, "jpegFormat": "baseline"}));
            assert_eq!(saved.is_err(), layered, "{flat}: only the layered document is refused: {saved:?}");
            assert!(saved.err().is_none_or(|refused| refused.contains("Save a Copy")), "{flat}");
            assert_eq!(identity(&app), before, "{flat}, layered: {layered}");
        }
        menus::invoke(&mut app, &ctx, "file.save", json!({})).unwrap();
        let copies: &[&str] = if layered { &[] } else { &["art.jpg", "art.png"] };
        assert_eq!(*written.borrow(), [&["art.psd"][..], copies, &["art.psd"][..]].concat());
        let st = app.session.active().unwrap();
        assert_eq!(st.saved_revision, st.revision);
    }
    // An untitled layered document refused a JPEG is still untitled and unsaved.
    let mut app = app();
    let written = Rc::new(RefCell::new(Vec::new()));
    let w = written.clone();
    app.services.write = Some(Box::new(move |path, _| {
        w.borrow_mut().push(path.to_string());
        Ok(())
    }));
    let ctx = app.ctx().clone();
    let before = identity(&app);
    let refused = menus::invoke(&mut app, &ctx, "file.saveAs", json!({"path": "flat.jpg", "jpegFormat": "baseline"})).unwrap_err();
    assert!(refused.contains("Save a Copy"), "{refused}");
    assert!(written.borrow().is_empty());
    assert_eq!(identity(&app), before);
}

/// A flat document that isn't in a layered file becomes the flat file it is saved as, as before.
#[test]
fn save_as_flat_retargets_a_flat_document() {
    let mut app = app();
    app.run("file.new", json!({"width": 4, "height": 4, "name": "Untitled-2"})).unwrap();
    app.save_as(Some("shot.png".into())).unwrap();
    assert_eq!(app.session.active().unwrap().path.as_deref(), Some("shot.png"));
    app.save_as(Some("shot.jpg".into())).unwrap();
    // JPEG Options asks first; OK writes.
    let ctx = app.ctx().clone();
    crate::format_prompts::confirm(&mut app, &ctx);
    let st = app.session.active().unwrap();
    assert_eq!((st.doc.name.as_str(), st.path.as_deref()), ("shot.jpg", Some("shot.jpg")));
    assert_eq!(st.saved_revision, st.revision);
}

/// `app.save` (control channel, MCP bridge) to a flat format is a copy, as in the headless server
/// (#1547); only a layered format becomes the document's file (#2579).
#[test]
fn automation_flat_save_is_a_copy() {
    let mut app = app();
    let before = identity(&app);
    for flat in ["flat.png", "flat.jpg", "flat.tif"] {
        app.save_automation(Some(flat.into())).unwrap();
        assert_eq!(identity(&app), before, "{flat}");
    }
    app.save_automation(Some("layers.psd".into())).unwrap();
    let st = app.session.active().unwrap();
    assert_eq!((st.doc.name.as_str(), st.path.as_deref()), ("layers.psd", Some("layers.psd")));
    assert_eq!(st.saved_revision, st.revision);
}

/// Preferences › File Handling › Save Full-Size Composite in .pcraft Files reaches the exporter
/// of Save As, Save and automation saves, and is off by default.
#[test]
fn full_composite_preference_reaches_the_exporter() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let mut app = app();
    assert!(!app.save_settings().pcraft_full_composite, "off by default");
    let log = seen.clone();
    app.services.export = Some(Box::new(move |_, _, settings: &ExportSettings| {
        log.borrow_mut().push(settings.io_options().pcraft_full_composite);
        Ok((b"out".to_vec(), Vec::new()))
    }));
    let ctx = app.ctx().clone();
    for value in [true, false] {
        app.run("prefs.set", json!({"path": "fileHandling.pcraftFullComposite", "value": value})).unwrap();
        seen.borrow_mut().clear();
        menus::invoke(&mut app, &ctx, "file.saveAs", json!({"path": format!("{value}.pcraft")})).unwrap();
        menus::invoke(&mut app, &ctx, "file.save", json!({})).unwrap();
        app.save_automation(Some(format!("{value} agent.pcraft"))).unwrap();
        assert_eq!(*seen.borrow(), [value; 3], "{value}");
    }
}

/// #2399: Save and Save As start at the opened file's own encoding: a JPEG's estimated quality,
/// a WebP lossy (at its quality) or lossless; a new document keeps the codec defaults.
#[test]
fn save_settings_start_at_the_opened_files_encoding() {
    use photocraft_codecs::{ChannelLayout, EncodeOptions, Format, Image, SampleType};
    let px: Vec<u8> = (0..32u32 * 24).flat_map(|i| [(i * 3) as u8, (i / 32 * 9) as u8, (i % 97) as u8]).collect();
    let img = Image::from_raw(32, 24, ChannelLayout::Rgb, SampleType::U8, px).unwrap();
    let mut app = app();
    assert_eq!(app.save_settings().jpeg_quality, None);
    assert!(app.save_settings().webp_lossless);

    let jpeg = photocraft_codecs::encode(&img, Format::Jpeg, &EncodeOptions { jpeg_quality: 65, ..Default::default() }).unwrap();
    app.open_bytes("photo.jpg", &jpeg).unwrap();
    let q = app.save_settings().jpeg_quality.unwrap();
    assert!(q.abs_diff(65) <= 2, "estimated {q}");

    let lossy = photocraft_codecs::encode(&img, Format::WebP, &EncodeOptions { webp_lossless: false, webp_quality: 80, ..Default::default() }).unwrap();
    app.open_bytes("photo.webp", &lossy).unwrap();
    let s = app.save_settings();
    assert!(!s.webp_lossless);
    assert!(s.webp_quality.unwrap().abs_diff(80) <= 2, "{:?}", s.webp_quality);

    let lossless = photocraft_codecs::encode(&img, Format::WebP, &EncodeOptions::default()).unwrap();
    app.open_bytes("art.webp", &lossless).unwrap();
    assert!(app.save_settings().webp_lossless);
}

/// The names of the active document's History panel snapshots.
fn snapshots(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().snapshots().iter().map(|s| s.name.clone()).collect()
}

/// History Options › Automatically Create New Snapshot When Saving (#2966) through the desktop
/// save path: a save adds one snapshot, saving again unchanged adds none, Save a Copy adds none.
#[test]
fn a_save_adds_one_snapshot_and_a_copy_none() {
    let mut app = app();
    app.run("history.options", json!({"automaticallyCreateNewSnapshotWhenSaving": true})).unwrap();
    let before = snapshots(&app).len();
    app.save_as(Some("saved.psd".into())).unwrap();
    assert_eq!(snapshots(&app).len(), before + 1, "the save adds a snapshot");
    let st = app.session.active().unwrap();
    assert!(std::sync::Arc::ptr_eq(&st.snapshots().last().unwrap().doc, &st.doc), "of the document as saved");
    app.save_as(Some("saved.psd".into())).unwrap();
    assert_eq!(snapshots(&app).len(), before + 1, "saving an unchanged document adds no duplicate");

    app.run("layer.new.layer", json!({})).unwrap();
    app.write_document("copy.psd".into(), &ExportSettings::default(), true).unwrap();
    assert_eq!(snapshots(&app).len(), before + 1, "Save a Copy adds none");
    app.save_as(Some("saved.psd".into())).unwrap();
    assert_eq!(snapshots(&app).len(), before + 2);
}

/// A background save that finishes while another document is active snapshots the document it
/// saved, not the active one.
#[test]
fn a_background_save_snapshots_its_own_document() {
    let mut app = app();
    app.run("history.options", json!({"automaticallyCreateNewSnapshotWhenSaving": true})).unwrap();
    let (saved_doc, revision) = {
        let st = app.session.active().unwrap();
        (st.doc.id, st.revision)
    };
    let saved_snaps = snapshots(&app).len();
    app.run("file.new", json!({"width": 4, "height": 4, "name": "Untitled-2"})).unwrap();
    let active = app.active_doc_id().unwrap();
    assert_ne!(active, saved_doc);
    let active_snaps = snapshots(&app).len();
    // What jobs_ui does when the save job of `saved_doc` ends.
    app.saved(saved_doc, revision, "background.psd", &[], false);
    assert_eq!(app.active_doc_id(), Ok(active), "the active document stays active");
    assert_eq!(snapshots(&app).len(), active_snaps, "the active document gets no snapshot");
    let st = app.session.documents().iter().find(|st| st.doc.id == saved_doc).unwrap();
    assert_eq!(st.snapshots().len(), saved_snaps + 1, "the saved document gets one");
    assert_eq!(st.path.as_deref(), Some("background.psd"));
}

/// A browser download is only requested: the document takes the name but keeps its unsaved
/// changes, so the leave-page guard stays armed (#4962). A confirmed write still saves it.
#[test]
fn unconfirmed_download_names_the_document_but_keeps_it_unsaved() {
    assert_eq!(crate::saved_revision_after_write(true, 7, 3), 7);
    assert_eq!(crate::saved_revision_after_write(false, 7, 3), 3);
    let mut app = app();
    app.services.write_unconfirmed = true;
    let (_, _, revision, saved) = identity(&app);
    app.save_as(Some("download.psd".into())).unwrap();
    assert_eq!(identity(&app), ("download.psd".into(), Some("download.psd".into()), revision, saved));
    assert!(app.session.active().unwrap().is_dirty());
    assert!(app.has_unsaved_work());
    app.services.write_unconfirmed = false;
    app.save_as(Some("download.psd".into())).unwrap();
    assert!(!app.has_unsaved_work());
}

/// A layered Lab (or Multichannel) document saved as TIFF is written flat, so the TIFF can't hold
/// its layers: the save would be a copy, so `file.saveAs` with that path is refused (#26060) and
/// the document keeps its file and its edits stay unsaved, as for any other flat file (#2550). An RGB document's layered TIFF keeps its layers and becomes its file.
#[test]
fn save_as_tiff_is_a_copy_when_the_tiff_cant_keep_the_layers() {
    for (mode, keeps) in [("lab", false), ("rgb", true)] {
        let mut app = app();
        app.run("file.new", json!({"width": 4, "height": 4, "name": "Untitled-2", "mode": mode})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        let ctx = app.ctx().clone();
        let before = identity(&app);
        let saved = menus::invoke(&mut app, &ctx, "file.saveAs", json!({"path": "art.tif", "tiffCompression": "none", "tiffLayers": true}));
        let st = app.session.active().unwrap();
        if keeps {
            saved.unwrap();
            assert_eq!((st.path.as_deref(), st.saved_revision), (Some("art.tif"), st.revision), "{mode}");
        } else {
            // The flat TIFF would be a copy, which Save As with a path refuses (#26060).
            let message = saved.expect_err("a TIFF can't keep a Lab document's layers");
            assert!(message.contains("Save a Copy"), "{mode}: {message}");
            assert_eq!(identity(&app), before, "{mode}: the document keeps its file");
        }
    }
}

/// The Save dialog suggests the document's own TIFF only while that TIFF can keep its layers; a
/// layered RGB document converted to Lab is offered a PSD instead.
#[test]
fn save_dialog_suggests_the_tiff_only_while_it_keeps_the_layers() {
    for (lab, suggested) in [(false, "art.tif"), (true, "art.psd")] {
        let files = std::sync::Arc::new(craft::host::ScriptedFiles::new());
        let mut app = app_over(Some(files.clone()));
        let ctx = app.ctx().clone();
        menus::invoke(&mut app, &ctx, "file.saveAs", json!({"path": "art.tif", "tiffCompression": "none", "tiffLayers": true})).unwrap();
        assert_eq!(app.session.active().unwrap().path.as_deref(), Some("art.tif"));
        if lab {
            app.run("image.mode.lab", json!({})).unwrap();
        }
        let _ = app.save_as(None);
        let asked = files.requests().pop().expect("the save dialog was asked");
        assert!(asked.file_name.as_deref().is_some_and(|n| n.ends_with(suggested)), "lab: {lab}: {:?}", asked.file_name);
    }
}

/// The same through TIFF Options, as interactive Save As asks it: OK writes the parked save as a
/// copy for a layered Lab document, and as the document's file for a layered RGB one.
#[test]
fn save_as_tiff_through_tiff_options_is_a_copy_when_the_tiff_cant_keep_the_layers() {
    for (mode, keeps) in [("lab", false), ("rgb", true)] {
        let mut app = app();
        app.run("file.new", json!({"width": 4, "height": 4, "name": "Untitled-2", "mode": mode})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        let ctx = app.ctx().clone();
        let before = identity(&app);
        app.save_as(Some("art.tif".into())).unwrap();
        crate::format_prompts::confirm(&mut app, &ctx);
        let st = app.session.active().unwrap();
        if keeps {
            assert_eq!((st.path.as_deref(), st.saved_revision), (Some("art.tif"), st.revision), "{mode}");
        } else {
            assert_eq!(identity(&app), before, "{mode}: the flat TIFF is a copy");
        }
    }
}

/// Any Multichannel document saved as TIFF is written flat (merging its ink channels), so Save As
/// TIFF is always a copy and never binds the flat TIFF to the document—even when the document has
/// no existing path and carries a single plain Background row (#35385).
#[test]
fn save_as_tiff_is_a_copy_for_multichannel_without_path() {
    use photocraft_color::{Color, ColorMode, PixelFormat, SampleType};
    use photocraft_doc::{AlphaChannel, Document, Layer};
    use photocraft_geom::Size;
    use photocraft_raster::Surface;

    let mut layerless = Document::new("Inks", Size::new(4, 4), ColorMode::Multichannel, SampleType::U8);
    let mut ink = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    ink.fill_rect(layerless.bounds(), &[1.0]);
    let mut channel = AlphaChannel::new("Cyan", ink);
    channel.spot = Some((Color::BLACK, 1.0));
    layerless.channels.push(channel);

    let mut with_empty_bg = layerless.clone();
    let mut bg = Layer::raster("Background", with_empty_bg.pixel_format());
    bg.locks.transparency = true;
    bg.locks.position = true;
    with_empty_bg.layers.push(bg);

    let mut with_painted_bg = with_empty_bg.clone();
    let bounds = with_painted_bg.bounds();
    with_painted_bg.layers[0].surface_mut().unwrap().fill_rect(bounds, &[1.0; 4]);

    for (label, doc) in [("layerless", layerless), ("empty Background", with_empty_bg), ("painted Background", with_painted_bg)] {
        let mut app = app();
        let active = app.session.active_mut().unwrap();
        *active.doc_mut() = std::sync::Arc::new(doc);
        active.path = None;
        let before = identity(&app);
        assert_eq!(app.saves_copy("inks.tif", None), Ok(true), "{label}: saves_copy(None) must be true");
        assert_eq!(app.saves_copy("inks.tif", Some(true)), Ok(true), "{label}: saves_copy(Some(true)) must be true");

        let ctx = app.ctx().clone();
        app.save_as(Some("inks.tif".into())).unwrap();
        crate::format_prompts::confirm(&mut app, &ctx);
        assert_eq!(identity(&app), before, "{label}: TIFF Options save must not bind the flat TIFF");
        assert_eq!(app.session.active().unwrap().path, None, "{label}: document stays untitled");

        menus::invoke(&mut app, &ctx, "file.saveAs", json!({"path": "inks.tif", "tiffCompression": "none", "tiffLayers": true})).unwrap();
        assert_eq!(identity(&app), before, "{label}: direct Save As TIFF must not bind the flat TIFF");
        assert_eq!(app.session.active().unwrap().path, None, "{label}: document stays untitled after direct Save As");
    }
}

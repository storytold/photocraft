//! History Log entries in the document's XMP `History` property (#25931).

use super::*;
use crate::Services;
use photocraft_engine::Session;
use photocraft_engine::file_cmds::file_history;
use serde_json::json;
use std::cell::RefCell;
use std::rc::Rc;

type Appends = Rc<RefCell<Vec<(String, String)>>>;

const SAVED_PATH: &str = "/work/folder/con1.psd";

/// An enabled History Log on a new, untitled document whose setup ran while logging was off, with
/// in-memory open and save services and the text file appends captured.
fn app(destination: prefs::LogDestination, detail: prefs::LogDetail) -> (Box<PhotocraftApp>, Appends) {
    let calls = Appends::default();
    let sink = calls.clone();
    let services = Services {
        import: Some(Box::new(|name, bytes, opts| {
            photocraft_io::import_with_options(name, bytes, opts).map(|r| (r.document, r.warnings)).map_err(|e| e.to_string())
        })),
        export: Some(Box::new(|doc, path, _| photocraft_io::export(doc, path, &Default::default()).map(|r| (r.bytes, r.warnings)).map_err(|e| e.to_string()))),
        write: Some(Box::new(|_, _| Ok(()))),
        append_text: Some(Box::new(move |path, text| {
            sink.borrow_mut().push((path.into(), text.into()));
            Ok(())
        })),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(Session::new(), services);
    app.background_jobs = false;
    app.run("file.new", json!({"width": 4, "height": 3})).unwrap();
    history_log(&mut app); // Consume setup while the default preference is disabled.
    app.session.edit_prefs(|p| {
        p.history_log.enabled = true;
        p.history_log.destination = destination;
        p.history_log.file_path = "history.txt".into();
        p.history_log.detail = detail;
    });
    (app, calls)
}

/// The History text in the active document's XMP, as File Info's History page reads it.
fn history(app: &PhotocraftApp) -> String {
    file_history(app.session.active().unwrap().doc.metadata.xmp.as_deref())
}

/// One logged step through the command registry, then one upkeep pass.
fn step(app: &mut PhotocraftApp, id: &str, params: serde_json::Value) {
    app.run(id, params).unwrap();
    history_log(app);
}

/// File > Save As to [`SAVED_PATH`] through the shell's save, then one upkeep pass.
fn save(app: &mut PhotocraftApp) {
    app.save_as_with(Some(SAVED_PATH.into()), Default::default()).unwrap();
    history_log(app);
}

/// `<timestamp><TAB>File <what> <event>` with an XMP timestamp in local time with its offset.
fn assert_session_line(line: &str, what: &str, event: &str) {
    let (stamp, text) = line.split_once('\t').unwrap_or_else(|| panic!("no tab in {line:?}"));
    assert!(chrono::DateTime::parse_from_rfc3339(stamp).is_ok(), "{stamp:?} is not an XMP date with an offset");
    assert!(!stamp.ends_with('Z'), "local time with its offset: {stamp:?}");
    assert_eq!(text, format!("File {what} {event}"));
}

#[test]
fn concise_metadata_appends_each_step_and_the_saved_line_without_editing_the_document() {
    let (mut app, calls) = app(prefs::LogDestination::Metadata, prefs::LogDetail::Concise);
    assert_eq!(history(&app), "", "no property before the first logged event");
    step(&mut app, "edit.fill", json!({"color": "#ff0000"}));
    assert_eq!(history(&app), "Fill\n", "the property is created on the first logged event");
    step(&mut app, "layer.renameLayer", json!({"name": "Renamed"}));
    app.save_as_with(Some(SAVED_PATH.into()), Default::default()).unwrap();
    let before = {
        let d = app.session.active().unwrap();
        (d.revision, d.saved_revision, d.history.past_len())
    };
    history_log(&mut app);
    let text = history(&app);
    let lines: Vec<&str> = text.split('\n').collect();
    assert_eq!(&lines[..2], ["Fill", "Rename Layer"], "{text:?}");
    assert_session_line(lines[2], SAVED_PATH, "saved");
    assert_eq!(lines[3..], [""], "LF ends every line: {text:?}");
    assert!(!text.contains('\r'));
    let d = app.session.active().unwrap();
    assert_eq!((d.revision, d.saved_revision, d.history.past_len()), before, "writing the log is no edit and no History state");
    assert_eq!(d.revision, d.saved_revision, "the saved document stays saved");
    assert!(calls.borrow().is_empty(), "Metadata writes no text file");
    // File Info's History page shows it.
    let info = app.session.execute("file.fileInfo", json!({})).unwrap();
    assert_eq!(info["history"], text.as_str());
}

#[test]
fn detailed_metadata_puts_the_event_and_its_parameters_after_each_step() {
    let (mut app, _) = app(prefs::LogDestination::Metadata, prefs::LogDetail::Detailed);
    step(&mut app, "filter.blur.gaussianBlur", json!({"radius": 1.0}));
    step(&mut app, "image.adjustments.invert", json!({}));
    step(&mut app, "select.all", json!({}));
    // Its parameter doc names the unit: `"tolerance":0.5..10 px`.
    step(&mut app, "select.toWorkPath", json!({"tolerance": 2.0}));
    save(&mut app);
    let text = history(&app);
    let lines: Vec<&str> = text.split('\n').collect();
    assert_eq!(lines[..4], ["Gaussian Blur", "Gaussian Blur\tRadius: 1 pixels", "Invert", "Invert\t"], "{text:?}");
    assert_eq!(lines[6..8], ["Make Work Path", "Make Work Path\tTolerance: 2 pixels"], "{text:?}");
    assert!(!text.contains(['{', '"']) && !text.contains("filter.blur"), "no raw JSON and no command id: {text:?}");
    assert_session_line(lines[8], SAVED_PATH, "saved");
    assert_eq!(lines[9..], ["Save\t", ""], "a tab follows the event name without parameters");
}

#[test]
fn history_uses_the_shell_label_for_zoom_in() {
    for (detail, expected) in [(prefs::LogDetail::Concise, "Zoom In\n"), (prefs::LogDetail::Detailed, "Zoom In\nZoom In\t\n")] {
        let (mut app, _) = app(prefs::LogDestination::Metadata, detail);
        app.session.journal.push(("view.zoomIn".into(), json!({})));
        history_log(&mut app);
        assert_eq!(history(&app), expected);
    }
}

#[test]
fn detailed_history_keeps_integer_values_and_puts_multiline_text_on_one_line() {
    let (mut app, _) = app(prefs::LogDestination::Metadata, prefs::LogDetail::Detailed);
    app.session.journal.push(("file.fileInfo".into(), json!({"description": "Spring\nPhoto\tNotes", "count": 9_007_199_254_740_993_u64})));
    history_log(&mut app);
    let text = history(&app);
    assert_eq!(text.lines().count(), 2);
    assert!(text.contains(r"Spring\nPhoto\tNotes") && text.contains("9007199254740993"), "{text:?}");
}

#[test]
fn sessions_only_metadata_keeps_only_the_saved_line() {
    let (mut app, _) = app(prefs::LogDestination::Metadata, prefs::LogDetail::SessionsOnly);
    step(&mut app, "edit.fill", json!({"color": "#ff0000"}));
    assert_eq!(history(&app), "", "a step alone writes nothing");
    save(&mut app);
    let text = history(&app);
    let lines: Vec<&str> = text.split('\n').collect();
    assert_eq!(lines.len(), 2, "{text:?}");
    assert_session_line(lines[0], SAVED_PATH, "saved");
    // Undo puts back a document from before the save: the saved line stays.
    step(&mut app, "edit.undo", json!({}));
    assert_eq!(history(&app), text);
}

#[test]
fn an_opened_file_names_only_the_file_and_the_earlier_history_is_extended() {
    let packet = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:photoshop="http://ns.adobe.com/photoshop/1.0/" photoshop:History="Earlier step&#xA;"><dc:title><rdf:Alt><rdf:li xml:lang="x-default">Kept</rdf:li></rdf:Alt></dc:title></rdf:Description></rdf:RDF></x:xmpmeta>"#;
    let (mut app, _) = app(prefs::LogDestination::Metadata, prefs::LogDetail::Concise);
    let mut file = (*app.session.active().unwrap().doc).clone();
    file.metadata.xmp = Some(packet.into());
    let bytes = photocraft_io::export(&file, "psd", &Default::default()).unwrap().bytes;
    let untitled = app.session.active().unwrap().doc.id;
    app.open_bytes_from("con1.psd", &bytes, Some(SAVED_PATH)).unwrap();
    assert_ne!(app.session.active().unwrap().doc.id, untitled, "the opened file is the active document");
    history_log(&mut app);
    step(&mut app, "edit.fill", json!({"color": "#ff0000"}));
    let info = app.session.execute("file.fileInfo", json!({})).unwrap();
    assert_eq!(info["title"], "Kept", "other properties stay");
    let text = history(&app);
    let lines: Vec<&str> = text.split('\n').collect();
    assert_eq!(lines[0], "Earlier step", "the earlier history is kept first: {text:?}");
    assert_session_line(lines[1], "con1.psd", "opened");
    assert_eq!(lines[2..], ["Fill", ""]);
    let xmp = app.session.active().unwrap().doc.metadata.xmp.clone().unwrap();
    assert_eq!(xmp.matches("History").count(), 1, "one History property, the attribute, rewritten where it is: {xmp}");
    let other = app.session.documents().iter().find(|d| d.doc.id == untitled).unwrap();
    assert_eq!(file_history(other.doc.metadata.xmp.as_deref()), "", "only the opened document gets the line");
}

/// A save counts when it has finished, with the path it wrote, in the document it saved: the
/// journal has the Save As step from its start, and a background save can end under another tab.
#[test]
fn a_save_is_logged_when_it_finishes_with_the_path_written_in_its_own_document() {
    let (mut app, _) = app(prefs::LogDestination::Metadata, prefs::LogDetail::Concise);
    let (saving, revision) = {
        let d = app.session.active().unwrap();
        (d.doc.id, d.revision)
    };
    app.session.journal.push(("file.saveAs".into(), json!({"path": "/work/folder"})));
    history_log(&mut app);
    assert_eq!(history(&app), "", "a save still running writes no line");
    app.run("file.new", json!({"width": 2, "height": 2})).unwrap();
    app.saved(saving, revision, SAVED_PATH, &[], false);
    history_log(&mut app);
    assert!(!history(&app).contains("saved"), "the active document was not saved");
    let saved = app.session.documents().iter().find(|d| d.doc.id == saving).unwrap();
    let text = file_history(saved.doc.metadata.xmp.as_deref());
    let lines: Vec<&str> = text.split('\n').collect();
    assert_session_line(lines[0], SAVED_PATH, "saved");
    assert_eq!(lines[1..], [""]);
}

#[test]
fn text_file_only_or_logging_off_leaves_the_history_property_unchanged() {
    let packet = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:photoshop="http://ns.adobe.com/photoshop/1.0/"><photoshop:History>Earlier step&#xA;</photoshop:History></rdf:Description></rdf:RDF></x:xmpmeta>"#;
    for off in [false, true] {
        let (mut app, calls) = app(prefs::LogDestination::TextFile, prefs::LogDetail::Concise);
        if off {
            app.session.edit_prefs(|p| p.history_log.enabled = false);
        }
        std::sync::Arc::make_mut(app.session.active_mut().unwrap().doc_mut()).metadata.xmp = Some(packet.into());
        step(&mut app, "edit.fill", json!({"color": "#ff0000"}));
        save(&mut app);
        assert_eq!(app.session.active().unwrap().doc.metadata.xmp.as_deref(), Some(packet), "off: {off}");
        assert_eq!(calls.borrow().is_empty(), off, "the text file still gets the entries when on");
    }
}

#[test]
fn both_with_no_text_file_path_still_writes_the_metadata() {
    for with_path in [false, true] {
        let (mut shell, calls) = app(prefs::LogDestination::Both, prefs::LogDetail::Concise);
        if !with_path {
            shell.session.edit_prefs(|p| p.history_log.file_path.clear());
        }
        step(&mut shell, "edit.fill", json!({"color": "#ff0000"}));
        assert_eq!(history(&shell), "Fill\n", "with a text file path: {with_path}");
        assert_eq!(calls.borrow().len(), usize::from(with_path), "only a set path gets the text file");
    }
}

#[test]
fn the_history_round_trips_through_psd_and_pcraft() {
    let (mut app, _) = app(prefs::LogDestination::Metadata, prefs::LogDetail::Concise);
    step(&mut app, "edit.fill", json!({"color": "#ff0000"}));
    save(&mut app);
    let expected = history(&app);
    assert!(expected.starts_with("Fill\n") && expected.ends_with("saved\n"), "{expected:?}");
    let doc = app.session.active().unwrap().doc.clone();
    for ext in ["psd", "pcraft"] {
        let bytes = photocraft_io::export(&doc, ext, &Default::default()).unwrap().bytes;
        let mut session = Session::new();
        photocraft_engine::file_cmds::open_bytes_as(&mut session, &format!("con1.{ext}"), &bytes, None, None).unwrap();
        let info = session.execute("file.fileInfo", json!({})).unwrap();
        assert_eq!(info["history"], expected.as_str(), "{ext}");
    }
}

/// Saves a Copy, exports, New and Close are not measured: they keep today's behaviour and write
/// nothing.
#[test]
fn unmeasured_saves_a_copy_and_exports_write_nothing() {
    let (mut app, _) = app(prefs::LogDestination::Metadata, prefs::LogDetail::Concise);
    let before = app.session.active().unwrap().doc.metadata.xmp.clone();
    for id in ["file.saveACopy", "file.export.exportAs", "file.export.layersToFiles", "file.export.colorLookupTables", "file.new", "file.close"] {
        app.session.journal.push((id.into(), json!({"path": "/work/copy.png"})));
        history_log(&mut app);
    }
    let (doc, revision) = {
        let d = app.session.active().unwrap();
        (d.doc.id, d.revision)
    };
    app.saved(doc, revision, "/work/copy.psd", &[], true);
    history_log(&mut app);
    assert_eq!(app.session.active().unwrap().doc.metadata.xmp, before);
}

/// Undo and Redo put back an earlier document with the History text it had: the lines logged
/// since then stay, and every append rewrites the one property instead of adding to the packet.
#[test]
fn undo_and_redo_keep_the_logged_lines_and_the_packet_holds_one_history() {
    let (mut app, _) = app(prefs::LogDestination::Metadata, prefs::LogDetail::Concise);
    step(&mut app, "edit.fill", json!({"color": "#ff0000"}));
    step(&mut app, "image.adjustments.invert", json!({}));
    let logged = history(&app);
    assert_eq!(logged, "Fill\nInvert\n");
    let descriptions = |app: &PhotocraftApp| app.session.active().unwrap().doc.metadata.xmp.as_deref().unwrap().matches("<rdf:Description").count();
    let before = descriptions(&app);
    for id in ["edit.undo", "edit.redo"] {
        step(&mut app, id, json!({}));
        let text = history(&app);
        assert!(text.starts_with(&logged) && text.len() > logged.len(), "{id} dropped logged lines: {text:?}");
    }
    assert_eq!(descriptions(&app), before, "appending rewrites the property where it is");
}

/// The bytes the next saves write, kept in order.
fn written_files(app: &mut PhotocraftApp) -> Rc<RefCell<Vec<Vec<u8>>>> {
    let files: Rc<RefCell<Vec<Vec<u8>>>> = Rc::default();
    let sink = files.clone();
    app.services.write = Some(Box::new(move |_, bytes| {
        sink.borrow_mut().push(bytes.to_vec());
        Ok(())
    }));
    files
}

/// The History text of a written PSD, read by opening its bytes.
fn history_of_file(bytes: &[u8]) -> String {
    let mut session = Session::new();
    photocraft_engine::file_cmds::open_bytes_as(&mut session, "con1.psd", bytes, None, None).unwrap();
    file_history(session.active().unwrap().doc.metadata.xmp.as_deref())
}

/// The reference application's file holds its own saved line: closing after the save loses
/// nothing, and Sessions Only still leaves a History in the file.
#[test]
fn the_written_file_holds_the_pending_steps_and_its_own_saved_line() {
    for detail in [prefs::LogDetail::Concise, prefs::LogDetail::SessionsOnly] {
        let (mut app, _) = app(prefs::LogDestination::Metadata, detail);
        let files = written_files(&mut app);
        // The step is not logged yet when the save starts.
        app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
        app.save_as_with(Some(SAVED_PATH.into()), Default::default()).unwrap();
        let in_file = history_of_file(&files.borrow()[0]);
        let lines: Vec<&str> = in_file.split('\n').collect();
        let saved = lines.len() - 2;
        assert_session_line(lines[saved], SAVED_PATH, "saved");
        assert_eq!(lines[..saved].contains(&"Fill"), detail == prefs::LogDetail::Concise, "{in_file:?}");
        assert_eq!(history(&app), in_file, "the open document has the lines of its file");
        let d = app.session.active().unwrap();
        assert_eq!(d.revision, d.saved_revision, "the saved document stays saved");
    }
}

#[test]
fn a_failed_save_leaves_no_saved_line() {
    let (mut app, _) = app(prefs::LogDestination::Metadata, prefs::LogDetail::Concise);
    step(&mut app, "edit.fill", json!({"color": "#ff0000"}));
    app.services.write = Some(Box::new(|_, _| Err("disk full".into())));
    assert!(app.save_as_with(Some(SAVED_PATH.into()), Default::default()).is_err());
    history_log(&mut app);
    assert_eq!(history(&app), "Fill\n");
    let files = written_files(&mut app);
    save(&mut app);
    assert_eq!(history(&app).matches("saved").count(), 1);
    assert_eq!(history_of_file(&files.borrow()[0]), history(&app));
}

#[test]
fn a_new_document_gets_an_opened_line_with_its_name() {
    let (mut app, _) = app(prefs::LogDestination::Metadata, prefs::LogDetail::SessionsOnly);
    step(&mut app, "file.new", json!({"width": 2, "height": 2}));
    let name = app.session.active().unwrap().doc.name.clone();
    let text = history(&app);
    let lines: Vec<&str> = text.split('\n').collect();
    assert_session_line(lines[0], &name, "opened");
    assert_eq!(lines[1..], [""]);
}

/// A .pcraft file keeps its document id: closed and opened again before the next pass, the open
/// documents have the same ids as before, and it is still another opening with its own line.
#[test]
fn a_file_closed_and_opened_again_between_two_passes_gets_its_opened_line() {
    let (mut app, _) = app(prefs::LogDestination::Metadata, prefs::LogDetail::SessionsOnly);
    // A file of its own id: the untitled document stays open and keeps its own.
    let mut file = (*app.session.active().unwrap().doc).clone();
    file.id = photocraft_doc::DocId::fresh();
    let bytes = photocraft_io::export(&file, "pcraft", &Default::default()).unwrap().bytes;
    app.open_bytes_from("con1.pcraft", &bytes, Some("/work/folder/con1.pcraft")).unwrap();
    let id = app.session.active().unwrap().doc.id;
    history_log(&mut app);
    assert_eq!(history(&app).matches("opened").count(), 1, "{:?}", history(&app));
    app.run("file.close", json!({})).unwrap();
    app.open_bytes_from("con1.pcraft", &bytes, Some("/work/folder/con1.pcraft")).unwrap();
    assert_eq!(app.session.active().unwrap().doc.id, id, "the file opens under its id again");
    history_log(&mut app);
    let text = history(&app);
    let lines: Vec<&str> = text.split('\n').collect();
    assert_session_line(lines[0], "con1.pcraft", "opened");
    assert_eq!(lines[1..], [""], "the closed opening's line was never saved: {text:?}");
}

/// A selection step keeps a clean document clean (#6865), and so does undoing it: the logged
/// lines are no difference between the document and the History state Undo puts back.
#[test]
fn undoing_a_selection_step_leaves_a_saved_document_clean() {
    let (mut app, _) = app(prefs::LogDestination::Metadata, prefs::LogDetail::Concise);
    step(&mut app, "edit.fill", json!({"color": "#ff0000"}));
    save(&mut app);
    step(&mut app, "select.all", json!({}));
    assert!(!app.session.active().unwrap().is_dirty(), "a selection is no edit");
    step(&mut app, "edit.undo", json!({}));
    assert!(!app.session.active().unwrap().is_dirty(), "undoing the selection is no edit either");
    assert!(history(&app).contains("All\n"), "{:?}", history(&app));
}

#[test]
fn saving_an_unchanged_document_again_adds_no_second_snapshot() {
    let (mut app, _) = app(prefs::LogDestination::Metadata, prefs::LogDetail::SessionsOnly);
    app.session.edit_prefs(|p| p.history_options.automatically_create_new_snapshot_when_saving = true);
    step(&mut app, "edit.fill", json!({"color": "#ff0000"}));
    save(&mut app);
    let snapshots = app.session.active().unwrap().snapshots().len();
    save(&mut app);
    assert_eq!(history(&app).matches("saved").count(), 2, "both saves are logged");
    assert_eq!(app.session.active().unwrap().snapshots().len(), snapshots);
}

/// Only File Info's OK replaces a packet that cannot be edited: the log leaves it and its other
/// properties as they are.
#[test]
fn a_packet_without_an_rdf_end_is_left_as_it_is() {
    let packet = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title><rdf:Alt><rdf:li xml:lang="x-default">Kept</rdf:li></rdf:Alt></dc:title>"#;
    let (mut app, _) = app(prefs::LogDestination::Metadata, prefs::LogDetail::Concise);
    std::sync::Arc::make_mut(app.session.active_mut().unwrap().doc_mut()).metadata.xmp = Some(packet.into());
    step(&mut app, "edit.fill", json!({"color": "#ff0000"}));
    save(&mut app);
    assert_eq!(app.session.active().unwrap().doc.metadata.xmp.as_deref(), Some(packet));
}

/// A packet that cannot take a line does not make the log forget it: once File Info's OK has
/// replaced the packet, every line logged this session is in the new one, also after an Undo back
/// to the old packet (which gives way to a packet that holds them) and another File Info.
#[test]
fn lines_logged_for_a_packet_that_cannot_take_them_reach_the_one_that_replaces_it() {
    let packet = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">"#;
    let (mut app, _) = app(prefs::LogDestination::Metadata, prefs::LogDetail::Concise);
    std::sync::Arc::make_mut(app.session.active_mut().unwrap().doc_mut()).metadata.xmp = Some(packet.into());
    step(&mut app, "edit.fill", json!({"color": "#ff0000"}));
    step(&mut app, "file.fileInfo", json!({"title": "New"}));
    assert!(history(&app).starts_with("Fill\n"), "{:?}", history(&app));
    step(&mut app, "edit.undo", json!({}));
    assert_eq!(history(&app), "Fill\nFile Info\nUndo\n", "the restored packet has no place for the lines: it is replaced by one that holds them");
    step(&mut app, "image.adjustments.invert", json!({}));
    step(&mut app, "file.fileInfo", json!({"title": "Again"}));
    let text = history(&app);
    assert!(text.starts_with("Fill\n") && text.contains("Invert\n"), "{text:?}");
}

/// OpenRaster has no place for XMP, but the log's own packet is no reason to save a copy: the
/// saved file is the document's own. Other metadata still makes it a copy.
#[test]
fn the_logs_own_packet_does_not_turn_an_openraster_save_into_a_copy() {
    for (title, own) in [(None, true), (Some("Kept"), false)] {
        let (mut app, _) = app(prefs::LogDestination::Metadata, prefs::LogDetail::Concise);
        std::sync::Arc::make_mut(app.session.active_mut().unwrap().doc_mut()).metadata.xmp = None;
        if let Some(title) = title {
            step(&mut app, "file.fileInfo", json!({"title": title}));
        }
        step(&mut app, "edit.fill", json!({"color": "#ff0000"}));
        app.save_as_with(Some("/work/folder/art.ora".into()), Default::default()).unwrap();
        history_log(&mut app);
        let st = app.session.active().unwrap();
        assert_eq!((st.path.is_some(), !st.is_dirty()), (own, own), "{title:?}");
        assert_eq!(history(&app).contains("art.ora saved"), own, "{:?}", history(&app));
    }
}

/// The History property is found by its namespace, whatever the prefix, and not inside a comment.
#[test]
fn a_history_under_another_prefix_is_extended_and_a_commented_one_is_not() {
    let comment = "<!-- <photoshop:History>example</photoshop:History> -->";
    let packet = format!(
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">{comment}<rdf:Description rdf:about="" xmlns:p="http://ns.adobe.com/photoshop/1.0/"><p:History>Earlier step&#xA;</p:History></rdf:Description></rdf:RDF></x:xmpmeta>"#
    );
    let (mut app, _) = app(prefs::LogDestination::Metadata, prefs::LogDetail::Concise);
    std::sync::Arc::make_mut(app.session.active_mut().unwrap().doc_mut()).metadata.xmp = Some(packet.into());
    step(&mut app, "edit.fill", json!({"color": "#ff0000"}));
    step(&mut app, "image.adjustments.invert", json!({}));
    assert_eq!(history(&app), "Earlier step\nFill\nInvert\n");
    let xmp = app.session.active().unwrap().doc.metadata.xmp.clone().unwrap();
    assert!(xmp.contains(comment), "{xmp}");
    assert_eq!(xmp.matches("History>").count(), 4, "the comment's and the one property: {xmp}");
}

/// Detailed parameters are words also for switches, lists and nested settings, and a character
/// XML cannot hold does not make the packet unreadable.
#[test]
fn nested_parameters_read_as_words_and_control_characters_are_left_out() {
    let (mut app, _) = app(prefs::LogDestination::Metadata, prefs::LogDetail::Detailed);
    app.session.journal.push(("edit.fill".into(), json!({"name": "A\u{1}B", "preserve": true, "points": [[1, 2], [3, 4]], "shadow": {"blurRadius": 2.0}})));
    history_log(&mut app);
    let text = history(&app);
    assert_eq!(text, "Fill\nFill\tName: AB, Points: 1, 2, 3, 4, Preserve: On, Shadow: Blur radius: 2\n");
}

/// A painting stroke's points are thousands of numbers: Detailed writes their count, so the line
/// and the packet stay short, and a short list is still written in full.
#[test]
fn a_long_list_of_points_is_written_as_its_count() {
    let (mut app, _) = app(prefs::LogDestination::Metadata, prefs::LogDetail::Detailed);
    let points: Vec<_> = (0..5000).map(|i| json!([i, i + 1])).collect();
    app.session.journal.push(("edit.fill".into(), json!({"points": points, "anchors": [[1, 2], [3, 4]]})));
    history_log(&mut app);
    assert_eq!(history(&app), "Fill\nFill\tAnchors: 1, 2, 3, 4, Points: 5000 items\n");
}

/// A save that finishes under another tab writes the lines of the saved document only: the steps
/// of the tab the user works in wait for the next pass, so that tab keeps its Paths panel selection.
#[test]
fn a_save_finishing_under_another_tab_leaves_the_active_tabs_lines_and_selection() {
    let (mut app, _) = app(prefs::LogDestination::Metadata, prefs::LogDetail::Concise);
    let (saving, revision) = {
        let d = app.session.active().unwrap();
        (d.doc.id, d.revision)
    };
    app.run("file.new", json!({"width": 2, "height": 2})).unwrap();
    let working = app.session.active().unwrap().doc.id;
    app.sync_views();
    app.ui.selected_path = Some("work".into());
    // The step of the tab the user works in is not logged yet when the save finishes.
    app.run("image.adjustments.invert", json!({})).unwrap();
    app.sync_views();
    app.saved(saving, revision, SAVED_PATH, &[], false);
    app.sync_views();
    assert_eq!(app.ui.selected_path.as_deref(), Some("work"));
    assert_eq!(app.session.active().unwrap().doc.id, working);
    assert_eq!(history(&app), "", "its step waits for the next pass");
    let saved = app.session.documents().iter().find(|d| d.doc.id == saving).unwrap();
    assert!(file_history(saved.doc.metadata.xmp.as_deref()).contains("saved"), "the saved document has its line");
    history_log(&mut app);
    assert!(history(&app).ends_with("Invert\n"), "{:?}", history(&app));
}

/// An RDF element closed on the spot is a packet with no property yet: it takes the History, and
/// what the packet holds besides stays.
#[test]
fn an_rdf_element_closed_on_the_spot_takes_the_history() {
    let packet = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/" x:xmptk="kept"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"/></x:xmpmeta>"#;
    let (mut app, _) = app(prefs::LogDestination::Metadata, prefs::LogDetail::Concise);
    std::sync::Arc::make_mut(app.session.active_mut().unwrap().doc_mut()).metadata.xmp = Some(packet.into());
    step(&mut app, "edit.fill", json!({"color": "#ff0000"}));
    assert_eq!(history(&app), "Fill\n");
    let xmp = app.session.active().unwrap().doc.metadata.xmp.clone().unwrap();
    assert!(xmp.contains(r#"x:xmptk="kept""#), "{xmp}");
}

/// A save brings the metadata up to date before it encodes, but leaves the text file to the
/// upkeep pass: a failed append is still on the status line after the save's own message.
#[test]
fn a_text_file_error_stays_visible_after_a_save() {
    for destination in [prefs::LogDestination::Both, prefs::LogDestination::TextFile] {
        let (mut app, _) = app(destination, prefs::LogDetail::Concise);
        // Only the first append fails: an error shown before the save's message is not repeated.
        let mut failed = false;
        app.services.append_text = Some(Box::new(move |_, _| if std::mem::replace(&mut failed, true) { Ok(()) } else { Err("disk full".into()) }));
        app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
        save(&mut app);
        assert!(app.ui.status_error, "{destination:?}: {}", app.ui.status);
        assert!(app.ui.status.contains("disk full"), "{destination:?}: {}", app.ui.status);
    }
}

/// The saved line of a failed save is not kept for a later save of the same file: with the log
/// turned off in between, that save adds nothing.
#[test]
fn a_failed_save_leaves_no_saved_line_for_a_later_save_with_the_log_off() {
    let (mut app, _) = app(prefs::LogDestination::Metadata, prefs::LogDetail::Concise);
    step(&mut app, "edit.fill", json!({"color": "#ff0000"}));
    app.services.write = Some(Box::new(|_, _| Err("disk full".into())));
    assert!(app.save_as_with(Some(SAVED_PATH.into()), Default::default()).is_err());
    app.session.edit_prefs(|p| p.history_log.enabled = false);
    let files = written_files(&mut app);
    save(&mut app);
    assert_eq!(history(&app), "Fill\n");
    assert_eq!(history_of_file(&files.borrow()[0]), "Fill\n");
}

/// Selecting a snapshot brings back its document, not its History text: the steps logged since
/// the snapshot stay, and the selection is logged after them.
#[test]
fn selecting_a_snapshot_keeps_the_lines_logged_since() {
    let (mut app, _) = app(prefs::LogDestination::Metadata, prefs::LogDetail::Concise);
    step(&mut app, "image.adjustments.invert", json!({}));
    let snapshot = app.run("history.newSnapshot", json!({})).unwrap()["snapshot"].clone();
    history_log(&mut app);
    step(&mut app, "edit.fill", json!({"color": "#ff0000"}));
    let before = history(&app);
    assert!(before.ends_with("Fill\n"), "{before:?}");
    step(&mut app, "history.selectSnapshot", json!({"snapshot": snapshot}));
    let after = history(&app);
    assert!(after.starts_with(&before) && after.len() > before.len(), "{before:?} then {after:?}");
}

/// Writing the log replaces the document's allocation without a new revision, which is how a
/// document opened again looks. The Paths panel selection stays through a logged step and through
/// the saved line of a document that has its file already.
#[test]
fn the_paths_panel_selection_stays_when_the_log_is_written() {
    let (mut app, _) = app(prefs::LogDestination::Metadata, prefs::LogDetail::Concise);
    step(&mut app, "select.all", json!({}));
    step(&mut app, "select.toWorkPath", json!({"tolerance": 2.0}));
    save(&mut app);
    app.sync_views();
    app.ui.selected_path = Some("work".into());
    // A frame sees the step before the upkeep pass logs it.
    app.run("image.adjustments.invert", json!({})).unwrap();
    app.sync_views();
    history_log(&mut app);
    assert!(history(&app).ends_with("Invert\n"), "the step was logged");
    app.sync_views();
    assert_eq!(app.ui.selected_path.as_deref(), Some("work"), "after a logged step");
    save(&mut app);
    app.sync_views();
    assert_eq!(app.ui.selected_path.as_deref(), Some("work"), "after saving the named document again");
}

/// A document large enough to click anchors apart, opened and saved under [`SAVED_PATH`] with the log on.
fn saved_canvas(app: &mut PhotocraftApp) {
    app.run("file.new", json!({"width": 80, "height": 60})).unwrap();
    save(app);
    app.sync_views();
}

/// A path the Pen is drawing stays the Pen's when a save's line is written into the document.
#[test]
fn a_path_being_drawn_stays_with_the_pen_when_the_saved_line_is_written() {
    let (mut app, _) = app(prefs::LogDestination::Metadata, prefs::LogDetail::Concise);
    saved_canvas(&mut app);
    app.ui.tool = crate::state::Tool::Pen;
    app.ui.tool_options.vector_mode = craft::draw::ui::VectorMode::Path;
    for at in [[10.0, 30.0], [25.0, 15.0], [40.0, 30.0]] {
        crate::canvas::testing::click(&mut app, at, egui::Modifiers::NONE);
    }
    assert!(crate::vector_ui::pen_can_undo(&app), "the Pen is drawing");
    let before = history(&app);
    save(&mut app);
    assert!(history(&app).len() > before.len(), "the saved line was written");
    app.sync_views();
    assert!(app.ui.pen.is_some(), "the Pen still has its path");
    assert!(crate::vector_ui::pen_can_undo(&app), "and it belongs to the document as it is now");
}

/// The anchors Direct Selection holds stay selected when a save's line is written into the document.
#[test]
fn selected_anchors_stay_selected_when_the_saved_line_is_written() {
    let (mut app, _) = app(prefs::LogDestination::Metadata, prefs::LogDetail::Concise);
    saved_canvas(&mut app);
    step(&mut app, "path.set", json!({"name": "Path 1", "path": {"subpaths": [{"closed": true, "knots": [[10, 10], [60, 10], [60, 50], [10, 50]]}]}}));
    save(&mut app);
    app.sync_views();
    app.ui.selected_path = Some("Path 1".into());
    app.ui.tool = crate::state::Tool::DirectSelection;
    crate::canvas::testing::click(&mut app, [10.0, 10.0], egui::Modifiers::NONE);
    app.sync_views();
    let selected = app.ui.direct_selection.anchors.clone();
    assert!(!selected.is_empty(), "the click selected an anchor");
    let before = history(&app);
    save(&mut app);
    assert!(history(&app).len() > before.len(), "the saved line was written");
    app.sync_views();
    assert_eq!(app.ui.direct_selection.anchors, selected);
}

/// A step the user makes, and only that, is a line: what an automation request ran is not.
#[test]
fn steps_run_by_automation_write_nothing_to_the_metadata() {
    let (mut app, _) = app(prefs::LogDestination::Metadata, prefs::LogDetail::Concise);
    let doc = app.session.active().map(|st| st.doc.id);
    app.session.journal.push_as(("edit.fill".into(), json!({})), doc, None, false);
    history_log(&mut app);
    assert_eq!(history(&app), "");
    step(&mut app, "image.adjustments.invert", json!({}));
    assert_eq!(history(&app), "Invert\n");
    // Run under an automation request's gate, the engine journals it as not interactive.
    app.session.authorize = Some(|_, _| Ok(()));
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.session.authorize = None;
    history_log(&mut app);
    assert_eq!(history(&app), "Invert\n", "{:?}", app.session.journal.info());
}

/// Each step goes to the document it ran in, also when another document is opened or activated
/// before the log reads the journal.
#[test]
fn a_step_is_written_to_the_document_it_ran_in() {
    let (mut app, _) = app(prefs::LogDestination::Metadata, prefs::LogDetail::Concise);
    let first = app.session.active().unwrap().doc.id;
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("file.new", json!({"width": 2, "height": 2})).unwrap();
    let second = app.session.active().unwrap().doc.id;
    assert_ne!(first, second);
    history_log(&mut app);
    let of = |app: &PhotocraftApp, id| file_history(app.session.documents().iter().find(|d| d.doc.id == id).unwrap().doc.metadata.xmp.as_deref());
    assert_eq!(of(&app, first), "Fill\n");
    assert!(!of(&app, second).contains("Fill"), "{:?}", of(&app, second));
}

/// A session line and a parameter value with a line end or a tab stays on its own line and field.
#[test]
fn line_ends_and_tabs_in_names_and_values_are_written_as_text() {
    let (mut app, _) = app(prefs::LogDestination::Metadata, prefs::LogDetail::Detailed);
    app.session.journal.push(("file.fileInfo".into(), json!({"title": "A\r\nB\tC", "keywords": ["x\ny", "z"]})));
    history_log(&mut app);
    let text = history(&app);
    assert_eq!(text, "File Info\nFile Info\tKeywords: x\\ny, z, Title: A\\nB\\tC\n");
}

/// A command the engine and the shell give no label has no words: no internal id in the History.
#[test]
fn a_command_without_a_label_writes_no_id() {
    for detail in [prefs::LogDetail::Concise, prefs::LogDetail::Detailed] {
        let (mut app, _) = app(prefs::LogDestination::Metadata, detail);
        app.session.journal.push(("view.noSuchCommand".into(), json!({"amount": 2})));
        history_log(&mut app);
        assert_eq!(history(&app), "", "{detail:?}");
        assert!(app.session.journal.unlogged().is_empty(), "it is dealt with, not kept for every pass");
    }
}

/// Every registered export, not only Export As, is no step of its document.
#[test]
fn every_registered_export_writes_no_step() {
    let ids: Vec<&str> = photocraft_engine::command_specs().iter().map(|c| c.id).filter(|id| id.starts_with("file.export.")).collect();
    assert!(ids.len() > 3, "{ids:?}");
    for detail in [prefs::LogDetail::Concise, prefs::LogDetail::Detailed] {
        let (mut app, _) = app(prefs::LogDestination::Metadata, detail);
        for id in &ids {
            app.session.journal.push(((*id).into(), json!({"path": "/work/out"})));
        }
        history_log(&mut app);
        assert_eq!(history(&app), "", "{detail:?}");
    }
}

/// A file closed without saving and opened again starts from the History in its file, not from
/// the lines of the session it discarded.
#[test]
fn a_reopened_pcraft_file_does_not_inherit_the_lines_of_a_discarded_session() {
    let (mut app, _) = app(prefs::LogDestination::Metadata, prefs::LogDetail::Concise);
    let mut file = (*app.session.active().unwrap().doc).clone();
    file.id = photocraft_doc::DocId::fresh();
    let bytes = photocraft_io::export(&file, "pcraft", &Default::default()).unwrap().bytes;
    app.open_bytes_from("con1.pcraft", &bytes, Some("/work/folder/con1.pcraft")).unwrap();
    let id = app.session.active().unwrap().doc.id;
    history_log(&mut app);
    step(&mut app, "edit.fill", json!({"color": "#ff0000"}));
    assert!(history(&app).contains("Fill"));
    app.run("file.close", json!({})).unwrap();
    history_log(&mut app);
    app.open_bytes_from("con1.pcraft", &bytes, Some("/work/folder/con1.pcraft")).unwrap();
    assert_eq!(app.session.active().unwrap().doc.id, id);
    history_log(&mut app);
    let text = history(&app);
    assert!(!text.contains("Fill"), "{text:?}");
    assert_eq!(text.matches("opened").count(), 1, "{text:?}");
}

/// A save is written with the decision it was prepared with: the log turned on, or off, while it
/// runs neither invents its line nor drops it.
#[test]
fn a_save_applies_only_the_line_it_was_written_with() {
    for (on_at_start, expected) in [(false, 0), (true, 1)] {
        let (mut app, _) = app(prefs::LogDestination::Metadata, prefs::LogDetail::Concise);
        app.session.edit_prefs(|p| p.history_log.enabled = on_at_start);
        let (doc, revision) = {
            let d = app.session.active().unwrap();
            (d.doc.id, d.revision)
        };
        let written = app.document_to_save(SAVED_PATH, None, false, false).unwrap();
        assert_eq!(file_history(written.metadata.xmp.as_deref()).matches("saved").count(), expected);
        app.session.edit_prefs(|p| p.history_log.enabled = !on_at_start);
        app.saved(doc, revision, SAVED_PATH, &[], false);
        history_log(&mut app);
        assert_eq!(history(&app).matches("saved").count(), expected, "log on at the start: {on_at_start}");
    }
}

/// A save that failed or was cancelled leaves no record for a later completion of the same file.
#[test]
fn a_failed_save_clears_its_record() {
    let (mut app, _) = app(prefs::LogDestination::Metadata, prefs::LogDetail::Concise);
    let (doc, revision) = {
        let d = app.session.active().unwrap();
        (d.doc.id, d.revision)
    };
    app.document_to_save(SAVED_PATH, None, false, false).unwrap();
    history_log_save_ended(&mut app, doc);
    app.session.edit_prefs(|p| p.history_log.enabled = false);
    app.saved(doc, revision, SAVED_PATH, &[], false);
    history_log(&mut app);
    assert_eq!(history(&app), "");
}

/// The document a background job will apply its result to is not changed by the log: the result
/// is applied, and the steps (the job's own too) are logged after it.
#[test]
fn a_document_with_a_running_job_is_logged_after_the_job_is_applied() {
    let (mut app, _) = app(prefs::LogDestination::Metadata, prefs::LogDetail::Concise);
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    let doc = app.session.active().unwrap().doc.id;
    let started = app.session.start("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
    assert!(matches!(started, photocraft_engine::jobs::Started::Job(_)), "the blur runs in the background");
    history_log(&mut app);
    assert_eq!(history(&app), "", "the log waits for the job");
    assert!(!app.session.journal.unlogged().is_empty());
    let begun = std::time::Instant::now();
    while app.session.document_in_use(doc) {
        assert!(begun.elapsed() < std::time::Duration::from_secs(60), "the job did not end");
        let events = app.session.poll_jobs();
        assert!(events.iter().all(|e| !matches!(e.outcome, photocraft_engine::jobs::JobOutcome::Failed(_))), "the result was discarded: {events:?}");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    history_log(&mut app);
    assert_eq!(history(&app), "Fill\nGaussian Blur\n");
}

/// A job that is cancelled leaves its document as it was and no line of its own; the steps before
/// it are logged once it has ended.
#[test]
fn a_cancelled_job_writes_no_line_and_the_log_goes_on_after_it() {
    let (mut app, _) = app(prefs::LogDestination::Metadata, prefs::LogDetail::Concise);
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    let doc = app.session.active().unwrap().doc.id;
    let photocraft_engine::jobs::Started::Job(job) = app.session.start("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap() else {
        panic!("the blur runs in the background");
    };
    history_log(&mut app);
    assert_eq!(history(&app), "", "the log waits for the job");
    assert!(app.session.cancel_job(job));
    let begun = std::time::Instant::now();
    while app.session.document_in_use(doc) {
        assert!(begun.elapsed() < std::time::Duration::from_secs(60), "the job did not end");
        app.session.poll_jobs();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    history_log(&mut app);
    assert_eq!(history(&app), "Fill\n");
}

/// The steps a script runs, and the Browse call itself, are no steps the user made (as for the
/// reference application, whose scripts write nothing to the History).
#[test]
fn steps_run_by_a_script_write_nothing_to_the_metadata() {
    for detail in [prefs::LogDetail::Concise, prefs::LogDetail::Detailed] {
        let (mut app, _) = app(prefs::LogDestination::Metadata, detail);
        app.run("file.scripts.browse", json!({"steps": [["edit.fill", {"color": "#ff0000"}], ["image.adjustments.invert", {}]]})).unwrap();
        history_log(&mut app);
        assert_eq!(history(&app), "", "{detail:?}: {:?}", app.session.journal.info());
        app.run("file.scripts.browse", json!({"script": "edit.fill {\"color\": \"#00ff00\"}"})).unwrap();
        history_log(&mut app);
        assert_eq!(history(&app), "", "{detail:?}");
        assert!(app.session.journal.unlogged().is_empty(), "they are dealt with, not kept for every pass");
        // The user's own step after it is a line.
        step(&mut app, "image.adjustments.invert", json!({}));
        assert!(history(&app).starts_with("Invert\n"), "{detail:?}: {:?}", history(&app));
    }
}

/// A line held back for a document belongs to its opening: the same file closed and opened again
/// under its id is given none of it.
#[test]
fn held_lines_go_to_their_own_opening_of_a_document_id() {
    let (mut app, _) = app(prefs::LogDestination::Metadata, prefs::LogDetail::Concise);
    let mut file = (*app.session.active().unwrap().doc).clone();
    file.id = photocraft_doc::DocId::fresh();
    let bytes = photocraft_io::export(&file, "pcraft", &Default::default()).unwrap().bytes;
    app.open_bytes_from("con1.pcraft", &bytes, Some("/work/folder/con1.pcraft")).unwrap();
    let id = app.session.active().unwrap().doc.id;
    history_log(&mut app);
    let opening = (id, app.session.instance_of(id));
    app.prefs_rt.log_pending.push((opening, "Held by the first opening\n".into()));
    app.run("file.close", json!({})).unwrap();
    app.open_bytes_from("con1.pcraft", &bytes, Some("/work/folder/con1.pcraft")).unwrap();
    assert_eq!(app.session.active().unwrap().doc.id, id, "the file keeps its id");
    assert_ne!(app.session.instance_of(id), opening.1, "and is another opening");
    history_log(&mut app);
    assert!(!history(&app).contains("Held"), "{:?}", history(&app));
    assert!(app.prefs_rt.log_pending.is_empty(), "the closed session's lines are dropped, not kept for ever");
    // The opening they were made for gets them.
    let opening = (id, app.session.instance_of(id));
    app.prefs_rt.log_pending.push((opening, "Held by this opening\n".into()));
    history_log(&mut app);
    assert!(history(&app).contains("Held by this opening\n"), "{:?}", history(&app));
}

/// Starts a background blur on the active document after a fill, and leaves the fill's step in the
/// journal, which the log keeps while the job locks the document.
fn blur_running_after_a_fill(app: &mut PhotocraftApp) -> photocraft_doc::DocId {
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    let doc = app.session.active().unwrap().doc.id;
    let started = app.session.start("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
    assert!(matches!(started, photocraft_engine::jobs::Started::Job(_)), "the blur runs in the background");
    history_log(app);
    assert_eq!(history(app), "", "the log waits for the job");
    doc
}

/// Lets the blur end and its result be applied.
fn finish_the_job(app: &mut PhotocraftApp, doc: photocraft_doc::DocId) {
    let begun = std::time::Instant::now();
    while app.session.document_in_use(doc) {
        assert!(begun.elapsed() < std::time::Duration::from_secs(60), "the job did not end");
        let events = app.session.poll_jobs();
        assert!(events.iter().all(|e| !matches!(e.outcome, photocraft_engine::jobs::JobOutcome::Failed(_))), "the result was discarded: {events:?}");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// A save written while the log holds steps back for the document writes them before its saved
/// line, and the document reads as its file does once the job is through.
#[test]
fn a_save_during_a_job_writes_the_held_steps_before_its_saved_line() {
    let (mut app, _) = app(prefs::LogDestination::Metadata, prefs::LogDetail::Concise);
    let doc = blur_running_after_a_fill(&mut app);
    let revision = app.session.active().unwrap().revision;
    let written = app.document_to_save(SAVED_PATH, None, false, false).unwrap();
    let file = file_history(written.metadata.xmp.as_deref());
    let lines: Vec<&str> = file.split('\n').collect();
    assert_eq!(lines[0], "Fill", "{file:?}");
    assert_session_line(lines[1], SAVED_PATH, "saved");
    // The save finishes once the job has applied its result: the document it wrote was the one
    // the job's snapshot was taken of.
    finish_the_job(&mut app, doc);
    app.saved(doc, revision, SAVED_PATH, &[], false);
    history_log(&mut app);
    let text = history(&app);
    assert!(text.starts_with(&file), "the document keeps the order its file has: {text:?} after {file:?}");
    assert!(text.ends_with("Gaussian Blur\n"), "{text:?}");
    assert_eq!(text.matches("Fill").count(), 1, "no step twice: {text:?}");
}

/// A save that fails gives the lines it took back: they are logged, in order, and no saved line.
#[test]
fn a_failed_save_during_a_job_gives_the_held_steps_back() {
    let (mut app, _) = app(prefs::LogDestination::Metadata, prefs::LogDetail::Concise);
    let doc = blur_running_after_a_fill(&mut app);
    app.document_to_save(SAVED_PATH, None, false, false).unwrap();
    history_log_save_ended(&mut app, doc);
    finish_the_job(&mut app, doc);
    history_log(&mut app);
    assert_eq!(history(&app), "Fill\nGaussian Blur\n");
}

//! The History Log text file's line format (#25932): time-stamped session lines, tab-indented steps, Detailed's
//! parameters.

use super::*;
use crate::Services;
use photocraft_engine::Session;
use serde_json::json;
use std::cell::RefCell;
use std::rc::Rc;

type Appended = Rc<RefCell<String>>;

/// An app whose History Log writes a text file at `detail`, with everything it appends gathered in one string. With
/// `launch_logged`, the launch pass runs before the log is turned on, so later passes write no launch line.
fn app(detail: prefs::LogDetail, launch_logged: bool) -> (Box<PhotocraftApp>, Appended) {
    app_with_services(detail, launch_logged, Services::default())
}

fn app_with_services(detail: prefs::LogDetail, launch_logged: bool, services: Services) -> (Box<PhotocraftApp>, Appended) {
    let file = Appended::default();
    let sink = file.clone();
    let services = Services {
        append_text: Some(Box::new(move |_, text| {
            sink.borrow_mut().push_str(text);
            Ok(())
        })),
        import: Some(Box::new(|name: &str, bytes: &[u8], opts: &photocraft_io::ImportOptions| {
            photocraft_io::import_with_options(name, bytes, opts).map(|r| (r.document, r.warnings)).map_err(|e| e.to_string())
        })),
        ..services
    };
    let mut app = PhotocraftApp::new(Session::new(), services);
    app.background_jobs = false;
    if launch_logged {
        history_log(&mut app);
    }
    app.session.edit_prefs(|p| {
        p.history_log.enabled = true;
        p.history_log.destination = prefs::LogDestination::TextFile;
        p.history_log.file_path = "history.txt".into();
        p.history_log.detail = detail;
    });
    (app, file)
}

const ALL: [prefs::LogDetail; 3] = [prefs::LogDetail::SessionsOnly, prefs::LogDetail::Concise, prefs::LogDetail::Detailed];

const PICTURE: &str = if cfg!(windows) { r"C:\test\out\picture.psd" } else { "/test/out/picture.psd" };

/// PNG bytes of a white 4 x 3 image.
fn png() -> Vec<u8> {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 4, "height": 3, "background": "white"})).unwrap();
    photocraft_io::export(&s.active().unwrap().doc, "p.png", &Default::default()).unwrap().bytes
}

fn lines(text: &str) -> Vec<&str> {
    text.split(LOG_NL).filter(|line| !line.is_empty()).collect()
}

/// The session line whose text after the tab satisfies `what`, checked to start with a `YYYY-MM-DD HH:MM:SS` stamp.
fn session_line(text: &str, what: impl Fn(&str) -> bool) -> Option<&str> {
    lines(text).into_iter().find(|line| line.split_once('\t').is_some_and(|(stamp, rest)| !stamp.is_empty() && what(rest))).inspect(|line| {
        let (stamp, _) = line.split_once('\t').unwrap();
        assert!(chrono::NaiveDateTime::parse_from_str(stamp, "%Y-%m-%d %H:%M:%S").is_ok(), "{line:?} starts with a local time stamp");
    })
}

#[test]
fn the_launch_line_comes_first_once_at_every_level_also_without_a_document() {
    for detail in ALL {
        let (mut app, file) = app(detail, false);
        assert!(app.session.documents().is_empty());
        history_log(&mut app);
        assert!(session_line(&file.borrow(), |rest| rest == "PhotoCraft launched").is_some(), "{detail:?}: {:?}", file.borrow());
        let written = file.borrow().len();
        history_log(&mut app);
        assert_eq!(file.borrow().len(), written, "{detail:?}: launched once");
    }
}

#[test]
fn the_quit_line_follows_what_is_pending_at_every_level() {
    for detail in ALL {
        let (mut app, file) = app(detail, true);
        history_log_quit(&mut app);
        let text = file.borrow();
        let last = lines(&text).last().copied().unwrap_or_default();
        assert!(last.ends_with("\tPhotoCraft quit"), "{detail:?}: {text:?}");
        assert!(session_line(&text, |rest| rest == "PhotoCraft quit").is_some());
    }
}

#[test]
fn quit_closes_each_remaining_named_file_once() {
    for detail in ALL {
        let (mut app, file) = app(detail, true);
        let bytes = png();
        app.open_bytes("first.png", &bytes).unwrap();
        app.open_bytes("second.png", &bytes).unwrap();
        app.run("file.new", json!({"width": 4, "height": 3})).unwrap();
        history_log(&mut app);
        let before = file.borrow().len();
        app.open_bytes("last.png", &bytes).unwrap();
        app.run("file.close", json!({})).unwrap();
        history_log_quit(&mut app);
        let log = file.borrow();
        let tail = &log[before..];
        assert_eq!(session_texts(tail), ["File last.png opened", "File last.png closed", "File first.png closed", "File second.png closed", "PhotoCraft quit"]);
        assert_eq!(lines(tail).iter().filter(|line| **line == "\t\tClose").count(), if matches!(detail, prefs::LogDetail::Detailed) { 3 } else { 0 });
        assert_eq!(app.session.documents().len(), 3);
    }
}

#[test]
fn opened_and_closed_files_get_session_lines_at_every_level() {
    for detail in ALL {
        let (mut app, file) = app(detail, true);
        app.open_bytes_from("photo.png", &png(), Some("/test/photo.png")).unwrap();
        history_log(&mut app);
        assert!(session_line(&file.borrow(), |rest| rest == "File photo.png opened").is_some(), "{detail:?}: {:?}", file.borrow());
        app.run("file.close", json!({})).unwrap();
        assert!(app.session.documents().is_empty(), "a clean document closes without asking");
        history_log(&mut app);
        let text = file.borrow();
        assert!(session_line(&text, |rest| rest == "File photo.png closed").is_some(), "{detail:?}: {text:?}");
        // The Open and Close commands write no step line of their own.
        assert!(!lines(&text).iter().any(|line| matches!(*line, "\tOpen" | "\tClose")), "{detail:?}: {text:?}");
        drop(text);
        // A file that came as bytes, with no path, is opened under the name it came with.
        app.open_bytes("dropped.png", &png()).unwrap();
        history_log(&mut app);
        assert!(session_line(&file.borrow(), |rest| rest == "File dropped.png opened").is_some(), "{detail:?}: {:?}", file.borrow());
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_relative_native_save_expands_only_the_log_path() {
    let (mut app, file) = app(prefs::LogDetail::SessionsOnly, true);
    app.services.export = Some(Box::new(|_, _, _| Ok((Vec::new(), Vec::new()))));
    app.services.write = Some(Box::new(|path, _| {
        assert_eq!(path, "album.pcraft");
        Ok(())
    }));
    app.run("file.new", json!({"width": 4, "height": 3})).unwrap();
    app.save_as(Some("album.pcraft".into())).unwrap();
    history_log(&mut app);
    assert_eq!(app.session.active().unwrap().path.as_deref(), Some("album.pcraft"));
    let expected = std::env::current_dir().unwrap().join("album.pcraft");
    let path = expected.to_str().unwrap_or("album.pcraft");
    assert!(session_texts(&file.borrow()) == [format!("File {path} saved")]);
}

#[test]
fn an_automation_save_uses_only_the_reported_location() {
    let (mut app, file) = app(prefs::LogDetail::SessionsOnly, true);
    app.run("file.new", json!({"width": 4, "height": 3})).unwrap();
    app.services.export = Some(Box::new(|_, _, _| Ok((Vec::new(), Vec::new()))));
    app.services.automation_write = Some(Box::new(|_, _| Ok(())));
    app.services.automation_write_location = Some(Box::new(|path| (path == "alias.psd").then(|| PICTURE.to_owned())));
    app.save_automation(Some("unlocated.psd".into())).unwrap();
    history_log(&mut app);
    assert!(app.session.active().unwrap().path.is_none());
    assert!(file.borrow().is_empty());
    app.save_automation(Some("alias.psd".into())).unwrap();
    history_log_quit(&mut app);
    assert_eq!(session_texts(&file.borrow()), [format!("File {PICTURE} saved"), "File picture.psd closed".to_owned(), "PhotoCraft quit".to_owned()]);
}

#[test]
fn a_save_writes_the_full_path_and_detailed_adds_the_event() {
    for detail in ALL {
        let (mut app, file) = app(detail, true);
        app.run("file.new", json!({"width": 4, "height": 3})).unwrap();
        history_log(&mut app);
        let before = file.borrow().len();
        // A view change keeps the clean document clean by moving its saved revision: that is no save.
        let st = app.session.active_mut().unwrap();
        st.saved_revision = st.revision;
        app.run("layer.selectTop", json!({})).unwrap();
        history_log(&mut app);
        assert!(session_line(&file.borrow()[before..], |rest| rest.ends_with(" saved")).is_none(), "{detail:?}: {:?}", file.borrow());
        // The written save, as the save paths report it.
        let (doc, revision) = app.session.active().map(|d| (d.doc.id, d.revision)).unwrap();
        app.saved(doc, revision, PICTURE, &[], false);
        history_log(&mut app);
        let text = file.borrow()[before..].to_string();
        assert!(session_line(&text, |rest| rest == format!("File {PICTURE} saved")).is_some(), "{detail:?}: {text:?}");
        let event = lines(&text).contains(&"\t\tSave");
        assert_eq!(event, matches!(detail, prefs::LogDetail::Detailed), "{detail:?}: {text:?}");
    }
}

#[test]
fn concise_writes_one_tabbed_line_per_step_in_order_and_sessions_only_none() {
    for detail in [prefs::LogDetail::Concise, prefs::LogDetail::SessionsOnly] {
        let (mut app, file) = app(detail, true);
        app.run("file.new", json!({"width": 4, "height": 3})).unwrap();
        history_log(&mut app);
        let before = file.borrow().len();
        app.run("image.adjustments.invert", json!({})).unwrap();
        app.run("image.adjustments.desaturate", json!({})).unwrap();
        history_log(&mut app);
        let text = file.borrow()[before..].to_string();
        let steps: Vec<&str> = lines(&text).into_iter().filter(|line| line.starts_with('\t')).collect();
        match detail {
            prefs::LogDetail::Concise => assert_eq!(steps, ["\tInvert", "\tDesaturate"], "{text:?}"),
            _ => assert!(text.is_empty(), "{text:?}"),
        }
    }
}

#[test]
fn detailed_writes_the_step_its_name_again_and_readable_parameters_never_the_id_or_json() {
    let (mut app, file) = app(prefs::LogDetail::Detailed, true);
    app.run("file.new", json!({"width": 4, "height": 3})).unwrap();
    history_log(&mut app);
    let before = file.borrow().len();
    app.run("filter.blur.gaussianBlur", json!({"radius": 1})).unwrap();
    history_log(&mut app);
    let text = file.borrow()[before..].to_string();
    let got = lines(&text);
    let at = got.iter().position(|line| *line == "\tGaussian Blur").unwrap_or_else(|| panic!("the step line: {text:?}"));
    assert_eq!(got.get(at + 1), Some(&"\t\tGaussian Blur"), "{text:?}");
    assert_eq!(got.get(at + 2), Some(&"\t\t\tRadius: 1 pixels"), "{text:?}");
    assert!(!text.contains("filter.blur.gaussianBlur") && !text.contains("\"radius\""), "{text:?}");
    // A parameter whose command names its unit is written with it, `px` in words.
    app.run("select.all", json!({})).unwrap();
    history_log(&mut app);
    let before = file.borrow().len();
    app.run("select.toWorkPath", json!({"tolerance": 2})).unwrap();
    history_log(&mut app);
    let text = file.borrow()[before..].to_string();
    assert!(lines(&text).contains(&"\t\t\tTolerance: 2 pixels"), "{text:?}");
}

/// The lines after the tab of every session line in `text`, in order.
fn session_texts(text: &str) -> Vec<&str> {
    lines(text).into_iter().filter_map(|line| line.split_once('\t').filter(|(stamp, _)| !stamp.is_empty()).map(|(_, rest)| rest)).collect()
}

#[test]
fn a_document_with_no_file_gets_no_closed_line_until_it_is_saved() {
    let (mut app, file) = app(prefs::LogDetail::SessionsOnly, true);
    app.run("file.new", json!({"width": 4, "height": 3})).unwrap();
    history_log(&mut app);
    app.run("file.close", json!({})).unwrap();
    history_log(&mut app);
    assert!(file.borrow().is_empty(), "neither opened nor closed: {:?}", file.borrow());
    // Saved and closed with no pass between: the closed line names the file it was saved to, not the old name.
    app.run("file.new", json!({"width": 4, "height": 3})).unwrap();
    history_log(&mut app);
    let (doc, revision) = app.session.active().map(|d| (d.doc.id, d.revision)).unwrap();
    app.saved(doc, revision, PICTURE, &[], false);
    app.run("file.close", json!({})).unwrap();
    assert!(app.session.documents().is_empty());
    history_log(&mut app);
    assert_eq!(session_texts(&file.borrow()), [format!("File {PICTURE} saved"), "File picture.psd closed".to_owned()]);
}

#[test]
fn a_direct_path_change_while_logging_is_off_names_the_next_close() {
    let (mut app, file) = app(prefs::LogDetail::SessionsOnly, true);
    app.session.edit_prefs(|p| p.history_log.enabled = false);
    app.open_bytes("original.png", &png()).unwrap();
    history_log(&mut app);
    let generation = app.session.documents_generation();
    app.session.active_mut().unwrap().path = Some("renamed.psd".into());
    assert_eq!(app.session.documents_generation(), generation);
    history_log(&mut app);
    app.session.edit_prefs(|p| p.history_log.enabled = true);
    history_log(&mut app);
    assert!(file.borrow().is_empty());
    app.run("file.close", json!({})).unwrap();
    history_log(&mut app);
    assert_eq!(session_texts(&file.borrow()), ["File renamed.psd closed"]);
}

#[test]
fn a_file_opened_and_closed_between_two_passes_gets_both_lines() {
    let (mut app, file) = app(prefs::LogDetail::SessionsOnly, true);
    app.open_bytes_from("photo.png", &png(), Some("/test/photo.png")).unwrap();
    app.run("file.close", json!({})).unwrap();
    assert!(app.session.documents().is_empty());
    history_log(&mut app);
    assert_eq!(session_texts(&file.borrow()), ["File photo.png opened", "File photo.png closed"]);
}

#[test]
fn a_template_opened_from_disk_is_opened_and_closed_under_its_file_name() {
    let (mut app, file) = app(prefs::LogDetail::SessionsOnly, true);
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 4, "height": 3, "background": "white"})).unwrap();
    let bytes = photocraft_io::export(&s.active().unwrap().doc, "card.psd", &Default::default()).unwrap().bytes;
    app.open_bytes_from("card.psdt", &bytes, Some("/test/card.psdt")).unwrap();
    assert!(app.session.active().unwrap().path.is_none(), "a template is not the document's file");
    history_log(&mut app);
    app.run("file.close", json!({})).unwrap();
    history_log(&mut app);
    assert_eq!(session_texts(&file.borrow()), ["File card.psdt opened", "File card.psdt closed"]);
}

#[test]
fn shell_steps_use_their_menu_labels() {
    let steps = [(crate::export_dialog::COMMAND.to_owned(), json!({}))];
    let events = [(0, LogEvent::Step("file.saveAs".into(), json!({})))];
    assert_eq!(lines(&log_text("", prefs::LogDetail::Concise, &steps, &events, LOG_NL)), ["\tSave As", "\tExport As"]);
    assert_eq!(lines(&log_text("", prefs::LogDetail::Detailed, &steps, &events, LOG_NL)), ["\tSave As", "\t\tSave As", "\tExport As", "\t\tExport As"]);
}

#[test]
fn save_a_copy_keeps_its_step_line() {
    let (mut app, file) = app(prefs::LogDetail::Concise, true);
    app.run("file.new", json!({"width": 4, "height": 3})).unwrap();
    history_log(&mut app);
    app.session.journal.push(("file.saveACopy".into(), json!({})));
    history_log(&mut app);
    let text = file.borrow();
    assert_eq!(lines(&text).len(), 1, "{text:?}");
    assert!(lines(&text)[0].starts_with('\t'), "{text:?}");
}

#[test]
fn session_lines_and_steps_are_written_in_the_order_they_happened() {
    let (mut app, file) = app(prefs::LogDetail::Concise, true);
    app.run("file.new", json!({"width": 4, "height": 3})).unwrap();
    history_log(&mut app);
    app.run("image.adjustments.invert", json!({})).unwrap();
    let (doc, revision) = app.session.active().map(|d| (d.doc.id, d.revision)).unwrap();
    app.saved(doc, revision, PICTURE, &[], false);
    app.run("image.adjustments.desaturate", json!({})).unwrap();
    history_log(&mut app);
    let text = file.borrow();
    let got = lines(&text);
    let at = |what: &str| got.iter().position(|line| line.ends_with(what)).unwrap_or_else(|| panic!("{what}: {text:?}"));
    assert!(at("\tInvert") < at(" saved") && at(" saved") < at("\tDesaturate"), "{text:?}");
}

#[test]
fn detailed_parameters_stay_on_one_indented_line_each_without_json_or_rounding() {
    let (mut app, file) = app(prefs::LogDetail::Detailed, true);
    app.run("file.new", json!({"width": 4, "height": 3})).unwrap();
    history_log(&mut app);
    let params = json!({
        "points": [[1, 2], [3, 4]],
        "seed": u64::MAX,
        "text": "first\nsecond\r\n2026-01-01 00:00:00\tFile a.psd saved",
        "options": {"antiAlias": true, "feather": 0.5},
    });
    app.session.journal.push(("select.lasso".into(), params));
    history_log(&mut app);
    let text = file.borrow();
    let got = lines(&text);
    assert!(got.iter().all(|line| line.starts_with('\t')), "every line belongs to the step: {text:?}");
    let parameters: Vec<&str> = got.iter().filter_map(|line| line.strip_prefix("\t\t\t")).collect();
    assert_eq!(parameters.len(), 4, "one line per parameter: {text:?}");
    assert!(!parameters.iter().any(|line| line.contains(['[', '{', '"', '\t', '\r', '\n'])), "{text:?}");
    assert!(text.contains(&u64::MAX.to_string()), "{text:?}");
    for part in ["first", "second", "Anti alias", "0.5"] {
        assert!(text.contains(part), "{part}: {text:?}");
    }
}

#[test]
fn a_file_name_with_a_line_break_stays_on_its_session_line() {
    let (mut app, file) = app(prefs::LogDetail::SessionsOnly, true);
    app.open_bytes("a\n2026-01-01 00:00:00\tPhotoCraft quit.png", &png()).unwrap();
    history_log(&mut app);
    let text = file.borrow();
    assert_eq!(lines(&text).len(), 1, "{text:?}");
    assert_eq!(session_texts(&text).len(), 1, "{text:?}");
}

#[test]
fn a_template_opened_from_bytes_is_opened_and_closed_under_its_file_name() {
    let (mut app, file) = app(prefs::LogDetail::SessionsOnly, true);
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 4, "height": 3, "background": "white"})).unwrap();
    let bytes = photocraft_io::export(&s.active().unwrap().doc, "card.psd", &Default::default()).unwrap().bytes;
    app.open_bytes("card.psdt", &bytes).unwrap();
    assert_ne!(app.session.active().unwrap().doc.name, "card.psdt", "the template opens as an untitled document");
    history_log(&mut app);
    app.run("file.close", json!({})).unwrap();
    history_log(&mut app);
    assert_eq!(session_texts(&file.borrow()), ["File card.psdt opened", "File card.psdt closed"]);
}

#[test]
fn a_file_opened_by_automation_gets_its_lines_also_when_closed_before_the_next_pass() {
    let (mut app, file) = app(prefs::LogDetail::SessionsOnly, true);
    app.open_automation_bytes("auto.png", &png()).unwrap();
    assert!(app.session.active().unwrap().path.is_none(), "the automation import records no file");
    app.run("file.close", json!({})).unwrap();
    assert!(app.session.documents().is_empty());
    history_log(&mut app);
    assert_eq!(session_texts(&file.borrow()), ["File auto.png opened", "File auto.png closed"]);
}

#[test]
fn a_directory_pcraft_opened_by_automation_gets_its_opened_and_closed_lines() {
    use crate::control::{ControlRequest, Reply, handle};
    let services = Services {
        automation_open_pcraft: Some(Box::new(|_| {
            let doc =
                photocraft_doc::Document::new("Native", photocraft_doc::Size::new(16, 12), photocraft_doc::ColorMode::Rgb, photocraft_doc::SampleType::U8);
            Ok(Some(("native.pcraft".to_string(), doc)))
        })),
        ..Services::default()
    };
    let (mut app, file) = app_with_services(prefs::LogDetail::SessionsOnly, true, services);
    let ctx = app.ctx().clone();
    let (request, _rx) = ControlRequest::new("app.open", json!({"path": "native.pcraft"}));
    assert!(matches!(handle(&mut app, &ctx, &request), Reply::Done(reply) if reply["ok"] == true));
    assert!(app.session.active().unwrap().path.is_none(), "the directory open records no file");
    app.run("file.close", json!({})).unwrap();
    assert!(app.session.documents().is_empty());
    history_log(&mut app);
    assert_eq!(session_texts(&file.borrow()), ["File native.pcraft opened", "File native.pcraft closed"]);
}

#[test]
fn a_save_as_that_writes_a_copy_keeps_its_step_line_and_gets_no_saved_line() {
    let (mut app, file) = app(prefs::LogDetail::Concise, true);
    app.run("file.new", json!({"width": 4, "height": 3})).unwrap();
    history_log(&mut app);
    let (doc, revision) = app.session.active().map(|d| (d.doc.id, d.revision)).unwrap();
    // The save paths report the written file, then journal the step.
    app.saved(doc, revision, "/test/out/flat.png", &[], true);
    app.session.journal.push(("file.saveAs".into(), json!({"path": "/test/out/flat.png"})));
    history_log(&mut app);
    let copy = file.borrow().clone();
    assert_eq!(lines(&copy).len(), 1, "{copy:?}");
    assert!(lines(&copy)[0].starts_with('\t'), "a step line, not a session line: {copy:?}");
    // The same step of a save the document moved to is the saved line alone.
    app.saved(doc, revision, PICTURE, &[], false);
    app.session.journal.push(("file.saveAs".into(), json!({"path": PICTURE})));
    history_log(&mut app);
    let text = file.borrow()[copy.len()..].to_string();
    assert_eq!(session_texts(&text), [format!("File {PICTURE} saved")], "{text:?}");
    assert_eq!(lines(&text).len(), 1, "{text:?}");
}

#[test]
fn a_closed_line_comes_before_the_steps_that_follow_the_close() {
    let (mut app, file) = app(prefs::LogDetail::Concise, true);
    app.open_bytes_from("photo.png", &png(), Some("/test/photo.png")).unwrap();
    app.run("file.new", json!({"width": 4, "height": 3})).unwrap();
    history_log(&mut app);
    let photo = app.session.documents().iter().position(|d| d.path.is_some()).unwrap();
    app.run("file.close", json!({"document": photo})).unwrap();
    assert_eq!(app.session.documents().len(), 1);
    app.run("image.adjustments.invert", json!({})).unwrap();
    history_log(&mut app);
    let text = file.borrow();
    let got = lines(&text);
    let at = |what: &str| got.iter().position(|line| line.ends_with(what)).unwrap_or_else(|| panic!("{what}: {text:?}"));
    assert!(at("photo.png closed") < at("\tInvert"), "{text:?}");
    assert_eq!(session_texts(&text).iter().filter(|line| line.ends_with(" closed")).count(), 1, "closed once: {text:?}");
}

/// PSD bytes of a 4 x 3 image; tagged with a profile that is not the working space when `tagged`.
fn psd(tagged: bool) -> Vec<u8> {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 4, "height": 3, "background": "white"})).unwrap();
    let mut doc = (*s.active().unwrap().doc).clone();
    if tagged {
        doc.icc_profile = Some(craft::cms::Builtin::from_id("adobe-rgb-compat").unwrap().profile().to_bytes());
    }
    photocraft_io::export(&doc, "card.psd", &Default::default()).unwrap().bytes
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn an_automation_template_uses_the_name_from_the_reader() {
    let (mut app, file) = app(prefs::LogDetail::SessionsOnly, true);
    let bytes = psd(false);
    app.services.automation_read = Some(Box::new(move |_| Ok(crate::AutomationReadResult { name: "card.psdt".into(), bytes: bytes.clone(), save_path: None })));
    let ctx = app.ctx().clone();
    let (req, _rx) = crate::ControlRequest::new("app.open", json!({"path": "alias.psdt"}));
    assert!(matches!(crate::control::handle(&mut app, &ctx, &req), crate::control::Reply::Done(reply) if reply["ok"] == true));
    let st = app.session.active().unwrap();
    assert!(st.path.is_none());
    assert_ne!(st.doc.name, "card.psdt");
    app.run("file.close", json!({})).unwrap();
    history_log(&mut app);
    assert_eq!(session_texts(&file.borrow()), ["File card.psdt opened", "File card.psdt closed"]);
}

#[test]
fn a_template_opened_from_bytes_by_the_open_job_is_logged_under_its_file_name() {
    let (mut app, file) = app(prefs::LogDetail::SessionsOnly, true);
    // The path a drop takes with background jobs on; here the job finishes at once.
    crate::jobs_ui::start_open(&mut app, "card.psdt", None, crate::jobs_ui::bytes(&psd(false)), None, None).unwrap();
    assert_ne!(app.session.active().unwrap().doc.name, "card.psdt", "the template opens as an untitled document");
    history_log(&mut app);
    assert_eq!(session_texts(&file.borrow()), ["File card.psdt opened"]);
}

#[test]
fn templates_waiting_at_the_profile_prompt_are_each_logged_under_their_own_file_name() {
    let (mut app, file) = app(prefs::LogDetail::SessionsOnly, true);
    app.run("edit.colorSettings", json!({"askOnMismatch": true, "policyRgb": "preserve"})).unwrap();
    let bytes = psd(true);
    app.open_bytes("a.psdt", &bytes).unwrap();
    app.open_bytes("b.psdt", &bytes).unwrap();
    assert_eq!(app.held_opens.len(), 2, "both templates wait for their answer");
    crate::open_prompt::answer(&mut app, Some("useEmbedded")).unwrap();
    crate::open_prompt::answer(&mut app, Some("useEmbedded")).unwrap();
    history_log(&mut app);
    assert_eq!(session_texts(&file.borrow()), ["File a.psdt opened", "File b.psdt opened"]);
}

#[test]
fn a_template_cancelled_at_the_profile_prompt_gives_its_file_name_to_no_later_open() {
    let (mut app, file) = app(prefs::LogDetail::SessionsOnly, true);
    app.run("edit.colorSettings", json!({"askOnMismatch": true, "policyRgb": "preserve"})).unwrap();
    app.open_bytes("card.psdt", &psd(true)).unwrap();
    let waiting = app.held_opens.front().map(|held| held.name.clone()).expect("the template waits for its answer");
    crate::open_prompt::answer(&mut app, None).unwrap();
    // A file that happens to carry the name the cancelled template had reserved.
    app.open_bytes(&waiting, &png()).unwrap();
    // No frame has run to take the cancelled prompt down, so the file queued behind it: let it through.
    if !app.held_opens.is_empty() {
        crate::open_prompt::answer(&mut app, Some("useEmbedded")).unwrap();
    }
    history_log(&mut app);
    assert_eq!(session_texts(&file.borrow()), [format!("File {waiting} opened")]);
}

#[test]
fn a_save_a_copy_does_not_bring_back_the_line_of_an_earlier_save_as() {
    let (mut app, file) = app(prefs::LogDetail::Concise, true);
    app.run("file.new", json!({"width": 4, "height": 3})).unwrap();
    let (doc, revision) = app.session.active().map(|d| (d.doc.id, d.revision)).unwrap();
    // A Save As that kept the document's name records its folder, not its path.
    app.saved(doc, revision, PICTURE, &[], false);
    app.session.journal.push(("file.saveAs".into(), json!({"folder": "/test/out", "extension": "psd"})));
    history_log(&mut app);
    let before = file.borrow().len();
    app.saved(doc, revision, "/test/out/copy.jpg", &[], true);
    app.session.journal.push(("file.saveACopy".into(), json!({"path": "/test/out/copy.jpg"})));
    history_log(&mut app);
    let text = file.borrow()[before..].to_string();
    assert_eq!(lines(&text).len(), 1, "the Save a Copy step alone: {text:?}");
    assert!(lines(&text)[0].starts_with('\t'), "{text:?}");
}

/// A background Save As that writes a copy, through the save job: the log passes and steps of another document that
/// run while the file is written, and another document's Save after them, leave the copy's step line where the
/// command ran.
#[test]
fn a_background_save_as_that_writes_a_copy_keeps_its_place_among_the_steps() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let (mut app, file) = app(prefs::LogDetail::Concise, true);
    let release = Arc::new(AtomicBool::new(false));
    app.services.save_file = Some({
        let release = release.clone();
        Arc::new(move |_: &photocraft_doc::Document, _: &str, _: &crate::ExportSettings, _: &crate::jobs_ui::SaveCtl| {
            while !release.load(Ordering::Acquire) {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            Ok(Vec::new())
        }) as crate::SaveFileFn
    });
    let ctx = app.ctx().clone();
    app.run("file.new", json!({"width": 4, "height": 3})).unwrap();
    let (other, revision) = app.session.active().map(|d| (d.doc.id, d.revision)).unwrap();
    app.run("file.new", json!({"width": 4, "height": 3})).unwrap();
    history_log(&mut app);
    let before = file.borrow().len();
    // As Save As does: the write starts, then the step is journaled.
    app.background_jobs = true;
    app.write_document("/test/out/flat.png".into(), &crate::ExportSettings::default(), true).unwrap();
    app.session.journal.push(("file.saveAs".into(), json!({"path": "/test/out/flat.png"})));
    assert!(app.saving(), "the copy is being written");
    app.background_jobs = false;
    history_log(&mut app);
    // While the file is written, the other document is edited and saved.
    let index = app.session.documents().iter().position(|d| d.doc.id == other).unwrap();
    app.session.set_active(index);
    app.run("image.adjustments.invert", json!({})).unwrap();
    let path = if cfg!(windows) { r"C:\test\out\other.psd" } else { "/test/out/other.psd" };
    app.saved(other, revision, path, &[], false);
    app.session.journal.push(("file.save".into(), json!({})));
    release.store(true, Ordering::Release);
    for _ in 0..2000 {
        if !app.saving() {
            break;
        }
        crate::jobs_ui::tick(&mut app, &ctx);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(!app.saving(), "the copy was written");
    history_log(&mut app);
    let text = file.borrow()[before..].to_string();
    assert_eq!(session_texts(&text), [format!("File {path} saved")], "{text:?}");
    let steps: Vec<_> = lines(&text).into_iter().filter(|line| line.starts_with('\t')).collect();
    assert_eq!(steps, ["\tSave As", "\tInvert"], "the copy's Save As step, once, before the step that followed it: {text:?}");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn save_all_keeps_the_discard_layers_copy_in_the_log_but_not_the_recording() {
    use craft::host::{Picked, ScriptedFiles};
    use craft::ui::dialog::StackDialog as _;
    use craft::ui::patterns::form_dialogs::HostedFormatOptions;
    use photocraft_engine::actions_cmds::ActionsExt;

    let services = Services {
        files: Some(std::sync::Arc::new(ScriptedFiles::answering([Picked::Paths(vec!["copy.tif".into()])]))),
        export: Some(Box::new(|_, _, _| Ok((Vec::new(), Vec::new())))),
        write: Some(Box::new(|_, _| Ok(()))),
        ..Default::default()
    };
    let (mut app, file) = app_with_services(prefs::LogDetail::Detailed, true, services);
    app.run("file.new", json!({"width": 4, "height": 3})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("actions.record", json!({"name": "Saves"})).unwrap();
    let ctx = app.ctx().clone();
    crate::dialogs::save_all::start(&mut app, &ctx).unwrap();
    app.poll_file_dialog();
    let dialog = app.framework.dialogs.get::<HostedFormatOptions>().unwrap().id();
    app.framework.dialogs.set_json_field(&ctx, dialog, "discardLayers", json!(true)).unwrap();
    history_log(&mut app);
    let before = file.borrow().len();
    let at = app.session.journal.len();
    crate::dialogs::confirm(&mut app, &ctx, dialog).unwrap();
    assert_eq!(app.session.journal.len(), at);
    assert!(app.session.active().unwrap().is_dirty());
    assert!(app.session.active().unwrap().path.is_none());
    // This save reuses the copy's journal slot before the log reads it.
    app.save_as(Some(PICTURE.into())).unwrap();
    assert_eq!(app.session.journal[at].0, "file.saveAs");
    history_log(&mut app);
    history_log(&mut app);
    let log = file.borrow();
    let tail = &log[before..];
    let got = lines(tail);
    assert_eq!(got.first(), Some(&"\tSave As"));
    assert_eq!(got.iter().filter(|line| **line == "\tSave As").count(), 1);
    assert!(got.contains(&"\t\t\tTiff layers: false"));
    assert_eq!(session_texts(tail), [format!("File {PICTURE} saved")]);
    assert_eq!(got.last(), Some(&"\t\tSave"));
    app.run("actions.stop", json!({})).unwrap();
    let action = app.session.actions().list.actions().iter().find(|a| a.name == "Saves").unwrap();
    let saves: Vec<_> = action.steps.iter().filter(|s| matches!(s.command.as_str(), "file.save" | "file.saveAs")).collect();
    assert_eq!(saves.len(), 1);
    assert!(saves[0].params.get("tiffLayers").is_none());
}

/// An automation save journals no step: a copy it writes gives no line to a Save As journaled after it.
#[test]
fn an_automation_copy_gives_no_step_line_to_the_save_as_that_follows_it() {
    let (mut app, file) = app(prefs::LogDetail::Concise, true);
    app.run("file.new", json!({"width": 4, "height": 3})).unwrap();
    let (doc, revision) = app.session.active().map(|d| (d.doc.id, d.revision)).unwrap();
    history_log(&mut app);
    let before = file.borrow().len();
    app.saved_automation(doc, revision, "flat.png", Some("/write-root/flat.png"), &[], true);
    // A Save As the document moves to: the saved line alone.
    app.saved(doc, revision, PICTURE, &[], false);
    app.session.journal.push(("file.saveAs".into(), json!({"path": PICTURE})));
    history_log(&mut app);
    let text = file.borrow()[before..].to_string();
    assert_eq!(lines(&text).len(), 1, "{text:?}");
    assert_eq!(session_texts(&text), [format!("File {PICTURE} saved")], "{text:?}");
}

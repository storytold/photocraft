//! Which answers to a colour profile question leave the opened document modified, so that closing
//! asks to save (#30907): a conversion under Preserve Embedded Profiles, and the working space
//! assigned to a file without a profile. The other answers, and a silent open, do not. Nothing here needs the
//! window (`profile_open_tests` draws the question), so the app runs without one.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use craft::color_ui::ui::ProfileMismatchDialog;
use photocraft_doc::{Color, ColorMode, Document, SampleType, Size};
use photocraft_engine::Session;
use photocraft_engine::color_cmds::ColorExt;
use serde_json::{Value, json};

use crate::profile_open_tests::adobe_png;
use crate::{PhotocraftApp, Services};

/// The app without its window, asking about a profile that differs from the working space.
fn windowless(background: bool) -> Box<PhotocraftApp> {
    let import: crate::ImportFn =
        Box::new(|name, bytes, opts| photocraft_io::import_with_options(name, bytes, opts).map(|r| (r.document, r.warnings)).map_err(|e| e.to_string()));
    let mut app = PhotocraftApp::new(Session::new(), Services { import: Some(import), ..Default::default() });
    app.background_jobs = background;
    settings(&mut app, json!({"askOnMismatch": true, "policyRgb": "preserve"}));
    app
}

/// Applies finished jobs as each frame does, until no open and no job is left.
fn settle(app: &mut PhotocraftApp) {
    let (ctx, started) = (app.ctx().clone(), Instant::now());
    loop {
        crate::jobs_ui::tick(app, &ctx);
        if app.jobs.opens.is_empty() && app.session.jobs().is_empty() {
            crate::jobs_ui::tick(app, &ctx);
            return;
        }
        assert!(started.elapsed() < Duration::from_secs(30), "the jobs did not finish");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Answers the profile question with OK on `action`, for the files still waiting too when `remember`.
fn answer_with(app: &mut PhotocraftApp, action: &str, remember: bool) {
    let ctx = app.ctx().clone();
    assert!(app.framework.dialogs.is_open::<ProfileMismatchDialog>(), "the question is up");
    let id = app.framework.dialogs.stack().top().unwrap();
    app.framework.dialogs.set_json_field(&ctx, id, "action", json!(action)).unwrap();
    if remember {
        app.framework.dialogs.set_json_field(&ctx, id, "remember", json!(true)).unwrap();
    }
    crate::dialogs::confirm(app, &ctx, id).expect("OK answers the question");
    settle(app);
}

fn profile(app: &PhotocraftApp) -> Option<String> {
    let doc = &app.session.active().unwrap().doc;
    doc.icc_profile.as_ref().map(|b| photocraft_engine::color_cmds::profile_from_bytes(b).unwrap().description.clone())
}

/// A BMP, which holds no profile (a PNG of an untagged document says it is sRGB).
fn untagged_bmp() -> Vec<u8> {
    let d = Document::with_background("t", Size::new(8, 8), ColorMode::Rgb, SampleType::U8, Color::rgba(0.2, 0.6, 0.9, 1.0));
    photocraft_io::export(&d, "t.bmp", &Default::default()).unwrap().bytes
}

fn settings(app: &mut PhotocraftApp, v: Value) {
    app.run("edit.colorSettings", v).unwrap();
}

/// Opens a file with or without a profile and gives `answer` in the profile dialog, or expects no question with `None`.
fn opened(app: &mut PhotocraftApp, tagged: bool, answer: Option<&str>) {
    let (path, bytes) = if tagged { ("/pics/a.png", adobe_png()) } else { ("/pics/a.bmp", untagged_bmp()) };
    app.open_file(path, &bytes).unwrap();
    settle(app);
    if let Some(answer) = answer {
        assert!(app.session.documents().is_empty(), "held for the question");
        answer_with(app, answer, false);
    }
    assert!(app.framework.dialogs.is_empty(), "no question left");
    assert_eq!(app.session.documents().len(), 1, "opened");
}

/// Closes the document as File › Close does: whether it asks first.
fn close_asks(app: &mut PhotocraftApp) -> bool {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, "file.close", json!({})).unwrap();
    settle(app);
    let asks = app.discard.is_some();
    assert_eq!(app.session.documents().len(), usize::from(asks), "a document that asks stays open");
    asks
}

/// Closes a document that asked without saving it, so the next case starts with none.
fn discard(app: &mut PhotocraftApp) {
    app.discard = None;
    app.run("file.close", json!({})).unwrap();
    assert!(app.session.documents().is_empty());
}

#[test]
fn an_answer_that_changes_the_file_makes_closing_ask() {
    for background in [false, true] {
        let mut app = windowless(background);
        for (policy, tagged, answer) in [("preserve", true, "convertToWorking"), ("preserve", false, "assignWorking"), ("off", false, "assignWorking")] {
            settings(&mut app, json!({"policyRgb": policy, "askOnMismatch": true, "askOnMissing": true}));
            opened(&mut app, tagged, Some(answer));
            let case = format!("background {background}, policy {policy}: {answer}");
            let st = app.session.active().unwrap();
            assert!(st.is_dirty(), "{case}");
            assert_eq!(st.history.entries().len(), 1, "{case}: the answer is no step of its own");
            assert!(close_asks(&mut app), "{case}: closing asks to save");
            discard(&mut app);
        }
    }
}

#[test]
fn other_answers_and_silent_opens_leave_the_file_unmodified() {
    for background in [false, true] {
        let mut app = windowless(background);
        for (policy, tagged, answer) in [
            ("preserve", true, "useEmbedded"),
            ("off", true, "useEmbedded"),
            ("convert", true, "useEmbedded"),
            ("convert", true, "convertToWorking"),
            ("off", true, "discard"),
            ("preserve", false, "leaveAsIs"),
            // Not measured in the reference application: unmodified, as before #30907.
            ("off", true, "convertToWorking"),
            ("preserve", true, "discard"),
            ("convert", true, "discard"),
        ] {
            settings(&mut app, json!({"policyRgb": policy, "askOnMismatch": true, "askOnMissing": true}));
            opened(&mut app, tagged, Some(answer));
            let case = format!("background {background}, policy {policy}: {answer}");
            assert!(!app.session.active().unwrap().is_dirty(), "{case}");
            assert!(!close_asks(&mut app), "{case}: closes without a question");
        }
        // No question at all: the policy alone converts, discards or assigns.
        for policy in ["preserve", "off", "convert"] {
            for tagged in [true, false] {
                settings(&mut app, json!({"policyRgb": policy, "askOnMismatch": false, "askOnMissing": false, "workingRgb": "display-p3"}));
                opened(&mut app, tagged, None);
                assert!(!close_asks(&mut app), "background {background}, policy {policy}, tagged {tagged}: a silent open");
            }
        }
    }
}

/// With "Remember this choice" the files asked about before the choice are answered by it; a file
/// opened later only follows the new policy.
#[test]
fn a_remembered_answer_changes_the_waiting_files_and_not_the_later_ones() {
    let mut app = windowless(false);
    for name in ["a.png", "b.png"] {
        app.open_file(&format!("/pics/{name}"), &adobe_png()).unwrap();
    }
    settle(&mut app);
    answer_with(&mut app, "convertToWorking", true);
    app.open_file("/pics/c.png", &adobe_png()).unwrap();
    settle(&mut app);
    let docs: Vec<_> = app.session.documents().iter().map(|st| (st.doc.name.clone(), st.is_dirty())).collect();
    assert_eq!(docs, [("a.png".to_owned(), true), ("b.png".to_owned(), true), ("c.png".to_owned(), false)]);
    assert!(app.session.color().open_question(&app.session.documents()[2].doc).is_none());
}

#[test]
fn saving_a_converted_file_makes_it_unmodified() {
    for background in [false, true] {
        let mut app = windowless(background);
        // Not sRGB, which a PNG without a profile stands for.
        settings(&mut app, json!({"workingRgb": "display-p3"}));
        let written = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&written);
        let services = &mut app.services;
        services.export =
            Some(Box::new(|doc, path, _| photocraft_io::export(doc, path, &Default::default()).map(|r| (r.bytes, r.warnings)).map_err(|e| e.to_string())));
        services.write = Some(Box::new(move |_, bytes| {
            *sink.lock().unwrap() = bytes.to_vec();
            Ok(())
        }));
        opened(&mut app, true, Some("convertToWorking"));
        assert!(app.session.active().unwrap().is_dirty());
        // An edit that is undone leaves the conversion unsaved.
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("edit.undo", json!({})).unwrap();
        assert!(app.session.active().unwrap().is_dirty(), "background {background}: undo keeps the conversion");
        app.save_to("/pics/a.png".into(), Default::default()).unwrap();
        settle(&mut app);
        assert!(!app.session.active().unwrap().is_dirty(), "background {background}: saved");
        let bytes = written.lock().unwrap().clone();
        let saved = photocraft_io::import("a.png", &bytes).unwrap().document;
        assert!(app.session.color().open_question(&saved).is_none(), "background {background}: the file holds the working space");
        // An untagged file raises no question either (Ask When Opening is off for those): the profile must be in the file.
        assert_eq!(profile(&app).as_deref(), Some("Display P3"));
        assert!(saved.icc_profile.is_some(), "background {background}: the file has a profile");
        assert_eq!(saved.icc_profile, app.session.active().unwrap().doc.icc_profile, "background {background}: the working space's profile");
        assert!(!close_asks(&mut app), "background {background}");
    }
}

/// Revert goes back to the file, with its own profile; undoing that brings the conversion back.
#[test]
fn reverting_a_converted_file_makes_it_unmodified_until_undone() {
    let dir = std::env::temp_dir().join(format!("photocraft-revert-profile-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.png");
    std::fs::write(&path, adobe_png()).unwrap();
    let mut app = windowless(false);
    app.open_file(&path.to_string_lossy(), &adobe_png()).unwrap();
    settle(&mut app);
    answer_with(&mut app, "convertToWorking", false);
    let state = |app: &PhotocraftApp| (app.session.active().unwrap().is_dirty(), profile(app).unwrap().starts_with("Adobe RGB"));
    assert_eq!(state(&app), (true, false));
    app.run("file.revert", json!({})).unwrap();
    assert_eq!(state(&app), (false, true), "reverted");
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(state(&app), (true, false), "the Revert undone");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A crash right after opening does not lose the conversion: the document is autosaved like any
/// other with unsaved changes. One that keeps its profile is not.
#[test]
fn a_converted_file_is_autosaved() {
    for (answer, expected) in [("convertToWorking", 1), ("useEmbedded", 0)] {
        let mut app = windowless(false);
        let saved = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&saved);
        app.services.autosave = Some(Box::new(move |doc, _, _| {
            sink.lock().unwrap().push(doc.icc_profile.clone());
            Ok(())
        }));
        opened(&mut app, true, Some(answer));
        app.autosave.autosave_now();
        let ctx = app.ctx().clone();
        for _ in 0..3 {
            crate::prefs_ui::tick(&mut app, &ctx, Instant::now());
        }
        let saved = saved.lock().unwrap();
        assert_eq!(saved.len(), expected, "{answer}");
        assert!(saved.iter().all(|icc| *icc == app.session.active().unwrap().doc.icc_profile), "{answer}");
    }
}

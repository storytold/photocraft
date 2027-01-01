//! #30910: Contact Sheet II runs as a job with its progress shown, and Escape stops it with a message.

use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::contact_sheet_layout_tests::{harness, image_folder, opened, set};

#[test]
fn ok_closes_the_dialog_that_says_how_to_stop_and_the_run_goes_on_as_a_job() {
    crate::i18n::with_language(crate::i18n::Lang::EN, || {
        let (mut h, id) = opened();
        assert!(h.query_by_label_contains("Press Esc to stop").is_some());
        let dir = image_folder();
        h.state_mut().background_jobs = true;
        set(&mut h, id, "input", json!(dir.path().to_string_lossy()));
        crate::dialogs::testing::confirm(h.state_mut(), id).expect("OK is accepted");
        assert!(h.state().framework.dialogs.is_empty());
        assert_eq!(crate::jobs_ui::job_in_view(h.state()).map(|job| job.command), Some(super::COMMAND.to_owned()));
    });
}

#[test]
fn escape_stops_the_run_before_a_file_opening_in_view_and_a_message_says_how_far_it_came() {
    crate::i18n::with_language(crate::i18n::Lang::EN, || {
        let dir = image_folder();
        let image = dir.path().join("a.png").to_string_lossy().into_owned();
        let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = true;
        // The first caption waits for the fonts, so the run cannot end before Escape.
        let fonts = photocraft_text::shared().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        crate::jobs_ui::run(&mut app, super::COMMAND, json!({"input": [image.clone(), image.clone(), image.clone()]})).unwrap();
        crate::jobs_ui::start_open(&mut app, "a.png", Some(image.clone()), photocraft_engine::jobs::OpenSource::Path(image), None, None).unwrap();
        assert_ne!(crate::jobs_ui::job_in_view(&app).map(|job| job.command), Some(super::COMMAND.to_owned()), "the file is in view");
        std::thread::sleep(std::time::Duration::from_millis(crate::jobs_ui::DIALOG_DELAY_MS as u64 + 50));
        let job = crate::jobs_ui::job_for_escape(&app);
        assert_eq!(job.as_ref().map(|job| job.command.as_str()), Some(super::COMMAND), "the card says that Esc cancels it");
        let ctx = egui::Context::default();
        let escape = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        crate::testing::run_ui(&ctx, egui::RawInput { events: vec![escape], ..Default::default() }, |ui| {
            crate::jobs_ui::escape(&mut app, ui.ctx(), job.clone())
        });
        drop(fonts);
        while app.session.has_jobs() {
            let events = app.session.poll_jobs();
            crate::jobs_ui::on_events(&mut app, &ctx, events);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let notice = app.ui.notices.iter().find(|notice| notice.title == "Contact Sheet canceled").expect("a message");
        assert!(notice.lines[0].contains("before the stop"), "{:?}", notice.lines);
        assert!(!app.ui.status_error);
    });
}

#[test]
fn a_stopped_run_names_the_files_it_could_not_read() {
    let mut h = harness(crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default()));
    super::landed(h.state_mut(), &json!({"images": 3, "errors": [{"file": "bad.png", "error": "not an image"}], "cancelled": true}));
    let lines = &h.state().ui.notices.last().expect("a message").lines;
    assert!(lines[0].contains('3') && lines[1].contains("bad.png"), "{lines:?}");
}

/// Runs the jobs of `h` to their end, `before` first.
fn finish(h: &mut egui_kittest::Harness<'static, Box<crate::PhotocraftApp>>, before: impl FnOnce(&mut crate::PhotocraftApp)) {
    before(h.state_mut());
    let ctx = h.ctx.clone();
    while h.state().session.has_jobs() {
        let events = h.state_mut().session.poll_jobs();
        crate::jobs_ui::on_events(h.state_mut(), &ctx, events);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// The dialog's values are kept once its run has succeeded, not when it was stopped.
#[test]
fn a_stopped_run_keeps_the_dialogs_values_from_before() {
    for stop in [true, false] {
        let (mut h, id) = opened();
        let folder = |h: &egui_kittest::Harness<'static, Box<crate::PhotocraftApp>>| {
            super::rows(h.state()).iter().find(|row| row.key == "input").and_then(|row| row.kind.default_value())
        };
        let before = folder(&h);
        let dir = image_folder();
        h.state_mut().background_jobs = true;
        set(&mut h, id, "input", json!(dir.path().to_string_lossy()));
        set(&mut h, id, "columns", json!(3));
        let fonts = photocraft_text::shared().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        crate::dialogs::testing::confirm(h.state_mut(), id).expect("OK is accepted");
        let remembered = |h: &egui_kittest::Harness<'static, Box<crate::PhotocraftApp>>| {
            crate::filter_dialog::remembered_form(&h.ctx, super::COMMAND).and_then(|fields| fields.int("columns"))
        };
        assert_eq!((folder(&h), remembered(&h)), (before.clone(), None), "not while it runs");
        finish(&mut h, |app| {
            if stop {
                let job = app.session.jobs().first().expect("the run").id;
                app.session.cancel_job(job);
            }
            drop(fonts);
        });
        assert_eq!(folder(&h) != before, !stop);
        assert_eq!(remembered(&h), (!stop).then_some(3));
    }
}

/// A run that could read no file says so, also when it ran as a job.
#[test]
fn a_finished_job_names_the_files_it_could_not_read() {
    let (mut h, id) = opened();
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("bad.png"), "not an image").unwrap();
    h.state_mut().background_jobs = true;
    set(&mut h, id, "input", json!(dir.path().to_string_lossy()));
    crate::dialogs::testing::confirm(h.state_mut(), id).expect("OK is accepted");
    finish(&mut h, |_| ());
    assert!(h.state().ui.notices.iter().any(|notice| notice.lines.iter().any(|line| line.contains("bad.png"))));
}

/// With a script bound to New Document Esc stops nothing, so the dialog does not promise it.
#[test]
fn the_dialog_does_not_promise_a_stop_a_script_prevents() {
    let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let note = |app: &crate::PhotocraftApp| super::rows(app).iter().any(|row| row.key == "stopNote");
    assert!(note(&app));
    let binding = json!({"enabled": true, "add": {"event": "newDocument", "steps": [["select.all", {}]]}});
    app.run("file.scripts.scriptEventsManager", binding).unwrap();
    assert!(!note(&app));
}

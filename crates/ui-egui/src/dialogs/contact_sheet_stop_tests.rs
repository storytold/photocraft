//! #30910: Contact Sheet II runs as a job with its progress shown, and Escape stops it with a message.

use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::contact_sheet_layout_tests::{harness, image_folder, opened, set};

#[test]
fn escape_stops_the_run_and_a_message_says_how_far_it_came() {
    crate::i18n::with_language(crate::i18n::Lang::EN, || {
        let (mut h, id) = opened();
        assert!(h.query_by_label_contains("Press Esc to stop").is_some(), "the dialog says how to stop");
        let dir = image_folder();
        for n in 0..60 {
            std::fs::copy(dir.path().join("a.png"), dir.path().join(format!("b{n}.png"))).unwrap();
        }
        h.state_mut().background_jobs = true;
        set(&mut h, id, "input", json!(dir.path().to_string_lossy()));
        crate::dialogs::testing::confirm(h.state_mut(), id).expect("OK is accepted");
        h.run_steps(2);
        let app = h.state_mut();
        assert!(app.framework.dialogs.is_empty(), "the dialog closed");
        let job = crate::jobs_ui::job_in_view(app).expect("the run goes on as a job");
        let ctx = egui::Context::default();
        let escape = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        let input = egui::RawInput { events: vec![escape], ..Default::default() };
        crate::testing::run_ui(&ctx, input, |ui| crate::jobs_ui::escape(app, ui.ctx(), Some(job.clone())));
        while app.session.has_jobs() {
            let events = app.session.poll_jobs();
            crate::jobs_ui::on_events(app, &ctx, events);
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

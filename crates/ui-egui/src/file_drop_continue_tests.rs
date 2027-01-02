//! #30961: cancelling one of several files dropped on the canvas asks whether to place the others.

use super::*;
use crate::dialogs::alerts;
use egui::Key;
use serde_json::{Value, json};

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 60, "background": "white"})).unwrap();
    app
}

fn png() -> Vec<u8> {
    let img = photocraft_codecs::Image::from_u8(8, 6, photocraft_codecs::ChannelLayout::Rgb, vec![128; 8 * 6 * 3]).unwrap();
    photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &Default::default()).unwrap()
}

/// Two painted pages.
fn two_page_pdf() -> Vec<u8> {
    let page = |n: u32| format!("{n} 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 20 15] /Resources << >> /Contents 5 0 R >>\nendobj\n");
    let paint = "1 0 0 rg 0 0 20 15 re f";
    format!(
        "%PDF-1.4\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n2 0 obj\n<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>\nendobj\n{}{}5 0 obj\n<< /Length {} >>\nstream\n{paint}\nendstream\nendobj\ntrailer\n<< /Root 1 0 R /Size 6 >>\n%%EOF\n",
        page(3),
        page(4),
        paint.len()
    )
    .into_bytes()
}

/// Drops the files on the canvas together and starts the first.
fn drop_files(app: &mut PhotocraftApp, files: &[(&str, Vec<u8>)]) {
    let ctx = app.ctx().clone();
    let files = files
        .iter()
        .map(|(name, bytes)| {
            let mut f = OsFile::default();
            f.name = (*name).into();
            f.bytes = Some(bytes.clone().into());
            f
        })
        .collect();
    app.open_dropped(&ctx, files, DropTo::Canvas { at: None });
    app.place_next_dropped(&ctx);
}

/// A frame without input, which serves the queue.
fn frame(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    crate::jobs_ui::tick(app, &ctx);
    app.place_next_dropped(&ctx);
}

/// Layer names, bottom to top, and the number of history steps.
fn placed(app: &PhotocraftApp) -> (Vec<String>, usize) {
    let st = app.session.active().unwrap();
    (st.doc.layers.iter().map(|l| l.name.clone()).collect(), st.history.past_len())
}

fn call(app: &mut PhotocraftApp, method: &str, params: Value) -> Value {
    let (request, _rx) = crate::control::ControlRequest::new(method, params);
    let ctx = app.ctx().clone();
    let crate::control::Reply::Done(reply) = crate::control::handle(app, &ctx, &request) else { panic!("{method} answers at once") };
    assert_eq!(reply["ok"], true, "{method}: {reply}");
    reply["result"].clone()
}

/// The open question as the automation interface lists it.
fn question(app: &mut PhotocraftApp) -> Value {
    let dialogs = call(app, "ui.inspect", json!({}))["dialogs"].as_array().unwrap().clone();
    assert_eq!(dialogs.len(), 1, "one question is open: {dialogs:?}");
    assert!(dialogs[0].to_string().contains("remaining files"), "{dialogs:?}");
    dialogs[0].clone()
}

/// Shows the question and answers it with `key`.
fn press(app: &mut PhotocraftApp, key: Key) {
    question(app);
    crate::dialogs::testing::show(app);
    let ctx = app.ctx().clone();
    // Released too: a key still down from one question is a repeat in the next, which answers nothing.
    let events = [true, false].map(|pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE });
    crate::testing::run_ui(&ctx, egui::RawInput { events: events.into(), ..Default::default() }, |ui| crate::dialogs::run(app, ui));
    assert!(!alerts::prompt_open(app));
}

fn cancel(app: &mut PhotocraftApp) {
    crate::transform_tool::cancel(app);
    frame(app);
}

#[test]
fn enter_goes_on_with_the_next_file_and_the_last_one_asks_nothing() {
    let mut app = app();
    let (mut names, steps) = placed(&app);
    drop_files(&mut app, &[("a.png", png()), ("b.png", png())]);
    cancel(&mut app);
    assert!(app.ui.transform.is_none(), "the next file waits for the answer");
    assert_eq!(placed(&app), (names.clone(), steps));
    press(&mut app, Key::Enter);
    assert!(app.ui.transform.is_some());
    names.push("b".into());
    assert_eq!(placed(&app).0, names);
    names.pop();
    cancel(&mut app);
    assert!(!alerts::prompt_open(&app) && app.ui.transform.is_none());
    assert_eq!(placed(&app), (names, steps));
}

#[test]
fn escape_places_nothing_more() {
    let mut app = app();
    let before = placed(&app);
    drop_files(&mut app, &[("a.png", png()), ("b.png", png()), ("c.png", png())]);
    cancel(&mut app);
    press(&mut app, Key::Escape);
    frame(&mut app);
    assert!(app.drop_places.is_empty() && app.ui.transform.is_none());
    assert_eq!(placed(&app), before);
    assert!(!app.session.active().unwrap().history.can_redo());
}

#[test]
fn files_committed_before_the_cancelled_one_stay() {
    let mut app = app();
    let (mut names, steps) = placed(&app);
    drop_files(&mut app, &[("a.png", png()), ("b.png", png()), ("c.png", png())]);
    crate::transform_tool::commit(&mut app);
    frame(&mut app);
    assert!(!alerts::prompt_open(&app), "a committed file asks nothing");
    cancel(&mut app);
    press(&mut app, Key::Escape);
    frame(&mut app);
    names.push("a".into());
    assert_eq!(placed(&app), (names, steps + 1));
}

#[test]
fn a_single_file_asks_nothing() {
    let mut app = app();
    let before = placed(&app);
    drop_files(&mut app, &[("a.png", png())]);
    cancel(&mut app);
    assert!(!alerts::prompt_open(&app));
    assert_eq!(placed(&app), before);
}

/// Desktop places run as background jobs, the web's and the tests' inline.
#[test]
fn an_unreadable_file_asks_while_others_wait_and_is_a_plain_error_as_the_last() {
    for background in [false, true] {
        let mut app = app();
        app.background_jobs = background;
        let settle = |app: &mut PhotocraftApp| {
            let start = std::time::Instant::now();
            while app.jobs.place.is_some() {
                assert!(start.elapsed() < std::time::Duration::from_secs(30));
                frame(app);
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        };
        drop_files(&mut app, &[("bad.png", b"bad".to_vec()), ("b.png", png()), ("worse.png", b"bad".to_vec())]);
        settle(&mut app);
        assert!(question(&mut app).to_string().contains("bad.png"), "the warning names the file");
        assert!(app.ui.transform.is_none() && app.ui.notices.is_empty(), "background {background}");
        press(&mut app, Key::Enter);
        settle(&mut app);
        assert!(app.ui.transform.is_some(), "background {background}: the next file started");
        crate::transform_tool::cancel(&mut app);
        press(&mut app, Key::Enter);
        settle(&mut app);
        assert!(!alerts::prompt_open(&app), "background {background}");
        assert!(app.ui.status_error && app.ui.status.contains("worse.png"), "{}", app.ui.status);
    }
}

#[test]
fn automation_lists_and_answers_the_question() {
    for (method, goes_on) in [("ui.dialog.confirm", true), ("ui.dialog.cancel", false)] {
        let mut app = app();
        drop_files(&mut app, &[("a.png", png()), ("b.png", png())]);
        cancel(&mut app);
        let id = question(&mut app)["id"].clone();
        call(&mut app, method, json!({"dialog": id}));
        let ctx = app.ctx().clone();
        crate::testing::run_ui(&ctx, Default::default(), |ui| crate::dialogs::run(&mut app, ui));
        frame(&mut app);
        assert_eq!(app.ui.transform.is_some(), goes_on, "{method}");
        assert!(app.drop_places.is_empty());
    }
}

/// Automation that may not read a file by its path can't do so through OK, Enter or a click: the question stays, no file
/// is lost and the user's own OK places it.
#[test]
fn a_refused_ok_from_automation_keeps_the_question_and_the_files() {
    let dir = tempfile::tempdir().unwrap();
    let files = ["a.png", "b.png"].map(|name| {
        let mut f = OsFile::default();
        f.path = Some(dir.path().join(name));
        std::fs::write(f.path.as_ref().unwrap(), png()).unwrap();
        f
    });
    let mut app = app();
    let before = placed(&app);
    let ctx = app.ctx().clone();
    app.open_dropped(&ctx, files.into(), DropTo::Canvas { at: None });
    app.place_next_dropped(&ctx);
    // A place by path may run as a background job.
    let wait = |app: &mut PhotocraftApp| {
        for _ in 0..1000 {
            if app.ui.transform.is_some() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            frame(app);
        }
        panic!("the file is placed");
    };
    wait(&mut app);
    cancel(&mut app);
    app.services.automation_command = Some(Box::new(|id, params| {
        if id == "file.placeEmbedded" && params["path"].as_str().is_some_and(|path| path.ends_with("b.png")) {
            return Err(photocraft_engine::EngineError::Other("reading paths denied".into()));
        }
        Ok(())
    }));
    let id = question(&mut app)["id"].clone();
    let (request, _rx) = crate::control::ControlRequest::new("ui.dialog.confirm", json!({"dialog": id}));
    let crate::control::Reply::Done(reply) = crate::control::handle(&mut app, &ctx, &request) else { panic!("answers at once") };
    assert_eq!(reply["ok"], false, "{reply}");
    assert!(reply["error"].to_string().contains("reading paths denied"), "{reply}");
    assert_eq!(question(&mut app)["id"], id, "the same question stays open");
    // The framework closes the question itself, as an injected Enter or click does.
    app.automation_input = true;
    let open = alerts::prompt_tagged::<PlaceRemaining>(&app).unwrap();
    assert!(app.framework.dialogs.confirm_by_id(&ctx, open));
    crate::dialogs::prompts_take(&mut app, &ctx);
    app.automation_input = false;
    assert!(question(&mut app).to_string().contains("remaining files"));
    assert_eq!((app.drop_places.len(), placed(&app)), (1, before));
    press(&mut app, Key::Enter);
    wait(&mut app);
    assert!(app.drop_places.is_empty());
}

/// Escape while the Free Transform of a dropped file is being applied in the background gives that file up too.
#[test]
fn cancelling_a_running_commit_asks() {
    let mut app = app();
    drop_files(&mut app, &[("a.png", png()), ("b.png", png())]);
    app.background_jobs = true;
    app.ui.transform.as_mut().unwrap().edit_box(|b| *b = b.moved((2.0, 1.0).into()));
    crate::transform_tool::commit(&mut app);
    assert!(crate::transform_tool::committing(&app).is_some());
    cancel(&mut app);
    question(&mut app);
    assert!(app.ui.transform.is_none(), "b waits for the answer");
}

/// Not measured: files chosen in Place Embedded and the pages of a PDF go on without a question, as before.
#[test]
fn chosen_files_and_pdf_pages_go_on_without_a_question() {
    let mut app = app();
    let ctx = app.ctx().clone();
    let doc = app.session.active().unwrap().doc.id;
    let chosen = ["a.png", "b.png"].map(|name| crate::file_dialog::PickedFile::Contents(name.into(), png())).into();
    app.place_picked(&ctx, doc, chosen);
    cancel(&mut app);
    assert!(!alerts::prompt_open(&app) && app.ui.transform.is_some(), "the second chosen file");
    cancel(&mut app);

    drop_files(&mut app, &[("two.pdf", two_page_pdf())]);
    assert_eq!(app.drop_places.len(), 1, "the second page waits");
    cancel(&mut app);
    assert!(!alerts::prompt_open(&app) && app.ui.transform.is_some(), "the second page");
}

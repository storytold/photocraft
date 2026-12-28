//! The Batch Stop For Errors question (#13667) through the real dialog: a failing file parks
//! the run and the desktop asks with the step's error, the failing file's name and Continue /
//! Stop buttons. Continue (the focused answer) goes on; Stop asks the second question, whose
//! focused Stop answer ends the run.

use std::time::Duration;

use craft::ui::dialog::StandardPrompt;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_engine::jobs::{JobId, Started};
use serde_json::json;

use crate::PhotocraftApp;

fn app_harness() -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_size(vec2(1280.0, 800.0)).with_max_steps(8).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 320, "height": 240})).unwrap();
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), s, crate::Services::default());
        app.background_jobs = true;
        app
    });
    h.run_steps(4);
    h
}

/// Step at least `min` frames and until `ready` holds; fail after 60 s.
fn frames_until(h: &mut Harness<'_, Box<PhotocraftApp>>, min: u64, ready: impl Fn(&Harness<'_, Box<PhotocraftApp>>) -> bool) {
    let t = std::time::Instant::now();
    let mut n = 0;
    while n < min || !ready(h) {
        assert!(t.elapsed() < Duration::from_secs(60), "not ready after {n} frames");
        h.step();
        n += 1;
    }
}

/// A desktop Batch worker parks on each failed input and reports both answers in its result.
fn pausing_batch(h: &mut Harness<'_, Box<PhotocraftApp>>) -> photocraft_engine::jobs::JobId {
    h.state_mut().session.set_batch_failure_questions(true);
    let Started::Job(id) = h
        .state_mut()
        .session
        .start_job(
            "file.automate.batch",
            json!({}),
            "Batch",
            false,
            |ctx| {
                let first = ctx.batch_pause_for_error("broken.png", "The command \"Invert\" is not currently available.");
                // A Stop answer ends the run: only a Continue answer reaches the next input,
                // whose failure asks the same question again.
                let second =
                    if first == Some(true) { ctx.batch_pause_for_error("also broken.png", "The command \"Levels\" is not currently available.") } else { None };
                Ok(json!({"first": first, "second": second}))
            },
            |_, result| Ok(result),
        )
        .unwrap()
    else {
        panic!("batch did not start as a job")
    };
    id
}

fn question_text(h: &Harness<'_, Box<PhotocraftApp>>) -> bool {
    h.query_all_by_label("The command \"Invert\" is not currently available.").count() >= 1
}

const STOP_CONFIRM: &str = "A command was canceled or stopped during batch processing. Continue with the next file or stop?";

#[test]
fn stop_for_errors_failure_question_offers_continue_and_stop_and_enter_goes_on() {
    let mut h = app_harness();
    let id = pausing_batch(&mut h);
    frames_until(&mut h, 1, question_text);
    assert!(h.query_all_by_label("broken.png").count() >= 1, "the question names the failing file");
    assert!(h.query_by_label("Continue").is_some() && h.query_by_label("Stop").is_some(), "the question offers Continue and Stop");
    // Continue is the focused answer: Enter answers it and the same run asks about the next file.
    h.key_press(egui::Key::Enter);
    frames_until(&mut h, 1, |h| h.query_all_by_label("The command \"Levels\" is not currently available.").count() >= 1);
    assert!(h.query_all_by_label("also broken.png").count() >= 1, "a further failure asks again");
    // Stop brings the second question; there, Stop is the focused answer.
    h.get_by_label("Stop").click();
    frames_until(&mut h, 1, |h| h.query_all_by_label(STOP_CONFIRM).count() >= 1);
    assert!(h.query_by_label("Continue").is_some() && h.query_by_label("Stop").is_some(), "the second question offers Continue and Stop");
    h.key_press(egui::Key::Enter);
    frames_until(&mut h, 1, |h| h.state().session.job(id).is_none());
    let result = h.state().session.jobs_with_recent().into_iter().find(|job| job.id == id).and_then(|job| job.result).unwrap();
    assert_eq!(result["first"], json!(true), "Enter answered the failure question with Continue");
    assert_eq!(result["second"], json!(false), "Enter answered the second question with Stop");
}

#[test]
fn stop_for_errors_stop_on_the_failure_question_can_still_continue() {
    let mut h = app_harness();
    let id = pausing_batch(&mut h);
    frames_until(&mut h, 1, question_text);
    h.get_by_label("Stop").click();
    frames_until(&mut h, 1, |h| h.query_all_by_label(STOP_CONFIRM).count() >= 1);
    h.get_by_label("Continue").click();
    // The run went on to the next input and its failure asks again.
    frames_until(&mut h, 1, |h| h.query_all_by_label("also broken.png").count() >= 1);
    h.key_press(egui::Key::Enter);
    frames_until(&mut h, 1, |h| h.state().session.job(id).is_none());
    let result = h.state().session.jobs_with_recent().into_iter().find(|job| job.id == id).and_then(|job| job.result).unwrap();
    assert_eq!(result["first"], json!(true), "the second question's Continue goes on with the next file");
    assert_eq!(result["second"], json!(true), "the next failure asked and Continue answered again");
}

#[test]
fn stop_for_errors_escape_on_the_failure_question_answers_stop() {
    let mut h = app_harness();
    let id = pausing_batch(&mut h);
    frames_until(&mut h, 1, question_text);
    h.key_press(egui::Key::Escape);
    frames_until(&mut h, 1, |h| h.query_all_by_label(STOP_CONFIRM).count() >= 1);
    // Escape on the second question answers its focused Stop, ending the run (#13667).
    h.key_press(egui::Key::Escape);
    frames_until(&mut h, 1, |h| h.state().session.job(id).is_none());
    let result = h.state().session.jobs_with_recent().into_iter().find(|job| job.id == id).and_then(|job| job.result).unwrap();
    assert_eq!(result["first"], json!(false), "the failure question's Escape answered Stop, and the second question's Escape ended the run");
    assert_eq!(result["second"], json!(null), "Stop ended the run before the next input");
}

/// One real PNG in a temp folder; the Batch's single step fails on it under Stop For Errors.
fn failing_folder_batch(dir: &std::path::Path) -> serde_json::Value {
    let image = photocraft_codecs::Image::from_u8(4, 4, photocraft_codecs::ChannelLayout::Rgba, [10u8, 200, 30, 255].repeat(16)).unwrap();
    std::fs::write(dir.join("one.png"), photocraft_codecs::encode(&image, photocraft_codecs::Format::Png, &Default::default()).unwrap()).unwrap();
    json!({
        "source": "folder",
        "input": dir.to_string_lossy(),
        "output": dir.join("out").to_string_lossy(),
        "format": "png",
        "stopOnError": true,
        "steps": [["layer.select", { "layer": "does not exist" }]],
    })
}

/// The control channel's own route: `ui.menu.invoke` of `file.automate.batch` with explicit
/// params runs the engine command (no form). A control client waits for the job instead of
/// answering prompts, so the run must keep stopping at the first failure (#13667, Done-when
/// "headless").
#[test]
fn stop_for_errors_a_control_channel_menu_batch_stops_at_the_first_failure() {
    let dir = std::env::temp_dir().join(format!("pc-13667-menu-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut h = app_harness();
    let ctx = h.ctx.clone();
    let (req, _rx) =
        crate::ControlRequest::new("ui.menu.invoke", json!({"command": "file.automate.batch", "params": failing_folder_batch(&dir), "wait": false}));
    let crate::control::Reply::Done(v) = crate::control::handle(h.state_mut(), &ctx, &req) else { panic!("wait: false replies at once") };
    let id = JobId(v["result"]["job"].as_u64().unwrap_or_else(|| panic!("the menu route started the Batch as a job: {v}")));
    let t = std::time::Instant::now();
    while h.state().session.job(id).is_some() && !h.state().session.batch_interrupt_waiting(id) && t.elapsed() < Duration::from_secs(30) {
        h.step();
    }
    let parked = h.state().session.batch_interrupt_waiting(id);
    if parked {
        h.state_mut().session.decide_batch_interrupt_job(id, false);
    }
    let t = std::time::Instant::now();
    while h.state().session.job(id).is_some() && t.elapsed() < Duration::from_secs(30) {
        h.step();
    }
    let result = h.state().session.jobs_with_recent().into_iter().find(|job| job.id == id).and_then(|job| job.result).expect("the batch reported");
    assert!(!parked, "a control-channel menu click parked the Batch on a failure question its caller cannot answer");
    assert!(result["stopped"].is_string(), "today's partial result stands: {result}");
    assert_eq!(result["errors"].as_array().map(Vec::len), Some(1), "{result}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A Batch the desktop route runs with automation input set (the state a control-channel
/// dialog answer or a synthetic pass leaves): Stop For Errors keeps stopping at the first
/// failure for headless callers, so this run never parks (#13667, Done-when "headless").
#[test]
fn stop_for_errors_an_automation_run_never_parks_and_ends_at_the_first_failure() {
    let dir = std::env::temp_dir().join(format!("pc-13667-ctl-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut h = app_harness();
    let app = h.state_mut();
    app.automation_input = true;
    let r = app.run("file.automate.batch", failing_folder_batch(&dir)).unwrap();
    app.automation_input = false;
    let id = JobId(r["job"].as_u64().expect("the desktop's Batch runs as a background job"));
    let t = std::time::Instant::now();
    while h.state().session.job(id).is_some() && !h.state().session.batch_interrupt_waiting(id) && t.elapsed() < Duration::from_secs(30) {
        h.step();
    }
    let parked = h.state().session.batch_interrupt_waiting(id);
    if parked {
        // Release the parked worker so its thread ends before the failure reports.
        h.state_mut().session.decide_batch_interrupt_job(id, false);
    }
    let t = std::time::Instant::now();
    while h.state().session.job(id).is_some() && t.elapsed() < Duration::from_secs(30) {
        h.step();
    }
    let result = h.state().session.jobs_with_recent().into_iter().find(|job| job.id == id).and_then(|job| job.result).expect("the batch reported");
    assert!(!parked, "an automation run parked on the Stop For Errors question instead of stopping at the first failure");
    assert!(result["stopped"].is_string(), "today's partial result stands: {result}");
    assert_eq!(result["errors"].as_array().map(Vec::len), Some(1), "{result}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The same folder Batch through the plain desktop route (background jobs on, no automation or
/// playback flag): it arms and parks, so the headless gate cannot switch the person's question
/// off. Passes before and after the automation fix on purpose: it pins the desktop half of the
/// gate.
#[test]
fn stop_for_errors_the_desktop_route_arms_the_question() {
    let dir = std::env::temp_dir().join(format!("pc-13667-desk-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut h = app_harness();
    let r = h.state_mut().run("file.automate.batch", failing_folder_batch(&dir)).unwrap();
    let id = JobId(r["job"].as_u64().expect("the desktop's Batch runs as a background job"));
    let t = std::time::Instant::now();
    while !h.state().session.batch_interrupt_waiting(id) && h.state().session.job(id).is_some() && t.elapsed() < Duration::from_secs(30) {
        h.step();
    }
    assert!(h.state().session.batch_interrupt_waiting(id), "the desktop run parks on the failure question");
    assert!(h.state_mut().session.decide_batch_interrupt_job(id, true), "the person's Continue answers through the existing channel");
    let t = std::time::Instant::now();
    while h.state().session.job(id).is_some() && t.elapsed() < Duration::from_secs(30) {
        h.step();
    }
    let result = h.state().session.jobs_with_recent().into_iter().find(|job| job.id == id).and_then(|job| job.result).expect("the batch reported");
    assert!(result.get("stopped").is_none(), "Continue went on past the failed file: {result}");
    assert_eq!(result["errors"].as_array().map(Vec::len), Some(1), "{result}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A `jobs.cancel` that ends the run while the failure question is on screen takes that prompt
/// with it: its Stop cannot open a second blocking question for a run that has already ended,
/// and no stale question is left on screen behind (#13667).
#[test]
fn stop_for_errors_a_cancelled_run_takes_its_open_prompt_with_it() {
    let mut h = app_harness();
    let id = pausing_batch(&mut h);
    frames_until(&mut h, 1, question_text);
    h.state_mut().session.cancel_job(id);
    let t = std::time::Instant::now();
    while h.state().session.job(id).is_some() && t.elapsed() < Duration::from_secs(30) {
        h.step();
    }
    assert!(h.state().session.job(id).is_none(), "the parked run ends on jobs.cancel");
    h.step();
    assert_eq!(h.query_all_by_label(STOP_CONFIRM).count(), 0, "the open Stop answer cannot ask a second question for a run that ended");
    assert!(!h.state().framework.dialogs.is_open::<StandardPrompt>(), "the question prompt left with its job");
}

/// The question's file name follows the platform's own path rules: a Unix name holding a
/// literal backslash stays whole, and a Windows path still names just its file (#13667).
#[test]
fn stop_for_errors_the_question_name_follows_the_platform_path_rules() {
    assert_eq!(crate::jobs_ui::batch_failure_name("broken.png"), "broken.png");
    #[cfg(windows)]
    assert_eq!(
        crate::jobs_ui::batch_failure_name(r"C:\Users\me\in\set\broken.png"),
        "broken.png",
        "Windows: separators split, the last component names the file"
    );
    #[cfg(unix)]
    assert_eq!(crate::jobs_ui::batch_failure_name("/in/set\\broken.png"), "set\\broken.png", "Unix: a backslash is part of the file name");
    #[cfg(unix)]
    assert_eq!(crate::jobs_ui::batch_failure_name("/in/broken.png"), "broken.png", "Unix: the separator splits");
    assert_eq!(crate::jobs_ui::batch_failure_name(""), "", "no file name: the input itself stands");
}

/// A desktop Batch the engine refuses before any worker starts leaves no question opt-in
/// behind: a Batch started later through `Session::start` (a control-channel wait, a script)
/// keeps stopping at its first failure instead of parking where no one can answer (#13667).
#[test]
fn stop_for_errors_a_refused_desktop_batch_leaves_no_question_behind() {
    let mut h = app_harness();
    let refused = crate::jobs_ui::run(h.state_mut(), "file.automate.batch", json!({"source": "nowhere", "stopOnError": true}));
    assert!(refused.is_err(), "the engine refuses the Batch before it starts: {refused:?}");
    let Started::Job(id) = h
        .state_mut()
        .session
        .start_job(
            "file.automate.batch",
            json!({}),
            "Batch",
            false,
            |ctx| Ok(json!({"asked": ctx.batch_pause_for_error("broken.png", "boom")})),
            |_, result| Ok(result),
        )
        .unwrap()
    else {
        panic!("batch did not start as a job")
    };
    let t = std::time::Instant::now();
    while h.state().session.job(id).is_some() && !h.state().session.batch_interrupt_waiting(id) && t.elapsed() < Duration::from_secs(5) {
        h.step();
    }
    let parked = h.state().session.batch_interrupt_waiting(id);
    if parked {
        // Release the parked worker so its thread ends before the failure reports.
        h.state_mut().session.decide_batch_interrupt_job(id, false);
    }
    let t = std::time::Instant::now();
    while h.state().session.job(id).is_some() && t.elapsed() < Duration::from_secs(30) {
        h.step();
    }
    let result = h.state().session.jobs_with_recent().into_iter().find(|job| job.id == id).and_then(|job| job.result).expect("the batch reported");
    assert!(!parked, "the refused Batch's opt-in leaked into the next one, which parked on a question no one answers");
    assert_eq!(result["asked"], json!(null), "an un-armed Batch keeps the stop-at-first-failure answer");
}

/// Fill the desktop tabs with two failures separated by a document the same action can edit.
fn opened_files_fixture(h: &mut Harness<'_, Box<PhotocraftApp>>, all_good: bool) -> serde_json::Value {
    let app = h.state_mut();
    app.session.close_and_release(0);
    app.session.prefs.edit(|p| p.actions.create_single_history_state = true);
    for (name, succeeds) in [("First failed input", false), ("First good input", true), ("Second failed input", false), ("Last good input", true)] {
        app.session.execute("file.new", json!({"name": name, "width": 12, "height": 12})).unwrap();
        if succeeds || all_good {
            app.session.execute("layer.new.layer", json!({"name": "Batch target"})).unwrap();
        }
    }
    app.sync_views();
    json!({
        "source":"open",
        "stopOnError":true,
        "steps":[["layer.select",{"layer":"Batch target"}],["layer.new.layer",{"name":"Batch result"}]]
    })
}

fn visited_opened_files<'a>(h: &'a Harness<'_, Box<PhotocraftApp>>) -> Vec<&'a str> {
    h.state().session.documents().iter().filter(|s| s.doc.layers.iter().any(|layer| layer.name == "Batch result")).map(|s| s.doc.name.as_str()).collect()
}

#[test]
fn opened_files_continue_reaches_the_next_input_and_can_ask_again() {
    let mut h = app_harness();
    let params = opened_files_fixture(&mut h, false);
    let reply = h.state_mut().run("file.automate.batch", params).unwrap();
    assert_eq!(reply["pending"], true);
    frames_until(&mut h, 1, |h| {
        matches!(h.state().session.opened_batch_question(), Some(photocraft_engine::jobs::BatchQuestion::Failure { input, .. }) if input == "First failed input")
            && h.query_by_label("Continue").is_some()
    });
    assert!(visited_opened_files(&h).is_empty(), "later tabs wait for the first answer");

    h.key_press(egui::Key::Enter);
    frames_until(&mut h, 1, |h| {
        matches!(h.state().session.opened_batch_question(), Some(photocraft_engine::jobs::BatchQuestion::Failure { input, .. }) if input == "Second failed input")
            && h.query_by_label("Continue").is_some()
    });
    assert_eq!(visited_opened_files(&h), ["First good input"]);

    h.get_by_label("Stop").click();
    frames_until(&mut h, 1, |h| h.query_by_label(STOP_CONFIRM).is_some());
    assert_eq!(visited_opened_files(&h), ["First good input"], "the second prompt still holds the remaining inputs");
    h.get_by_label("Continue").click();
    frames_until(&mut h, 1, |h| h.state().session.opened_batch_question().is_none());
    assert_eq!(visited_opened_files(&h), ["First good input", "Last good input"]);
    let session = &h.state().session;
    assert_eq!(session.active().unwrap().doc.name, "Last good input", "the run restores its original active document");
    assert_eq!(session.documents()[1].doc.layers.iter().filter(|l| l.name == "Batch result").count(), 1, "resuming never reruns the completed document");
}

#[test]
fn opened_files_can_stop_and_keeps_the_synchronous_automation_route() {
    let mut h = app_harness();
    let params = opened_files_fixture(&mut h, false);
    let reply = h.state_mut().run("file.automate.batch", params.clone()).unwrap();
    assert_eq!(reply["pending"], true);
    frames_until(&mut h, 1, |h| h.query_by_label("Stop").is_some());
    h.get_by_label("Stop").click();
    frames_until(&mut h, 1, |h| h.query_by_label(STOP_CONFIRM).is_some());
    h.key_press(egui::Key::Enter);
    frames_until(&mut h, 1, |h| h.state().session.opened_batch_question().is_none());
    assert!(visited_opened_files(&h).is_empty());

    let ctx = h.ctx.clone();
    let (req, _rx) = crate::ControlRequest::new("ui.menu.invoke", json!({"command":"file.automate.batch","params":params,"wait":false}));
    let crate::control::Reply::Done(control) = crate::control::handle(h.state_mut(), &ctx, &req) else {
        panic!("a control-channel batch responds synchronously")
    };
    assert_eq!(control["result"]["stopped"], "First failed input");
    assert_eq!(control["result"]["errors"].as_array().map(Vec::len), Some(1));
    assert!(h.state().session.opened_batch_question().is_none());
    assert!(visited_opened_files(&h).is_empty());
}

#[test]
fn opened_files_refused_continue_keeps_partial_outputs_and_the_error_log_available_to_stop() {
    let mut h = app_harness();
    let mut params = opened_files_fixture(&mut h, false);
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("out");
    let log = dir.path().join("errors.txt");
    std::fs::create_dir(&output).unwrap();
    params["output"] = json!(output);
    params["format"] = json!("png");
    params["errorLog"] = json!(log);
    assert_eq!(h.state_mut().run("file.automate.batch", params).unwrap()["pending"], true);
    assert_eq!(h.state_mut().session.answer_opened_batch(true).unwrap().unwrap()["pending"], true);
    assert!(output.join("First good input.png").is_file(), "the completed output is already saved");
    assert!(!log.exists(), "the error log is finalized with the Batch result");

    let s = &mut h.state_mut().session;
    assert!(s.set_active(3), "a different document can become active while the prompt waits");
    let refused = s.answer_opened_batch(true).expect("a retained run").unwrap_err();
    assert!(refused.to_string().contains("document is no longer current"), "{refused}");
    assert!(s.opened_batch_question().is_some(), "Stop can still finalize the retained run");
    assert_eq!(s.active().unwrap().doc.name, "Last good input");
    let stopped = s.answer_opened_batch(false).expect("the same retained run").unwrap();
    assert_eq!(stopped["stopped"], "Second failed input");
    assert_eq!(stopped["skipped"], json!(["Last good input"]));
    assert_eq!(stopped["files"].as_array().map(Vec::len), Some(1));
    assert_eq!(stopped["errors"].as_array().map(Vec::len), Some(2));
    assert!(!output.join("Last good input.png").exists());
    let bytes = std::fs::read(log).unwrap();
    let body = bytes.strip_prefix(&[0xfe, 0xff]).expect("the Batch error log has a UTF-16BE BOM");
    let (units, remainder) = body.as_chunks::<2>();
    assert!(remainder.is_empty(), "the log has complete UTF-16 code units");
    let units = units.iter().copied().map(u16::from_be_bytes).collect::<Vec<_>>();
    let logged = String::from_utf16(&units).unwrap();
    assert!(logged.contains("File: \"First failed input\"") && logged.contains("File: \"Second failed input\""), "{logged}");
}

#[test]
fn opened_files_resumes_without_recording_the_batch_children() {
    let mut h = app_harness();
    let params = opened_files_fixture(&mut h, false);
    h.state_mut().session.execute("actions.record", json!({"name": "Opened Files Recording"})).unwrap();
    assert_eq!(h.state_mut().run("file.automate.batch", params).unwrap()["pending"], true);
    let s = &mut h.state_mut().session;
    s.execute("tools.setBrush", json!({"brush": {"size": 37}})).unwrap();
    assert_eq!(s.answer_opened_batch(true).unwrap().unwrap()["pending"], true);
    assert!(s.answer_opened_batch(true).unwrap().unwrap().get("pending").is_none());
    assert_eq!(s.execute("actions.stop", json!({})).unwrap()["steps"], 2);
    let recorded = s.execute("actions.get", json!({"action": "Opened Files Recording"})).unwrap();
    let steps = recorded["steps"].as_array().unwrap();
    assert_eq!(steps[0][0], "file.automate.batch");
    assert_eq!(steps[1][0], "tools.setBrush");
    assert_eq!(steps[1][1]["brush"]["size"].as_f64(), Some(37.0), "the separate during-prompt edit survives");
}

#[test]
fn opened_files_without_a_failure_never_waits_for_a_prompt() {
    let mut h = app_harness();
    let params = opened_files_fixture(&mut h, true);
    let result = h.state_mut().run("file.automate.batch", params).unwrap();
    assert_eq!(result["documents"], 4);
    assert_eq!(visited_opened_files(&h).len(), 4);
    h.run_steps(3);
    assert!(!h.state().framework.dialogs.is_open::<StandardPrompt>());
}

fn open_output_batch_form(h: &mut Harness<'_, Box<PhotocraftApp>>) -> craft::ui::dialog::DialogId {
    let ctx = h.ctx.clone();
    let reply = crate::menus::invoke(h.state_mut(), &ctx, "file.automate.batch", json!({})).expect("open the Batch form from the menu");
    let id = h
        .state()
        .framework
        .dialogs
        .open_dialogs()
        .into_iter()
        .find(|dialog| reply["dialog"].as_str().is_some_and(|want| dialog.id.value().to_string() == want))
        .expect("the Batch form is hosted")
        .id;
    h.run_steps(4);
    id
}

fn run_opened_output_batch(h: &mut Harness<'_, Box<PhotocraftApp>>, id: craft::ui::dialog::DialogId, action: &str, output: &std::path::Path) {
    let ctx = h.ctx.clone();
    for (key, value) in [("source", json!("open")), ("action", json!(action)), ("output", json!(output)), ("format", json!("png"))] {
        h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value).expect("set a real Batch form field");
    }
    crate::dialogs::confirm(h.state_mut(), &ctx, id).expect("confirm the Batch form");
}

#[test]
fn opened_files_remembers_the_folder_only_when_a_paused_batch_finishes_successfully() {
    use craft::automation::actions::{Action, ActionStep};
    use craft::ui::patterns::form_dialogs::DialogFields;
    use craft::ui::runtime::memory::{SaveKey, saved_value};
    use photocraft_engine::actions_cmds::ActionsExt;

    // Full hosted form plus two real Stop For Errors sequences and tiny synthetic PNG writes.
    let mut h = app_harness();
    let _ = opened_files_fixture(&mut h, false);
    let actions = &mut h.state_mut().session.actions_mut().list;
    actions.push(Action::new("Seed folder", vec![ActionStep::new("layer.new.layer", json!({"name": "Seed layer"}))])).unwrap();
    actions.push(Action::new("Select target", vec![ActionStep::new("layer.select", json!({"layer": "Batch target"}))])).unwrap();

    let temp = tempfile::tempdir().unwrap();
    let previous = temp.path().join("previous");
    let stopped = temp.path().join("stopped");
    let completed = temp.path().join("completed");
    for dir in [&previous, &stopped, &completed] {
        std::fs::create_dir(dir).unwrap();
    }

    let scope = SaveKey::named(crate::dialogs::params::memory_scope("file.automate.batch"));
    let remembered =
        |h: &Harness<'_, Box<PhotocraftApp>>| saved_value::<Option<DialogFields>>(&h.ctx, &scope).and_then(|fields| fields.text("output").map(str::to_owned));
    let second_pause = |h: &Harness<'_, Box<PhotocraftApp>>| {
        matches!(h.state().session.opened_batch_question(), Some(photocraft_engine::jobs::BatchQuestion::Failure { input, .. }) if input == "Second failed input")
            && h.query_by_label("Continue").is_some()
    };

    let id = open_output_batch_form(&mut h);
    run_opened_output_batch(&mut h, id, "Seed folder", &previous);
    h.run_steps(4);
    assert!(previous.join("Last good input.png").is_file(), "seed via an actual successful Batch");
    let before = remembered(&h).expect("the successful output is remembered");
    assert_eq!(std::path::Path::new(&before), previous);

    for (destination, finish) in [(&stopped, false), (&completed, true)] {
        let id = open_output_batch_form(&mut h);
        run_opened_output_batch(&mut h, id, "Select target", destination);
        frames_until(&mut h, 1, |h| h.state().session.opened_batch_question().is_some() && h.query_by_label("Continue").is_some());
        assert_eq!(remembered(&h).as_deref(), Some(before.as_str()), "a pause must not persist the edited folder");
        h.get_by_label("Continue").click();
        frames_until(&mut h, 1, second_pause);
        assert!(destination.join("First good input.png").is_file());
        assert_eq!(remembered(&h).as_deref(), Some(before.as_str()), "partial output while paused is not a finished run");

        if finish {
            h.get_by_label("Continue").click();
        } else {
            h.get_by_label("Stop").click();
            frames_until(&mut h, 1, |h| h.query_by_label(STOP_CONFIRM).is_some());
            h.get_by_label("Stop").click();
        }
        frames_until(&mut h, 1, |h| h.state().session.opened_batch_question().is_none());
        assert_eq!(destination.join("Last good input.png").is_file(), finish);

        let id = open_output_batch_form(&mut h);
        let form = h.state().framework.dialogs.open_dialogs().into_iter().find(|dialog| dialog.id == id).unwrap();
        let expected = if finish { &completed } else { &previous };
        assert_eq!(form.fields.unwrap()["output"], json!(expected), "reopen only remembers the last finished successful run");
        let ctx = h.ctx.clone();
        crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
        h.run_steps(4);
    }
}

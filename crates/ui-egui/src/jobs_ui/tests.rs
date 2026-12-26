//! UI tests for background jobs (#210): the whole app (eframe harness, CPU canvas) keeps
//! rendering frames while a slow job runs, shows the status-bar progress and the blocking progress
//! overlay, and Esc / Cancel leave the document unchanged.

use photocraft_engine::color_cmds::ColorExt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use craft::behavior::kurbo::Point;
use craft::behavior::{EditEvent, Mixed};
use craft::draw::ui::transform::TransformEdit;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::jobs::{JobId, Started};
use serde_json::{Value, json};

use crate::PhotocraftApp;

fn app_harness() -> Harness<'static, Box<PhotocraftApp>> {
    app_harness_with(crate::Services::default())
}

/// [`app_harness`] over the given services (the beep test records the hook's calls).
fn app_harness_with(services: crate::Services) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_size(vec2(1280.0, 800.0)).with_max_steps(8).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 320, "height": 240})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        s.execute("edit.fill", json!({"color": "#3366cc"})).unwrap();
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), s, services);
        app.background_jobs = true;
        app
    });
    h.run_steps(4);
    h
}

/// A fake document job that runs until `gate` opens (or it is cancelled), reporting 40 %.
fn slow_job(app: &mut PhotocraftApp, gate: &Arc<AtomicBool>) -> JobId {
    let gate = gate.clone();
    let r = app
        .session
        .start_job(
            "test.slow",
            json!({}),
            "Slow Filter",
            true,
            move |ctx| {
                ctx.progress(0.4, "Filtering tiles");
                while !gate.load(Ordering::Relaxed) {
                    ctx.check()?;
                    std::thread::sleep(Duration::from_millis(1));
                }
                Ok(())
            },
            |s, ()| {
                s.edit("Slow Filter", |_, _| Ok(()))?;
                Ok(json!({"slow": true}))
            },
        )
        .unwrap();
    match r {
        Started::Job(id) => id,
        Started::Done(v) => panic!("ran inline: {v}"),
    }
}

/// Step frames for `ms` of wall time; returns (frames, slowest frame in ms).
fn frames_for(h: &mut Harness<'_, Box<PhotocraftApp>>, ms: u64) -> (u64, f64) {
    frames_for_at_least(h, ms, 0)
}

/// Prove the frame loop advances while a gated worker stays blocked, without assuming a
/// minimum frame rate on software-rendered CI machines. Also wait for the progress modal.
fn frames_for_at_least(h: &mut Harness<'_, Box<PhotocraftApp>>, ms: u64, min_frames: u64) -> (u64, f64) {
    let t = Instant::now();
    let (mut n, mut worst) = (0, 0.0f64);
    while t.elapsed() < Duration::from_millis(ms) || n < min_frames {
        assert!(t.elapsed() < Duration::from_secs(30), "frame observation timed out after {n} frames");
        let f = Instant::now();
        h.step();
        worst = worst.max(f.elapsed().as_secs_f64() * 1000.0);
        n += 1;
    }
    (n, worst)
}

/// Step at least `min` frames and until `ready` holds; returns (frames, slowest frame in ms).
/// The test fails when `ready` still does not hold after 60 s.
fn frames_until(h: &mut Harness<'_, Box<PhotocraftApp>>, min: u64, ready: impl Fn(&Harness<'_, Box<PhotocraftApp>>) -> bool) -> (u64, f64) {
    let t = Instant::now();
    let (mut n, mut worst) = (0, 0.0f64);
    while n < min || !ready(h) {
        assert!(t.elapsed() < Duration::from_secs(60), "not ready after {n} frames");
        let f = Instant::now();
        h.step();
        worst = worst.max(f.elapsed().as_secs_f64() * 1000.0);
        n += 1;
    }
    (n, worst)
}

#[test]
fn a_job_started_while_drawing_requests_the_follow_up_poll() {
    let mut h = app_harness();
    let gate = Arc::new(AtomicBool::new(false));
    let job = slow_job(h.state_mut(), &gate);
    let repaints = Arc::new(AtomicUsize::new(0));
    let seen = repaints.clone();
    h.ctx.set_request_repaint_callback(move |_| {
        seen.fetch_add(1, Ordering::Relaxed);
    });

    // A job may start from a menu or dialog after the frame's initial `jobs_ui::tick`.
    // The UI must still schedule a poll, or an idle Wayland event loop leaves the document
    // locked after the worker finishes and blocks Edit > Undo / Redo.
    assert!(crate::jobs_ui::keep_polling(h.state(), &h.ctx));
    assert_eq!(repaints.load(Ordering::Relaxed), 1);

    crate::jobs_ui::cancel(h.state_mut(), job);
    h.run_steps(2);
}

#[test]
fn a_finished_job_lands_as_one_undo_step_and_the_dialog_cancel_button_works() {
    let mut h = app_harness();
    let gate = Arc::new(AtomicBool::new(false));
    let steps = h.state().session.active().unwrap().history.past_len();
    slow_job(h.state_mut(), &gate);
    frames_for(&mut h, 320);
    gate.store(true, Ordering::Relaxed);
    let t = Instant::now();
    while h.state().session.has_jobs() && t.elapsed() < Duration::from_secs(10) {
        h.step();
    }
    h.run_steps(2);
    assert_eq!(h.state().session.active().unwrap().history.past_len(), steps + 1);

    // A second job, cancelled from the overlay's Cancel button (it closes as `Requested`).
    let gate = Arc::new(AtomicBool::new(false));
    let job = slow_job(h.state_mut(), &gate);
    frames_for(&mut h, 320);
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert!(h.state().session.job(job).is_none());
    assert_eq!(h.state().session.active().unwrap().history.past_len(), steps + 1);
}

#[test]
fn filters_from_the_ui_run_in_the_background() {
    let mut h = app_harness();
    let steps = h.state().session.active().unwrap().history.past_len();
    let r = h.state_mut().run("filter.blur.gaussianBlur", json!({"radius": 3})).unwrap();
    assert_eq!(r["pending"], true, "{r}");
    let t = Instant::now();
    while h.state().session.has_jobs() && t.elapsed() < Duration::from_secs(30) {
        h.step();
    }
    h.run_steps(2);
    let st = h.state().session.active().unwrap();
    assert_eq!(st.history.past_len(), steps + 1, "one step for the blur");
    assert_eq!(h.state().ui.status, "Gaussian Blur");
}

#[test]
fn control_requests_wait_for_jobs_unless_asked_not_to() {
    let mut h = app_harness();
    let ctx = h.ctx.clone();
    let (req, _rx) = crate::ControlRequest::new("engine.execute", json!({"command": "filter.blur.gaussianBlur", "params": {"radius": 2}}));
    let job = match crate::control::handle(h.state_mut(), &ctx, &req) {
        crate::control::Reply::AfterJob(job) => JobId(job),
        _ => panic!("expected a deferred reply"),
    };
    assert!(h.state().session.jobs().iter().any(|j| j.id == job) || h.state().session.jobs_with_recent().iter().any(|j| j.id == job));
    // The app's frame loop answers the request when the job lands.
    let (req, rx) = crate::ControlRequest::new("engine.execute", json!({"command": "jobs.list"}));
    let _ = crate::control::handle(h.state_mut(), &ctx, &req);
    drop(rx);
    let reply = job_reply(&mut h, job);
    assert_eq!(reply["ok"], true, "{reply}");
    assert!(reply["result"]["filter"].is_object(), "{reply}");

    // `wait: false` replies with the job id at once.
    let (req, _rx) = crate::ControlRequest::new("engine.execute", json!({"command": "filter.blur.gaussianBlur", "params": {"radius": 2}, "wait": false}));
    let crate::control::Reply::Done(v) = crate::control::handle(h.state_mut(), &ctx, &req) else { panic!("expected an immediate reply") };
    let id = v["result"]["job"].as_u64().unwrap();
    let (req, _rx) = crate::ControlRequest::new("jobs.cancel", json!({"job": id}));
    let crate::control::Reply::Done(v) = crate::control::handle(h.state_mut(), &ctx, &req) else { panic!() };
    assert_eq!(v["ok"], true, "{v}");
    let (req, _rx) = crate::ControlRequest::new("jobs.cancel", json!({"job": 99999}));
    let crate::control::Reply::Done(v) = crate::control::handle(h.state_mut(), &ctx, &req) else { panic!() };
    assert_eq!(v["ok"], false);
}

#[test]
fn accepted_control_job_applies_after_its_dispatch_deadline() {
    let mut h = app_harness();
    let ctx = h.ctx.clone();
    let steps = h.state().session.active().unwrap().history.past_len();
    let deadline = Instant::now() + Duration::from_secs(1);
    let (mut req, reply) = crate::ControlRequest::new("engine.execute", json!({"command": "filter.blur.gaussianBlur", "params": {"radius": 2}}));
    req.deadline = Some(deadline);
    let (tx, rx) = std::sync::mpsc::channel();
    h.state_mut().control = Some(craft::automation::ControlChannel::new(rx));
    tx.send(req).unwrap();
    h.state_mut().drain_control(&ctx);
    assert_eq!(h.state().control.as_ref().map(craft::automation::ControlChannel::waiting), Some(1), "the accepted request waits for its job");
    let job = h.state().session.jobs().first().expect("the filter runs as a job").id;
    assert_eq!(h.state().session.active().unwrap().history.past_len(), steps, "the job has not been applied yet");
    assert!(reply.try_recv().is_err());
    // No frames poll the worker until the transport's deadline has elapsed.
    std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
    assert!(Instant::now() >= deadline);
    drop(reply);
    let result = job_reply(&mut h, job);
    assert_eq!(result["ok"], true, "{result}");
    assert!(result["result"]["filter"].is_object(), "{result}");
    assert_eq!(h.state().session.active().unwrap().history.past_len(), steps + 1);
}

/// A control request waiting for `job` to end, as a waiting `engine.execute` leaves one.
fn wait_for_job(app: &mut PhotocraftApp, job: JobId) -> std::sync::mpsc::Receiver<Value> {
    let (req, reply) = crate::ControlRequest::new("engine.execute", json!({}));
    let channel = app.control.get_or_insert_with(|| craft::automation::ControlChannel::new(std::sync::mpsc::channel().1));
    channel.settle(req, crate::control::Reply::AfterJob(job.0), None, 0.0);
    reply
}

/// The control reply for `job`, once the app's frame loop has applied it.
fn job_reply(h: &mut Harness<'static, Box<PhotocraftApp>>, job: JobId) -> Value {
    let rx = wait_for_job(h.state_mut(), job);
    let t = Instant::now();
    loop {
        h.step();
        if let Ok(v) = rx.try_recv() {
            return v;
        }
        assert!(t.elapsed() < Duration::from_secs(30));
    }
}

/// #511: a filter started by a menu item (Blur More has no dialog) or by a filter dialog's OK
/// replies with its result once applied, like `engine.execute`; `wait: false` replies at once.
#[test]
fn menu_and_dialog_requests_wait_for_jobs_unless_asked_not_to() {
    let mut h = app_harness();
    let ctx = h.ctx.clone();
    let control = |h: &mut Harness<'static, Box<PhotocraftApp>>, method: &str, params: Value| {
        let (req, _rx) = crate::ControlRequest::new(method, params);
        crate::control::handle(h.state_mut(), &ctx, &req)
    };
    // The job a request started: deferred while waiting, `{job, pending}` at once otherwise.
    // Lets it land and checks the filter's result.
    let land = |h: &mut Harness<'static, Box<PhotocraftApp>>, what: &str, outcome: crate::control::Reply, wait: bool| {
        let job = match (outcome, wait) {
            (crate::control::Reply::AfterJob(job), true) => JobId(job),
            (crate::control::Reply::Done(v), false) => {
                assert_eq!(v["result"]["pending"], true, "{what}: {v}");
                JobId(v["result"]["job"].as_u64().unwrap())
            }
            _ => panic!("{what}, wait {wait}: wrong reply kind"),
        };
        let reply = job_reply(h, job);
        assert!(reply["result"]["filter"].is_object(), "{what}: {reply}");
    };
    let steps = |h: &Harness<'static, Box<PhotocraftApp>>| h.state().session.active().unwrap().history.past_len();
    for wait in [true, false] {
        let before = steps(&h);
        let outcome = control(&mut h, "ui.menu.invoke", json!({"id": "filter.blur.blurMore", "wait": wait}));
        land(&mut h, "Blur More", outcome, wait);
        let crate::control::Reply::Done(v) = control(&mut h, "ui.menu.invoke", json!({"id": "filter.blur.gaussianBlur"})) else { panic!("dialog") };
        let dialog = v["result"]["dialog"].as_str().expect("Gaussian Blur opens its dialog (its id is the string ui.inspect lists)");
        control(&mut h, "ui.dialog.set", json!({"dialog": dialog, "field": "radius", "value": 3}));
        let outcome = control(&mut h, "ui.dialog.confirm", json!({"dialog": dialog, "wait": wait}));
        land(&mut h, "Gaussian Blur", outcome, wait);
        assert_eq!(steps(&h), before + 2, "both filters applied");
    }
}

fn psd_bytes() -> Vec<u8> {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let doc = (*s.active().unwrap().doc).clone();
    photocraft_io::export(&doc, "x.psd", &Default::default()).unwrap().bytes
}

#[test]
fn files_open_in_the_background_with_a_tab_and_cancel_closes_it() {
    let mut h = app_harness();
    let bytes = psd_bytes();
    h.state_mut().open_file("/tmp/photocraft-test/bg.psd", &bytes).unwrap();
    // The tab is there before the document.
    assert_eq!(h.state().jobs.opens.len(), 1);
    assert_eq!(h.state().session.documents().len(), 1);
    let t = Instant::now();
    while !h.state().jobs.opens.is_empty() && t.elapsed() < Duration::from_secs(30) {
        h.step();
    }
    h.run_steps(2);
    let st = h.state().session.active().unwrap();
    assert_eq!(st.doc.size.width, 64);
    assert_eq!(st.path.as_deref(), Some("/tmp/photocraft-test/bg.psd"));
    assert_eq!(h.state().ui.recent_files.first().map(String::as_str), Some("/tmp/photocraft-test/bg.psd"));

    // Cancel: the half-open tab closes, no document is added.
    h.state_mut().open_file("/tmp/photocraft-test/bg2.psd", &bytes).unwrap();
    let job = h.state().jobs.opens[0].job;
    crate::jobs_ui::cancel(h.state_mut(), job);
    h.run_steps(3);
    assert!(h.state().jobs.opens.is_empty());
    assert_eq!(h.state().session.documents().len(), 2);
    assert!(h.state().jobs.focus.is_none());
}

#[test]
fn templates_open_untitled_in_the_background() {
    let mut h = app_harness();
    h.state_mut().open_file("/tmp/photocraft-test/card.psdt", &psd_bytes()).unwrap();
    assert_eq!(h.state().jobs.opens[0].name, "Untitled-1");
    let t = Instant::now();
    while !h.state().jobs.opens.is_empty() && t.elapsed() < Duration::from_secs(30) {
        h.step();
    }
    h.run_steps(2);
    let st = h.state().session.active().unwrap();
    assert_eq!((st.doc.name.as_str(), st.path.as_deref()), ("Untitled-1", None));
    assert_eq!(h.state().ui.recent_files.first().map(String::as_str), Some("/tmp/photocraft-test/card.psdt"));
}

/// Gates for a fake save: it encodes until `encode` opens and writes until `write` opens
/// (polling for cancellation only while encoding, as the real one does).
#[derive(Clone, Default)]
struct Gates {
    encode: Arc<AtomicBool>,
    write: Arc<AtomicBool>,
    written: Arc<std::sync::Mutex<Vec<String>>>,
}

impl Gates {
    fn open() -> Self {
        let g = Gates::default();
        g.encode.store(true, Ordering::Relaxed);
        g.write.store(true, Ordering::Relaxed);
        g
    }

    /// A `save_file` service held by these gates that records the path written, or fails with
    /// `fail` once encoded.
    fn save(&self, fail: Option<&'static str>) -> crate::SaveFileFn {
        let g = self.clone();
        Arc::new(move |_, path, _, ctl| {
            ctl.progress(0.0, "Encoding");
            while !g.encode.load(Ordering::Relaxed) {
                ctl.check()?;
                std::thread::sleep(Duration::from_millis(1));
            }
            if let Some(e) = fail {
                return Err(e.into());
            }
            ctl.commit()?;
            ctl.progress(0.0, "Writing");
            while !g.write.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(1));
            }
            g.written.lock().unwrap().push(path.to_string());
            Ok(vec!["a warning".into()])
        })
    }

    fn written(&self) -> Vec<String> {
        self.written.lock().unwrap().clone()
    }
}

/// A notice (or toast card) carrying `text` is up after the harness's passes.
fn noticed(h: &Harness<'_, Box<PhotocraftApp>>, text: &str) -> bool {
    crate::notices::shown(h.state(), &h.ctx).iter().any(|(title, lines, _)| title.contains(text) || lines.iter().any(|l| l.contains(text)))
}

fn step_until(h: &mut Harness<'_, Box<PhotocraftApp>>, done: impl Fn(&PhotocraftApp) -> bool) {
    let t = Instant::now();
    while !done(h.state()) && t.elapsed() < Duration::from_secs(30) {
        h.step();
    }
    h.run_steps(2);
}

#[test]
fn saves_run_in_the_background_and_are_recorded_when_they_end() {
    let mut h = app_harness();
    let gates = Gates { write: Arc::new(AtomicBool::new(true)), ..Gates::default() };
    h.state_mut().services.save_file = Some(gates.save(None));
    let r = h.state_mut().save_as(Some("/tmp/photocraft-test/big.psd".into())).unwrap();
    assert_eq!(r["pending"], true);
    assert_eq!(r["job"].as_u64(), h.state().jobs.saves.first().map(|s| s.job.0), "control clients get the job to wait on");
    assert!(h.state().saving());

    // The window keeps drawing; the document stays unsaved and can't be edited meanwhile.
    let (frames, _) = frames_for_at_least(&mut h, 400, 4);
    assert!(frames >= 4, "only {frames} frames while saving");
    let st = h.state().session.active().unwrap();
    assert!(st.is_dirty() && st.path.is_none());
    assert!(h.state_mut().run("layer.new.layer", json!({})).is_err(), "the saving document is locked");
    // Save in Background is on by default: no blocking overlay, so the rest of the app stays usable
    // (#6207); the status bar's progress is named "Saving" and shows the percentage itself (#3389).
    assert!(h.query_by_label("Esc to cancel").is_none() && h.query_by_label("Encoding").is_none(), "no progress overlay");
    assert!(h.query_all_by_label("Saving").count() >= 1, "the status bar names the save");
    assert!(crate::jobs_ui::foreground_save(h.state()).is_none());

    gates.encode.store(true, Ordering::Relaxed);
    step_until(&mut h, |a| !a.saving());
    assert_eq!(gates.written(), ["/tmp/photocraft-test/big.psd"]);
    let st = h.state().session.active().unwrap();
    assert!(!st.is_dirty());
    assert_eq!(st.path.as_deref(), Some("/tmp/photocraft-test/big.psd"));
    assert_eq!(st.doc.name, "big.psd", "the document takes the saved file's name, as a synchronous Save As does");
    assert!(noticed(&h, "a warning"), "the export warnings are shown");
    assert!(h.state_mut().run("layer.new.layer", json!({})).is_ok(), "unlocked again");
}

/// A writer that can't confirm the bytes were stored (a mobile exporter the user may cancel)
/// leaves the document unsaved after a background save, as after an inline one (#4962).
#[test]
fn an_unconfirmed_background_save_leaves_the_document_unsaved() {
    let mut h = app_harness();
    let gates = Gates { encode: Arc::new(AtomicBool::new(true)), write: Arc::new(AtomicBool::new(true)), ..Gates::default() };
    h.state_mut().services.save_file = Some(gates.save(None));
    h.state_mut().services.write_unconfirmed = true;
    let before = h.state().session.active().unwrap().saved_revision;
    h.state_mut().save_as(Some("/tmp/photocraft-test/unconfirmed.psd".into())).unwrap();
    step_until(&mut h, |a| !a.saving());
    assert_eq!(gates.written(), ["/tmp/photocraft-test/unconfirmed.psd"]);
    let st = h.state().session.active().unwrap();
    assert!(st.is_dirty(), "not saved until the writer confirms");
    assert_eq!(st.saved_revision, before, "still saved at the revision it was before");
    assert_eq!(st.path.as_deref(), Some("/tmp/photocraft-test/unconfirmed.psd"), "but it is the document's file now");
    // A writer that confirms (the host's policy changes, as when a later save writes in place)
    // saves it.
    h.state_mut().services.write_unconfirmed = false;
    h.state_mut().save_as(Some("/tmp/photocraft-test/unconfirmed.psd".into())).unwrap();
    step_until(&mut h, |a| !a.saving());
    assert!(!h.state().session.active().unwrap().is_dirty(), "a confirmed save saves it");
}

/// Where the session has no worker threads (the web build) the save runs inline, and an
/// unconfirmed write still leaves the document unsaved.
#[test]
fn an_unconfirmed_inline_save_through_the_save_service_leaves_the_document_unsaved() {
    let mut h = app_harness();
    let gates = Gates { encode: Arc::new(AtomicBool::new(true)), write: Arc::new(AtomicBool::new(true)), ..Gates::default() };
    h.state_mut().session.set_cooperative_jobs(true);
    h.state_mut().services.save_file = Some(gates.save(None));
    h.state_mut().services.write_unconfirmed = true;
    let before = h.state().session.active().unwrap().saved_revision;
    h.state_mut().save_as(Some("/tmp/photocraft-test/inline.psd".into())).unwrap();
    assert!(!h.state().saving(), "the save ran inline");
    assert_eq!(gates.written(), ["/tmp/photocraft-test/inline.psd"]);
    let st = h.state().session.active().unwrap();
    assert!(st.is_dirty(), "not saved until the writer confirms");
    assert_eq!(st.saved_revision, before, "still saved at the revision it was before");
    assert_eq!(st.path.as_deref(), Some("/tmp/photocraft-test/inline.psd"), "but it is the document's file now");
}

/// An automation save writes through the control session's own write root, which stores the
/// bytes: in the background as inline, it saves the document whatever the host's own writer can
/// confirm.
#[test]
fn a_background_automation_save_saves_the_document_with_an_unconfirmed_host_writer() {
    let mut h = app_harness();
    let gates = Gates { encode: Arc::new(AtomicBool::new(true)), write: Arc::new(AtomicBool::new(true)), ..Gates::default() };
    let save = gates.save(None);
    h.state_mut().services.automation_save =
        Some(Arc::new(move |doc, path, settings, ctl| save(doc, path, settings, ctl).map_err(photocraft_engine::EngineError::Other)));
    h.state_mut().services.write_unconfirmed = true;
    let r = h.state_mut().save_automation(Some("/tmp/photocraft-test/automation.psd".into())).unwrap();
    assert_eq!(r["pending"], true, "saved in the background");
    step_until(&mut h, |a| !a.saving());
    assert_eq!(gates.written(), ["/tmp/photocraft-test/automation.psd"]);
    let st = h.state().session.active().unwrap();
    assert!(!st.is_dirty(), "saved");
    assert_eq!(st.path.as_deref(), Some("/tmp/photocraft-test/automation.psd"));
}

/// Save in Background off (#6207): the same worker writes the file, but the app waits for it
/// like Photoshop's foreground save. The progress dialog shows at once, shortcuts don't reach the
/// app, and a close asked for meanwhile happens only once the file is complete.
#[test]
fn save_in_background_off_blocks_the_app_until_the_file_is_written() {
    let mut h = app_harness();
    h.state_mut().run("prefs.set", json!({"path": "fileHandling.saveInBackground", "value": false})).unwrap();
    let gates = Gates { write: Arc::new(AtomicBool::new(true)), ..Gates::default() };
    h.state_mut().services.save_file = Some(gates.save(None));
    h.state_mut().ui.tool = crate::state::Tool::Move;
    let r = h.state_mut().save_as(Some("/tmp/photocraft-test/fg.psd".into())).unwrap();
    assert_eq!(r["pending"], true, "the same background job does the work");
    h.run_steps(1);
    // The overlay's card is up from the first frame (no delay), titled with the save, then its stage. The overlay's
    // own node (named for the save) is in the accessibility tree a pass before the card's body, so the wait is for the
    // body's hint.
    let t = Instant::now();
    while (h.query_all_by_label("Saving fg.psd").count() == 0 || h.query_by_label("Esc to cancel").is_none()) && t.elapsed() < Duration::from_secs(30) {
        h.step();
    }
    h.get_by_label("Esc to cancel");
    while h.query_by_label("Encoding").is_none() && t.elapsed() < Duration::from_secs(30) {
        h.step();
    }
    h.get_by_label("Encoding");
    assert!(crate::jobs_ui::foreground_save(h.state()).is_some());
    h.key_press(egui::Key::B);
    h.run_steps(2);
    assert_eq!(h.state().ui.tool, crate::state::Tool::Move, "no shortcut reaches the app while it saves");
    assert!(h.state_mut().run("layer.new.layer", json!({})).is_err(), "the saving document is locked");
    // Quitting now waits for the file.
    let st = h.state_mut().session.active_mut().unwrap();
    st.saved_revision = st.revision;
    assert!(press_window_close(h.state_mut()), "the close waits for the save");
    assert!(h.state().jobs.close_after_saves);

    gates.encode.store(true, Ordering::Relaxed);
    let t = Instant::now();
    while h.state().jobs.close_after_saves && t.elapsed() < Duration::from_secs(30) {
        h.step();
        if h.state().jobs.close_after_saves {
            assert!(h.query_by_label("Esc to cancel").is_some(), "the overlay stays up until the save ends");
        }
    }
    assert_eq!(gates.written(), ["/tmp/photocraft-test/fg.psd"], "the file is complete before the close goes on");
    assert!(!h.state().jobs.close_after_saves, "then the held close is repeated");
    h.run_steps(2);
    assert!(h.query_by_label("Esc to cancel").is_none(), "the overlay is gone");
    let st = h.state().session.active().unwrap();
    assert_eq!(st.path.as_deref(), Some("/tmp/photocraft-test/fg.psd"));
    assert!(!st.is_dirty());
    // Give the two key events the same input time: this is a tap, even in the slow job harness.
    let tap_time = h.ctx.input(|i| i.time) + 1.0 / 60.0;
    h.input_mut().time = Some(tap_time);
    h.key_press(egui::Key::B);
    for _ in 0..2 {
        h.step();
    }
    assert_eq!(h.state().ui.tool, crate::state::Tool::Brush, "shortcuts work again");
}

/// A failing foreground save reports its error, closes its dialog and leaves the document
/// unsaved, as a background one does; Esc still cancels one that is encoding.
#[test]
fn a_failed_or_cancelled_foreground_save_leaves_the_document_unsaved() {
    let mut h = app_harness();
    h.state_mut().run("prefs.set", json!({"path": "fileHandling.saveInBackground", "value": false})).unwrap();
    let gates = Gates::open();
    h.state_mut().services.save_file = Some(gates.save(Some("disk full")));
    h.state_mut().save_as(Some("/tmp/photocraft-test/f.psd".into())).unwrap();
    step_until(&mut h, |a| !a.saving());
    let st = h.state().session.active().unwrap();
    assert!(st.is_dirty() && st.path.is_none());
    assert!(noticed(&h, "disk full"), "the failure is reported");
    assert!(h.query_by_label("Esc to cancel").is_none(), "the overlay is gone");

    gates.encode.store(false, Ordering::Relaxed);
    h.state_mut().services.save_file = Some(gates.save(None));
    h.state_mut().save_as(Some("/tmp/photocraft-test/g.psd".into())).unwrap();
    h.run_steps(2);
    h.key_press(egui::Key::Escape);
    step_until(&mut h, |a| !a.saving());
    assert!(gates.written().is_empty(), "nothing written");
    let st = h.state().session.active().unwrap();
    assert!(st.is_dirty() && st.path.is_none());
    assert_eq!(h.state().ui.status, "Canceled Saving g.psd");
    assert!(crate::jobs_ui::foreground_save(h.state()).is_none());
}

#[test]
fn a_failed_save_or_one_cancelled_while_encoding_leaves_the_document_unsaved() {
    let mut h = app_harness();
    let gates = Gates::open();
    h.state_mut().services.save_file = Some(gates.save(Some("disk full")));
    h.state_mut().save_as(Some("/tmp/photocraft-test/a.psd".into())).unwrap();
    step_until(&mut h, |a| !a.saving());
    let st = h.state().session.active().unwrap();
    assert!(st.is_dirty() && st.path.is_none());
    assert!(noticed(&h, "disk full"), "the failure is reported");

    gates.encode.store(false, Ordering::Relaxed);
    h.state_mut().services.save_file = Some(gates.save(None));
    h.state_mut().save_as(Some("/tmp/photocraft-test/b.psd".into())).unwrap();
    h.run_steps(2);
    h.key_press(egui::Key::Escape);
    step_until(&mut h, |a| !a.saving());
    assert!(gates.written().is_empty(), "nothing written");
    let st = h.state().session.active().unwrap();
    assert!(st.is_dirty() && st.path.is_none());
    assert_eq!(h.state().ui.status, "Canceled Saving b.psd");
}

/// Step until the save in `h` has started writing.
fn until_writing(h: &mut Harness<'_, Box<PhotocraftApp>>) {
    let t = Instant::now();
    while h.state().session.jobs().first().is_none_or(|j| j.message != "Writing") && t.elapsed() < Duration::from_secs(30) {
        h.step();
    }
}

#[test]
fn a_save_that_has_started_writing_cannot_be_cancelled() {
    let mut h = app_harness();
    let gates = Gates { encode: Arc::new(AtomicBool::new(true)), ..Gates::default() };
    h.state_mut().services.save_file = Some(gates.save(None));
    h.state_mut().save_as(Some("/tmp/photocraft-test/w.psd".into())).unwrap();
    until_writing(&mut h);
    let job = h.state().jobs.saves[0].job;
    crate::jobs_ui::cancel(h.state_mut(), job);
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    assert_eq!(h.state().ui.status, "Saving w.psd is writing the file and can no longer be canceled");
    assert!(h.state().session.job(job).is_some(), "still running, the document still locked");

    gates.write.store(true, Ordering::Relaxed);
    step_until(&mut h, |a| !a.saving());
    assert_eq!(gates.written(), ["/tmp/photocraft-test/w.psd"]);
    assert!(!h.state().session.active().unwrap().is_dirty(), "the written save is recorded");
}

/// A `save_file` service held by `gates` that really replaces the file: it encodes until
/// `encode` opens, commits, then writes `new` once `write` opens.
fn file_save(gates: &Gates) -> crate::SaveFileFn {
    let g = gates.clone();
    Arc::new(move |_, path, _, ctl| {
        ctl.progress(0.0, "Encoding");
        while !g.encode.load(Ordering::Relaxed) {
            ctl.check()?;
            std::thread::sleep(Duration::from_millis(1));
        }
        ctl.commit()?;
        ctl.progress(0.0, "Writing");
        while !g.write.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(1));
        }
        std::fs::write(path, b"new").map_err(|e| e.to_string())?;
        Ok(Vec::new())
    })
}

/// A file holding `old`, in a fresh directory named for the test.
fn old_file(test: &str) -> String {
    let dir = std::env::temp_dir().join(format!("photocraft-jobs-ui-{}-{test}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("w.psd");
    std::fs::write(&path, b"old").unwrap();
    path.to_string_lossy().into_owned()
}

fn control(h: &mut Harness<'static, Box<PhotocraftApp>>, method: &str, params: Value) -> Value {
    let (req, _rx) = crate::ControlRequest::new(method, params);
    let ctx = h.ctx.clone();
    let crate::control::Reply::Done(v) = crate::control::handle(h.state_mut(), &ctx, &req) else { panic!("{method} replies at once") };
    v
}

#[test]
fn jobs_cancel_before_a_save_writes_stops_it_and_leaves_the_target_untouched() {
    let mut h = app_harness();
    let path = old_file("cancel-before-write");
    let gates = Gates::default();
    h.state_mut().services.save_file = Some(file_save(&gates));
    h.state_mut().save_as(Some(path.clone())).unwrap();
    h.run_steps(2);
    let job = h.state().jobs.saves[0].job;
    let v = control(&mut h, "jobs.cancel", json!({"job": job.0}));
    assert_eq!(v["result"], json!({"cancelled": 1}), "{v}");
    // The worker reaches its commit point only now, and must give up there.
    gates.encode.store(true, Ordering::Relaxed);
    gates.write.store(true, Ordering::Relaxed);
    step_until(&mut h, |a| !a.saving());
    assert_eq!(std::fs::read(&path).unwrap(), b"old", "target untouched");
    let st = h.state().session.active().unwrap();
    assert!(st.is_dirty() && st.path.is_none(), "the document is not marked saved");
    assert_eq!(h.state().ui.status, "Canceled Saving w.psd");
}

#[test]
fn jobs_cancel_during_the_write_reports_the_save_as_not_cancelled_and_it_finishes() {
    let mut h = app_harness();
    let path = old_file("cancel-during-write");
    let gates = Gates { encode: Arc::new(AtomicBool::new(true)), ..Gates::default() };
    h.state_mut().services.save_file = Some(file_save(&gates));
    h.state_mut().save_as(Some(path.clone())).unwrap();
    let saved_doc = h.state().session.active().unwrap().doc.id;
    until_writing(&mut h);
    let save = h.state().jobs.saves[0].job;
    // A second document with a job that can still be cancelled.
    h.state_mut().session.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    let slow = slow_job(h.state_mut(), &Arc::new(AtomicBool::new(false)));

    let refused = json!([{"job": save.0, "reason": "committing"}]);
    let v = control(&mut h, "jobs.cancel", json!({"job": save.0}));
    assert_eq!(v["result"], json!({"cancelled": 0, "notCancelled": refused}), "{v}");
    assert_eq!(h.state().ui.status, "Saving w.psd is writing the file and can no longer be canceled");
    // Cancel everything: the other job stops, the save is reported as left running.
    let v = control(&mut h, "jobs.cancel", json!({}));
    assert_eq!(v["result"], json!({"cancelled": 1, "notCancelled": refused}), "{v}");
    assert!(h.state().session.job(slow).is_none());
    assert!(h.state().session.job(save).is_some(), "the save still runs and keeps its document locked");

    gates.write.store(true, Ordering::Relaxed);
    step_until(&mut h, |a| !a.saving());
    assert_eq!(std::fs::read(&path).unwrap(), b"new");
    let st = h.state().session.documents().iter().find(|st| st.doc.id == saved_doc).unwrap();
    assert!(!st.is_dirty() && st.path.as_deref() == Some(path.as_str()), "the save that happened is recorded");
}

/// One frame with the window's close button pressed; whether the close path cancelled the close.
fn press_window_close(app: &mut PhotocraftApp) -> bool {
    let mut info = egui::ViewportInfo::default();
    info.events.push(egui::ViewportEvent::Close);
    let mut input = egui::RawInput::default();
    input.viewports.insert(egui::ViewportId::ROOT, info);
    let mut out = crate::app::framework::close_path_frame(app, input);
    out.textures_delta.clear();
    out.viewport_output.remove(&egui::ViewportId::ROOT).is_some_and(|o| o.commands.iter().any(|c| matches!(c, egui::ViewportCommand::CancelClose)))
}

/// A clean document (so the close prompt has nothing to ask) saved as a copy in the background.
fn save_a_copy(h: &mut Harness<'static, Box<PhotocraftApp>>, gates: &Gates, path: &str) {
    h.state_mut().services.save_file = Some(gates.save(None));
    let st = h.state_mut().session.active_mut().unwrap();
    st.saved_revision = st.revision;
    assert_eq!(h.state_mut().write_document(path.into(), &crate::ExportSettings::default(), true), Ok(None));
    h.run_steps(2);
}

#[test]
fn quitting_waits_for_a_background_save_to_finish() {
    let mut h = app_harness();
    let gates = Gates { write: Arc::new(AtomicBool::new(true)), ..Gates::default() };
    save_a_copy(&mut h, &gates, "/tmp/photocraft-test/copy.psd");
    assert!(press_window_close(h.state_mut()), "the close waits for the save");
    assert!(h.state().jobs.close_after_saves);

    gates.encode.store(true, Ordering::Relaxed);
    step_until(&mut h, |a| !a.saving());
    assert_eq!(gates.written(), ["/tmp/photocraft-test/copy.psd"]);
    assert!(!h.state().jobs.close_after_saves, "the close is repeated once the save ends");
}

#[test]
fn a_failed_save_does_not_close_the_window_over_its_error() {
    let mut h = app_harness();
    let gates = Gates::default();
    h.state_mut().services.save_file = Some(gates.save(Some("disk full")));
    let st = h.state_mut().session.active_mut().unwrap();
    st.saved_revision = st.revision;
    h.state_mut().write_document("/tmp/photocraft-test/copy.psd".into(), &crate::ExportSettings::default(), true).unwrap();
    assert!(press_window_close(h.state_mut()));
    gates.encode.store(true, Ordering::Relaxed);
    step_until(&mut h, |a| !a.saving());
    assert!(noticed(&h, "disk full"));
    assert!(!h.state().jobs.close_after_saves, "the window stays open to show the error");
}

fn save_and_close_shortcut(h: &mut Harness<'_, Box<PhotocraftApp>>, key: egui::Key) {
    crate::shortcut_dispatch::tests::tap(h, key, egui::Modifiers::COMMAND);
}

fn start_save_shortcut(h: &mut Harness<'_, Box<PhotocraftApp>>, path: &str, save: crate::SaveFileFn, clean: bool) {
    let app = h.state_mut();
    app.services.save_file = Some(save);
    app.services.export = Some(Box::new(|doc, path, _| {
        let exported = photocraft_io::export(doc, path, &Default::default()).map_err(|err| err.to_string())?;
        Ok((exported.bytes, exported.warnings))
    }));
    let st = app.session.active_mut().unwrap();
    st.path = Some(path.into());
    if clean {
        st.saved_revision = st.revision;
    }
    save_and_close_shortcut(h, egui::Key::S);
    assert!(h.state().saving(), "the Save shortcut started the background save: {}", h.state().ui.status);
}

#[test]
fn close_shortcut_waits_for_a_save_of_a_clean_document() {
    let mut h = app_harness();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("save-before-close.psd");
    let gate = Arc::new(AtomicBool::new(false));
    let release = gate.clone();
    let save = Arc::new(move |doc: &photocraft_doc::Document, path: &str, _: &crate::ExportSettings, ctl: &crate::jobs_ui::SaveCtl| {
        while !release.load(Ordering::Relaxed) {
            ctl.check()?;
            std::thread::sleep(Duration::from_millis(1));
        }
        let exported = photocraft_io::export(doc, path, &Default::default()).map_err(|err| err.to_string())?;
        ctl.commit()?;
        photocraft_format::atomic_write(std::path::Path::new(path), &exported.bytes).map_err(|err| err.to_string())?;
        Ok(exported.warnings)
    });

    start_save_shortcut(&mut h, path.to_str().unwrap(), save, true);
    save_and_close_shortcut(&mut h, egui::Key::W);
    let remained_open = h.state().session.documents().len() == 1;
    let wrote_early = path.exists();
    gate.store(true, Ordering::Relaxed);
    step_until(&mut h, |app| !app.saving());

    assert!(remained_open, "the Close shortcut must keep the tab open while the save is running");
    assert!(!wrote_early, "the worker was still held when Close ran");
    assert!(h.state().discard.is_none());
    assert!(h.state().session.documents().is_empty(), "the tab closes once saved");
    let saved = photocraft_io::import_with_options("save-before-close.psd", &std::fs::read(path).unwrap(), &Default::default()).unwrap().document;
    assert_eq!(saved.size, photocraft_geom::Size::new(320, 240));
}

#[test]
fn close_shortcut_waits_for_a_save_of_a_dirty_document() {
    let mut h = app_harness();
    let gates = Gates { write: Arc::new(AtomicBool::new(true)), ..Gates::default() };
    let path = "/tmp/photocraft-test/save-before-dirty-close.psd";
    start_save_shortcut(&mut h, path, gates.save(None), false);
    save_and_close_shortcut(&mut h, egui::Key::W);
    let remained_open = h.state().session.documents().len() == 1;
    gates.encode.store(true, Ordering::Relaxed);
    step_until(&mut h, |app| !app.saving());
    assert!(remained_open);
    assert_eq!(gates.written(), [path]);
    assert!(h.state().discard.is_none());
    assert!(h.state().session.documents().is_empty());
}

#[test]
fn a_close_queued_during_save_keeps_the_document_after_failure_or_cancel() {
    for (clean, fail) in [(true, Some("disk full")), (true, None), (false, Some("disk full")), (false, None)] {
        let mut h = app_harness();
        let gates = Gates { write: Arc::new(AtomicBool::new(true)), ..Gates::default() };
        let path = "/tmp/photocraft-test/save-before-failed-close.psd";
        start_save_shortcut(&mut h, path, gates.save(fail), clean);
        save_and_close_shortcut(&mut h, egui::Key::W);
        if fail.is_some() {
            gates.encode.store(true, Ordering::Relaxed);
        } else {
            h.key_press(egui::Key::Escape);
        }
        step_until(&mut h, |app| !app.saving());
        assert!(!h.state().saving());
        assert!(gates.written().is_empty());
        assert_eq!(h.state().session.documents().len(), 1);
        assert_eq!(h.state().discard.is_some(), !clean, "only a dirty document asks what to do with unsaved changes");
        if let Some(error) = fail {
            assert!(noticed(&h, error));
        } else {
            assert!(h.state().ui.status.contains("Canceled"), "the save was explicitly canceled");
        }
        // A later save should not replay the old Close.
        if !clean {
            h.key_press(egui::Key::Escape);
            h.run_steps(2);
            assert!(h.state().discard.is_none());
        }
        let retry = Gates { write: Arc::new(AtomicBool::new(true)), ..Gates::default() };
        start_save_shortcut(&mut h, path, retry.save(None), clean);
        retry.encode.store(true, Ordering::Relaxed);
        step_until(&mut h, |app| !app.saving());
        assert_eq!(retry.written(), [path]);
        assert_eq!(h.state().session.documents().len(), 1);
    }
}

#[test]
fn a_close_queued_during_save_rechecks_edits_from_save_hooks() {
    let mut h = app_harness();
    let gates = Gates { write: Arc::new(AtomicBool::new(true)), ..Gates::default() };
    h.state_mut()
        .run(
            "file.scripts.scriptEventsManager",
            json!({"enabled": true, "add": {"event": "saveDocument", "steps": [["layer.new.layer", {"name": "After save"}]]}}),
        )
        .unwrap();
    let path = "/tmp/photocraft-test/save-before-new-edits.psd";
    start_save_shortcut(&mut h, path, gates.save(None), true);
    save_and_close_shortcut(&mut h, egui::Key::W);
    gates.encode.store(true, Ordering::Relaxed);
    step_until(&mut h, |app| !app.saving());
    assert_eq!(gates.written(), [path]);
    let app = h.state();
    let st = app.session.active().expect("the document with newer edits stays open");
    assert!(st.is_dirty());
    assert!(st.doc.layers.iter().any(|layer| layer.name == "After save"));
    assert!(app.discard.is_some(), "ask about the edits made after saving");
}

#[test]
fn a_repeated_close_during_the_write_follows_the_original_tab() {
    let mut h = app_harness();
    let gates = Gates::default();
    let app = h.state_mut();
    let earlier = app.session.active().unwrap().doc.id;
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    let saving = app.session.active().unwrap().doc.id;
    let path = "/tmp/photocraft-test/save-while-switching-tabs.psd";
    start_save_shortcut(&mut h, path, gates.save(None), true);
    gates.encode.store(true, Ordering::Relaxed);
    let writing = |app: &PhotocraftApp| app.jobs.saves.first().is_some_and(|save| app.session.job(save.job).is_some_and(|job| job.message == "Writing"));
    step_until(&mut h, writing);
    assert!(writing(h.state()));

    for _ in 0..2 {
        save_and_close_shortcut(&mut h, egui::Key::W);
    }
    let ctx = h.ctx.clone();
    let app = h.state_mut();
    assert_eq!(app.session.active().unwrap().doc.id, saving);
    app.session.set_active(0);
    let st = app.session.active_mut().unwrap();
    assert_eq!(st.doc.id, earlier);
    st.saved_revision = st.revision;
    crate::menus::invoke(app, &ctx, "file.close", json!({"document": 0})).unwrap();
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    let later = app.session.active().unwrap().doc.id;
    assert_eq!(app.session.documents()[0].doc.id, saving, "the deferred close's original index changed");
    gates.write.store(true, Ordering::Relaxed);
    step_until(&mut h, |app| !app.saving());
    assert_eq!(gates.written(), [path]);
    assert_eq!(h.state().session.documents().len(), 1);
    assert_eq!(h.state().session.active().unwrap().doc.id, later);
}

/// Two clean tabs, the second (active) being saved in the background and held at its write.
fn two_clean_tabs_the_second_saving(h: &mut Harness<'static, Box<PhotocraftApp>>, gates: &Gates, fail: Option<&'static str>) -> photocraft_doc::DocId {
    let app = h.state_mut();
    let st = app.session.active_mut().unwrap();
    st.saved_revision = st.revision;
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    let saving = app.session.active().unwrap().doc.id;
    start_save_shortcut(h, "/tmp/photocraft-test/save-before-close-many.psd", gates.save(fail), true);
    saving
}

#[test]
fn close_all_and_others_wait_for_a_save_of_a_clean_document() {
    for all in [true, false] {
        let mut h = app_harness();
        let gates = Gates { write: Arc::new(AtomicBool::new(true)), ..Gates::default() };
        let saving = two_clean_tabs_the_second_saving(&mut h, &gates, None);
        let ctx = h.ctx.clone();
        let app = h.state_mut();
        let first = app.session.documents()[0].doc.id;
        if all {
            crate::menus::invoke(app, &ctx, "file.closeAll", json!({})).unwrap();
        } else {
            crate::menus::invoke(app, &ctx, "file.closeOthers", json!({"document": 0})).unwrap();
        }
        let ids = |app: &PhotocraftApp| app.session.documents().iter().map(|d| d.doc.id).collect::<Vec<_>>();
        let held = ids(app);
        assert!(app.saving(), "the save keeps running: {}", app.ui.status);
        gates.encode.store(true, Ordering::Relaxed);
        step_until(&mut h, |app| !app.saving());
        assert_eq!(held, if all { vec![saving] } else { vec![first, saving] }, "only the tab that isn't saving closes at once");
        assert_eq!(gates.written(), ["/tmp/photocraft-test/save-before-close-many.psd"]);
        assert_eq!(ids(h.state()), if all { vec![] } else { vec![first] }, "the saved tab closes once written");
    }
}

#[test]
fn close_all_keeps_a_tab_whose_save_failed() {
    let mut h = app_harness();
    let gates = Gates::default();
    let saving = two_clean_tabs_the_second_saving(&mut h, &gates, Some("disk full"));
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "file.closeAll", json!({})).unwrap();
    gates.encode.store(true, Ordering::Relaxed);
    step_until(&mut h, |app| !app.saving());
    assert!(noticed(&h, "disk full"));
    let open: Vec<_> = h.state().session.documents().iter().map(|d| d.doc.id).collect();
    assert_eq!(open, [saving], "the tab whose save failed stays open");
}

#[test]
fn a_cancelled_save_still_counts_until_its_worker_returns() {
    let mut h = app_harness();
    // A worker that keeps encoding after the cancel, as the real encoder does (it checks only
    // before writing).
    let (encode, release) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
    let (e, r) = (encode.clone(), release.clone());
    h.state_mut().services.save_file = Some(Arc::new(move |_, _, _, ctl| {
        while !r.load(Ordering::Relaxed) {
            e.store(true, Ordering::Relaxed);
            std::thread::sleep(Duration::from_millis(1));
        }
        ctl.commit()?;
        Ok(Vec::new())
    }));
    let st = h.state_mut().session.active_mut().unwrap();
    st.saved_revision = st.revision;
    h.state_mut().write_document("/tmp/photocraft-test/c.psd".into(), &crate::ExportSettings::default(), true).unwrap();
    while !encode.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(1));
    }
    let job = h.state().jobs.saves[0].job;
    crate::jobs_ui::cancel(h.state_mut(), job);
    h.run_steps(3);
    assert!(h.state().session.job(job).is_none(), "the job ended");
    assert!(h.state().saving(), "but its worker is still running");
    assert!(press_window_close(h.state_mut()), "quitting waits for the worker");
    assert!(
        h.state_mut().save_as(Some("/tmp/photocraft-test/c.psd".into())).unwrap_err().contains("still running"),
        "a second save to the same file waits for it too"
    );

    release.store(true, Ordering::Relaxed);
    step_until(&mut h, |a| !a.saving());
    assert!(!h.state().jobs.close_after_saves, "the held close is repeated once the worker returns");
}

/// The command returns before anything moved, so the panels are asked to scroll when its job lands.
#[test]
fn a_landed_job_scrolls_the_history_and_layers_panels_to_its_result() {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 320, "height": 240})).unwrap();
    let mut app = PhotocraftApp::new(session, crate::Services::default());
    app.background_jobs = true;
    let ctx = app.ctx().clone();
    // HDR Toning adds a history step and replaces the layers.
    let reply = app.run("image.adjustments.hdrToning", json!({})).unwrap();
    assert!(crate::jobs_ui::pending_job(&reply).is_some(), "runs as a job: {reply}");
    assert!(app.ui.history_reveal.is_none() && app.pending_reveal.is_none());

    let started = Instant::now();
    while app.session.has_jobs() {
        crate::jobs_ui::tick(&mut app, &ctx);
        assert!(started.elapsed() < Duration::from_secs(10), "the job did not finish");
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(app.ui.history_reveal.is_some(), "History scrolls to the new step");
    assert_eq!(app.pending_reveal.map(|(layer, _)| layer), app.session.active().unwrap().active_layer, "Layers scrolls to the new layer");
}

#[test]
fn jobs_that_only_keep_the_window_drawing_finish_without_beeping() {
    static BEEPS: AtomicUsize = AtomicUsize::new(0);
    fn count_beep() {
        BEEPS.fetch_add(1, Ordering::Relaxed);
    }
    BEEPS.store(0, Ordering::Relaxed);
    let mut h = app_harness_with(crate::Services { beep: Some(count_beep), ..Default::default() });
    h.state_mut().run("prefs.set", json!({"path": "general.beepWhenDone", "value": true})).unwrap();
    let mut finish = |command: &str| {
        let Started::Job(id) = h.state_mut().session.start_job(command, json!({}), "Job", false, |_| Ok(json!({})), |_, result| Ok(result)).unwrap() else {
            panic!("{command} did not start as a job")
        };
        let started = Instant::now();
        let event = loop {
            if let Some(event) = h.state_mut().session.poll_jobs().into_iter().find(|event| event.id == id) {
                break event;
            }
            assert!(started.elapsed() < Duration::from_secs(10), "{command} did not finish");
            std::thread::sleep(Duration::from_millis(1));
        };
        let ctx = h.ctx.clone();
        crate::jobs_ui::on_event(h.state_mut(), &ctx, event);
    };
    // They ran on the UI thread before, silently: a beep on every Copy or thumbnail Ctrl+click
    // is new noise.
    for command in ["edit.copy", "edit.copyMerged", "select.loadSelection", "select.loadLuminosity"] {
        finish(command);
    }
    assert_eq!(BEEPS.load(Ordering::Relaxed), 0, "no beep for a copy or a selection load");
    finish("filter.blur.gaussianBlur");
    assert_eq!(BEEPS.load(Ordering::Relaxed), 1, "other jobs still beep");
}

#[test]
fn cancelled_batch_with_partial_results_reports_cancellation_without_beeping() {
    static BEEPS: AtomicUsize = AtomicUsize::new(0);
    fn count_beep() {
        BEEPS.fetch_add(1, Ordering::Relaxed);
    }
    BEEPS.store(0, Ordering::Relaxed);
    let mut h = app_harness_with(crate::Services { beep: Some(count_beep), ..Default::default() });
    h.state_mut().run("prefs.set", json!({"path": "general.beepWhenDone", "value": true})).unwrap();
    let Started::Job(id) = h
        .state_mut()
        .session
        .start_job(
            "file.automate.batch",
            json!({}),
            "Batch",
            false,
            |ctx| {
                while !ctx.cancelled() {
                    std::thread::sleep(Duration::from_millis(1));
                }
                Ok(json!({"files": ["done.png"], "notices": [{"file": "done.png", "warnings": ["Varnish was left out"]}], "cancelled": true}))
            },
            |_, result| Ok(result),
        )
        .unwrap()
    else {
        panic!("batch did not start as a job")
    };
    assert!(h.state_mut().session.cancel_job(id));
    let started = Instant::now();
    let event = loop {
        if let Some(event) = h.state_mut().session.poll_jobs().into_iter().find(|event| event.id == id) {
            break event;
        }
        assert!(started.elapsed() < Duration::from_secs(10), "batch did not finish");
        std::thread::sleep(Duration::from_millis(1));
    };
    use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue};
    use craft::ui::runtime::memory::{SaveKey, saved_value, set_saved_value};
    let ctx = h.ctx.clone();
    let key = SaveKey::named(crate::dialogs::params::memory_scope("file.automate.batch"));
    let previous = FieldValue::Text("last-successful-output".into());
    let mut fields = DialogFields::new();
    fields.set("output", previous.clone());
    set_saved_value::<Option<DialogFields>>(&ctx, &key, Some(fields));
    h.state_mut().jobs.batch_folder_jobs.push((id, FieldValue::Text("cancelled-output".into())));
    let reply_rx = wait_for_job(h.state_mut(), id);
    crate::jobs_ui::on_event(h.state_mut(), &ctx, event);
    assert!(h.state().jobs.batch_folder_jobs.iter().all(|(pending, _)| *pending != id));
    let fields = saved_value::<Option<DialogFields>>(&ctx, &key).expect("Batch has saved fields");
    assert_eq!(fields.get("output"), Some(&previous));
    assert!(h.state().ui.status.contains("Canceled"), "{}", h.state().ui.status);
    assert_eq!(BEEPS.load(Ordering::Relaxed), 0);
    let reply = reply_rx.recv_timeout(Duration::from_secs(1)).unwrap();
    assert_eq!(reply["ok"], false);
    assert_eq!(reply["error"], "cancelled");
    assert_eq!(reply["result"]["files"], json!(["done.png"]));
    let told = h.state().ui.notices.iter().any(|notice| notice.lines.iter().any(|line| line.contains("Varnish")));
    assert!(told, "the file it finished still says what it left out");
}

#[test]
fn interactive_batch_shows_its_read_only_input_and_asks_after_escape() {
    let mut h = app_harness();
    let original = h.state().session.active().unwrap().doc.clone();
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let Started::Job(id) = h
        .state_mut()
        .session
        .start_job(
            "file.automate.batch",
            json!({}),
            "Batch",
            false,
            move |ctx| {
                let mut scratch = photocraft_engine::Session::new();
                scratch.execute("file.new", json!({"name": "input.png", "width": 16, "height": 12, "background": "#00ff00"}))?;
                ctx.publish_batch_preview("/source/input.png", scratch.active().map(|state| state.doc.clone()));
                let _ = ready_tx.send(());
                while !ctx.batch_take_interrupt() {
                    ctx.check()?;
                    std::thread::sleep(Duration::from_millis(1));
                }
                let continued = ctx.batch_wait_for_decision();
                ctx.publish_batch_preview("/source/input.png", None);
                Ok(json!({"continued": continued, "files": []}))
            },
            |_, result| Ok(result),
        )
        .unwrap()
    else {
        panic!("batch did not start as a job")
    };
    ready_rx.recv_timeout(Duration::from_secs(10)).unwrap();
    frames_until(&mut h, 1, |h| h.query_by_label("Batch preview").is_some());
    assert!(h.query_all_by_label("input.png").count() >= 1, "the current input's header and picture appear in the canvas");
    assert!(h.query_by_label("Batch").is_none(), "the Batch progress readout is hidden while its input is visible");
    assert!(Arc::ptr_eq(&original, &h.state().session.active().unwrap().doc), "preview cannot replace the editable document");
    h.key_press(egui::Key::Escape);
    frames_until(&mut h, 1, |h| h.query_by_label("Continue").is_some());
    assert!(h.state().session.batch_interrupt_waiting(id));
    h.get_by_label("Continue").click();
    frames_until(&mut h, 1, |h| h.state().session.job(id).is_none());
    let result = h.state().session.jobs_with_recent().into_iter().find(|job| job.id == id).and_then(|job| job.result).unwrap();
    assert_eq!(result["continued"], true);
    assert!(h.query_by_label("Batch preview").is_none(), "the input closes after the decision");
    assert!(Arc::ptr_eq(&original, &h.state().session.active().unwrap().doc));
}

#[test]
fn printing_keeps_drawing_and_reports_only_the_final_spooler_result() {
    for success in [true, false] {
        let mut h = app_harness();
        let gate = Arc::new(AtomicBool::new(false));
        let worker_gate = gate.clone();
        let Started::Job(id) = h
            .state_mut()
            .session
            .start_job(
                "file.print",
                json!({}),
                "Print",
                false,
                move |_| {
                    while !worker_gate.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    if success {
                        Ok(json!({"sent": true, "spooler": "request id is Office-42", "pdf": null}))
                    } else {
                        Err(photocraft_engine::EngineError::Other("queue refused".into()))
                    }
                },
                |_, result| Ok(result),
            )
            .unwrap()
        else {
            panic!("must run on a worker")
        };
        let frame = h.state().frame;
        h.run_steps(4);
        assert!(h.state().frame > frame);
        assert!(!h.state().ui.status.contains("Sent to the printer"));
        // The bar's cancel is refused for a submitted print, with its reason as the tooltip; a click does nothing.
        let cancel = h.get_by_label("Cancel (Esc)");
        assert!(cancel.accesskit_node().is_disabled(), "a submitted print cannot be cancelled from the bar");
        cancel.click();
        h.run_steps(2);
        assert!(h.state().session.job(id).is_some() && !h.state().ui.status.contains("Canceled"), "the refused cancel changes nothing");
        h.key_press(egui::Key::Escape);
        h.run_steps(2);
        assert!(h.state().session.job(id).is_some(), "Esc cannot retract a submitted job");
        let (request, _) = crate::control::ControlRequest::new("jobs.cancel", json!({"job": id.0}));
        let ctx = h.ctx.clone();
        let crate::control::Reply::Done(reply) = crate::control::handle(h.state_mut(), &ctx, &request) else { panic!("cancel replies immediately") };
        assert_eq!(reply["result"]["cancelled"], 0, "control must not falsely report cancellation: {reply}");
        let st = h.state_mut().session.active_mut().unwrap();
        st.saved_revision = st.revision;
        assert!(press_window_close(h.state_mut()), "quit waits for print submission");
        assert!(h.state().jobs.close_after_saves);
        gate.store(true, Ordering::Relaxed);
        let deadline = Instant::now() + Duration::from_secs(10);
        while h.state().session.has_jobs() && Instant::now() < deadline {
            h.step();
        }
        assert!(!h.state().session.has_jobs());
        assert!(!h.state().jobs.close_after_saves, "close repeats on success or is cleared for a visible error");
        if success {
            assert!(h.state().ui.status.contains("Office-42"), "{}", h.state().ui.status);
            assert!(!h.state().ui.status_error);
        } else {
            assert!(h.state().ui.status.contains("queue refused"), "{}", h.state().ui.status);
            assert!(h.state().ui.status_error);
        }
    }
    // The job and its status do not ask the system spooler for its printers.
    assert_eq!(photocraft_engine::print_cmds::system_printer_listings(), 0, "a test asked the system spooler for its printers");
}

fn layer_count(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().doc.layers.len()
}

/// Free Transform the active layer to the right half of the canvas, then ↩.
fn transform_and_commit(h: &mut Harness<'static, Box<PhotocraftApp>>, copy: bool) {
    let ctx = h.ctx.clone();
    let app = h.state_mut();
    if copy { crate::transform_tool::begin_copy(app, &ctx) } else { crate::transform_tool::begin(app, &ctx) }.unwrap();
    move_box(app, [[160.0, 0.0], [320.0, 0.0], [320.0, 120.0], [160.0, 120.0]]);
    crate::transform_tool::commit(app);
}

/// Sets the open box's corners as one edit of the session.
fn move_box(app: &mut PhotocraftApp, corners: [[f64; 2]; 4]) {
    let session = &mut app.ui.transform.as_mut().unwrap().session;
    let before = *session.state();
    let mut after = before;
    after.quad = corners.map(|[x, y]| Point::new(x, y));
    session.apply(TransformEdit::Box(EditEvent::set(Mixed::Same(before), after, "Free Transform".into(), None)), 0.0);
}

#[test]
fn a_free_transform_commit_runs_in_the_background_and_keeps_its_preview() {
    let mut h = app_harness();
    let (layers, steps) = (layer_count(h.state()), h.state().session.active().unwrap().history.past_len());
    transform_and_commit(&mut h, true);
    let app = h.state();
    // The warp runs as a job; the moving pixels stay on screen until it lands, and the box's
    // history is closed meanwhile.
    let job = crate::transform_tool::committing(app).expect("the commit runs as a job");
    assert!(app.session.job(job).is_some_and(|j| j.label == "Free Transform"));
    assert!(app.ui.transform.is_some() && app.transform_preview.is_some());
    assert_eq!(crate::transform_tool::is_enabled(app, "edit.undo"), Some(false));
    assert!(h.state_mut().run("edit.undo", json!({})).is_err());
    crate::transform_tool::commit(h.state_mut());
    let t = Instant::now();
    while h.state().session.has_jobs() && t.elapsed() < Duration::from_secs(10) {
        h.step();
    }
    h.run_steps(2);
    let app = h.state();
    assert!(app.ui.transform.is_none() && app.transform_preview.is_none(), "the session ends with the job");
    // The copy and its transform are one step, as when the commit ran inline.
    let st = app.session.active().unwrap();
    assert_eq!((layer_count(app), st.history.past_len()), (layers + 1, steps + 1));
    assert_eq!(st.history.undo_label(), Some("Free Transform"));
    let moved = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().content_bounds();
    assert_eq!((moved.x0, moved.y0, moved.x1, moved.y1), (160, 0, 320, 120));
}

/// A copy of a turned, warped smart object, Warp mode, then OK with nothing touched: the job finds nothing changed, so
/// there is no step to fold the copy into. It stays its own step, and the step before it stays too (#27072).
#[test]
fn an_untouched_background_warp_of_a_copy_keeps_the_steps_before_it() {
    let mut h = app_harness();
    let ctx = h.ctx.clone();
    let app = h.state_mut();
    app.session.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.session.execute("edit.transform", json!({"rotate": 30})).unwrap();
    let st = app.session.active().unwrap();
    let r = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().content_bounds();
    let b = [r.x0, r.y0, r.x1, r.y1].map(f64::from);
    let mut mesh = photocraft_geom::warp::BezierMesh::identity(b, 1, 1);
    mesh.points[5][0] += 20.0;
    app.session.execute("edit.transform.warp", json!({"rect": b, "warp": photocraft_geom::warp::Warp::custom(mesh, b)})).unwrap();
    app.sync_views();
    let steps = app.session.active().unwrap().history.entries();

    crate::transform_tool::begin_copy(app, &ctx).unwrap();
    crate::transform_tool::begin_warp(app, &ctx).unwrap();
    let t = Instant::now();
    while h.state().ui.transform.as_ref().is_none_or(|t| t.session.warp().is_none()) && t.elapsed() < Duration::from_secs(10) {
        h.step();
    }
    crate::transform_tool::commit(h.state_mut());
    assert!(crate::transform_tool::committing(h.state()).is_some(), "the commit runs as a job");
    let t = Instant::now();
    while h.state().session.has_jobs() && t.elapsed() < Duration::from_secs(10) {
        h.step();
    }
    h.run_steps(2);
    let app = h.state();
    assert!(app.ui.transform.is_none(), "the session ends with the job");
    let now = app.session.active().unwrap().history.entries();
    assert_eq!(now[..steps.len()], steps, "nothing before the copy is lost");
    assert_eq!(now.len(), steps.len() + 1, "the copy is its own step");
}

#[test]
fn esc_cancels_a_background_free_transform_commit() {
    let mut h = app_harness();
    let (layers, steps) = (layer_count(h.state()), h.state().session.active().unwrap().history.past_len());
    let before = h.state().session.active().unwrap().doc.clone();
    transform_and_commit(&mut h, true);
    let job = crate::transform_tool::committing(h.state()).expect("the commit runs as a job");
    // Esc reaches the transform tool first (shortcuts), which cancels the job.
    crate::transform_tool::cancel(h.state_mut());
    h.run_steps(3);
    let app = h.state();
    assert!(app.session.job(job).is_none());
    assert!(app.ui.transform.is_none() && app.transform_preview.is_none());
    // The copy is taken back with the transform, leaving nothing to redo.
    let st = app.session.active().unwrap();
    assert_eq!((layer_count(app), st.history.past_len()), (layers, steps));
    assert!(!st.history.can_redo());
    assert_eq!(st.doc.layers.len(), before.layers.len());
}

/// Warp the active layer into an arc, then ↩.
fn warp_and_commit(h: &mut Harness<'static, Box<PhotocraftApp>>) {
    let ctx = h.ctx.clone();
    let app = h.state_mut();
    crate::transform_tool::begin(app, &ctx).unwrap();
    let session = &mut app.ui.transform.as_mut().unwrap().session;
    let rect = session.rect();
    let warp = photocraft_geom::warp::Warp::preset(photocraft_geom::warp::WarpStyle::Arc, 40.0, [rect.x0, rect.y0, rect.x1, rect.y1]);
    session.apply(TransformEdit::Warp(crate::state::SessionWarp::new(warp, false)), 0.0);
    crate::transform_tool::commit(app);
}

#[test]
fn a_warp_commit_runs_in_the_background_and_keeps_its_preview() {
    let mut h = app_harness();
    let steps = h.state().session.active().unwrap().history.past_len();
    warp_and_commit(&mut h);
    let app = h.state();
    let job = crate::transform_tool::committing(app).expect("the commit runs as a job");
    assert!(app.session.job(job).is_some_and(|j| j.label == "Warp"));
    assert!(app.ui.transform.is_some() && app.transform_preview.is_some());
    assert_eq!(h.state_mut().run("edit.undo", json!({})).err().as_deref(), Some("Warp is still being applied"));
    let t = Instant::now();
    while h.state().session.has_jobs() && t.elapsed() < Duration::from_secs(10) {
        h.step();
    }
    h.run_steps(2);
    let app = h.state();
    assert!(app.ui.transform.is_none() && app.transform_preview.is_none(), "the session ends with the job");
    let st = app.session.active().unwrap();
    assert_eq!(st.history.past_len(), steps + 1);
    assert_eq!(st.history.undo_label(), Some("Warp"));
    // The arc bulges the layer past its old edges.
    let b = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().content_bounds();
    assert_ne!(b, photocraft_geom::Rect::new(0, 0, 320, 240), "the layer was warped");
}

#[test]
fn esc_cancels_a_background_warp_commit() {
    let mut h = app_harness();
    let steps = h.state().session.active().unwrap().history.past_len();
    let before = h.state().session.active().unwrap().doc.clone();
    warp_and_commit(&mut h);
    let job = crate::transform_tool::committing(h.state()).expect("the commit runs as a job");
    crate::transform_tool::cancel(h.state_mut());
    h.run_steps(3);
    let app = h.state();
    assert!(app.session.job(job).is_none());
    assert!(app.ui.transform.is_none() && app.transform_preview.is_none());
    let st = app.session.active().unwrap();
    assert_eq!(st.history.past_len(), steps);
    let id = st.active_layer.unwrap();
    let px = |d: &photocraft_doc::Document| d.layer(id).unwrap().surface().unwrap().read_region(photocraft_geom::Rect::new(0, 0, 320, 240));
    assert_eq!(px(&st.doc), px(&before), "the layer is untouched");
}

/// #4559: a background open (the desktop app's) also warns, when its document arrives, about
/// type in a font that isn't installed.
#[test]
fn background_open_warns_about_missing_fonts() {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 40, "height": 20})).unwrap();
    s.execute("type.create", json!({"text": "Hi", "x": 2, "y": 12, "size": 10, "font": "NoSuchFamily4559"})).unwrap();
    let doc = (*s.active().unwrap().doc).clone();
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    // What the open job leaves behind: the decoded document in the session, then its result.
    let (index, _) = app.session.open_document(doc, None);
    let id = app.session.documents()[index].doc.id;
    super::finish_open(&mut app, "poster.psd", None, None, &json!({"document": index, "docId": id.0, "warnings": []}), None, None).unwrap();
    let want = vec!["font 'NoSuchFamily4559' is not installed; text may render using a fallback face".to_string()];
    assert!(app.ui.notices.last().is_some_and(|n| n.title.contains("poster.psd") && n.lines == want), "{:?}", app.ui.notices);
}

/// Verifies that jobs UI does not cancel active background jobs upon Escape keypress while splash is rendered.
#[test]
fn splash_active_blocks_escape_job_cancellation() {
    let mut h = app_harness();
    let gate = Arc::new(AtomicBool::new(false));
    let job = slow_job(h.state_mut(), &gate);
    assert!(h.state().session.job(job).is_some());

    let now = h.ctx.input(|i| i.time);
    let mut splash = crate::splash::SplashState::new();
    splash.start_time = Some(now - crate::splash::SPLASH_APPEAR_DELAY - 0.1);
    h.state_mut().splash = Some(splash);
    h.state_mut().system_ready_override = Some(false);

    // Press Escape key via Context input
    let ctx = h.ctx.clone();
    ctx.input_mut(|i| {
        i.events.push(egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE })
    });

    // Run tick; jobs_ui should NOT cancel the job while splash is rendered
    super::tick(h.state_mut(), &ctx);
    assert!(h.state().session.job(job).is_some(), "job must not be cancelled while splash is rendered");

    // Clean up
    gate.store(true, Ordering::Relaxed);
    let _ = h.state_mut().session.cancel_job(job);
}

/// Verifies that Escape still cancels an eligible background job during the splash appear delay before any overlay is shown.
#[test]
fn splash_appear_delay_allows_escape_job_cancellation() {
    let mut h = app_harness();
    let gate = Arc::new(AtomicBool::new(false));
    let job = slow_job(h.state_mut(), &gate);
    assert!(h.state().session.job(job).is_some());

    let ctx = h.ctx.clone();
    let now = ctx.input(|i| i.time);
    let mut splash = crate::splash::SplashState::new();
    splash.start_time = Some(now);
    assert!(!splash.should_render(now));
    h.state_mut().splash = Some(splash);
    h.state_mut().system_ready_override = Some(false);

    ctx.input_mut(|i| {
        i.events.push(egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE })
    });

    super::tick(h.state_mut(), &ctx);
    assert!(h.state().session.job(job).is_none(), "job must be cancelled by Escape during splash appear delay");

    gate.store(true, Ordering::Relaxed);
}

/// Verifies that jobs UI allows cancelling active jobs via Escape when injected input is pending even if splash is rendered.
#[test]
fn splash_injected_input_allows_escape_job_cancellation() {
    let mut h = app_harness();
    let gate = Arc::new(AtomicBool::new(false));
    let job = slow_job(h.state_mut(), &gate);
    assert!(h.state().session.job(job).is_some());

    let ctx = h.ctx.clone();
    let now = ctx.input(|i| i.time);
    let mut splash = crate::splash::SplashState::new();
    splash.start_time = Some(now - crate::splash::SPLASH_APPEAR_DELAY - 0.1);
    h.state_mut().splash = Some(splash);
    h.state_mut().system_ready_override = Some(false);

    // Queue injected input on the window host
    let host = craft::ui::runtime::windows::WindowHost::of(&ctx);
    host.inject_move(egui::ViewportId::ROOT, egui::Pos2::new(10.0, 10.0), craft::keymap::Mods::NONE, 0.0);
    assert!(!host.injected_idle());

    // Press Escape key via Context input
    ctx.input_mut(|i| {
        i.events.push(egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE })
    });

    // Run tick; jobs_ui SHOULD cancel the job because injected input is pending (splash_shortcuts_blocked is false)
    super::tick(h.state_mut(), &ctx);
    assert!(h.state().session.job(job).is_none(), "job must be cancelled when injected input is pending");

    // Clean up
    host.cancel_injected();
    gate.store(true, Ordering::Relaxed);
}

/// Verifies that splash dismisses immediately when failure notices arrive so errors are never hidden.
#[test]
fn splash_dismisses_when_notices_arrive_to_not_hide_failures() {
    let mut h = app_harness();
    let now = h.ctx.input(|i| i.time);
    let mut splash = crate::splash::SplashState::new();
    splash.start_time = Some(now);
    h.state_mut().splash = Some(splash);
    h.state_mut().system_ready_override = Some(false);

    // If a notice arrives (e.g. web preset loading failure), the splash must not hide it
    crate::notices::post(h.state_mut(), String::from("Preset warning"), vec!["Failed to load brush".into()], craft::theme::variant::Tone::Bad, None);
    assert!(!h.state().ui.notices.is_empty());

    // Step frame: frame logic checks for notices and dismisses splash immediately
    h.step();
    assert!(h.state().splash.is_none(), "splash must be dismissed so failure notices are not hidden");
}

/// Verifies that splash dismisses immediately when injected input or a screenshot capture request is pending.
#[test]
fn splash_dismisses_on_injected_input_or_pending_captures() {
    let mut h = app_harness();
    let now = h.ctx.input(|i| i.time);
    let mut splash = crate::splash::SplashState::new();
    splash.start_time = Some(now);
    h.state_mut().splash = Some(splash);
    h.state_mut().system_ready_override = Some(false);

    // If injected input is queued, splash dismisses immediately
    let host = craft::ui::runtime::windows::WindowHost::of(&h.ctx);
    host.inject_move(egui::ViewportId::ROOT, egui::Pos2::new(10.0, 10.0), craft::keymap::Mods::NONE, 0.0);
    h.step();
    assert!(h.state().splash.is_none(), "splash must dismiss when injected input is pending");
    host.cancel_injected();

    // If a capture request is pending, splash also dismisses immediately
    #[cfg(not(target_arch = "wasm32"))]
    {
        let mut splash2 = crate::splash::SplashState::new();
        splash2.start_time = Some(h.ctx.input(|i| i.time));
        h.state_mut().splash = Some(splash2);
        let (_req_tx, req_rx) = std::sync::mpsc::channel();
        let mut channel = craft::automation::control::ControlChannel::new(req_rx);
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut request = craft::automation::screenshot::ScreenshotRequest::new(1, egui::ViewportId::ROOT, tx);
        request.document = h.state().document_identity();
        channel.captures.admit(request, craft::ui::runtime::motion::now()).unwrap();
        h.state_mut().control = Some(channel);
        assert!(h.state().captures_pending());
        h.step();
        assert!(h.state().splash.is_none(), "splash must dismiss when capture is pending");
    }
}

/// Verifies that shortcuts remain available during splash appearance delay and are suppressed when splash renders.
#[test]
fn splash_shortcuts_gate_allows_shortcuts_during_appear_delay_and_suppresses_when_rendered() {
    let mut h = app_harness();
    let ctx = h.ctx.clone();
    let now = ctx.input(|i| i.time);

    // No splash: shortcuts not blocked
    assert!(!h.state().splash_shortcuts_blocked(&ctx, now));

    // 1. Splash is started but within appearance delay (< SPLASH_APPEAR_DELAY).
    // time_until_appearance is Some, should_render is false.
    let mut splash = crate::splash::SplashState::new();
    splash.start_time = Some(now);
    assert!(splash.time_until_appearance(now).is_some());
    assert!(!splash.should_render(now));
    h.state_mut().splash = Some(splash);
    h.state_mut().system_ready_override = Some(false);

    // Shortcuts remain unblocked during appearance delay
    assert!(!h.state().splash_shortcuts_blocked(&ctx, now), "shortcuts must remain available during appearance delay when splash is not visible");

    // 2. Splash past appearance delay while system is not ready: actually rendering on screen.
    // should_render is true, time_until_appearance is None.
    assert!(!h.state().system_ready());
    let rendered_now = now + crate::splash::SPLASH_APPEAR_DELAY + 0.1;
    let mut splash_rendered = crate::splash::SplashState::new();
    splash_rendered.start_time = Some(now);
    assert!(splash_rendered.time_until_appearance(rendered_now).is_none());
    assert!(splash_rendered.should_render(rendered_now));
    h.state_mut().splash = Some(splash_rendered);

    // Shortcuts are suppressed while splash renders before system is ready
    assert!(h.state().splash_shortcuts_blocked(&ctx, rendered_now), "shortcuts must be suppressed on frames where splash is rendered");

    // 3. Injected input bypasses splash suppression for automated testing
    let host = craft::ui::runtime::windows::WindowHost::of(&ctx);
    host.inject_move(egui::ViewportId::ROOT, egui::Pos2::new(10.0, 10.0), craft::keymap::Mods::NONE, 0.0);
    assert!(!h.state().splash_shortcuts_blocked(&ctx, rendered_now), "shortcuts must not be blocked when injected input is active");
    host.cancel_injected();

    // 4. Once splash is dismissed, shortcuts are unblocked immediately
    if let Some(s) = h.state_mut().splash.as_mut() {
        s.dismiss();
    }
    assert!(!h.state().splash_shortcuts_blocked(&ctx, rendered_now), "shortcuts must be unblocked once splash is dismissed");

    // 5. Notices posted (e.g. during jobs_ui::tick) unblock shortcuts since splash will be dismissed
    let mut splash_active = crate::splash::SplashState::new();
    splash_active.start_time = Some(now);
    h.state_mut().splash = Some(splash_active);
    crate::notices::post(h.state_mut(), String::from("Notice"), vec!["Warning".into()], craft::theme::variant::Tone::Neutral, None);
    assert!(!h.state().ui.notices.is_empty());
    assert!(!h.state().splash_shortcuts_blocked(&ctx, rendered_now), "shortcuts must not be blocked when notices are present");
    h.state_mut().ui.notices.clear();

    // 6. System readiness unblocks shortcuts matching splash dismissal in ui_frame
    h.state_mut().system_ready_override = Some(true);
    assert!(h.state().system_ready());
    assert!(!h.state().splash_shortcuts_blocked(&ctx, rendered_now), "shortcuts must be unblocked once system is ready");
}

/// Frame-level integration test: verifies that when a background job completes with an error
/// (posting a notice) during `jobs_ui::tick` while the splash screen is visible past its appearance delay,
/// the splash is dismissed immediately so failure notices are never hidden and shortcuts work right after.
#[test]
fn splash_shortcuts_unblocked_when_job_fails_with_notice_during_tick() {
    let mut h = app_harness();
    let ctx = h.ctx.clone();
    let now = ctx.input(|i| i.time);

    // Initial state: tool is Move.
    h.state_mut().ui.tool = crate::Tool::Move;
    assert_eq!(h.state().ui.tool, crate::Tool::Move);

    // Configure splash past appearance delay while system readiness is pending (e.g. font scan in flight).
    let mut splash = crate::splash::SplashState::new();
    splash.start_time = Some(now - crate::splash::SPLASH_APPEAR_DELAY - 0.1);
    h.state_mut().splash = Some(splash);
    h.state_mut().system_ready_override = Some(false);

    // Verify initial condition: shortcuts are blocked while splash renders without notices.
    assert!(h.state().splash_shortcuts_blocked(&ctx, now), "shortcuts must be blocked while splash renders past appear delay");

    // Phase 1: Verify control behavior - a key press is suppressed while splash is visible without notices.
    h.key_press(egui::Key::B);
    h.run_steps(2);
    assert_eq!(h.state().ui.tool, crate::Tool::Move, "tool shortcut must not run while splash is visible without notices");

    // Restore splash for Phase 2: background job completes with an error during tick.
    let now2 = ctx.input(|i| i.time);
    let mut splash2 = crate::splash::SplashState::new();
    splash2.start_time = Some(now2 - crate::splash::SPLASH_APPEAR_DELAY - 0.1);
    h.state_mut().splash = Some(splash2);

    let r = h
        .state_mut()
        .session
        .start_job(
            "test.failing_job",
            json!({}),
            "Failing Filter",
            false,
            |_ctx| Err(photocraft_engine::EngineError::Other("simulated worker failure".into())),
            |_s, ()| Ok(json!({})),
        )
        .unwrap();
    let Started::Job(id) = r else {
        panic!("expected background job");
    };

    // Wait for the failed job to finish; wait_job records the failure event for tick to drain.
    assert!(h.state_mut().session.wait_job(id).is_err());

    // Step frame: jobs_ui::tick posts the failure notice, unblocking splash gating and dismissing splash in ui_frame.
    h.step();
    assert!(h.state().splash.is_none(), "splash must be dismissed in ui_frame when notices arrive");
    assert!(!h.state().ui.notices.is_empty() || !crate::notices::shown(h.state(), &ctx).is_empty(), "failed background job must post a notice");

    // Subsequent key press ('B' for Brush tool) executes normally.
    // Give the two key events the same input time: this is a tap, even in the slow job harness.
    let tap_time = h.ctx.input(|i| i.time) + 1.0 / 60.0;
    h.input_mut().time = Some(tap_time);
    h.key_press(egui::Key::B);
    for _ in 0..2 {
        h.step();
    }
    assert_eq!(h.state().ui.tool, crate::Tool::Brush, "shortcuts::handle must execute once splash dismisses on notice");
}

/// Regression test: holding the erase key (`~`) across the splash appearance boundary and releasing it
/// on a splash-blocked frame must still clear `held_erase` rather than leaving it stuck after dismissal.
#[test]
fn splash_preserves_erase_key_release_across_boundary() {
    let mut h = Harness::builder().with_size(vec2(1280.0, 800.0)).with_max_steps(8).with_step_dt(1.0 / 60.0).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 320, "height": 240})).unwrap();
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), s, crate::Services::default());
        app.ui.tool = crate::Tool::Brush;
        app
    });
    h.run_steps(4);

    let ctx = h.ctx.clone();
    let start = ctx.input(|i| i.time);
    let mut splash = crate::splash::SplashState::new();
    splash.start_time = Some(start);
    h.state_mut().splash = Some(splash);
    h.state_mut().system_ready_override = Some(false);
    assert!(!h.state().splash_shortcuts_blocked(&ctx, start), "shortcuts must be allowed during appear delay");

    // Press and hold `~` before the splash appears.
    h.event(egui::Event::Key { key: egui::Key::Backtick, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE });
    h.run_steps(2);
    assert!(h.state().held_erase, "held_erase must be true after pressing erase key before splash renders");

    // Advance past SPLASH_APPEAR_DELAY while holding `~`.
    for _ in 0..16 {
        if h.state().splash_shortcuts_blocked(&ctx, ctx.input(|i| i.time)) {
            break;
        }
        h.step();
    }
    assert!(h.state().splash_shortcuts_blocked(&ctx, ctx.input(|i| i.time)), "splash must block shortcuts after appear delay");
    assert!(h.state().held_erase, "held_erase must stay true across the splash boundary while held");

    // Release `~` on a splash-blocked frame.
    h.event(egui::Event::Key { key: egui::Key::Backtick, physical_key: None, pressed: false, repeat: false, modifiers: egui::Modifiers::NONE });
    h.run_steps(2);
    assert!(h.state().splash.is_some(), "releasing the erase key must not dismiss the splash");
    assert!(h.state().splash_shortcuts_blocked(&ctx, ctx.input(|i| i.time)), "splash must remain shortcut-blocked");

    // Dismiss the splash and verify held_erase is false.
    h.state_mut().system_ready_override = Some(true);
    h.run_steps(2);
    assert!(h.state().splash.is_none(), "splash must dismiss once system is ready");
    assert!(!h.state().held_erase, "held_erase must be false after splash dismissal");
}

/// Regression test: holding a spring-loaded tool letter (`H`) across the splash appearance boundary
/// and releasing it on a splash-blocked frame must still release the spring hold so the previous
/// tool is restored once the splash dismisses.
#[test]
fn splash_preserves_spring_tool_release_across_boundary() {
    let mut h = Harness::builder().with_size(vec2(1280.0, 800.0)).with_max_steps(8).with_step_dt(1.0 / 60.0).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 320, "height": 240})).unwrap();
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), s, crate::Services::default());
        app.ui.tool = crate::Tool::Brush;
        app
    });
    h.run_steps(4);

    let ctx = h.ctx.clone();
    let start = ctx.input(|i| i.time);
    let mut splash = crate::splash::SplashState::new();
    splash.start_time = Some(start);
    h.state_mut().splash = Some(splash);
    h.state_mut().system_ready_override = Some(false);
    assert!(!h.state().splash_shortcuts_blocked(&ctx, start), "shortcuts must be allowed during appear delay");

    // Press and hold `H` (Hand tool) before the splash appears.
    h.event(egui::Event::Key { key: egui::Key::H, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE });
    h.run_steps(2);
    assert_eq!(h.state().ui.tool, crate::Tool::Hand, "H must pick Hand tool while shortcuts are allowed");
    assert!(h.state().ui.spring.is_some(), "holding H must record a spring-loaded tool hold");

    // Advance past SPLASH_APPEAR_DELAY and past the default spring-loaded hold threshold (200 ms).
    for _ in 0..30 {
        let now = ctx.input(|i| i.time);
        if h.state().splash_shortcuts_blocked(&ctx, now) && now >= start + 0.30 {
            break;
        }
        h.step();
    }
    let blocked_now = ctx.input(|i| i.time);
    assert!(h.state().splash_shortcuts_blocked(&ctx, blocked_now), "splash must block shortcuts after appear delay");
    assert!(blocked_now >= start + 0.30, "elapsed time must exceed spring-loaded hold threshold");

    // Release `H` on a splash-blocked frame.
    h.event(egui::Event::Key { key: egui::Key::H, physical_key: None, pressed: false, repeat: false, modifiers: egui::Modifiers::NONE });
    h.run_steps(2);
    assert!(h.state().splash.is_some(), "releasing H must not dismiss the splash");
    assert!(h.state().splash_shortcuts_blocked(&ctx, ctx.input(|i| i.time)), "splash must remain shortcut-blocked");

    // Dismiss the splash and verify the previous tool (Brush) is restored and no spring hold remains.
    h.state_mut().system_ready_override = Some(true);
    h.run_steps(3);
    assert!(h.state().splash.is_none(), "splash must dismiss once system is ready");
    assert!(h.state().ui.spring.is_none(), "spring hold must not remain stuck after splash dismissal");
    assert_eq!(h.state().ui.tool, crate::Tool::Brush, "previous tool must be restored after releasing H across splash boundary");
}

/// Regression test: holding Toggle Preview Mode (`N` on Object Selection) across the splash
/// appearance boundary and releasing it on a splash-blocked frame must clear the all-objects preview.
#[test]
fn splash_preserves_preview_mode_release_across_boundary() {
    let mut h = Harness::builder().with_size(vec2(1280.0, 800.0)).with_max_steps(8).with_step_dt(1.0 / 60.0).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 320, "height": 240})).unwrap();
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), s, crate::Services::default());
        app.ui.tool = crate::Tool::ObjectSelection;
        app
    });
    h.run_steps(4);

    let ctx = h.ctx.clone();
    let start = ctx.input(|i| i.time);
    let mut splash = crate::splash::SplashState::new();
    splash.start_time = Some(start);
    h.state_mut().splash = Some(splash);
    h.state_mut().system_ready_override = Some(false);
    assert!(!h.state().splash_shortcuts_blocked(&ctx, start), "shortcuts must be allowed during appear delay");

    // Press and hold `N` before the splash appears.
    h.event(egui::Event::Key { key: egui::Key::N, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE });
    h.run_steps(2);
    assert!(h.state().ui.tool_options.object_show_all_objects, "holding N must enable Object Selection all-objects preview");

    // Advance past SPLASH_APPEAR_DELAY while holding `N`.
    for _ in 0..16 {
        if h.state().splash_shortcuts_blocked(&ctx, ctx.input(|i| i.time)) {
            break;
        }
        h.step();
    }
    assert!(h.state().splash_shortcuts_blocked(&ctx, ctx.input(|i| i.time)), "splash must block shortcuts after appear delay");
    assert!(h.state().ui.tool_options.object_show_all_objects, "preview must stay active while N is held");

    // Release `N` on a splash-blocked frame.
    h.event(egui::Event::Key { key: egui::Key::N, physical_key: None, pressed: false, repeat: false, modifiers: egui::Modifiers::NONE });
    h.run_steps(2);
    assert!(h.state().splash.is_some(), "releasing N must not dismiss the splash");
    assert!(h.state().splash_shortcuts_blocked(&ctx, ctx.input(|i| i.time)), "splash must remain shortcut-blocked");
    assert!(!h.state().ui.tool_options.object_show_all_objects, "releasing N across splash boundary must clear preview");

    // Dismiss the splash and verify preview stays off.
    h.state_mut().system_ready_override = Some(true);
    h.run_steps(2);
    assert!(h.state().splash.is_none(), "splash must dismiss once system is ready");
    assert!(!h.state().ui.tool_options.object_show_all_objects, "preview must remain off after splash dismissal");
}

fn identity_app() -> Box<PhotocraftApp> {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 8, "height": 6})).unwrap();
    session.execute("layer.new.layer", json!({})).unwrap();
    session.execute("edit.fill", json!({"color": "#336699"})).unwrap();
    session.active_mut().unwrap().path = Some("accepted-control.pcraft".into());
    assert!(session.active().unwrap().is_dirty());
    PhotocraftApp::new(session, crate::Services::default())
}

fn identity_png(profile: Option<craft::cms::Builtin>) -> Vec<u8> {
    let app = identity_app();
    let mut doc = (*app.session.active().unwrap().doc).clone();
    doc.icc_profile = profile.map(|profile| profile.profile().to_bytes());
    photocraft_io::export(&doc, "synthetic.png", &Default::default()).unwrap().bytes
}

/// Complete the real decoder/apply path without delivering its result to the UI yet. This is
/// the same boundary as a poll that applies all ready jobs before handling their UI events.
fn completed_identity_open(app: &mut PhotocraftApp, name: &str, bytes: Vec<u8>) -> Value {
    match app.session.start_open(name, photocraft_engine::jobs::OpenSource::Bytes(Arc::new(bytes))).unwrap() {
        Started::Done(result) => result,
        Started::Job(job) => app.session.wait_job(job).unwrap(),
    }
}

struct IdentityControl {
    doc: Arc<photocraft_doc::Document>,
    path: Option<String>,
    revision: u64,
    saved_revision: u64,
    history: usize,
    redo: bool,
}

impl IdentityControl {
    fn capture(app: &PhotocraftApp) -> Self {
        let state = app.session.active().unwrap();
        Self {
            doc: state.doc.clone(),
            path: state.path.clone(),
            revision: state.revision,
            saved_revision: state.saved_revision,
            history: state.history.past_len(),
            redo: state.history.can_redo(),
        }
    }

    fn assert_untouched(&self, app: &PhotocraftApp) {
        let state = app.session.documents().iter().find(|state| state.doc.id == self.doc.id).expect("the accepted control remains open");
        assert!(Arc::ptr_eq(&state.doc, &self.doc), "the accepted control's pixels and document data must not change");
        assert_eq!(state.path, self.path, "an import must not rebind another document's save path");
        assert_eq!(
            (state.revision, state.saved_revision, state.history.past_len(), state.history.can_redo()),
            (self.revision, self.saved_revision, self.history, self.redo)
        );
        assert!(state.is_dirty(), "the unrelated document must still need saving");
    }
}

/// Exercise the consumer separately from the engine result-schema regression: the identity is
/// observed from the real imported document, then supplied even on the old producer.
fn identified_result(app: &PhotocraftApp, mut result: Value) -> (Value, photocraft_doc::DocId) {
    let id = app.session.documents()[result["document"].as_u64().unwrap() as usize].doc.id;
    result["docId"] = json!(id.0);
    (result, id)
}

#[test]
fn open_identity_survives_tab_reordering() {
    let mut app = identity_app();
    let control = IdentityControl::capture(&app);
    let result = completed_identity_open(&mut app, "imported.png", identity_png(None));
    let (result, imported) = identified_result(&app, result);
    let old_index = result["document"].as_u64().unwrap() as usize;
    app.session.move_document(old_index, 0).unwrap();
    assert_eq!(app.session.documents()[old_index].doc.id, control.doc.id);
    super::finish_open(&mut app, "imported.png", Some("imported.png"), None, &result, None, None).unwrap();
    control.assert_untouched(&app);
    assert_eq!(app.session.active().unwrap().doc.id, imported);
    assert_eq!(app.session.active().unwrap().path.as_deref(), Some("imported.png"));
}

#[test]
fn open_identity_survives_an_earlier_tab_closing() {
    let mut app = identity_app();
    let control = IdentityControl::capture(&app);
    app.session.execute("file.new", json!({"width": 2, "height": 2})).unwrap();
    let result = completed_identity_open(&mut app, "imported.png", identity_png(None));
    let (result, imported) = identified_result(&app, result);
    app.session.close(1).unwrap();
    app.session.set_active(0);
    super::finish_open(&mut app, "imported.png", Some("imported.png"), None, &result, Some(0), None).unwrap();
    control.assert_untouched(&app);
    assert_eq!(app.session.active().unwrap().doc.id, imported);
    assert_eq!(app.session.documents()[0].doc.id, imported, "the requested destination slot applies to the correct document");
}

#[test]
fn open_identity_rejects_closed_missing_and_invalid_identities() {
    for identity in [None, Some(Value::Null), Some(json!("not-an-id")), Some(json!(-1)), Some(json!(u64::MAX)), Some(json!(1.5))] {
        let mut app = identity_app();
        let control = IdentityControl::capture(&app);
        let result = completed_identity_open(&mut app, "closed.png", identity_png(None));
        let (mut result, imported) = identified_result(&app, result);
        app.session.close(result["document"].as_u64().unwrap() as usize).unwrap();
        // A reused/stale index must never become permission to finish another document.
        result["document"] = json!(0);
        match identity {
            None => {
                result.as_object_mut().unwrap().remove("docId");
            }
            Some(value) => result["docId"] = value,
        }
        assert!(
            super::finish_open(&mut app, "closed.png", Some("closed.png"), None, &result, Some(0), None).is_err(),
            "invalid identity was accepted: {result}"
        );
        control.assert_untouched(&app);
        assert_eq!(app.session.active().unwrap().doc.id, control.doc.id);
        assert_eq!(app.session.documents().len(), 1);
        result["docId"] = json!(imported.0);
        assert!(
            super::finish_open(&mut app, "closed.png", Some("closed.png"), None, &result, None, None).is_err(),
            "a closed identity must not fall back to the old tab index"
        );
        control.assert_untouched(&app);
    }
}

#[test]
fn open_identity_keeps_same_poll_results_in_the_profile_queue() {
    let mut app = identity_app();
    let control = IdentityControl::capture(&app);
    app.session.execute("edit.colorSettings", json!({"askOnMismatch": true, "askOnMissing": false, "policyRgb": "preserve"})).unwrap();
    let mismatched = identity_png(craft::cms::Builtin::from_id("adobe-rgb-compat"));
    let prompt = completed_identity_open(&mut app, "profile.png", mismatched);
    assert!(prompt["held"].as_u64().is_some());
    let first = completed_identity_open(&mut app, "first.png", identity_png(None));
    let (first, first_id) = identified_result(&app, first);
    let second = completed_identity_open(&mut app, "second.png", identity_png(None));
    let (second, second_id) = identified_result(&app, second);
    // All engine applies have finished. Handling the first ordinary result removes its tab,
    // shifting the second result before its UI callback runs.
    super::finish_open(&mut app, "profile.png", Some("profile.png"), None, &prompt, None, None).unwrap();
    super::finish_open(&mut app, "first.png", Some("first.png"), None, &first, None, None).unwrap();
    super::finish_open(&mut app, "second.png", Some("second.png"), None, &second, None, None).unwrap();
    assert_eq!(app.held_opens.iter().map(|held| held.name.as_str()).collect::<Vec<_>>(), ["profile.png", "first.png", "second.png"]);
    assert_eq!(app.held_opens.iter().skip(1).map(|held| held.doc.id).collect::<Vec<_>>(), [first_id, second_id]);
    assert_eq!(app.session.documents().len(), 1, "both completed imports wait behind the profile prompt");
    control.assert_untouched(&app);
    assert_eq!(crate::open_prompt::answer(&mut app, None).unwrap()["cancelled"], 3);
    assert!(app.held_opens.is_empty());
    control.assert_untouched(&app);
}

/// Cancel on a profile prompt stops the whole open request: files still queued behind the job
/// limit do not start later (#23908).
#[test]
fn cancelling_the_open_prompt_drops_files_queued_past_the_job_limit() {
    let mut app = identity_app();
    for name in ["late1.png", "late2.png"] {
        app.jobs.pending_opens.push_back(super::PendingOpen::path(name.into(), None, None));
    }
    assert_eq!(crate::open_prompt::answer(&mut app, None).unwrap()["cancelled"], 2);
    assert!(app.jobs.pending_opens.is_empty(), "nothing is left to start once slots free");
}

#[test]
fn asynchronous_place_completion_displays_result_warnings() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width":2,"height":2})).unwrap();
    let doc = app.session.active().unwrap().doc.id;
    let warning = "SVG: 1 embedded image was omitted";
    let place = super::PlaceJob { job: JobId(1), name: "omitted.svg".into(), doc };
    // A frame placement bypasses transform startup but must still display its warnings.
    super::finish_place(&mut app, &egui::Context::default(), place, photocraft_engine::jobs::JobOutcome::Done(json!({"frame":1,"warnings":[warning]})));
    assert!(app.ui.notices.iter().any(|notice| notice.lines.iter().any(|line| line == warning)));
}

/// Verifies the splash screen's AccessKit accessibility tree while active (indeterminate progress
/// indicator, expected labels, and workspace controls hidden) and confirms clean restoration after dismissal.
#[test]
fn splash_accessibility_tree_exposes_indeterminate_progress_and_hides_workspace() {
    use egui::accesskit::Role;

    let mut h = app_harness();
    let now = h.ctx.input(|i| i.time);
    let mut splash = crate::splash::SplashState::new();
    splash.start_time = Some(now - crate::splash::SPLASH_APPEAR_DELAY - 0.1);
    h.state_mut().splash = Some(splash);
    h.state_mut().system_ready_override = Some(false);
    h.run_steps(2);

    // Indeterminate progress indicator must expose the status label without a fabricated numeric value.
    let progress_nodes: Vec<_> = h.query_all_by_role(Role::ProgressIndicator).collect();
    assert_eq!(progress_nodes.len(), 1, "expected exactly one splash ProgressIndicator node");
    let progress_acc = progress_nodes[0].accesskit_node();
    assert_eq!(progress_acc.label().as_deref(), Some("Loading workspace & font assets…"));
    assert_eq!(progress_acc.numeric_value(), None, "indeterminate splash progress must not expose a fabricated numeric value");

    // Expected splash copy must be present in the accessibility tree.
    let expected_tagline = format!("v{}  ·  Open Source Native Image Editor", env!("CARGO_PKG_VERSION"));
    let labels: Vec<String> = h
        .query_all_by_role(Role::Label)
        .filter_map(|n| {
            let acc = n.accesskit_node();
            acc.label().or_else(|| acc.value().map(|v| v.to_string()))
        })
        .collect();
    for required in ["PhotoCraft", expected_tagline.as_str(), "Loading workspace & font assets…", "Click anywhere to skip"] {
        assert!(labels.iter().any(|l| l == required), "missing splash accessibility label {required:?} in {labels:?}");
        assert!(h.query_by_role_and_label(Role::Label, required).is_some(), "kittest role+label query did not find {required:?}");
    }

    // Main workspace menus/controls must not be exposed while splash replaces the workspace body.
    assert!(h.query_by_label("File").is_none(), "workspace File menu must not appear while splash is active");

    // Once system readiness completes, splash disappears from the tree and workspace menus return.
    h.state_mut().system_ready_override = Some(true);
    h.run_steps(3);
    assert!(h.state().splash.is_none(), "splash must dismiss once system is ready");
    assert_eq!(h.query_all_by_role(Role::ProgressIndicator).count(), 0, "splash progress must leave tree on dismissal");
    assert!(h.query_by_label("Click anywhere to skip").is_none(), "skip hint must leave tree on dismissal");
    assert!(h.query_by_label("File").is_some(), "workspace File menu must return after splash dismissal");
}

/// Verifies that dismissing a visible splash still paints it on the dismissal pass (no blank frame)
/// and blocks the dismissal key from reaching the workspace while scheduling the workspace next pass.
#[test]
fn splash_dismissal_pass_paints_splash_and_blocks_workspace_input() {
    use egui::accesskit::Role;

    let mut h = app_harness();
    h.state_mut().ui.tool = crate::Tool::Move;
    let now = h.ctx.input(|i| i.time);
    let mut splash = crate::splash::SplashState::new();
    splash.start_time = Some(now - crate::splash::SPLASH_APPEAR_DELAY - 0.1);
    h.state_mut().splash = Some(splash);
    h.state_mut().system_ready_override = Some(false);
    h.run_steps(2);

    assert_eq!(h.query_all_by_role(Role::ProgressIndicator).count(), 1, "splash must be visible before dismissal");
    assert!(h.query_by_label("File").is_none(), "workspace must be hidden while splash is visible");

    // Dismiss the visible splash with a single key-down event so `h.step()` runs only the dismissal pass.
    h.key_down(egui::Key::B);
    h.step();

    // On the dismissal pass itself: splash is cleared and scheduled for next frame, but still painted here.
    assert!(h.state().splash.is_none(), "splash state must clear on dismissal");
    assert_eq!(h.query_all_by_role(Role::ProgressIndicator).count(), 1, "splash must still paint on the dismissal pass");
    assert!(h.query_by_label("PhotoCraft").is_some(), "splash title must remain on the dismissal pass");
    assert!(h.query_by_label("File").is_none(), "workspace must not render on the dismissal pass");
    assert_eq!(h.state().ui.tool, crate::Tool::Move, "dismissal keypress must not leak to workspace shortcuts");

    // Next pass presents the workspace without executing the dismissal key.
    h.key_up(egui::Key::B);
    h.run_steps(2);
    assert_eq!(h.query_all_by_role(Role::ProgressIndicator).count(), 0, "splash must be gone after repaint");
    assert!(h.query_by_label("File").is_some(), "workspace must appear on the scheduled repaint");
    assert_eq!(h.state().ui.tool, crate::Tool::Move, "tool must remain Move after dismissal");
}

/// Verifies that splash layout and typography scale cleanly across DPI factors, `UiFontSize`
/// settings, themes, and tight logical viewports without clipping or overlapping nodes.
#[test]
fn splash_visual_scaling_fits_within_viewport_and_card_across_dpi_and_font_sizes() {
    use egui::accesskit::Role;

    struct ScaleCase {
        name: &'static str,
        size: egui::Vec2,
        native_ppp: f32,
        ui_scale: &'static str,
        ui_font_size: &'static str,
        theme: &'static str,
    }

    let cases = [
        ScaleCase { name: "100% Small Pro", size: vec2(1440.0, 900.0), native_ppp: 1.0, ui_scale: "auto", ui_font_size: "small", theme: "pro" },
        ScaleCase { name: "150% Small Pro", size: vec2(1440.0, 900.0), native_ppp: 1.5, ui_scale: "auto", ui_font_size: "small", theme: "pro" },
        ScaleCase { name: "200% Small Pro", size: vec2(1440.0, 900.0), native_ppp: 2.0, ui_scale: "auto", ui_font_size: "small", theme: "pro" },
        ScaleCase { name: "100% Large StudioLight", size: vec2(1440.0, 900.0), native_ppp: 1.0, ui_scale: "100", ui_font_size: "large", theme: "studioLight" },
        ScaleCase { name: "200% Large Pro", size: vec2(1440.0, 900.0), native_ppp: 2.0, ui_scale: "200", ui_font_size: "large", theme: "pro" },
        ScaleCase { name: "Compact 640x360 @200%", size: vec2(640.0, 360.0), native_ppp: 2.0, ui_scale: "auto", ui_font_size: "small", theme: "pro" },
        ScaleCase { name: "Narrow 500x300 Medium", size: vec2(500.0, 300.0), native_ppp: 1.5, ui_scale: "auto", ui_font_size: "medium", theme: "studio" },
    ];

    for case in cases {
        let mut h = Harness::builder().with_size(case.size).with_pixels_per_point(case.native_ppp).with_max_steps(8).build_eframe(|cc| {
            PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
            let s = photocraft_engine::Session::new();
            PhotocraftApp::with_context(cc.egui_ctx.clone(), s, crate::Services::default())
        });
        h.input_mut().viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(case.native_ppp);
        h.state_mut()
            .run(
                "prefs.set",
                json!({"values": {
                    "interface.uiScale": case.ui_scale,
                    "interface.uiFontSize": case.ui_font_size,
                    "interface.theme": case.theme,
                }}),
            )
            .unwrap();
        h.run_steps(4);

        let now = h.ctx.input(|i| i.time);
        let mut splash = crate::splash::SplashState::new();
        splash.start_time = Some(now - crate::splash::SPLASH_APPEAR_DELAY - 0.1);
        h.state_mut().splash = Some(splash);
        h.state_mut().system_ready_override = Some(false);
        h.run_steps(3);

        let screen_rect = h.ctx.content_rect();
        let card_rect = h.state().splash.as_ref().and_then(|s| s.last_card_rect).expect("splash card rect recorded");
        assert!(screen_rect.expand(1.0).contains_rect(card_rect), "{}: card_rect {card_rect:?} escaped screen_rect {screen_rect:?}", case.name);

        let mut vertical_rects = Vec::new();
        for node in h.query_all_by_role(Role::Label).chain(h.query_all_by_role(Role::ProgressIndicator)) {
            let r = node.rect();
            let acc = node.accesskit_node();
            let label = acc.label().or_else(|| acc.value().map(|v| v.to_string()));
            assert!(r.is_finite() && r.width() > 0.0 && r.height() > 0.0, "{}: invalid rect {r:?}", case.name);
            assert!(card_rect.expand(2.0).contains_rect(r), "{}: node {:?} rect {r:?} overflowed card_rect {card_rect:?}", case.name, label);
            vertical_rects.push((r.min.y, r.max.y, label));
        }
        assert!(vertical_rects.len() >= 5, "{}: expected at least 5 splash content nodes, got {}", case.name, vertical_rects.len());
        vertical_rects.sort_by(|a, b| a.0.total_cmp(&b.0));
        for pair in vertical_rects.windows(2) {
            assert!(
                pair[0].1 <= pair[1].0 + 1.0,
                "{}: overlapping splash nodes {:?} (max_y={}) and {:?} (min_y={})",
                case.name,
                pair[0].2,
                pair[0].1,
                pair[1].2,
                pair[1].0
            );
        }
    }
}

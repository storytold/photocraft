use super::*;
use crate::{Recoverable, Services};
use photocraft_doc::{Color, ColorMode, Document, SampleType, Size};
use photocraft_engine::Session;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

fn document(name: &str) -> Document {
    Document::with_background(name, Size::new(4, 3), ColorMode::Rgb, SampleType::U16, Color::WHITE)
}

fn entry(key: &str, doc: Document) -> Recoverable {
    Recoverable { key: key.into(), name: doc.name.clone(), path: Some("original.psb".into()), load: Box::new(move || Ok(doc)) }
}

type RecoveryLog = Arc<Mutex<Vec<String>>>;

fn services(entries: Vec<Recoverable>) -> (Services, RecoveryLog) {
    let mut entries = Some(entries);
    let log: RecoveryLog = Arc::default();
    let (adopted, discarded) = (log.clone(), log.clone());
    (
        Services {
            recover: Some(Box::new(move || entries.take().unwrap_or_default())),
            adopt_autosave: Some(Box::new(move |id, key| {
                adopted.lock().unwrap().push(format!("adopt {id} {key}"));
                true
            })),
            discard_autosave: Some(Box::new(move |id| discarded.lock().unwrap().push(format!("discard {id}")))),
            ..Default::default()
        },
        log,
    )
}

// Dropping `release` on an assertion failure also unblocks the worker.
fn gated(doc: Document) -> (Recoverable, mpsc::Receiver<()>, mpsc::Sender<()>, mpsc::Receiver<()>) {
    let (started, start) = mpsc::channel();
    let (release, wait) = mpsc::channel();
    let (finished, finish) = mpsc::channel();
    let mut item = entry("pending", doc.clone());
    item.load = Box::new(move || {
        let _ = started.send(());
        wait.recv_timeout(Duration::from_secs(10)).map_err(|e| e.to_string())?;
        let _ = finished.send(());
        Ok(doc)
    });
    (item, start, release, finish)
}

fn frame(app: &mut PhotocraftApp, ctx: &egui::Context) {
    ctx.run_ui(egui::RawInput::default(), |ui| {
        super::save::tick(app, ui.ctx(), Instant::now());
        crate::jobs_ui::tick(app, ui.ctx());
    })
    .textures_delta
    .clear();
}

fn settle(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        frame(app, ctx);
        if !app.session.has_jobs() && app.prefs_rt.recovery_queue.is_empty() {
            return;
        }
        assert!(Instant::now() < deadline, "recovery did not finish");
        std::thread::yield_now();
    }
}

#[test]
fn recovery_is_deferred_until_after_app_construction() {
    let calls = Arc::new(AtomicUsize::new(0));
    let called = calls.clone();
    let services = Services {
        recover: Some(Box::new(move || {
            called.fetch_add(1, Ordering::SeqCst);
            Vec::new()
        })),
        ..Default::default()
    };
    let app = PhotocraftApp::new(Session::new(), services);
    assert!(app.session.prefs().file_handling.recover_on_launch);
    assert_eq!(calls.load(Ordering::SeqCst), 0, "recovery must not hold up creation of the application window");
}

#[test]
fn recovery_keeps_frames_and_editing_live_and_adopts_the_admitted_document() {
    let mut doc = document("Recovered");
    doc.layers[0].surface_mut().unwrap().write_pixel(1, 2, &[1.0, 0.0, 0.0, 1.0]);
    let original = doc.clone();
    let (pending, started, release, finished) = gated(doc);
    let (services, log) = services(vec![pending]);
    let mut app = PhotocraftApp::new(Session::new(), services);
    let ctx = app.ctx().clone();
    assert!(app.session.documents().is_empty());
    frame(&mut app, &ctx);
    started.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(app.session.has_jobs());
    assert!(log.lock().unwrap().is_empty());
    // Opening a copy while decoding exercises ID collision handling as well as focus retention.
    app.session.add_document(original.clone(), Some("working.psb".into()));
    let working_id = app.session.active().unwrap().doc.id;
    app.run("edit.fill", json!({"color": "#0000ff"})).unwrap();
    for _ in 0..3 {
        frame(&mut app, &ctx);
        assert_eq!(app.session.documents().len(), 1);
    }
    assert_eq!(app.session.active().unwrap().doc.layers[0].surface().unwrap().pixel(1, 2), vec![0.0, 0.0, 1.0, 1.0]);
    release.send(()).unwrap();
    finished.recv_timeout(Duration::from_secs(10)).unwrap();
    settle(&mut app, &ctx);

    assert_eq!(app.session.active().unwrap().doc.id, working_id, "finishing recovery must not steal focus");
    let recovered = app.session.documents().iter().find(|st| st.doc.id != working_id).unwrap();
    assert_eq!(recovered.path.as_deref(), Some("original.psb"));
    assert!(recovered.is_dirty());
    assert_eq!(recovered.doc.layers, original.layers);
    // The recovered document's copy is current: even a forced autosave does not write it again.
    let docs: Vec<_> = app
        .session
        .documents()
        .iter()
        .map(|st| craft::platform::autosave::AutosaveDoc { id: st.doc.id.0, revision: st.revision, dirty: st.is_dirty() })
        .collect();
    // The test's services have no autosave writer, so the frame never set the timer's interval.
    app.autosave.set_interval(craft::platform::autosave::interval_for_minutes(10));
    app.autosave.autosave_now();
    let due = app.autosave.due(std::time::Instant::now(), docs);
    assert!(!due.save.contains(&recovered.doc.id.0), "{due:?}");
    assert!(due.save.contains(&working_id.0), "the edited working document is due: {due:?}");
    assert_eq!(*log.lock().unwrap(), [format!("adopt {} pending", recovered.doc.id.0)]);
}

#[test]
fn cancelling_recovery_skips_the_queue_and_never_adopts_a_late_result() {
    let (pending, started, release, finished) = gated(document("First"));
    let second_calls = Arc::new(AtomicUsize::new(0));
    let calls = second_calls.clone();
    let second = Recoverable {
        key: "second".into(),
        name: "Second".into(),
        path: None,
        load: Box::new(move || {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(document("Second"))
        }),
    };
    let (services, log) = services(vec![pending, second]);
    let mut app = PhotocraftApp::new(Session::new(), services);
    let ctx = app.ctx().clone();
    frame(&mut app, &ctx);
    started.recv_timeout(Duration::from_secs(10)).unwrap();
    let job = app.session.jobs()[0].id;
    crate::jobs_ui::cancel(&mut app, job);
    frame(&mut app, &ctx);
    assert!(!app.session.has_jobs());
    assert!(app.prefs_rt.recovery_queue.is_empty());
    release.send(()).unwrap();
    finished.recv_timeout(Duration::from_secs(10)).unwrap();
    for _ in 0..3 {
        frame(&mut app, &ctx);
    }
    assert!(app.session.documents().is_empty());
    assert!(log.lock().unwrap().is_empty(), "cancelled recovery must not adopt or discard saved entries");
    assert_eq!(second_calls.load(Ordering::SeqCst), 0);
}

/// Entries another process held at launch are looked for again, but not after Cancel, which skips
/// the rest of the launch's recovery.
#[test]
fn cancelling_recovery_also_stops_waiting_for_entries_held_elsewhere() {
    for cancel in [false, true] {
        let (pending, started, release, finished) = gated(document("First"));
        let mut batches = vec![vec![entry("freed", document("Freed"))], vec![pending]];
        let (mut services, log) = services(Vec::new());
        services.recover = Some(Box::new(move || batches.pop().unwrap_or_default()));
        services.recovery_elsewhere = Some(Box::new(|| true));
        let mut app = PhotocraftApp::new(Session::new(), services);
        let ctx = app.ctx().clone();
        frame(&mut app, &ctx);
        started.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(app.prefs_rt.recovery_retry.is_some());
        if cancel {
            let job = app.session.jobs()[0].id;
            crate::jobs_ui::cancel(&mut app, job);
            frame(&mut app, &ctx);
        }
        release.send(()).unwrap();
        finished.recv_timeout(Duration::from_secs(10)).unwrap();
        // The next look comes due by the clock passed in, not by waiting.
        super::startup::recovery(&mut app, Instant::now() + Duration::from_secs(5));
        settle(&mut app, &ctx);
        let names: Vec<_> = app.session.documents().iter().map(|st| st.doc.name.as_str()).collect();
        assert_eq!(names, if cancel { vec![] } else { vec!["First", "Freed"] });
        assert_eq!(log.lock().unwrap().len(), names.len());
    }
}

/// Cancel is known to the session at once but reaches recovery with the next poll. A look that is due
/// in between must not take over more entries, and those already taken are given back.
#[test]
fn a_look_due_right_after_cancel_takes_nothing_over() {
    let (pending, started, release, finished) = gated(document("First"));
    let mut batches = vec![vec![entry("freed", document("Freed"))], vec![pending, entry("queued", document("Queued"))]];
    let (mut services, log) = services(Vec::new());
    services.recover = Some(Box::new(move || batches.pop().unwrap_or_default()));
    services.recovery_elsewhere = Some(Box::new(|| true));
    let released = log.clone();
    services.release_recovery = Some(Box::new(move |key| released.lock().unwrap().push(format!("release {key}"))));
    let mut app = PhotocraftApp::new(Session::new(), services);
    let ctx = app.ctx().clone();
    frame(&mut app, &ctx);
    started.recv_timeout(Duration::from_secs(10)).unwrap();
    let job = app.session.jobs()[0].id;
    crate::jobs_ui::cancel(&mut app, job);
    super::startup::recovery(&mut app, Instant::now() + Duration::from_secs(5));
    assert_eq!(app.prefs_rt.recovery_queue.iter().map(|r| r.key.as_str()).collect::<Vec<_>>(), ["queued"]);
    release.send(()).unwrap();
    finished.recv_timeout(Duration::from_secs(10)).unwrap();
    settle(&mut app, &ctx);
    super::startup::recovery(&mut app, Instant::now() + Duration::from_secs(5));
    assert!(app.session.documents().is_empty() && !app.session.has_jobs());
    assert_eq!(*log.lock().unwrap(), ["release pending", "release queued"]);
}

/// A recovered document counts as autosaved only with its entry. When another PhotoCraft owns the
/// entry by then, the document is autosaved on its own at the next interval, edited or not.
#[test]
fn a_document_that_could_not_adopt_its_entry_is_autosaved_on_its_own() {
    for adopts in [true, false] {
        let (mut services, _) = services(vec![entry("work", document("Work"))]);
        services.adopt_autosave = Some(Box::new(move |_, _| adopts));
        let mut app = PhotocraftApp::new(Session::new(), services);
        let ctx = app.ctx().clone();
        settle(&mut app, &ctx);
        let st = app.session.active().unwrap();
        let doc = craft::platform::autosave::AutosaveDoc { id: st.doc.id.0, revision: st.revision, dirty: st.is_dirty() };
        assert!(doc.dirty);
        app.autosave.set_interval(craft::platform::autosave::interval_for_minutes(10));
        app.autosave.autosave_now();
        let due = app.autosave.due(Instant::now(), [doc]).save;
        assert_eq!(due, if adopts { vec![] } else { vec![doc.id] });
    }
}

/// An entry whose loading can't even start is given back, like one that fails to load.
#[test]
fn an_entry_whose_job_cannot_start_is_given_back() {
    let (mut services, log) = services(vec![entry("work", document("Work"))]);
    let released = log.clone();
    services.release_recovery = Some(Box::new(move |key| released.lock().unwrap().push(format!("release {key}"))));
    let mut app = PhotocraftApp::new(Session::new(), services);
    // As many background jobs as the session takes, each waiting for its sender to go.
    let mut running = Vec::new();
    loop {
        let (end, wait) = mpsc::channel::<()>();
        let work = move |_: &photocraft_engine::jobs::JobCtx| {
            let _ = wait.recv();
            Ok(())
        };
        if app.session.start_job("test.wait", json!({}), "Waiting", false, work, |_, ()| Ok(json!({}))).is_err() {
            break;
        }
        running.push(end);
    }
    super::startup::recovery(&mut app, Instant::now());
    assert_eq!(*log.lock().unwrap(), ["release work"]);
    assert!(app.prefs_rt.recovery_pending.is_none() && app.session.documents().is_empty());
}

/// The launch looks again for a minute. A window that slept longer must not open documents then.
#[test]
fn an_overdue_look_for_entries_held_elsewhere_is_skipped() {
    for (after, looks) in [(5, 2), (3600, 1)] {
        let calls = Arc::new(AtomicUsize::new(0));
        let called = calls.clone();
        let (mut services, _) = services(Vec::new());
        services.recover = Some(Box::new(move || {
            called.fetch_add(1, Ordering::SeqCst);
            Vec::new()
        }));
        services.recovery_elsewhere = Some(Box::new(|| true));
        let mut app = PhotocraftApp::new(Session::new(), services);
        let launch = Instant::now();
        super::startup::recovery(&mut app, launch);
        super::startup::recovery(&mut app, launch + Duration::from_secs(after));
        assert_eq!(calls.load(Ordering::SeqCst), looks, "{after} s after launch");
        assert_eq!(app.prefs_rt.recovery_retry.is_some(), looks == 2);
    }
}

#[test]
fn failed_recovery_reports_the_error_and_continues_to_the_next_entry() {
    let broken = Recoverable { key: "broken".into(), name: "Broken".into(), path: None, load: Box::new(|| Err("corrupt tile".into())) };
    let (services, log) = services(vec![broken, entry("good", document("Good"))]);
    let mut app = PhotocraftApp::new(Session::new(), services);
    let ctx = app.ctx().clone();
    settle(&mut app, &ctx);
    assert_eq!(app.session.documents().len(), 1);
    assert!(app.ui.chrome.home.is_none(), "the first recovered document should be visible");
    assert!(
        app.ui
            .notices
            .iter()
            .any(|n| n.tone == craft::theme::variant::Tone::Bad && (n.title.contains("corrupt tile") || n.lines.iter().any(|l| l.contains("corrupt tile"))))
    );
    assert_eq!(*log.lock().unwrap(), [format!("adopt {} good", app.session.active().unwrap().doc.id.0)]);
}

#[test]
fn disabled_recovery_never_discovers_or_decodes_entries() {
    let calls = Arc::new(AtomicUsize::new(0));
    let called = calls.clone();
    let mut session = Session::new();
    session.execute("prefs.set", json!({"path": "fileHandling.recoverOnLaunch", "value": false})).unwrap();
    let mut app = PhotocraftApp::new(
        session,
        Services {
            recover: Some(Box::new(move || {
                called.fetch_add(1, Ordering::SeqCst);
                vec![entry("disabled", document("Disabled"))]
            })),
            ..Default::default()
        },
    );
    let ctx = app.ctx().clone();
    for _ in 0..3 {
        frame(&mut app, &ctx);
    }
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(!app.session.has_jobs());
    assert!(app.session.documents().is_empty());
}

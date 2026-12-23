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
    Recoverable { key: key.into(), name: doc.name.clone(), path: Some("original.psb".into()), stamp: None, load: Box::new(move || Ok(doc)) }
}

type RecoveryLog = Arc<Mutex<Vec<String>>>;

fn services(entries: Vec<Recoverable>) -> (Services, RecoveryLog) {
    let mut entries = Some(entries);
    let log: RecoveryLog = Arc::default();
    let (adopted, discarded) = (log.clone(), log.clone());
    (
        Services {
            recover: Some(Box::new(move || entries.take().unwrap_or_default())),
            adopt_autosave: Some(Box::new(move |id, key| adopted.lock().unwrap().push(format!("adopt {id} {key}")))),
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
        stamp: None,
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

#[test]
fn failed_recovery_reports_the_error_and_continues_to_the_next_entry() {
    let broken = Recoverable { key: "broken".into(), name: "Broken".into(), path: None, stamp: None, load: Box::new(|| Err("corrupt tile".into())) };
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

/// The stamp a file has after `writes` writes, standing in for its size and modification time.
fn stamp(writes: u64) -> crate::FileStamp {
    crate::FileStamp { len: writes, modified: None }
}

type StampLog = Arc<Mutex<Vec<Option<crate::FileStamp>>>>;

/// An app that recovered an unsaved document whose own file was last seen as `stamp(1)` and now
/// looks like `on_disk`, with the paths it writes and the stamps it autosaves.
fn recovered_over(on_disk: crate::FileStamp) -> (Box<PhotocraftApp>, RecoveryLog, StampLog) {
    let path = "/pics/own.psd";
    let mut item = entry("own", document("Own"));
    item.path = Some(path.into());
    item.stamp = Some(stamp(1));
    let (mut services, _) = services(vec![item]);
    let (written, autosaved) = (RecoveryLog::default(), StampLog::default());
    let (w, a) = (written.clone(), autosaved.clone());
    services.file_stamp = Some(Box::new(move |p| (p == path).then_some(on_disk)));
    services.export = Some(Box::new(|_, _, _| Ok((vec![1], Vec::new()))));
    services.write = Some(Box::new(move |p, _| {
        w.lock().unwrap().push(p.to_string());
        Ok(())
    }));
    services.autosave = Some(Box::new(move |_, _, _, stamp| {
        a.lock().unwrap().push(stamp);
        Ok(())
    }));
    let mut app = PhotocraftApp::new(Session::new(), services);
    let ctx = app.ctx().clone();
    settle(&mut app, &ctx);
    assert!(app.session.active().unwrap().is_dirty(), "a recovered document is unsaved");
    (app, written, autosaved)
}

/// The changed-on-disk question of a Save, when one is open.
fn disk_prompt(app: &PhotocraftApp) -> Option<craft::ui::dialog::DialogId> {
    crate::dialogs::alerts::prompt_tagged::<crate::disk_change_prompt::HeldSave>(app)
}

#[test]
fn saving_a_recovered_document_asks_before_replacing_a_file_another_app_changed() {
    let (mut app, written, _) = recovered_over(stamp(2));
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "file.save", json!({})).unwrap();
    let id = disk_prompt(&app).expect("Save asks first");
    assert!(written.lock().unwrap().is_empty(), "nothing is written before the answer");
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    assert!(disk_prompt(&app).is_none() && written.lock().unwrap().is_empty(), "Cancel writes nothing");
    crate::menus::invoke(&mut app, &ctx, "file.save", json!({})).unwrap();
    let id = disk_prompt(&app).expect("the next Save asks again");
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert_eq!(*written.lock().unwrap(), ["/pics/own.psd"]);
}

#[test]
fn saving_a_recovered_document_over_its_unchanged_file_does_not_ask() {
    let (mut app, written, _) = recovered_over(stamp(1));
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "file.save", json!({})).unwrap();
    assert!(disk_prompt(&app).is_none());
    assert_eq!(*written.lock().unwrap(), ["/pics/own.psd"]);
}

#[test]
fn autosaving_a_recovered_document_keeps_the_last_seen_stamp_for_the_next_recovery() {
    let (mut app, _, autosaved) = recovered_over(stamp(2));
    let ctx = app.ctx().clone();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    autosave_now(&mut app);
    frame(&mut app, &ctx);
    assert_eq!(*autosaved.lock().unwrap(), [Some(stamp(1))], "not the file as another app left it");
}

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
    Recoverable {
        key: key.into(),
        name: doc.name.clone(),
        path: Some("original.psb".into()),
        update_file: None,
        load: Box::new(move || Ok(crate::RecoveredDocument::snapshot(doc))),
    }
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
        Ok(crate::RecoveredDocument::snapshot(doc))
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

#[cfg(windows)]
#[test]
fn startup_recovery_reattaches_only_the_bytes_decoded_by_the_updated_editor() {
    use std::fs::{self, FileTimes, OpenOptions};

    use crate::update_file_ownership::UpdateFileOwnership;
    use crate::update_receiver::GrantedDocument;
    use photocraft_format::autosave::UpdateRecoveryFile;

    for (changed, legacy) in [(false, false), (true, false), (false, true)] {
        let files = tempfile::tempdir().unwrap();
        let registry = tempfile::tempdir().unwrap();
        let path = files.path().join("original.pcraft");
        let path_text = path.to_str().unwrap().to_owned();
        let bytes = photocraft_format::save_to_bytes(&document("Saved"), &Default::default()).unwrap();
        fs::write(&path, &bytes).unwrap();

        let owner = UpdateFileOwnership::new(registry.path()).unwrap();
        let claim = owner.claim_document(&path_text).unwrap();
        let original_identity = claim.identity();
        let grant = GrantedDocument { revision: claim.handoff_revision(), grant_digest: "12".repeat(32), reservation: claim.handoff_reservation().clone() };
        claim.restrict_receiver(&grant.reservation, grant.grant_digest.clone()).unwrap();
        let mut first = PhotocraftApp::new(Session::new(), Services::default());
        first.open_claimed_native_document(claim, None).unwrap();
        first.session.execute("layer.new.layer", json!({})).unwrap();
        let state = first.session.active().unwrap();
        let digest = blake3::hash(&bytes).to_hex().to_string();
        assert_eq!(state.opened_file.as_ref().unwrap().content_digest.as_deref(), Some(digest.as_str()));
        let mut proof = first.autosave_update_file(state).unwrap();
        let UpdateRecoveryFile::Claimed { content_digest, .. } = &mut proof else { panic!("the decoded bytes must be recorded with the draft") };
        assert_eq!(content_digest.as_deref(), Some(digest.as_str()));
        if legacy {
            *content_digest = None;
        }
        let layers = state.doc.layers.len();
        let snapshot = photocraft_format::save_to_bytes(&state.doc, &Default::default()).unwrap();
        drop(first);
        drop(owner);

        let mut expected = bytes;
        if changed {
            expected[0] ^= 1;
            fs::write(&path, &expected).unwrap();
            OpenOptions::new().write(true).open(&path).unwrap().set_times(FileTimes::new().set_modified(original_identity.modified)).unwrap();
            assert_eq!(photocraft_io::FileIdentity::of_path(&path).unwrap(), original_identity);
        }
        let recovered = Recoverable {
            key: "work".into(),
            name: "Saved".into(),
            path: Some(path_text.clone()),
            update_file: Some(proof.clone()),
            load: Box::new(move || photocraft_format::load_from_bytes(&snapshot).map(crate::RecoveredDocument::snapshot).map_err(|error| error.to_string())),
        };
        let (services, log) = services(vec![recovered]);
        let mut updated = PhotocraftApp::new(Session::new(), services);
        updated.restore_updated_profile(UpdateFileOwnership::new(registry.path()).unwrap(), grant).unwrap();
        let ctx = updated.ctx().clone();
        settle(&mut updated, &ctx);

        let state = updated.session.active().unwrap();
        assert!(state.is_dirty());
        assert_eq!(state.doc.layers.len(), layers);
        assert!(!state.history.can_undo());
        assert_eq!(*log.lock().unwrap(), [format!("adopt {} work", state.doc.id.0)]);
        if changed || legacy {
            assert!(state.path.is_none());
            assert!(state.opened_file.is_none());
            assert!(!updated.update_document_claims.contains_key(&path_text));
            assert!(updated.recovered_update_copies.contains(&state.doc.id));
        } else {
            assert_eq!(state.path.as_deref(), Some(path_text.as_str()));
            assert_eq!(updated.autosave_update_file(state), Some(proof));
        }
        assert_eq!(fs::read(&path).unwrap(), expected);
    }
}

#[cfg(windows)]
#[test]
fn a_recovered_new_document_route_waits_for_startup_recovery_to_drain() {
    use crate::update_file_ownership::UpdateFileOwnership;
    use crate::update_receiver::GrantedDocument;

    let files = tempfile::tempdir().unwrap();
    let registry = tempfile::tempdir().unwrap();
    let file = files.path().join("admitted.pcraft");
    std::fs::write(&file, b"ordinary fixture for the existing file claim").unwrap();
    let owner = UpdateFileOwnership::new(registry.path()).unwrap();
    let original = owner.claim_document(file.to_str().unwrap()).unwrap();
    let grant = GrantedDocument { revision: original.handoff_revision(), grant_digest: "12".repeat(32), reservation: original.handoff_reservation().clone() };
    drop(original);

    let (mut draft, started, release, finished) = gated(document("Recovered"));
    draft.path = None;
    let (services, _) = services(vec![draft]);
    let mut b = PhotocraftApp::new(Session::new(), services);
    b.restore_updated_profile(owner, grant).unwrap();
    let (_source, requests) = mpsc::sync_channel(1);
    let (ready, drained) = mpsc::channel();
    b.receive_update_new_documents(requests, Some(ready));
    let context = b.ctx().clone();
    crate::updates_ui::tick(&mut b);
    assert_eq!(drained.try_recv(), Err(mpsc::TryRecvError::Empty), "the recovery scan has not started");

    frame(&mut b, &context);
    started.recv_timeout(Duration::from_secs(10)).unwrap();
    crate::updates_ui::tick(&mut b);
    assert_eq!(drained.try_recv(), Err(mpsc::TryRecvError::Empty), "the decode is still active");
    assert!(b.session.documents().is_empty());

    release.send(()).unwrap();
    finished.recv_timeout(Duration::from_secs(10)).unwrap();
    settle(&mut b, &context);
    assert_eq!(b.session.documents().len(), 1);
    crate::updates_ui::tick(&mut b);
    drained.try_recv().unwrap();
    assert_eq!(drained.try_recv(), Err(mpsc::TryRecvError::Disconnected));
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

#[cfg(windows)]
#[test]
fn a_retained_editor_recovers_a_reserved_file_as_an_unsaved_copy() {
    use crate::update_file_ownership::UpdateFileOwnership;
    use photocraft_engine::automate_cmds::ScriptBinding;
    use std::fs;

    let directory = tempfile::tempdir().unwrap();
    let original = directory.path().join("delegated.pcraft");
    fs::write(&original, b"current contents").unwrap();
    let path = original.to_string_lossy().into_owned();
    let owner = UpdateFileOwnership::new(directory.path()).unwrap();
    let target = UpdateFileOwnership::new(directory.path()).unwrap();
    let claimed = target.claim_document(&path).unwrap();
    owner.reserve_for_updated_editor(claimed.handoff_reservation().clone()).unwrap();
    drop(claimed);

    let mut autosave = entry("old autosave", document("Recovered draft"));
    autosave.path = Some(path);
    let (services, _) = services(vec![autosave]);
    let mut session = Session::new();
    session.edit_prefs(|prefs| {
        prefs.script_events.enabled = true;
        prefs.script_events.bindings = vec![ScriptBinding {
            event: "startApplication".into(),
            script: None,
            steps: Some(json!([["file.new", {"width": 2, "height": 2}]])),
            name: "Create a document".into(),
        }];
    });
    let ctx = egui::Context::default();
    PhotocraftApp::setup_context(&ctx, crate::theme::AppTheme::default());
    let (mut app, ()) = PhotocraftApp::with_update_context(ctx.clone(), session, services, |app| app.restore_retained_update_scope(owner)).unwrap();
    assert!(app.session.documents().is_empty(), "startup automation ran in the recovered writer scope");
    settle(&mut app, &ctx);
    let recovered = app.session.active().unwrap();
    assert_eq!(recovered.doc.name, "Recovered draft");
    assert!(recovered.path.is_none() && recovered.is_dirty());
    assert_eq!(fs::read(original).unwrap(), b"current contents");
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
        update_file: None,
        load: Box::new(move || {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(crate::RecoveredDocument::snapshot(document("Second")))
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
    let broken = Recoverable { key: "broken".into(), name: "Broken".into(), path: None, update_file: None, load: Box::new(|| Err("corrupt tile".into())) };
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

#[test]
fn snapshot_recovery_requires_a_local_choice_and_opens_a_distinct_unsaved_copy() {
    use craft::ui::dialog::{PromptChoice, StandardPrompt};
    use photocraft_engine::handoff::editing_session::{PreparedEditingSession, SNAPSHOT_VERSION, prepare};

    for accept in [false, true] {
        let source = document("Recovery draft");
        let id = source.id;
        let snapshot = photocraft_format::save_to_bytes(&source, &photocraft_format::SaveOptions::default()).unwrap();
        let lease = Arc::new(());
        let original = Arc::clone(&lease);
        let item = Recoverable {
            key: "snapshot-consent".into(),
            name: source.name,
            path: None,
            update_file: None,
            load: Box::new(move || {
                let PreparedEditingSession::SnapshotOnly { copy, reason } = prepare(SNAPSHOT_VERSION, &snapshot, Err("Unreadable history".into())).unwrap()
                else {
                    panic!("the native snapshot is readable");
                };
                Ok(crate::RecoveredDocument::SnapshotOffer(crate::SnapshotRecoveryOffer { copy, reason, lease: Box::new(original) }))
            }),
        };
        let (services, calls) = services(vec![item]);
        let mut app = PhotocraftApp::new(Session::new(), services);
        let ctx = app.ctx().clone();
        settle(&mut app, &ctx);
        frame(&mut app, &ctx);
        let prompt = super::recovery_snapshot_prompt(&app).expect("the editor should request snapshot consent");
        assert!(app.session.documents().is_empty());
        assert_eq!(Arc::strong_count(&lease), 2, "the original lease is held while deciding");
        let dialog = app.framework.dialogs.get_mut::<StandardPrompt>().unwrap();
        dialog.set_choice(PromptChoice::Proceed);
        app.automation_input = true;
        assert!(crate::dialogs::confirm(&mut app, &ctx, prompt).is_err());
        assert!(app.session.documents().is_empty());
        assert_eq!(super::recovery_snapshot_prompt(&app), Some(prompt));
        app.automation_input = false;

        if accept {
            crate::dialogs::confirm(&mut app, &ctx, prompt).unwrap();
            let copy = app.session.active().unwrap();
            assert_ne!(copy.doc.id, id);
            assert_eq!(copy.doc.name, "Recovery draft");
            assert!(copy.is_dirty());
            assert!(copy.path.is_none());
            assert!(!copy.history.can_undo() && !copy.history.can_redo());
        } else {
            crate::dialogs::cancel(&mut app, &ctx, prompt).unwrap();
            assert!(app.session.documents().is_empty());
        }
        assert_eq!(Arc::strong_count(&lease), 1);
        assert!(calls.lock().unwrap().is_empty(), "the separate copy does not adopt or discard the original");
    }
}

//! Source-side coordination for an edit-preserving Windows update.

use std::{
    rc::Rc,
    sync::{
        Arc,
        mpsc::{self, Receiver, TryRecvError},
    },
    time::{Duration, Instant},
};

use craft_update::{
    Release, Stop,
    pins::{Choice, Pins},
};
use photocraft_ui_egui::{
    PhotocraftApp, UPDATE_APP,
    i18n::{fmt, t},
    update_receiver::OfferOutcome,
};

use super::{
    ArmedSession, DecidingSession, ReadySource, SessionDecisionResult,
    admission::{ReleaseCheck, release_unpublished},
    problem,
    session_adoption::ActiveSessionTarget,
    session_rehearsal::{MAX_GENERATIONS, Rehearsed, Reply},
    source::{SourceUpdate, prepare_receiver},
    source_instance::{SourceActivity, SourceLease},
};

const POLL: Duration = Duration::from_millis(250);
const RECHECK: Duration = Duration::from_secs(1);
const MAX_RECOVERY_ATTEMPTS: u8 = 2;
const RECONCILIATION_LIMIT: Duration = Duration::from_secs(120);

pub(super) fn register(app: &mut PhotocraftApp, activity: Rc<SourceActivity>) {
    app.enable_session_update(move |app, release| {
        let mut transfer = Transfer::start(app, &activity, release)?;
        app.observe_session_update(transfer.stop.clone(), move |app| transfer.tick(app));
        Ok(())
    });
}

type Worker<T> = Receiver<Result<T, String>>;

enum Phase {
    Preparing(Worker<ReadySource>),
    Comparing { source: ReadySource, receipt: Option<Rehearsed> },
    Rehearsing(Worker<(ReadySource, Reply)>),
    Arming(Worker<ArmedSession>),
    RetainingNewEditor(SourceUpdate),
    Publishing(Worker<SessionDecisionResult>),
    Decided { decision: SessionDecisionResult, check_at: Instant },
    Confirming { decision: SessionDecisionResult, pending: Worker<Option<ActiveSessionTarget>> },
    Recovering { decision: SessionDecisionResult, pending: Worker<ActiveSessionTarget> },
    Held { _decision: Option<SessionDecisionResult> },
    Finished,
}

struct Transfer {
    phase: Phase,
    lease: SourceLease,
    stop: Arc<Stop>,
    deadline: Option<Instant>,
    revision: Option<String>,
    recovery_attempts: u8,
}

impl Transfer {
    fn start(app: &mut PhotocraftApp, activity: &Rc<SourceActivity>, release: Release) -> Result<Self, String> {
        let hold = app.hold_update_installer()?;
        let lease = activity.try_reserve()?;
        let root = activity.root().to_owned();
        let stop = Arc::new(Stop::default());
        let worker_stop = stop.clone();
        let prepare = worker(app, move || prepare_receiver(&root, &release, &worker_stop, hold))?;
        app.report_session_update(Ok(t("Preparing the updated editor.")));
        Ok(Self { phase: Phase::Preparing(prepare), lease, stop, deadline: None, revision: None, recovery_attempts: 0 })
    }

    fn tick(&mut self, app: &mut PhotocraftApp) -> bool {
        let phase = std::mem::replace(&mut self.phase, Phase::Finished);
        let before_publication = matches!(&phase, Phase::Preparing(_) | Phase::Comparing { .. } | Phase::Rehearsing(_) | Phase::Arming(_));
        if before_publication && app.ctx().input(|input| input.viewport().close_requested()) {
            self.stop.cancel();
        }
        self.phase = match self.advance(app, phase) {
            Ok(next) => next,
            Err(error) if before_publication => {
                if let Some(revision) = &self.revision {
                    app.cancel_handoff_source_before_publication(revision);
                }
                if self.stop.check().is_err() {
                    app.report_session_update(Ok(t("Update cancelled. Your editing session is still open.")));
                } else {
                    app.report_session_update(Err(error));
                }
                Phase::Finished
            }
            Err(error) => {
                self.mark_problem(app, error);
                Phase::Held { _decision: None }
            }
        };
        !matches!(self.phase, Phase::Finished)
    }

    fn advance(&mut self, app: &mut PhotocraftApp, phase: Phase) -> Result<Phase, String> {
        match phase {
            Phase::Preparing(pending) => match completed(&pending)? {
                Some(source) => {
                    self.stop.check()?;
                    if !source.session_adoption_protocol || source.next_rehearsal.is_none() {
                        return self.keep_source_session(app, source, t("This update cannot carry over the current editing session.").into());
                    }
                    self.deadline = Some(Instant::now() + RECONCILIATION_LIMIT);
                    self.compare(app, source, None)
                }
                None => Ok(Phase::Preparing(pending)),
            },
            Phase::Comparing { source, receipt } => self.compare(app, source, receipt),
            Phase::Rehearsing(pending) => match completed(&pending)? {
                Some((source, Reply::Prepared(receipt))) => self.compare(app, source, Some(receipt)),
                Some((source, Reply::Refused(reason))) => {
                    let reason = t(reason.as_deref().unwrap_or("The updated editor could not reproduce this editing session.")).to_owned();
                    self.keep_source_session(app, source, reason)
                }
                None => Ok(Phase::Rehearsing(pending)),
            },
            Phase::Arming(pending) => match completed(&pending)? {
                Some(armed) => {
                    self.stop.check()?;
                    if Pins::load_default().choice(UPDATE_APP.id) != Choice::Stable {
                        return Err(t("The launcher now manages PhotoCraft's version.").into());
                    }
                    self.start_decision(app, armed)
                }
                None => Ok(Phase::Arming(pending)),
            },
            Phase::RetainingNewEditor(mut update) => {
                let context = app.ctx().clone();
                if let Some(outcome) = update.poll(app, &context) {
                    Self::report_new_document_offer(app, outcome);
                }
                if update.finished() { Ok(Phase::Finished) } else { Ok(Phase::RetainingNewEditor(update)) }
            }
            Phase::Publishing(pending) => match completed(&pending)? {
                Some(decision) => {
                    if let Err(error) = &decision.confirmation {
                        self.mark_problem(app, error.clone());
                    }
                    Ok(self.check_decision(app, decision))
                }
                None => Ok(Phase::Publishing(pending)),
            },
            Phase::Decided { decision, check_at } => {
                let remaining = check_at.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    Ok(self.check_decision(app, decision))
                } else {
                    app.ctx().request_repaint_after(remaining);
                    Ok(Phase::Decided { decision, check_at })
                }
            }
            Phase::Confirming { mut decision, pending } => match completed(&pending) {
                Ok(Some(Some(target))) => {
                    decision.confirmation = Ok(target);
                    Ok(self.check_decision(app, decision))
                }
                Ok(Some(None)) => Ok(Self::wait_for_decision(app, decision)),
                Ok(None) => Ok(Phase::Confirming { decision, pending }),
                Err(error) => {
                    self.mark_problem(app, error);
                    Ok(Self::wait_for_decision(app, decision))
                }
            },
            Phase::Recovering { mut decision, pending } => match completed(&pending) {
                Ok(Some(target)) => {
                    decision.confirmation = Ok(target);
                    Ok(self.check_decision(app, decision))
                }
                Ok(None) => Ok(Phase::Recovering { decision, pending }),
                Err(error) => {
                    // Startup can lose its reply after a replacement editor took the lease.
                    // Give it time to publish its activation before checking again.
                    self.mark_problem(app, error.clone());
                    decision.confirmation = Err(error);
                    Ok(Self::wait_for_decision(app, decision))
                }
            },
            finished => Ok(finished),
        }
    }

    fn compare(&mut self, app: &mut PhotocraftApp, source: ReadySource, receipt: Option<Rehearsed>) -> Result<Phase, String> {
        self.stop.check()?;
        let idle = app.session_handoff_ready();
        if self.deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            let reason = idle.err().unwrap_or_else(|| t("The editing session did not settle in time to update.").into());
            return self.keep_source_session(app, source, reason);
        }
        if idle.is_err() {
            app.ctx().request_repaint_after(POLL);
            return Ok(Phase::Comparing { source, receipt });
        }
        let stop = self.stop.clone();
        if let Some(receipt) = receipt
            && let Some(frozen) = source.freeze_rehearsed_session(&receipt, app)?
        {
            self.revision = Some(frozen.adoption.envelope_revision.clone());
            let pending = worker(app, move || source.arm_frozen_session(frozen, &stop))?;
            return Ok(Phase::Arming(pending));
        }
        if source.next_rehearsal.is_none_or(|generation| generation > MAX_GENERATIONS) {
            return self.keep_source_session(app, source, t("The editing session kept changing while the update checked it.").into());
        }
        let checkpoint = match source.capture_session(app) {
            Ok(checkpoint) => checkpoint,
            Err(error) => return self.keep_source_session(app, source, error),
        };
        Ok(Phase::Rehearsing(worker(app, move || source.rehearse_session(checkpoint, &stop))?))
    }

    fn keep_source_session(&self, app: &mut PhotocraftApp, source: ReadySource, reason: String) -> Result<Phase, String> {
        self.stop.check()?;
        let reason = retained_session_message(app, source.target_version(), &reason);
        if !source.new_documents_only_protocol {
            return Err(reason);
        }
        if Pins::load_default().choice(UPDATE_APP.id) != Choice::Stable {
            return Err(t("The launcher now manages PhotoCraft's version.").into());
        }
        app.report_session_update(Err(reason));
        let writer = source.admit_new_documents(app)?;
        app.end_session_update_cancellation();
        app.wait_for_recovered_new_document_route(writer.version().to_owned());
        let (update, outcome) = SourceUpdate::from_admitted(writer, app.ctx());
        if let Some(outcome) = outcome {
            Self::report_new_document_offer(app, outcome);
        }
        Ok(Phase::RetainingNewEditor(update))
    }

    fn report_new_document_offer(app: &mut PhotocraftApp, outcome: OfferOutcome) {
        if !matches!(outcome, OfferOutcome::Open) {
            app.report_explicit_update(outcome);
        }
    }

    fn start_decision(&self, app: &mut PhotocraftApp, armed: ArmedSession) -> Result<Phase, String> {
        let (begin, ready) = mpsc::sync_channel::<DecidingSession>(1);
        // Reserve the worker before latching commit uncertainty on the UI thread.
        let pending = worker(app, move || {
            let decision = ready.recv().map_err(|error| error.to_string())?;
            Ok(decision.publish())
        })?;
        let decision = armed.begin_decision(app, &self.lease)?;
        if begin.send(decision).is_err() {
            self.mark_problem(app, t("PhotoCraft could not start the writer decision.").into());
            return Ok(Phase::Held { _decision: None });
        }
        Ok(Phase::Publishing(pending))
    }

    fn check_decision(&mut self, app: &mut PhotocraftApp, mut decision: SessionDecisionResult) -> Phase {
        if let Ok(target) = &decision.confirmation {
            // The receiving process holds its writer lease for its lifetime.
            // Check the exact process again after waiting for old editor work.
            let error = match target.is_running() {
                Ok(true) => {
                    app.retire_handoff_source(&decision.grant.baseline.adoption.envelope_revision);
                    return Self::wait_for_decision(app, decision);
                }
                Ok(false) => t("The updated editor closed before the update finished.").to_owned(),
                Err(error) => error,
            };
            self.mark_problem(app, error.clone());
            decision.confirmation = Err(error);
        }
        match self.check_unpublished(app, &mut decision) {
            Ok(Some(ReleaseCheck::Released)) => {
                if let Err(error) = decision.confirmation {
                    app.report_session_update(Err(error));
                }
                return Phase::Finished;
            }
            Ok(release) if can_retry_committed_recovery(release, self.recovery_attempts) => return self.start_recovery(app, decision),
            Ok(None) => return Phase::Held { _decision: Some(decision) },
            Ok(Some(ReleaseCheck::Waiting)) => return self.confirm_activation(app, decision),
            Ok(Some(_)) => {}
            Err(error) => self.mark_problem(app, error),
        }
        Self::wait_for_decision(app, decision)
    }

    fn wait_for_decision(app: &PhotocraftApp, decision: SessionDecisionResult) -> Phase {
        app.ctx().request_repaint_after(RECHECK);
        Phase::Decided { decision, check_at: Instant::now() + RECHECK }
    }

    fn confirm_activation(&self, app: &mut PhotocraftApp, decision: SessionDecisionResult) -> Phase {
        let directory = decision.source.child.directory().to_owned();
        let grant = decision.grant.clone();
        match worker(app, move || grant.live_activation(&directory)) {
            Ok(pending) => Phase::Confirming { decision, pending },
            Err(error) => {
                self.mark_problem(app, error);
                Self::wait_for_decision(app, decision)
            }
        }
    }

    fn start_recovery(&mut self, app: &mut PhotocraftApp, decision: SessionDecisionResult) -> Phase {
        self.recovery_attempts += 1;
        let result = (|| {
            let root = decision.source.child.directory().parent().ok_or("the update has no private transaction directory")?;
            self.lease.require_update_root(root)?;
            let root = root.to_owned();
            let exact = decision.grant.clone();
            worker(app, move || super::session_adoption::restart_with_decision(&root, &exact))
        })();
        match result {
            Ok(pending) => Phase::Recovering { decision, pending },
            Err(error) => {
                self.mark_problem(app, error);
                Self::wait_for_decision(app, decision)
            }
        }
    }

    fn check_unpublished(&self, app: &mut PhotocraftApp, decision: &mut SessionDecisionResult) -> Result<Option<ReleaseCheck>, String> {
        if decision.source.child.try_wait().map_err(problem)?.is_none() {
            return Ok(Some(ReleaseCheck::Waiting));
        }
        let revision = &decision.grant.baseline.adoption.envelope_revision;
        let directory = decision.source.child.directory();
        let root = directory.parent().ok_or("the update has no private transaction directory")?;
        self.lease.require_update_root(root)?;
        let mut released = false;
        let mut retired = Ok(());
        let outcome = release_unpublished(root, || {
            if let Some(checkpoint) = &decision.precommit {
                retired = checkpoint.retire(directory);
            }
            if retired.is_ok() {
                released = app.release_unpublished_handoff_source(revision);
            }
        })?;
        retired?;
        if matches!(outcome, Some(ReleaseCheck::Released)) && !released {
            return Err("the released writer decision does not match the source fence".into());
        }
        Ok(outcome)
    }

    fn mark_problem(&self, app: &mut PhotocraftApp, error: String) {
        if let Some(revision) = &self.revision {
            app.mark_handoff_source_problem(revision, error);
        }
    }
}

fn can_retry_committed_recovery(release: Option<ReleaseCheck>, attempts: u8) -> bool {
    // None means the writer lease was available but a durable grant still exists.
    release.is_none() && attempts < MAX_RECOVERY_ATTEMPTS
}

impl Drop for Transfer {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

fn worker<T: Send + 'static>(app: &PhotocraftApp, task: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<Worker<T>, String> {
    let (send, result) = mpsc::sync_channel(1);
    let context = app.ctx().clone();
    std::thread::Builder::new()
        .name("photocraft-session-update".into())
        .spawn(move || {
            let _ = send.send(task());
            context.request_repaint();
        })
        .map_err(problem)?;
    Ok(result)
}

fn completed<T>(worker: &Worker<T>) -> Result<Option<T>, String> {
    match worker.try_recv() {
        Ok(result) => result.map(Some),
        Err(TryRecvError::Empty) => Ok(None),
        Err(TryRecvError::Disconnected) => Err("the editing-session update worker stopped before replying".into()),
    }
}

fn retained_session_message(app: &PhotocraftApp, target: &str, reason: &str) -> String {
    let current = photocraft_engine::build_info::VERSION;
    let summary = if let [document] = app.session.documents() {
        fmt(
            t("“{document}” stays open in PhotoCraft {current}. Session transfer to PhotoCraft {target} stopped."),
            &[("current", current), ("target", target), ("document", document.doc.name.as_str())],
        )
    } else {
        fmt(
            t("Your editing session stays open in PhotoCraft {current}. Session transfer to PhotoCraft {target} stopped."),
            &[("current", current), ("target", target)],
        )
    };
    format!("{summary} {reason}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::accesskit::{Live, Role};
    use egui_kittest::{
        Harness,
        kittest::{NodeT, Queryable},
        wgpu::WgpuTestRenderer,
    };
    use serde_json::json;
    use std::path::PathBuf;

    #[test]
    fn a_committed_recovery_retries_only_after_the_writer_has_released() {
        let transaction = tempfile::tempdir().unwrap();
        let root = transaction.path();
        let target = super::super::acquire_target_writer(root).unwrap();
        let grant = root.join("session-writer-grant.json");
        // Even an unreadable decision keeps A fenced. Startup independently
        // authenticates the exact grant before it can launch another process.
        std::fs::write(&grant, b"decision present").unwrap();
        let fenced = || release_unpublished(root, || panic!("a committed source must remain fenced")).unwrap();

        let occupied = fenced();
        assert!(matches!(occupied, Some(ReleaseCheck::Waiting)));
        assert!(!can_retry_committed_recovery(occupied, 1));
        drop(target);
        assert!(can_retry_committed_recovery(fenced(), 0));
        assert!(can_retry_committed_recovery(fenced(), 1));
        assert!(!can_retry_committed_recovery(fenced(), 2));

        let reopened_target = super::super::writer_handle(root, false).unwrap();
        reopened_target.try_lock().unwrap();
        assert!(matches!(fenced(), Some(ReleaseCheck::Waiting)));
        assert!(!can_retry_committed_recovery(fenced(), 1));
        drop(reopened_target);

        std::fs::remove_file(grant).unwrap();
        let mut released = false;
        let outcome = release_unpublished(root, || released = true).unwrap();
        assert!(released);
        assert!(matches!(outcome, Some(ReleaseCheck::Released)));
        assert!(!can_retry_committed_recovery(outcome, 0));
    }

    #[test]
    fn rehearsal_refusal_announces_where_the_edit_remains_and_keeps_it_editable() {
        let evidence = std::env::var_os("PHOTOCRAFT_REFUSAL_EVIDENCE_DIR").map(PathBuf::from);
        let builder = Harness::builder().with_size(egui::vec2(1280.0, 800.0));
        let builder = if evidence.is_some() { builder.renderer(WgpuTestRenderer::new()) } else { builder };
        let mut harness = builder.build_eframe(|cc| {
            let mut session = photocraft_engine::Session::new();
            session.execute("file.new", json!({"name":"Island edit","width":96,"height":64,"background":"transparent"})).unwrap();
            PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
            PhotocraftApp::with_context(cc.egui_ctx.clone(), session, Default::default())
        });
        harness.run_steps(4);
        let app = harness.state_mut();
        app.run("layer.new.layer", json!({})).unwrap();
        let document = app.session.active().unwrap();
        assert!(document.is_dirty());
        let (id, revision) = (document.doc.id, document.revision);
        let target = "0.23.2";
        let reason = "The updated editor produced a different result while replaying Brush.";
        let message = retained_session_message(app, target, reason);
        app.report_session_update(Err(message.clone()));

        let mut announcement = None;
        for _ in 0..8 {
            harness.step();
            let live = harness
                .query_all_by_label_contains(reason)
                .map(|entry| entry.accesskit_node())
                .find(|node| node.role() == Role::Status && node.live() == Live::Assertive);
            if let Some(node) = live {
                announcement = node.label().map(|label| label.to_string());
            }
        }

        let announcement = announcement.expect("the refusal should be announced as an assertive live status");
        assert!(announcement.contains("Island edit"));
        assert!(announcement.contains(photocraft_engine::build_info::VERSION) && announcement.contains(target));
        assert!(harness.query_all_by_label_contains(reason).next().is_some(), "the refusal should remain on screen");
        if let Some(directory) = evidence {
            let tree = format!("Assertive status: {announcement}\n\n{:#?}\n", harness.root());
            std::fs::write(directory.join("refusal-accessibility.txt"), tree).unwrap();
            harness.render().unwrap().save(directory.join("refusal.png")).unwrap();
        }

        let app = harness.state_mut();
        let document = app.session.active().unwrap();
        assert_eq!((document.doc.id, document.revision), (id, revision));
        assert!(document.is_dirty());
        app.run("layer.new.layer", json!({})).unwrap();
        let document = app.session.active().unwrap();
        assert_eq!(document.doc.id, id);
        assert_ne!(document.revision, revision);
    }
}

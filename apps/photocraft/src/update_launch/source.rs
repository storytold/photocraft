//! The retained editor's worker and UI-thread admission for one explicit document open.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{
    Arc,
    mpsc::{self, Receiver, TryRecvError},
};
use std::time::{Duration, Instant};

use craft_update::{
    Http, Stop,
    self_update::{StagedWindowsChild, stage_windows_portable},
    updater::InstallHold,
};
use photocraft_ui_egui::{PhotocraftApp, UPDATE_APP, file_open::is_native_update_document_path, update_receiver::OfferOutcome};

use super::{
    ReadySource,
    admission::{AdmittedSource, RecoveredClose, ReleaseCheck, ReopenedChild},
    problem,
    source_instance::{SourceActivity, SourceLease},
    start_source,
};

const OFFER_LIMIT: Duration = Duration::from_secs(50);
const CLOSE_POLL: Duration = Duration::from_secs(1);

/// Keep the installer hold through native teardown if the recovered writer is still live.
pub(crate) fn observe_recovered_close(app: &mut PhotocraftApp, close: RecoveredClose, hold: Rc<RefCell<Option<(InstallHold, SourceLease)>>>) {
    let mut recovery = RecoverySession { close, state: RecoveryState::Watching { child: None, check_at: Instant::now() } };
    app.observe_explicit_update(move |app| {
        if recovery.poll(app) {
            return true;
        }
        drop(hold.borrow_mut().take());
        false
    });
}

struct RecoverySession {
    close: RecoveredClose,
    state: RecoveryState,
}

enum RecoveryState {
    Watching { child: Option<StagedWindowsChild>, check_at: Instant },
    Available,
    Starting(RestartAttempt),
    Held,
}

struct RestartAttempt {
    stop: Arc<Stop>,
    result: Receiver<Result<ReopenedChild, String>>,
}

impl Drop for RestartAttempt {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

impl RecoverySession {
    /// Return false only after the file reservation and durable decision are released.
    fn poll(&mut self, app: &mut PhotocraftApp) -> bool {
        self.state = match std::mem::replace(&mut self.state, RecoveryState::Held) {
            RecoveryState::Watching { mut child, check_at } => {
                if Instant::now() < check_at {
                    app.ctx().request_repaint_after(check_at.saturating_duration_since(Instant::now()));
                    RecoveryState::Watching { child, check_at }
                } else {
                    let release = match child.as_mut().map(StagedWindowsChild::try_wait).transpose().map_err(problem) {
                        Ok(Some(None)) => Ok(ReleaseCheck::Waiting),
                        Ok(_) => self.close.try_release(app),
                        Err(error) => Err(error),
                    };
                    match release {
                        Ok(ReleaseCheck::Waiting) => watch_recovered_child(app, child),
                        Ok(ReleaseCheck::Released) => {
                            app.offer_update_reopen(false);
                            return false;
                        }
                        Ok(ReleaseCheck::RecoveryRequired) => {
                            app.offer_update_reopen(true);
                            RecoveryState::Available
                        }
                        Err(error) => {
                            app.offer_update_reopen(false);
                            app.report_explicit_update(OfferOutcome::Indeterminate(error));
                            RecoveryState::Held
                        }
                    }
                }
            }
            RecoveryState::Available if app.take_update_reopen_request() => match self.begin_reopen(app.ctx()) {
                Ok(attempt) => RecoveryState::Starting(attempt),
                Err(error) => reopen_failed(app, error, None),
            },
            RecoveryState::Starting(attempt) => match attempt.result.try_recv() {
                Ok(Ok(ReopenedChild { child, confirmation: Ok(()) })) => {
                    app.report_update_reopened();
                    watch_recovered_child(app, Some(child))
                }
                Ok(Ok(ReopenedChild { child, confirmation: Err(error) })) => reopen_failed(app, error, Some(child)),
                Ok(Err(error)) => reopen_failed(app, error, None),
                Err(TryRecvError::Empty) => RecoveryState::Starting(attempt),
                Err(TryRecvError::Disconnected) => reopen_failed(app, "The updated editor ended before confirming recovery.".into(), None),
            },
            state => state,
        };
        true
    }

    fn begin_reopen(&self, ctx: &egui::Context) -> Result<RestartAttempt, String> {
        let (send, result) = mpsc::sync_channel(1);
        let stop = Arc::new(Stop::default());
        let worker_stop = Arc::clone(&stop);
        let close = self.close.clone();
        let ctx = ctx.clone();
        std::thread::Builder::new()
            .name("photocraft-update-recovery".into())
            .spawn(move || {
                let _ = send.send(close.reopen(&worker_stop));
                ctx.request_repaint();
            })
            .map_err(problem)?;
        Ok(RestartAttempt { stop, result })
    }
}

fn watch_recovered_child(app: &PhotocraftApp, child: Option<StagedWindowsChild>) -> RecoveryState {
    app.ctx().request_repaint_after(CLOSE_POLL);
    RecoveryState::Watching { child, check_at: Instant::now() + CLOSE_POLL }
}

fn reopen_failed(app: &mut PhotocraftApp, error: String, child: Option<StagedWindowsChild>) -> RecoveryState {
    app.report_explicit_update(OfferOutcome::Indeterminate(error));
    app.offer_update_reopen(false);
    watch_recovered_child(app, child)
}

pub(crate) fn register_source_open(app: &mut PhotocraftApp, activity: Rc<SourceActivity>) {
    if !activity.can_host() {
        return;
    }
    app.enable_explicit_update_open(move |app, path| {
        let ctx = app.ctx().clone();
        let mut update = SourceUpdate::start(app, &activity, path, &ctx)?;
        app.observe_explicit_update(move |app| {
            let ctx = app.ctx().clone();
            if let Some(outcome) = update.poll(app, &ctx) {
                app.report_explicit_update(outcome);
            }
            !matches!(update.state, State::Finished)
        });
        Ok(())
    });
}

/// Created by the desktop only after its startup recovery has enabled explicit opens.
pub(crate) struct SourceUpdate {
    state: State,
    source_lease: Option<SourceLease>,
}

enum State {
    Preparing(Preparation),
    Offering { writer: AdmittedSource, result: Receiver<OfferOutcome>, deadline: Instant },
    Retained { writer: AdmittedSource, check_at: Instant },
    RecoveryRequired { writer: AdmittedSource, recovery: Option<RecoverySession> },
    Finished,
}

struct Preparation {
    stop: Arc<Stop>,
    result: Receiver<Result<(ReadySource, String), String>>,
}

impl Drop for Preparation {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

impl SourceUpdate {
    /// Download, verify and launch off the UI thread. The selection stays in A until admission.
    pub(crate) fn start(app: &mut PhotocraftApp, activity: &Rc<SourceActivity>, path: String, ctx: &egui::Context) -> Result<Self, String> {
        if !is_native_update_document_path(&path) {
            return Err("Choose an absolute PhotoCraft document path for the update.".into());
        }
        let (release, install_hold) = app.prepare_explicit_update()?;
        let source_lease = activity.try_reserve()?;
        let root = activity.root().to_path_buf();
        let (send, result) = mpsc::sync_channel(1);
        let stop = Arc::new(Stop::default());
        let worker_stop = Arc::clone(&stop);
        let ctx = ctx.clone();
        std::thread::Builder::new()
            .name("photocraft-update-preparation".into())
            .spawn(move || {
                let prepared = (|| {
                    worker_stop.check()?;
                    let user = craft::platform::owner_only::current_user_sid().map_err(problem)?;
                    if !root.try_exists().map_err(problem)? {
                        craft::platform::owner_only::create_private_dir(&root, &user).map_err(problem)?;
                    }
                    super::verify_private_directory(&root, &user)?;
                    let http = Http::new(&format!("{}/Update", UPDATE_APP.name))?;
                    let stage = stage_windows_portable(&UPDATE_APP, &release, &http, &root, &worker_stop, &mut |_| {})?;
                    start_source(&stage, &root, &worker_stop, install_hold).map(|source| (source, path))
                })();
                let _ = send.send(prepared);
                ctx.request_repaint();
            })
            .map_err(problem)?;
        Ok(Self { state: State::Preparing(Preparation { stop, result }), source_lease: Some(source_lease) })
    }

    /// Run on the source editor thread so admission sees the live tabs and writes.
    /// Report the one outcome without inferring success from EOF or a deadline.
    pub(crate) fn poll(&mut self, app: &mut PhotocraftApp, ctx: &egui::Context) -> Option<OfferOutcome> {
        let (state, outcome) = match std::mem::replace(&mut self.state, State::Finished) {
            State::Preparing(preparation) => match preparation.result.try_recv() {
                Ok(result) => {
                    let admitted = result.and_then(|(source, path)| {
                        preparation.stop.check()?;
                        source.admit(app, path)
                    });
                    match admitted {
                        Ok(writer) => offer(writer, ctx),
                        Err(error) => (State::Finished, Some(OfferOutcome::NotSent(error))),
                    }
                }
                Err(TryRecvError::Empty) => (State::Preparing(preparation), None),
                Err(TryRecvError::Disconnected) => {
                    (State::Finished, Some(OfferOutcome::NotSent("The update preparation ended before the document was offered.".into())))
                }
            },
            State::Offering { writer, result, deadline } => match result.try_recv() {
                Ok(outcome) => (retained(writer, ctx), Some(outcome)),
                Err(TryRecvError::Empty) if Instant::now() < deadline => {
                    ctx.request_repaint_after(deadline.saturating_duration_since(Instant::now()));
                    (State::Offering { writer, result, deadline }, None)
                }
                Err(_) => (retained(writer, ctx), Some(OfferOutcome::Indeterminate("PhotoCraft could not confirm the updated editor's reply.".into()))),
            },
            State::Retained { mut writer, check_at } => {
                if Instant::now() < check_at {
                    ctx.request_repaint_after(check_at.saturating_duration_since(Instant::now()));
                    (State::Retained { writer, check_at }, None)
                } else {
                    match writer.try_release(app) {
                        Ok(ReleaseCheck::Waiting) => (retained(writer, ctx), None),
                        Ok(ReleaseCheck::Released) => (State::Finished, None),
                        Ok(ReleaseCheck::RecoveryRequired) => match writer.recovery_grant() {
                            Ok(close) => {
                                app.offer_update_reopen(true);
                                (
                                    State::RecoveryRequired { writer, recovery: Some(RecoverySession { close, state: RecoveryState::Available }) },
                                    Some(OfferOutcome::Indeterminate("The updated editor exited before closing normally. Use Help to reopen it.".into())),
                                )
                            }
                            Err(error) => (State::RecoveryRequired { writer, recovery: None }, Some(OfferOutcome::Indeterminate(error))),
                        },
                        Err(error) => (State::RecoveryRequired { writer, recovery: None }, Some(OfferOutcome::Indeterminate(error))),
                    }
                }
            }
            State::RecoveryRequired { writer, recovery: Some(mut recovery) } => {
                if recovery.poll(app) {
                    (State::RecoveryRequired { writer, recovery: Some(recovery) }, None)
                } else {
                    (State::Finished, None)
                }
            }
            state => (state, None),
        };
        self.state = state;
        if matches!(self.state, State::Finished) {
            drop(self.source_lease.take());
        }
        outcome
    }
}

fn retained(writer: AdmittedSource, ctx: &egui::Context) -> State {
    ctx.request_repaint_after(CLOSE_POLL);
    State::Retained { writer, check_at: Instant::now() + CLOSE_POLL }
}

fn offer(mut writer: AdmittedSource, ctx: &egui::Context) -> (State, Option<OfferOutcome>) {
    let offer = match writer.take_offer() {
        Ok(Some(offer)) => offer,
        Ok(None) => return (retained(writer, ctx), Some(OfferOutcome::NotSent("The update offer was already taken.".into()))),
        Err(error) => return (retained(writer, ctx), Some(OfferOutcome::Indeterminate(error))),
    };
    let (send, result) = mpsc::sync_channel(1);
    let worker_ctx = ctx.clone();
    match std::thread::Builder::new().name("photocraft-update-offer".into()).spawn(move || {
        let _ = send.send(offer.send());
        worker_ctx.request_repaint();
    }) {
        Ok(_) => {
            let deadline = Instant::now() + OFFER_LIMIT;
            ctx.request_repaint_after(OFFER_LIMIT);
            (State::Offering { writer, result, deadline }, None)
        }
        Err(error) => (retained(writer, ctx), Some(OfferOutcome::NotSent(error.to_string()))),
    }
}

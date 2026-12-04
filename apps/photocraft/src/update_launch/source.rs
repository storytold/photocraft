//! The retained editor's worker and UI-thread admission for one explicit document open.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{
    Arc,
    mpsc::{self, Receiver, SyncSender, TryRecvError},
};
use std::task::Poll;
use std::time::{Duration, Instant};

use craft_update::{
    Http, Stop,
    self_update::{StagedWindowsChild, stage_windows_portable},
    updater::InstallHold,
};
use photocraft_ui_egui::update_file_ownership::PendingUpdateSave;
use photocraft_ui_egui::updates_ui::ExplicitUpdateOpen;
use photocraft_ui_egui::{
    PhotocraftApp, UPDATE_APP,
    file_open::is_native_update_document_path,
    update_receiver::{NewDocumentOutcome, OfferOutcome, UpdateNewDocumentRequest},
};

use super::{
    ReadySource,
    admission::{AdmittedSource, RecoveredClose, ReleaseCheck, ReopenedChild, ReopenedNewDocumentPipe},
    problem,
    source_instance::{SourceActivity, SourceLease},
    start_source,
};

const OFFER_LIMIT: Duration = Duration::from_secs(50);
const CLOSE_POLL: Duration = Duration::from_secs(1);

/// Keep the installer hold through native teardown if the recovered writer is still live.
pub(crate) fn observe_recovered_close(app: &mut PhotocraftApp, close: RecoveredClose, hold: Rc<RefCell<Option<(InstallHold, SourceLease)>>>) {
    let reconnect = close.keeps_new_document_default();
    if reconnect {
        app.wait_for_recovered_new_document_route(close.version().to_owned());
        super::live_document::register(app, close.clone());
    }
    let mut recovery = RecoverySession {
        close,
        state: RecoveryState::Watching { child: None, check_at: Instant::now() },
        new_documents: None,
        release_error: None,
        reconnect,
    };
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
    new_documents: Option<PendingRecoveryNewDocuments>,
    release_error: Option<String>,
    reconnect: bool,
}

struct PendingRecoveryNewDocuments {
    version: String,
    send: SyncSender<UpdateNewDocumentRequest>,
    ready: Receiver<Result<(), String>>,
    deadline: Instant,
    requires_child: bool,
}

impl PendingRecoveryNewDocuments {
    fn start(pipe: ReopenedNewDocumentPipe, context: &egui::Context) -> Result<Self, String> {
        Self::spawn(pipe.version.clone(), true, context, |ready, requests, ctx| pipe.serve(ready, requests, ctx))
    }

    fn reconnect(close: RecoveredClose, context: &egui::Context) -> Result<Self, String> {
        Self::spawn(close.version().to_owned(), false, context, move |ready, requests, ctx| {
            let deadline = Instant::now() + crate::single_instance::TIMING.handoff;
            let connection = loop {
                match close.connect_new_documents() {
                    Ok(route) => break Ok(route),
                    Err(error) if Instant::now() >= deadline => break Err(error),
                    Err(_) => std::thread::sleep(super::STARTUP_POLL),
                }
            };
            let route = match connection {
                Ok(route) => route,
                Err(error) => {
                    let _ = ready.send(Err(error));
                    ctx.request_repaint();
                    return;
                }
            };
            if ready.send(Ok(())).is_err() {
                return;
            }
            ctx.request_repaint();
            while let Ok(request) = requests.recv() {
                if request.expired() {
                    continue;
                }
                let outcome = route.show();
                let unconfirmed = matches!(outcome, NewDocumentOutcome::Unavailable(_));
                request.complete(outcome);
                ctx.request_repaint();
                if unconfirmed {
                    break;
                }
            }
        })
    }

    fn spawn(
        version: String,
        requires_child: bool,
        context: &egui::Context,
        connect: impl FnOnce(SyncSender<Result<(), String>>, Receiver<UpdateNewDocumentRequest>, &egui::Context) + Send + 'static,
    ) -> Result<Self, String> {
        let (send, requests) = mpsc::sync_channel(1);
        let (ready_send, ready) = mpsc::sync_channel(1);
        let worker_context = context.clone();
        std::thread::Builder::new()
            .name("photocraft-update-recovered-new-document".into())
            .spawn(move || connect(ready_send, requests, &worker_context))
            .map_err(problem)?;
        context.request_repaint_after(OFFER_LIMIT);
        Ok(Self { version, send, ready, deadline: Instant::now() + OFFER_LIMIT, requires_child })
    }

    fn poll(&self) -> Option<Result<(), String>> {
        let unconfirmed = || Err("The recovered editor did not confirm its New Document route.".into());
        if Instant::now() >= self.deadline {
            return Some(unconfirmed());
        }
        match self.ready.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(unconfirmed()),
        }
    }
}

enum RecoveryState {
    Watching { child: Option<StagedWindowsChild>, check_at: Instant },
    Available,
    Starting(RestartAttempt),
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
        self.state = match std::mem::replace(&mut self.state, RecoveryState::Available) {
            RecoveryState::Watching { mut child, check_at } => {
                self.poll_new_documents(app, child.as_mut());
                if Instant::now() < check_at {
                    app.ctx().request_repaint_after(check_at.saturating_duration_since(Instant::now()));
                    RecoveryState::Watching { child, check_at }
                } else {
                    let child_state = child.as_mut().map(StagedWindowsChild::try_wait).transpose().map_err(problem);
                    let child_gone = !matches!(child_state, Ok(Some(None)));
                    if child_gone && child.is_some() {
                        self.new_documents = None;
                    }
                    let release = match child_state {
                        Ok(Some(None)) => Ok(ReleaseCheck::Waiting),
                        Ok(_) => self.close.try_release(app),
                        Err(error) => Err(error),
                    };
                    if release.is_ok() {
                        self.release_error = None;
                    }
                    match release {
                        Ok(ReleaseCheck::Waiting) => {
                            if child.is_none() && self.reconnect {
                                self.reconnect = false;
                                match PendingRecoveryNewDocuments::reconnect(self.close.clone(), app.ctx()) {
                                    Ok(route) => {
                                        app.wait_for_live_new_document_route(self.close.version().to_owned());
                                        self.new_documents = Some(route);
                                    }
                                    Err(error) => app.report_explicit_update(OfferOutcome::Indeterminate(error)),
                                }
                            } else if child_gone && child.is_some() {
                                app.update_new_document_route_unavailable();
                            }
                            watch_recovered_child(app, child)
                        }
                        Ok(ReleaseCheck::Released) => {
                            app.offer_update_reopen(false);
                            app.clear_update_new_document_route();
                            return false;
                        }
                        Ok(ReleaseCheck::ClosedDefault) => {
                            self.new_documents = None;
                            app.offer_default_new_document_reopen(self.close.version().to_owned());
                            RecoveryState::Available
                        }
                        Ok(ReleaseCheck::RecoveryRequired) => {
                            self.new_documents = None;
                            app.update_new_document_route_unavailable();
                            app.offer_update_reopen(true);
                            RecoveryState::Available
                        }
                        Err(error) => {
                            app.update_new_document_route_unavailable();
                            app.offer_update_reopen(false);
                            if let Some(outcome) = changed_release_error(&mut self.release_error, error) {
                                app.report_explicit_update(outcome);
                            }
                            watch_recovered_child(app, child)
                        }
                    }
                }
            }
            RecoveryState::Available if app.take_update_reopen_request() => match self.begin_reopen(app.ctx()) {
                Ok(attempt) => RecoveryState::Starting(attempt),
                Err(error) => reopen_failed(app, error, None),
            },
            RecoveryState::Starting(attempt) => match attempt.result.try_recv() {
                Ok(Ok(ReopenedChild { child, confirmation: Ok(new_documents) })) => {
                    app.report_update_reopened();
                    if let Some(pipe) = new_documents {
                        app.wait_for_recovered_new_document_route(pipe.version.clone());
                        match PendingRecoveryNewDocuments::start(pipe, app.ctx()) {
                            Ok(route) => self.new_documents = Some(route),
                            Err(error) => {
                                app.abandon_deferred_new_document();
                                app.report_explicit_update(OfferOutcome::Indeterminate(error));
                            }
                        }
                    } else {
                        app.abandon_deferred_new_document();
                    }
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

    fn poll_new_documents(&mut self, app: &mut PhotocraftApp, child: Option<&mut StagedWindowsChild>) {
        let Some(result) = self.new_documents.as_ref().and_then(PendingRecoveryNewDocuments::poll) else { return };
        let Some(route) = self.new_documents.take() else { return };
        match result {
            Ok(()) if !route.requires_child || child.is_some_and(|child| matches!(child.try_wait(), Ok(None))) => {
                app.bind_update_new_document_route(route.version, route.send);
            }
            Ok(()) => {
                app.abandon_deferred_new_document();
                app.update_new_document_route_unavailable();
            }
            Err(error) => {
                app.abandon_deferred_new_document();
                app.update_new_document_route_unavailable();
                app.report_explicit_update(OfferOutcome::Indeterminate(error));
            }
        }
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
    app.abandon_deferred_new_document();
    app.report_explicit_update(OfferOutcome::Indeterminate(error));
    app.offer_update_reopen(false);
    watch_recovered_child(app, child)
}

pub(crate) fn register_source_open(app: &mut PhotocraftApp, activity: Rc<SourceActivity>) {
    if !activity.can_host() {
        return;
    }
    // Only a participating stable primary records from its first eligible edit.
    // Starting an update never reconstructs chronology that was not recorded.
    app.session.enable_automatic_handoff_recording();
    super::session_source::register(app, activity.clone());
    app.enable_explicit_update_open(move |app, request| {
        let ctx = app.ctx().clone();
        let mut update = SourceUpdate::start(app, &activity, request, &ctx)?;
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

pub(super) fn prepare_receiver(root: &std::path::Path, release: &craft_update::Release, stop: &Stop, install_hold: InstallHold) -> Result<ReadySource, String> {
    stop.check()?;
    let user = craft::platform::owner_only::current_user_sid().map_err(problem)?;
    if !root.try_exists().map_err(problem)? {
        craft::platform::owner_only::create_private_dir(root, &user).map_err(problem)?;
    }
    super::verify_private_directory(root, &user)?;
    let http = Http::new(&format!("{}/Update", UPDATE_APP.name))?;
    let stage = stage_windows_portable(&UPDATE_APP, release, &http, root, stop, &mut |_| {})?;
    start_source(stage, root, stop, install_hold)
}

/// Created by the desktop only after its startup recovery has enabled explicit opens.
pub(crate) struct SourceUpdate {
    state: State,
    source_lease: Option<SourceLease>,
    release_error: Option<String>,
}

enum State {
    Preparing(Preparation),
    Saving { source: ReadySource, save: PendingUpdateSave },
    Offering { writer: AdmittedSource, result: Receiver<OfferOutcome>, deadline: Instant, new_documents: Option<SyncSender<UpdateNewDocumentRequest>> },
    Retained { writer: AdmittedSource, check_at: Instant },
    AwaitingReopen { writer: AdmittedSource, recovery: Box<RecoverySession> },
    Finished,
}

struct Preparation {
    stop: Arc<Stop>,
    result: Receiver<Result<(ReadySource, ExplicitUpdateOpen), String>>,
}

impl Drop for Preparation {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

impl SourceUpdate {
    /// Continue watching a draft-only editor under the transfer's existing source lease.
    pub(super) fn from_admitted(writer: AdmittedSource, ctx: &egui::Context) -> (Self, Option<OfferOutcome>) {
        let (state, outcome) = offer(writer, ctx);
        (Self { state, source_lease: None, release_error: None }, outcome)
    }

    pub(super) fn finished(&self) -> bool {
        matches!(self.state, State::Finished)
    }

    /// Download, verify and launch off the UI thread. The selection stays in A until admission.
    pub(crate) fn start(app: &mut PhotocraftApp, activity: &Rc<SourceActivity>, request: ExplicitUpdateOpen, ctx: &egui::Context) -> Result<Self, String> {
        if !is_native_update_document_path(request.path()) {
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
                let prepared = prepare_receiver(&root, &release, &worker_stop, install_hold).map(|source| (source, request));
                let _ = send.send(prepared);
                ctx.request_repaint();
            })
            .map_err(problem)?;
        Ok(Self { state: State::Preparing(Preparation { stop, result }), source_lease: Some(source_lease), release_error: None })
    }

    /// Run on the source editor thread so admission sees the live tabs and writes.
    /// Report the one outcome without inferring success from EOF or a deadline.
    pub(crate) fn poll(&mut self, app: &mut PhotocraftApp, ctx: &egui::Context) -> Option<OfferOutcome> {
        let (state, outcome) = match std::mem::replace(&mut self.state, State::Finished) {
            State::Preparing(preparation) => match preparation.result.try_recv() {
                Ok(result) => match result.and_then(|ready| preparation.stop.check().map(|()| ready)) {
                    Ok((source, ExplicitUpdateOpen::Save(request))) => match app.begin_update_save(source.owner.clone(), request) {
                        Ok(save) => {
                            ctx.request_repaint_after(Duration::from_millis(50));
                            (State::Saving { source, save }, None)
                        }
                        Err(error) => (State::Finished, Some(OfferOutcome::NotSent(error))),
                    },
                    Ok((source, request)) => match source.admit(app, request, false) {
                        Ok(writer) => offer(writer, ctx),
                        Err(error) => (State::Finished, Some(OfferOutcome::NotSent(error))),
                    },
                    Err(error) => (State::Finished, Some(OfferOutcome::NotSent(error))),
                },
                Err(TryRecvError::Empty) => (State::Preparing(preparation), None),
                Err(TryRecvError::Disconnected) => {
                    (State::Finished, Some(OfferOutcome::NotSent("The update preparation ended before the document was offered.".into())))
                }
            },
            State::Saving { source, save } => match save.poll(app) {
                Poll::Pending => {
                    ctx.request_repaint_after(Duration::from_millis(50));
                    (State::Saving { source, save }, None)
                }
                Poll::Ready(saved) => match saved.and_then(|saved| source.admit(app, ExplicitUpdateOpen::Saved(saved), true)) {
                    Ok(writer) => offer(writer, ctx),
                    Err(error) => {
                        // No grant was published. The Save and its file work have drained.
                        app.release_retained_update_scope();
                        (State::Finished, Some(OfferOutcome::NotSent(error)))
                    }
                },
            },
            State::Offering { mut writer, result, deadline, new_documents } => match result.try_recv() {
                Ok(outcome) => {
                    if matches!(outcome, OfferOutcome::Open)
                        && let Some(send) = new_documents
                    {
                        app.bind_update_new_document_route(writer.version().to_owned(), send);
                        if let Ok(close) = writer.recovery_grant() {
                            super::live_document::register(app, close);
                        }
                    }
                    let outcome = writer.finish_offer(app, &outcome).then_some(outcome);
                    (retained(writer, ctx), outcome)
                }
                Err(TryRecvError::Empty) if Instant::now() < deadline => {
                    ctx.request_repaint_after(deadline.saturating_duration_since(Instant::now()));
                    (State::Offering { writer, result, deadline, new_documents }, None)
                }
                Err(_) => (retained(writer, ctx), Some(OfferOutcome::Indeterminate("PhotoCraft could not confirm the updated editor's reply.".into()))),
            },
            State::Retained { mut writer, check_at } => {
                if Instant::now() < check_at {
                    ctx.request_repaint_after(check_at.saturating_duration_since(Instant::now()));
                    (State::Retained { writer, check_at }, None)
                } else {
                    match writer.try_release(app) {
                        Ok(ReleaseCheck::Waiting) => {
                            self.release_error = None;
                            (retained(writer, ctx), None)
                        }
                        Ok(ReleaseCheck::Released) => (State::Finished, None),
                        Ok(release @ (ReleaseCheck::RecoveryRequired | ReleaseCheck::ClosedDefault)) => match writer.recovery_grant() {
                            Ok(close) => {
                                let outcome = if matches!(release, ReleaseCheck::ClosedDefault) {
                                    app.offer_default_new_document_reopen(close.version().to_owned());
                                    None
                                } else {
                                    app.offer_update_reopen(true);
                                    Some(OfferOutcome::Indeterminate("The updated editor exited before closing normally. Use Help to reopen it.".into()))
                                };
                                (
                                    State::AwaitingReopen {
                                        writer,
                                        recovery: Box::new(RecoverySession {
                                            close,
                                            state: RecoveryState::Available,
                                            new_documents: None,
                                            release_error: None,
                                            reconnect: false,
                                        }),
                                    },
                                    outcome,
                                )
                            }
                            Err(error) => (retained(writer, ctx), changed_release_error(&mut self.release_error, error)),
                        },
                        Err(error) => {
                            app.update_new_document_route_unavailable();
                            (retained(writer, ctx), changed_release_error(&mut self.release_error, error))
                        }
                    }
                }
            }
            State::AwaitingReopen { writer, mut recovery } => {
                if recovery.poll(app) {
                    (State::AwaitingReopen { writer, recovery }, None)
                } else {
                    (State::Finished, None)
                }
            }
            state => (state, None),
        };
        self.state = state;
        if matches!(self.state, State::Finished) {
            app.clear_update_new_document_route();
            drop(self.source_lease.take());
        }
        outcome
    }
}

fn changed_release_error(last_error: &mut Option<String>, error: String) -> Option<OfferOutcome> {
    if last_error.as_ref() == Some(&error) {
        return None;
    }
    *last_error = Some(error.clone());
    Some(OfferOutcome::Indeterminate(error))
}

fn retained(writer: AdmittedSource, ctx: &egui::Context) -> State {
    ctx.request_repaint_after(CLOSE_POLL);
    State::Retained { writer, check_at: Instant::now() + CLOSE_POLL }
}

fn offer(mut writer: AdmittedSource, ctx: &egui::Context) -> (State, Option<OfferOutcome>) {
    let mut offer = match writer.take_offer() {
        Ok(Some(offer)) => offer,
        Ok(None) => return (retained(writer, ctx), Some(OfferOutcome::NotSent("The update offer was already taken.".into()))),
        Err(error) => return (retained(writer, ctx), Some(OfferOutcome::Indeterminate(error))),
    };
    let (new_documents, requests) = mpsc::sync_channel(1);
    let new_documents = offer.new_document_protocol.then_some(new_documents);
    let (send, result) = mpsc::sync_channel(1);
    let worker_ctx = ctx.clone();
    match std::thread::Builder::new().name("photocraft-update-offer".into()).spawn(move || {
        let outcome = offer.send();
        let route_ready = offer.new_document_protocol && matches!(outcome, OfferOutcome::Open);
        let delivered = send.send(outcome).is_ok();
        worker_ctx.request_repaint();
        if route_ready && delivered {
            offer.serve_new_documents(requests, &worker_ctx);
        }
    }) {
        Ok(_) => {
            let deadline = Instant::now() + OFFER_LIMIT;
            ctx.request_repaint_after(OFFER_LIMIT);
            (State::Offering { writer, result, deadline, new_documents }, None)
        }
        Err(error) => (retained(writer, ctx), Some(OfferOutcome::NotSent(error.to_string()))),
    }
}

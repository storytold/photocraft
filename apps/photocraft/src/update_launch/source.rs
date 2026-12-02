//! The retained editor's worker and UI-thread admission for one explicit document open.

use std::path::PathBuf;
use std::sync::{
    Arc, Mutex,
    mpsc::{self, Receiver, TryRecvError},
};
use std::time::{Duration, Instant};

use craft_update::{Http, Stop, self_update::stage_windows_portable, updater::InstallHold};
use photocraft_ui_egui::{PhotocraftApp, UPDATE_APP, file_open::is_native_update_document_path, update_receiver::OfferOutcome};

use super::{
    ReadySource,
    admission::{AdmittedSource, RecoveredClose, ReleaseCheck},
    problem, start_source,
};

const OFFER_LIMIT: Duration = Duration::from_secs(50);
const CLOSE_POLL: Duration = Duration::from_secs(1);

/// Keep the installer hold through native teardown if the recovered writer is still live.
pub(crate) fn observe_recovered_close(app: &mut PhotocraftApp, close: RecoveredClose, hold: Arc<Mutex<Option<InstallHold>>>) {
    let mut check_at = Instant::now();
    app.observe_recovered_update_close(move |app| {
        if Instant::now() >= check_at {
            match close.try_release(app) {
                Ok(ReleaseCheck::Waiting) => check_at = Instant::now() + CLOSE_POLL,
                Ok(ReleaseCheck::Released) => {
                    drop(hold.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take());
                    return false;
                }
                Ok(ReleaseCheck::RecoveryRequired) => return false,
                Err(error) => {
                    log::warn!("Retaining the recovered writer reservation: {error}");
                    return false;
                }
            }
        }
        app.ctx().request_repaint_after(check_at.saturating_duration_since(Instant::now()));
        true
    });
}

/// Created by the desktop only after its startup recovery has enabled explicit opens.
pub(crate) struct SourceUpdate {
    state: State,
}

enum State {
    Preparing(Preparation),
    Offering { writer: AdmittedSource, result: Receiver<OfferOutcome>, deadline: Instant },
    Retained { writer: AdmittedSource, check_at: Instant },
    RecoveryRequired { _writer: AdmittedSource },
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
    pub(crate) fn start(app: &mut PhotocraftApp, root: PathBuf, path: String, ctx: &egui::Context) -> Result<Self, String> {
        if !is_native_update_document_path(&path) {
            return Err("Choose an absolute PhotoCraft document path for the update.".into());
        }
        let (release, install_hold) = app.prepare_explicit_update()?;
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
                    super::verify_private_directory(&root, &user)?;
                    let http = Http::new(&format!("{}/Update", UPDATE_APP.name))?;
                    let stage = stage_windows_portable(&UPDATE_APP, &release, &http, &root, &worker_stop, &mut |_| {})?;
                    start_source(&stage, &root, &worker_stop, install_hold).map(|source| (source, path))
                })();
                let _ = send.send(prepared);
                ctx.request_repaint();
            })
            .map_err(problem)?;
        Ok(Self { state: State::Preparing(Preparation { stop, result }) })
    }

    /// A cancellation before publication prevents admission. Once offered, the durable
    /// recovery path owns the decision and the source retains its installer hold.
    pub(crate) fn cancel_preparation(&self) {
        if let State::Preparing(preparation) = &self.state {
            preparation.stop.cancel();
        }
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
                        Ok(ReleaseCheck::RecoveryRequired) => (
                            State::RecoveryRequired { _writer: writer },
                            Some(OfferOutcome::Indeterminate(
                                "The updated editor exited without a normal close. PhotoCraft is keeping its file reserved.".into(),
                            )),
                        ),
                        Err(error) => (State::RecoveryRequired { _writer: writer }, Some(OfferOutcome::Indeterminate(error))),
                    }
                }
            }
            state => (state, None),
        };
        self.state = state;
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

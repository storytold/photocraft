//! The document hook for an authenticated Windows update receiver.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{Receiver, Sender, TryRecvError},
};

use std::time::Instant;

use crate::file_open::is_native_update_document_path;
use crate::jobs_ui::OpenOrder;
use crate::update_file_ownership::{UpdateDocumentReservation, UpdateFileOwnership};
use crate::{PhotocraftApp, PreparedSessionHandoff, SessionHandoffVerification};

mod channel;
pub(crate) mod recovery;

pub use channel::{ExplicitUpdateChannel, NewDocumentOutcome, OfferOutcome, UpdateNewDocumentRequest};

/// Whole-session work supplied by the private, verified desktop host.
pub enum UpdateSessionRequest {
    OpenForNewDocuments {
        grant_digest: String,
        drained: Sender<()>,
        reply: Sender<Result<(), String>>,
    },
    OpenLiveFile(LiveFileOffer),
    Activate {
        receiver_build: String,
        adoption_revision: String,
        sequence: u64,
        write: SessionRecoveryWrite,
        os_events: Option<UpdateOsEvents>,
        reply: Sender<Result<(), String>>,
    },
    Stage {
        prepared: PreparedSessionHandoff,
        verification: SessionHandoffVerification,
        receiver_build: String,
        reply: Sender<Result<Vec<u8>, String>>,
    },
    Recover {
        checkpoint: Option<Vec<u8>>,
        receiver_build: String,
        adoption_revision: String,
        reply: Sender<Result<(), String>>,
    },
    OpenStartupPaths {
        paths: Vec<String>,
        reply: Sender<Result<usize, String>>,
    },
}

/// Publish one immutable recovery capture using the desktop host's verified writer.
pub type SessionRecoveryWrite = Arc<dyn Fn(u64, &[u8]) -> Result<u64, String> + Send + Sync>;

/// The ordinary open-files queue installed by the verified desktop host.
pub type UpdateOsEvents = Box<dyn FnMut() -> Vec<crate::OsEvent> + Send>;

/// One authorized document offer from the desktop host. The host binds this channel and the
/// reply to the verified update launch before forwarding the request to the editor thread.
pub struct ExplicitUpdateOffer {
    /// The absolute path the user selected in the existing editor.
    pub path: String,
    /// The document and revision attested by the source's durable grant.
    pub authorization: GrantedDocument,
    /// Whether the regular PhotoCraft import attached the offered document or refused it.
    pub reply: Sender<Result<(), String>>,
    // The transport has finished its reply attempt. An empty receiver can then close.
    reply_finished: Arc<AtomicBool>,
}

/// A native file authorized by the currently running editor's durable per-file grant.
pub struct LiveFileOffer {
    pub path: String,
    pub authorization: GrantedDocument,
    pub expires: Instant,
    pub reply: Sender<Result<(), String>>,
}

/// The file identity the verified desktop host read from the current durable grant.
#[derive(Debug, PartialEq, Eq)]
pub struct GrantedDocument {
    /// The original file revision read by the source before publishing its grant.
    pub revision: String,
    /// The digest of the original durable grant, unchanged on a verified reopen.
    pub grant_digest: String,
    /// The canonical name and physical ID covered by the grant.
    pub reservation: UpdateDocumentReservation,
}

pub(crate) enum ReceiverState {
    Waiting { owner: UpdateFileOwnership, offers: Receiver<ExplicitUpdateOffer> },
    Draining { reply_finished: Arc<AtomicBool> },
    Closing,
    StagedSession { revision: String, owner: UpdateFileOwnership },
}

pub(crate) struct UpdateOpenCompletion {
    pub(crate) order: OpenOrder,
    path: String,
    identity: photocraft_io::FileIdentity,
    reply: Sender<Result<(), String>>,
    scope: UpdateOpenScope,
}

enum UpdateOpenScope {
    Initial(Arc<AtomicBool>),
    Live(UpdateFileOwnership, UpdateDocumentReservation),
}

pub(crate) struct CloseApproval {
    completed: Arc<AtomicBool>,
    session_completed: Option<Arc<AtomicBool>>,
    drained: bool,
}

pub(crate) fn waiting_message() -> &'static str {
    tl!("Waiting for the update handoff.")
}

impl PhotocraftApp {
    /// Let the native host attest a close approved by the app's ordinary quit flow.
    pub fn track_update_receiver_close(&mut self, completed: Arc<AtomicBool>) {
        self.update_close = Some(CloseApproval { completed, session_completed: None, drained: false });
    }

    /// Distinguish a clean close of the activated whole-session writer from a
    /// legacy receiver or a staged editor that never became editable.
    pub fn track_update_session_close(&mut self, completed: Arc<AtomicBool>) {
        if let Some(close) = &mut self.update_close {
            close.session_completed = Some(completed);
        }
    }

    pub(crate) fn update_close_waits_for_work(&self) -> bool {
        self.update_close.is_some()
            && !self.window_lost()
            && (matches!(self.update_receiver, Some(ReceiverState::Draining { .. }))
                || self.active_session_recovery.as_ref().is_some_and(recovery::ActiveSessionRecovery::writing)
                || !self.session.update_file_workers_idle()
                || !self.prefs_rt.autosave_drained()
                || (!self.update_receiver_is_parked() && !self.prefs_rt.update_recovery_idle(self.services.recover.is_some())))
    }

    pub(crate) fn approve_update_close(&mut self) {
        if !self.window_lost()
            && let Some(close) = self.update_close.as_mut()
        {
            close.drained = true;
        }
    }

    pub(crate) fn update_close_is_drained(&self) -> bool {
        self.update_close.as_ref().is_some_and(|close| close.drained)
    }

    pub(crate) fn complete_update_close(&mut self) {
        if !self.update_close_is_drained() || self.window_lost() {
            return;
        }
        if self.services.flush_autosaves.as_mut().is_some_and(|flush| flush().into_iter().any(|(_, _, result)| result.is_err())) {
            log::warn!("PhotoCraft could not drain autosave writes while closing the update editor");
            return;
        }
        if let Some(close) = &self.update_close {
            if self.active_session_recovery.is_some()
                && let Some(session_completed) = &close.session_completed
            {
                session_completed.store(true, Ordering::Release);
            }
            close.completed.store(true, Ordering::Release);
        }
    }

    /// Fence a fresh isolated editor while it waits for an offer on its private host channel.
    /// The host installs this before starting the window's normal frame or incoming services.
    pub fn wait_for_explicit_update(&mut self, owner: UpdateFileOwnership, offers: Receiver<ExplicitUpdateOffer>) -> Result<(), String> {
        self.require_empty_receiver()?;
        self.update_receiver = Some(ReceiverState::Waiting { owner, offers });
        Ok(())
    }

    /// Allow the private host to stage one complete session behind the receiver fence.
    pub fn receive_update_session(&mut self, sessions: Receiver<UpdateSessionRequest>) -> Result<(), String> {
        if !self.update_receiver_is_waiting() || self.update_session_requests.is_some() {
            return Err("the receiving editor is not waiting for a whole-session offer".into());
        }
        self.update_session_requests = Some(sessions);
        Ok(())
    }

    pub fn receive_live_update_session(&mut self, sessions: Receiver<UpdateSessionRequest>) -> Result<(), String> {
        if self.update_session_requests.is_some() || !self.update_file_ownership.as_ref().is_some_and(UpdateFileOwnership::receives_only_new_documents) {
            return Err("the editor has no retained draft profile for editing sessions".into());
        }
        self.update_session_requests = Some(sessions);
        Ok(())
    }

    pub(crate) fn poll_update_session(&mut self, ctx: &egui::Context) -> bool {
        let Some(sessions) = self.update_session_requests.take() else { return false };
        let request = match sessions.try_recv() {
            Ok(request) => request,
            Err(TryRecvError::Empty) => {
                self.update_session_requests = Some(sessions);
                return false;
            }
            Err(TryRecvError::Disconnected) => {
                if self.staged_session_handoff_revision().is_some() {
                    self.close_update_receiver(ctx);
                    return true;
                }
                return false;
            }
        };
        self.update_session_requests = Some(sessions);
        match request {
            UpdateSessionRequest::OpenForNewDocuments { grant_digest, drained, reply } => {
                let result = self.activate_new_document_editor(grant_digest, drained);
                let _ = reply.send(result);
            }
            UpdateSessionRequest::OpenLiveFile(offer) => self.open_live_file(offer),
            UpdateSessionRequest::Activate { receiver_build, adoption_revision, sequence, write, os_events, reply } => {
                let result = self.activate_staged_session(receiver_build, adoption_revision, sequence, write);
                if result.is_ok()
                    && let Some(os_events) = os_events
                {
                    self.services.os_events = Some(os_events);
                }
                let _ = reply.send(result);
            }
            UpdateSessionRequest::Stage { prepared, verification, receiver_build, reply } => {
                let result = self.stage_prepared_session_handoff(prepared, &verification).and_then(|()| self.export_staged_session_recovery(&receiver_build));
                let _ = reply.send(result);
            }
            UpdateSessionRequest::Recover { checkpoint, receiver_build, adoption_revision, reply } => {
                let result = match checkpoint {
                    Some(bytes) => self.restore_staged_session_recovery(&bytes, &receiver_build, &adoption_revision),
                    None => self.stage_clean_session_reopen(&receiver_build, &adoption_revision),
                };
                let _ = reply.send(result);
            }
            UpdateSessionRequest::OpenStartupPaths { paths, reply } => {
                self.update_session_requests = None;
                let result = if self.active_session_recovery.is_none() || self.window_lost() || ctx.input(|input| input.viewport().close_requested()) {
                    Err(tl!("The updated editor is unavailable to open files.").into())
                } else {
                    Ok(self.open_update_startup_paths(&paths))
                };
                let _ = reply.send(result);
            }
        }
        true
    }

    fn activate_staged_session(&mut self, receiver_build: String, adoption_revision: String, sequence: u64, write: SessionRecoveryWrite) -> Result<(), String> {
        let Some(ReceiverState::StagedSession { revision, owner }) = &self.update_receiver else {
            return Err("the receiving editor has no staged session to activate".into());
        };
        if revision != &adoption_revision || self.window_lost() || self.active_session_recovery.is_some() {
            return Err("the staged session does not match the live writer activation".into());
        }
        self.active_session_recovery = Some(recovery::ActiveSessionRecovery::new(self, receiver_build, adoption_revision, sequence, write));
        let _ = self.enable_update_file_protection(owner.clone());
        // Only the committed whole-session recovery may restore this profile.
        // Tab autosaves belong to the ordinary and one-document paths.
        self.services.recover = None;
        self.services.autosave = None;
        self.update_receiver = None;
        self.ctx().request_repaint();
        Ok(())
    }

    fn activate_new_document_editor(&mut self, grant_digest: String, drained: Sender<()>) -> Result<(), String> {
        let Some(ReceiverState::Waiting { owner, .. }) = &self.update_receiver else {
            return Err("the receiving editor is no longer waiting for a new document route".into());
        };
        if self.window_lost() || self.ctx().input(|input| input.viewport().close_requested()) || !self.session.documents().is_empty() {
            return Err("the receiving editor cannot open for new documents".into());
        }
        let owner = owner.clone();
        self.wait_before_serving_new_documents(drained)?;
        owner.configure_receiver(None, grant_digest, false).map_err(|error| error.to_string())?;
        let _ = self.enable_update_file_protection(owner);
        self.update_receiver = None;
        self.remember_receiver_draft(None);
        self.ctx().request_repaint();
        Ok(())
    }

    /// Restore a draft-only profile before ordinary recovery starts, without granting a source file.
    pub fn restore_new_document_profile(&mut self, owner: UpdateFileOwnership, grant_digest: String) -> Result<(), String> {
        self.require_empty_receiver()?;
        owner.configure_receiver(None, grant_digest, true).map_err(|error| error.to_string())?;
        let _ = self.enable_update_file_protection(owner);
        Ok(())
    }

    /// Restore the profile of an already delegated document before ordinary recovery starts.
    /// The desktop host holds the original transaction's target writer lease.
    pub fn restore_updated_profile(&mut self, owner: UpdateFileOwnership, authorization: GrantedDocument) -> Result<(), String> {
        self.require_empty_receiver()?;
        owner.restore_receiver(authorization.reservation, authorization.grant_digest).map_err(|error| error.to_string())?;
        let _ = self.enable_update_file_protection(owner);
        Ok(())
    }

    fn require_empty_receiver(&self) -> Result<(), String> {
        if self.update_receiver_is_parked()
            || self.update_file_ownership.is_some()
            || !self.session.documents().is_empty()
            || !self.session.update_file_workers_idle()
            || !self.held_opens.is_empty()
            || !self.held_memory_prompts.is_empty()
        {
            return Err(tl!("An update handoff requires an empty receiving editor.").into());
        }
        Ok(())
    }

    /// Called by the host after the first native frames, before announcing readiness.
    pub fn update_receiver_is_waiting(&self) -> bool {
        matches!(&self.update_receiver, Some(ReceiverState::Waiting { .. })) && !self.window_lost()
    }

    /// An attached whole session continues to wait for acknowledged authority.
    pub fn staged_session_handoff_revision(&self) -> Option<&str> {
        match &self.update_receiver {
            Some(ReceiverState::StagedSession { revision, .. }) => Some(revision),
            _ => None,
        }
    }

    pub(crate) fn update_receiver_is_parked(&self) -> bool {
        self.update_receiver.is_some()
    }

    pub(crate) fn poll_update_receiver(&mut self, ctx: &egui::Context) {
        if self.poll_update_session(ctx) {
            return;
        }
        let (owner, offers) = match self.update_receiver.take() {
            Some(ReceiverState::Waiting { owner, offers }) => (owner, offers),
            Some(ReceiverState::Draining { reply_finished }) => {
                let replied = reply_finished.load(Ordering::Acquire);
                self.update_receiver = Some(ReceiverState::Draining { reply_finished });
                // A canceled Open may have reported its result before the worker returns.
                crate::jobs_ui::tick(self, ctx);
                if self.session.update_file_workers_idle() {
                    if replied {
                        self.close_update_receiver(ctx);
                    }
                } else {
                    ctx.request_repaint_after(std::time::Duration::from_millis(50));
                }
                return;
            }
            state => {
                self.update_receiver = state;
                return;
            }
        };
        if self.window_lost() || ctx.input(|input| input.viewport().close_requested()) {
            self.close_update_receiver(ctx);
            return;
        }
        let ExplicitUpdateOffer { path, authorization, reply, reply_finished } = match offers.try_recv() {
            Ok(offer) => offer,
            Err(TryRecvError::Empty) => {
                self.update_receiver = Some(ReceiverState::Waiting { owner, offers });
                return;
            }
            Err(TryRecvError::Disconnected) => {
                self.close_update_receiver(ctx);
                return;
            }
        };
        // The transport's one request ends here even if a second offer was queued.
        drop(offers);
        let claim = if is_native_update_document_path(&path) {
            owner.claim_document(&path).map_err(|error| error.to_string()).and_then(|claim| {
                if claim.handoff_revision() != authorization.revision {
                    return Err(tl!("The offered document changed before the updated editor could open it.").into());
                }
                claim.restrict_receiver(&authorization.reservation, authorization.grant_digest).map_err(|error| error.to_string())?;
                Ok(claim)
            })
        } else {
            Err(tl!("Choose a PhotoCraft document (.pcraft) to open in the updated editor.").into())
        };
        match claim {
            Ok(claim) => self.begin_offered_file(claim, path, reply, UpdateOpenScope::Initial(reply_finished)),
            Err(reason) => {
                let _ = reply.send(Err(reason));
                self.drain_refused_update(reply_finished);
            }
        }
    }

    fn open_live_file(&mut self, offer: LiveFileOffer) {
        let LiveFileOffer { path, authorization, expires, reply } = offer;
        let result = (|| {
            if Instant::now() >= expires || self.ctx().input(|input| input.viewport().close_requested()) || self.handoff_idle().is_err() {
                return Err(tl!("The updated editor is busy or closing. The document stayed in the original editor.").to_owned());
            }
            if !is_native_update_document_path(&path) {
                return Err(tl!("Choose a PhotoCraft document (.pcraft) to open in the updated editor.").into());
            }
            let owner = self.update_file_ownership.clone().ok_or("the updated editor has no retained draft profile")?;
            let reservation = authorization.reservation;
            owner.admit_receiver_file(reservation.clone(), &authorization.grant_digest).map_err(|error| error.to_string())?;
            match owner.claim_receiver_file(&path, &reservation) {
                Ok(claim) if claim.handoff_revision() == authorization.revision => Ok((claim, UpdateOpenScope::Live(owner, reservation))),
                result => {
                    owner.forget_receiver_file(&reservation);
                    Err(result
                        .err()
                        .map_or_else(|| tl!("The offered document changed before the updated editor could open it.").into(), |error| error.to_string()))
                }
            }
        })();
        match result {
            Ok((claim, scope)) => self.begin_offered_file(claim, path, reply, scope),
            Err(reason) => {
                let _ = reply.send(Err(reason));
            }
        }
    }

    fn begin_offered_file(
        &mut self,
        claim: crate::update_file_ownership::UpdateDocumentClaim,
        path: String,
        reply: Sender<Result<(), String>>,
        scope: UpdateOpenScope,
    ) {
        // An OpenOrder follows the admitted document through the worker and its ordinary prompts.
        let order = OpenOrder { batch: crate::jobs_ui::begin_batch(self), seq: 0 };
        self.update_open_completion = Some(UpdateOpenCompletion { order, path, identity: claim.identity(), reply, scope });
        if let Err(reason) = self.open_claimed_native_document(claim, Some(order)) {
            self.refuse_update_open(Some(order), reason);
        }
        crate::jobs_ui::end_batch(self);
    }

    pub(crate) fn confirm_update_open(&mut self, order: Option<OpenOrder>, document: crate::DocId) {
        let Some(completion) = self.take_update_open_completion(order) else { return };
        let attached = self.session.documents().iter().any(|state| {
            state.doc.id == document
                && state.path.as_deref() == Some(completion.path.as_str())
                && state.opened_file.as_ref().is_some_and(|file| file.identity == completion.identity)
        });
        if attached {
            // The installed tab owns its claim even if the receipt is lost.
            let _ = completion.reply.send(Ok(()));
        }
    }

    pub(crate) fn refuse_update_open(&mut self, order: Option<OpenOrder>, reason: String) {
        if let Some(completion) = self.take_update_open_completion(order) {
            match completion.scope {
                UpdateOpenScope::Initial(reply_finished) => self.drain_refused_update(reply_finished),
                UpdateOpenScope::Live(owner, reservation) => {
                    owner.forget_receiver_file(&reservation);
                    if !self.session.documents().iter().any(|state| state.path.as_deref() == Some(completion.path.as_str())) {
                        self.update_document_claims.remove(&completion.path);
                    }
                }
            }
            let _ = completion.reply.send(Err(reason));
        }
    }

    fn drain_refused_update(&mut self, reply_finished: Arc<AtomicBool>) {
        if self.session.documents().is_empty() && self.jobs.opens.is_empty() && !crate::open_prompt::waiting(self) {
            self.update_receiver = Some(ReceiverState::Draining { reply_finished });
            self.ctx().request_repaint();
        }
    }

    fn take_update_open_completion(&mut self, order: Option<OpenOrder>) -> Option<UpdateOpenCompletion> {
        if self.update_open_completion.as_ref()?.order != order? {
            return None;
        }
        self.update_open_completion.take()
    }

    fn close_update_receiver(&mut self, ctx: &egui::Context) {
        self.update_receiver = Some(ReceiverState::Closing);
        self.allow_close = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Services;
    use photocraft_color::{Color, ColorMode, SampleType};
    use photocraft_doc::Document;
    use photocraft_geom::Size;
    use std::{path::Path, sync::mpsc};

    fn authorization(owner: &UpdateFileOwnership, path: &str) -> GrantedDocument {
        let claim = owner.claim_document(path).unwrap();
        GrantedDocument { revision: claim.handoff_revision(), grant_digest: "12".repeat(32), reservation: claim.handoff_reservation().clone() }
    }

    fn already_replied(path: &str, authorization: GrantedDocument, reply: Sender<Result<(), String>>) -> ExplicitUpdateOffer {
        ExplicitUpdateOffer { path: path.into(), authorization, reply, reply_finished: Arc::new(AtomicBool::new(true)) }
    }

    #[test]
    fn the_receiver_attests_only_an_approved_close_with_drained_autosaves() {
        let app = || PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let mut receiver = app();
        let completed = Arc::new(AtomicBool::new(false));
        receiver.track_update_receiver_close(completed.clone());
        receiver.complete_update_close();
        assert!(!completed.load(Ordering::Acquire));

        crate::discard_ui::close_decision(&mut receiver);
        assert!(receiver.update_close_is_drained());
        receiver.services.flush_autosaves = Some(Box::new(|| vec![(1, 1, Err("write failed".into()))]));
        receiver.complete_update_close();
        assert!(!completed.load(Ordering::Acquire));
        receiver.services.flush_autosaves = Some(Box::new(Vec::new));
        receiver.complete_update_close();
        assert!(completed.load(Ordering::Acquire));
    }

    #[test]
    fn clean_session_reopens_empty_routes_files_and_attests_only_its_approved_close() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("fixture.pcraft");
        let fixture = Document::with_background("Launch fixture", Size::new(6, 4), ColorMode::Rgb, SampleType::U8, Color::WHITE);
        std::fs::write(&path, photocraft_format::save_to_bytes(&fixture, &Default::default()).unwrap()).unwrap();
        let path = path.to_str().unwrap().to_owned();
        let owner = UpdateFileOwnership::new(folder.path()).unwrap();
        let mut editor = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
        let ctx = editor.ctx().clone();
        let (_offer, waiting) = mpsc::channel();
        let (send, session) = mpsc::channel();
        editor.wait_for_explicit_update(owner, waiting).unwrap();
        editor.receive_update_session(session).unwrap();

        let completed = Arc::new(AtomicBool::new(false));
        let session_completed = Arc::new(AtomicBool::new(false));
        editor.track_update_receiver_close(completed.clone());
        editor.track_update_session_close(session_completed.clone());
        let receiver_build = "56".repeat(32);
        let adoption_revision = "78".repeat(32);
        let (reply, result) = mpsc::channel();
        send.send(UpdateSessionRequest::Recover {
            checkpoint: None,
            receiver_build: receiver_build.clone(),
            adoption_revision: adoption_revision.clone(),
            reply,
        })
        .ok()
        .unwrap();
        editor.poll_update_receiver(&ctx);
        assert_eq!(result.try_recv().unwrap(), Ok(()));
        assert!(editor.update_receiver_is_parked() && editor.session.documents().is_empty());
        editor.complete_update_close();
        assert!(!session_completed.load(Ordering::Acquire));

        editor.services.recover = Some(Box::new(|| panic!("whole-session recovery must suppress older tab snapshots")));
        let (reply, result) = mpsc::channel();
        send.send(UpdateSessionRequest::Activate {
            receiver_build,
            adoption_revision,
            sequence: 2,
            write: Arc::new(|previous, _| Ok(previous + 1)),
            os_events: None,
            reply,
        })
        .ok()
        .unwrap();
        editor.poll_update_receiver(&ctx);
        assert_eq!(result.try_recv().unwrap(), Ok(()));
        assert!(!editor.update_receiver_is_parked() && editor.session.documents().is_empty());
        assert!(editor.services.recover.is_none());

        let missing = folder.path().join("missing.pcraft").to_str().unwrap().to_owned();
        let (reply, result) = mpsc::channel();
        send.send(UpdateSessionRequest::OpenStartupPaths { paths: vec![path.clone(), missing, path.clone()], reply }).ok().unwrap();
        editor.poll_update_session(&ctx);
        assert_eq!(result.try_recv().unwrap(), Ok(2));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !editor.session.update_file_workers_idle() || editor.session.documents().is_empty() {
            assert!(std::time::Instant::now() < deadline);
            crate::jobs_ui::tick(&mut editor, &ctx);
            std::thread::yield_now();
        }
        assert_eq!(editor.session.documents().len(), 1);
        assert_eq!(editor.session.active().unwrap().path.as_deref(), Some(path.as_str()));

        let relative_file = folder.path().join("relative.pcraft");
        std::fs::copy(&path, &relative_file).unwrap();
        let working = std::env::current_dir().unwrap().canonicalize().unwrap();
        let absolute = relative_file.canonicalize().unwrap();
        let common = working.ancestors().find(|dir| absolute.starts_with(dir)).unwrap();
        let mut relative = std::path::PathBuf::new();
        for _ in working.strip_prefix(common).unwrap().components() {
            relative.push("..");
        }
        relative.push(absolute.strip_prefix(common).unwrap());
        let relative = relative.to_str().unwrap();
        assert!(!std::path::Path::new(relative).is_absolute());
        editor.open_path(relative).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while editor.session.documents().len() < 2 || !editor.session.update_file_workers_idle() {
            assert!(std::time::Instant::now() < deadline);
            crate::jobs_ui::tick(&mut editor, &ctx);
            std::thread::yield_now();
        }
        let expected = crate::file_open::absolute(relative);
        assert!(editor.update_document_claims.contains_key(&expected));
        assert_eq!(editor.session.active().unwrap().path.as_deref(), Some(expected.as_str()));
        editor.complete_update_close();
        assert!(!session_completed.load(Ordering::Acquire));
        assert!(matches!(crate::discard_ui::close_decision(&mut editor), craft::ui::shell::embed::CloseDecision::Close));
        editor.complete_update_close();
        assert!(completed.load(Ordering::Acquire));
        assert!(session_completed.load(Ordering::Acquire));
    }

    #[test]
    fn a_new_document_editor_activates_empty_and_cannot_open_or_replace_old_files() {
        let folder = tempfile::tempdir().unwrap();
        let original = folder.path().join("original.pcraft");
        let fresh = folder.path().join("new.pcraft");
        let content = photocraft_format::save_to_bytes(
            &Document::with_background("Old editor", Size::new(6, 4), ColorMode::Rgb, SampleType::U8, Color::WHITE),
            &Default::default(),
        )
        .unwrap();
        std::fs::write(&original, &content).unwrap();
        let old = UpdateFileOwnership::new(folder.path()).unwrap();
        let mut source = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
        // Use the desktop's native open worker, including its actual opened-file identity.
        source.background_jobs = true;
        let source_context = source.ctx().clone();
        source.open_path(original.to_str().unwrap()).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while source.session.documents().is_empty() || !source.session.update_file_workers_idle() {
            assert!(std::time::Instant::now() < deadline);
            crate::jobs_ui::tick(&mut source, &source_context);
            std::thread::yield_now();
        }
        source.run("layer.new.layer", serde_json::json!({})).unwrap();
        let source_state = source.session.active().unwrap().doc.clone();
        source.admit_new_document_editor(old.clone(), || Ok(())).unwrap();
        let files = Arc::new(craft::host::ScriptedFiles::held());
        let services = Services {
            files: Some(files.clone()),
            export: Some(Box::new(|document, path, settings| {
                photocraft_io::export(document, path, &settings.io_options()).map(|export| (export.bytes, export.warnings)).map_err(|error| error.to_string())
            })),
            ..Default::default()
        };

        let owner = UpdateFileOwnership::new(folder.path()).unwrap();
        let mut editor = PhotocraftApp::new(photocraft_engine::Session::new(), services);
        let ctx = editor.ctx().clone();
        let (_offer, waiting) = mpsc::channel();
        let (send, sessions) = mpsc::channel();
        let (route, requests) = mpsc::channel();
        editor.wait_for_explicit_update(owner, waiting).unwrap();
        editor.receive_update_session(sessions).unwrap();
        editor.receive_update_new_documents(requests, None);

        let (drained, ready) = mpsc::channel();
        let (reply, result) = mpsc::channel();
        assert!(send.send(UpdateSessionRequest::OpenForNewDocuments { grant_digest: "ab".repeat(32), drained, reply }).is_ok());
        editor.poll_update_receiver(&ctx);
        assert_eq!(result.try_recv().unwrap(), Ok(()));
        assert!(!editor.update_receiver_is_parked() && editor.session.documents().is_empty());
        assert_eq!(ready.try_recv(), Err(TryRecvError::Empty));
        assert_eq!(editor.editor_versions(false).new_documents, Some(photocraft_engine::build_info::VERSION));

        assert!(editor.open_path(original.to_str().unwrap()).is_err());
        assert!(source.session.active().unwrap().is_dirty());
        assert!(Arc::ptr_eq(&source_state, &source.session.active().unwrap().doc));
        let now = std::time::Instant::now();
        let (request, shown) = UpdateNewDocumentRequest::new(now + std::time::Duration::from_secs(5));
        assert!(route.send(request).is_ok());
        crate::updates_ui::tick(&mut editor);
        assert_eq!(ready.try_recv(), Ok(()));
        assert!(matches!(shown.try_recv(), Ok(NewDocumentOutcome::Shown)));
        assert!(editor.session.documents().is_empty());
        assert!(editor.framework.dialogs.cancel::<craft::ui::patterns::form_dialogs::HostedNewDocument>(&ctx));

        editor.run("file.new", serde_json::json!({"width": 8, "height": 8, "background": "white"})).unwrap();
        editor.run("layer.new.layer", serde_json::json!({})).unwrap();
        crate::menus::invoke(&mut editor, &ctx, "file.save", serde_json::Value::Null).unwrap();
        files.answer(craft::host::Picked::Paths(vec![fresh.clone()])).unwrap();
        editor.poll_file_dialog();
        let fresh_name = fresh.to_str().unwrap();
        assert_eq!(editor.session.active().unwrap().path.as_deref(), Some(fresh_name), "{}", editor.ui.status);
        assert!(old.claim_document(fresh_name).is_err());
        assert!(Arc::ptr_eq(&source_state, &source.session.active().unwrap().doc));
        source.run("layer.new.layer", serde_json::json!({})).unwrap();
        assert!(source.session.active().unwrap().doc.layers.len() > source_state.layers.len());
        // Even without a competing A lease, B cannot attach an existing file under this grant.
        source.release_retained_update_scope();
        assert!(editor.open_path(original.to_str().unwrap()).is_err());
        assert_eq!(std::fs::read(original).unwrap(), content);
    }

    #[test]
    fn a_retained_source_can_save_and_reclaim_one_refused_live_offer() {
        let folder = tempfile::tempdir().unwrap();
        let accepted = folder.path().join("an-existing-offer.pcraft");
        let refused = folder.path().join("save-and-open.pcraft");
        std::fs::write(&accepted, b"a separate admitted file").unwrap();
        let owner = UpdateFileOwnership::new(folder.path()).unwrap();
        let claim = owner.claim_document(accepted.to_str().unwrap()).unwrap();
        let existing_reservation = claim.handoff_reservation().clone();
        drop(claim);
        let services = Services {
            export: Some(Box::new(|doc, _, _| {
                photocraft_format::save_to_bytes(doc, &Default::default()).map(|bytes| (bytes, Vec::new())).map_err(|error| error.to_string())
            })),
            ..Services::default()
        };
        let mut source = PhotocraftApp::new(photocraft_engine::Session::new(), services);
        source.background_jobs = false;
        let ctx = source.ctx().clone();
        crate::prefs_ui::tick(&mut source, &ctx, Instant::now());
        source.run("file.new", serde_json::json!({"width":8,"height":8})).unwrap();
        source.run("layer.new.layer", serde_json::json!({"name":"Retained edit"})).unwrap();
        source.admit_new_document_editor(owner.clone(), || Ok(())).unwrap();
        owner.reserve_for_updated_editor(existing_reservation).unwrap();

        let tab = source.session.active().unwrap();
        let request = source.update_save_as_request(tab.doc.id, tab.open_tab_id(), tab.revision, None, refused.to_str().unwrap().into()).unwrap();
        let pending = source.begin_live_update_save(request).unwrap();
        let std::task::Poll::Ready(Ok(saved)) = pending.poll(&source) else { panic!("the native Save As did not finish") };
        assert!(refused.is_file());
        let reservation = source
            .admit_live_update_document(crate::update_file_ownership::UpdateDocumentOffer::Saved(&saved), |claim| Ok(claim.handoff_reservation().clone()))
            .unwrap();
        assert!(owner.claim_document(refused.to_str().unwrap()).is_err());
        assert!(source.session.active().unwrap().history.can_undo());
        source.release_live_update_document(&reservation).unwrap();
        assert!(owner.claim_document(refused.to_str().unwrap()).is_ok());
        assert!(owner.claim_document(accepted.to_str().unwrap()).is_err());
        assert_eq!(source.session.active().unwrap().path.as_deref(), refused.to_str());
    }

    #[test]
    fn a_running_draft_accepts_only_the_authorized_file_and_stays_open_on_refusal() {
        let files = tempfile::tempdir().unwrap();
        let ownership = tempfile::tempdir().unwrap();
        let path = files.path().join("approved.pcraft");
        let other = files.path().join("unrelated.pcraft");
        let fixture = Document::with_background("Offered document", Size::new(8, 6), ColorMode::Rgb, SampleType::U8, Color::WHITE);
        std::fs::write(&path, photocraft_format::save_to_bytes(&fixture, &Default::default()).unwrap()).unwrap();
        std::fs::copy(&path, &other).unwrap();
        let draft_owner = UpdateFileOwnership::new(ownership.path()).unwrap();
        let target_grant = authorization(&draft_owner, path.to_str().unwrap());
        let mut editor = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
        let ctx = editor.ctx().clone();
        editor.restore_new_document_profile(draft_owner.clone(), target_grant.grant_digest.clone()).unwrap();
        crate::prefs_ui::tick(&mut editor, &ctx, Instant::now());
        editor.run("file.new", serde_json::json!({"width":8,"height":8})).unwrap();
        let original = editor.session.active().unwrap().doc.clone();
        let (requests, inbox) = mpsc::channel();
        editor.receive_live_update_session(inbox).unwrap();
        let send = |editor: &mut PhotocraftApp, offered: &Path, revision: String| {
            let (reply, result) = mpsc::channel();
            assert!(
                requests
                    .send(UpdateSessionRequest::OpenLiveFile(LiveFileOffer {
                        path: offered.to_str().unwrap().into(),
                        authorization: GrantedDocument {
                            revision,
                            grant_digest: target_grant.grant_digest.clone(),
                            reservation: target_grant.reservation.clone()
                        },
                        expires: Instant::now() + std::time::Duration::from_secs(10),
                        reply,
                    }))
                    .is_ok()
            );
            editor.poll_update_session(&ctx);
            let end = Instant::now() + std::time::Duration::from_secs(10);
            loop {
                match result.try_recv() {
                    Ok(outcome) => break outcome,
                    Err(TryRecvError::Empty) if Instant::now() < end => {
                        crate::jobs_ui::tick(editor, &ctx);
                        std::thread::sleep(std::time::Duration::from_millis(1));
                    }
                    status => panic!("offer did not settle: {status:?}"),
                }
            }
        };
        assert!(send(&mut editor, &other, target_grant.revision.clone()).is_err());
        assert!(send(&mut editor, &path, "00".repeat(32)).is_err());
        assert!(!editor.update_receiver_is_parked());
        assert_eq!(editor.session.documents().len(), 1);
        assert!(draft_owner.claim_document(other.to_str().unwrap()).is_err());
        send(&mut editor, &path, target_grant.revision.clone()).unwrap();
        assert_eq!(editor.session.documents().len(), 2);
        assert!(Arc::ptr_eq(&original, &editor.session.documents()[0].doc));
        let state = editor.session.active().unwrap();
        assert_eq!(state.path.as_deref(), path.to_str());
        let recovery = editor.autosave_update_file(state).unwrap();
        assert!(matches!(recovery, photocraft_format::autosave::UpdateRecoveryFile::Claimed { .. }));
        assert!(draft_owner.claim_recovery_document(path.to_str().unwrap(), Some(&recovery)).is_ok());
    }

    #[test]
    fn parked_update_editor_opens_only_its_single_file_offer() {
        let ordinary = tempfile::tempdir().unwrap();
        let coordination = tempfile::tempdir().unwrap();
        let first = ordinary.path().join("first.pcraft");
        let separate = ordinary.path().join("separate.pcraft");
        let source = Document::with_background("Ordinary", Size::new(6, 4), ColorMode::Rgb, SampleType::U8, Color::WHITE);
        std::fs::write(&first, photocraft_format::save_to_bytes(&source, &Default::default()).unwrap()).unwrap();
        std::fs::copy(&first, &separate).unwrap();
        let first = first.to_str().unwrap().to_owned();
        let separate = separate.to_str().unwrap().to_owned();
        let (offer, requests) = mpsc::channel();
        let (reply, result) = mpsc::channel();
        let (extra_reply, extra_result) = mpsc::channel();
        let owner = UpdateFileOwnership::new(coordination.path()).unwrap();
        let mut editor = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
        editor.wait_for_explicit_update(owner.clone(), requests).unwrap();
        let ctx = editor.ctx().clone();
        editor.poll_update_receiver(&ctx);
        assert!(editor.update_receiver_is_waiting());
        assert!(editor.open_path(&separate).is_err());
        assert!(editor.run("file.new", serde_json::json!({"width": 8, "height": 8})).is_err());
        assert!(editor.session.documents().is_empty());

        let first_grant = authorization(&owner, &first);
        let separate_grant = authorization(&owner, &separate);
        offer.send(already_replied(&first, first_grant, reply)).ok().unwrap();
        offer.send(already_replied(&separate, separate_grant, extra_reply)).ok().unwrap();
        editor.poll_update_receiver(&ctx);
        assert_eq!(result.try_recv().unwrap(), Ok(()));
        assert_eq!(extra_result.try_recv(), Err(TryRecvError::Disconnected));
        assert!(!editor.update_receiver_is_parked());
        assert_eq!(editor.session.documents().len(), 1);
        assert_eq!(editor.session.active().unwrap().path.as_deref(), Some(first.as_str()));
        let versions = editor.editor_versions(true);
        assert_eq!(versions.editing, Some(photocraft_engine::build_info::VERSION));
        assert!(versions.new_documents.is_none());
        assert!(versions.available.is_none());
        assert!(editor.open_path(&separate).is_err());
        assert!(editor.reserve_update_save(&separate, false).is_err());
        assert!(editor.reserve_update_save(&first, false).is_err());
        assert_eq!(std::fs::read(&first).unwrap(), std::fs::read(&separate).unwrap());
        editor.session.add_document(source, None);
        assert!(editor.reserve_update_save(&first, false).is_err());
        let source = UpdateFileOwnership::new(coordination.path()).unwrap();
        assert!(source.claim_document(&separate).is_ok());
    }

    #[test]
    fn an_admitted_editor_can_create_and_keep_saving_its_own_native_draft() {
        let ordinary = tempfile::tempdir().unwrap();
        let coordination = tempfile::tempdir().unwrap();
        let offered = ordinary.path().join("offered.pcraft");
        let retained = ordinary.path().join("retained.pcraft");
        let draft = ordinary.path().join("draft.pcraft");
        let original = Document::with_background("Ordinary", Size::new(6, 4), ColorMode::Rgb, SampleType::U8, Color::WHITE);
        let original_bytes = photocraft_format::save_to_bytes(&original, &Default::default()).unwrap();
        std::fs::write(&offered, &original_bytes).unwrap();
        std::fs::write(&retained, &original_bytes).unwrap();
        let (offered, retained) = (offered.to_str().unwrap(), retained.to_str().unwrap());
        let owner = UpdateFileOwnership::new(coordination.path()).unwrap();
        let source = UpdateFileOwnership::new(coordination.path()).unwrap();
        let _retained_claim = source.claim_document(retained).unwrap();
        let files = Arc::new(craft::host::ScriptedFiles::held());
        let services = Services {
            files: Some(files.clone()),
            export: Some(Box::new(|document, path, settings| {
                photocraft_io::export(document, path, &settings.io_options()).map(|export| (export.bytes, export.warnings)).map_err(|error| error.to_string())
            })),
            write: Some(Box::new(|_, _| Err("an update draft must use its reservation".into()))),
            ..Default::default()
        };
        let mut editor = PhotocraftApp::new(photocraft_engine::Session::new(), services);
        let context = editor.ctx().clone();
        let (offer, requests) = mpsc::channel();
        let (reply, result) = mpsc::channel();
        editor.wait_for_explicit_update(owner.clone(), requests).unwrap();
        let params = serde_json::json!({"width": 8, "height": 8, "background": "white"});
        assert!(editor.run("file.new", params.clone()).is_err());
        offer.send(already_replied(offered, authorization(&owner, offered), reply)).ok().unwrap();
        editor.poll_update_receiver(&context);
        assert_eq!(result.try_recv().unwrap(), Ok(()));

        editor.run("file.new", params).unwrap();
        editor.run("layer.new.layer", serde_json::json!({})).unwrap();
        let save = |app: &mut PhotocraftApp| crate::menus::invoke(app, &context, "file.save", serde_json::Value::Null).unwrap();
        save(&mut editor);
        files.answer(craft::host::Picked::Cancelled).unwrap();
        editor.poll_file_dialog();
        assert!(editor.session.active().unwrap().path.is_none());
        assert!(!draft.exists());

        save(&mut editor);
        files.answer(craft::host::Picked::Paths(vec![draft.clone()])).unwrap();
        editor.poll_file_dialog();
        let draft = draft.to_str().unwrap();
        assert_eq!(editor.session.active().unwrap().path.as_deref(), Some(draft), "{}", editor.ui.status);
        let first = std::fs::read(draft).unwrap();
        let first_layers = photocraft_format::load_from_bytes(&first).unwrap().layers.len();
        let claim = editor.update_document_claims.get(draft).unwrap();
        assert_eq!(claim.identity(), photocraft_io::FileIdentity::of_path(std::path::Path::new(draft)).unwrap());
        assert!(source.claim_document(draft).is_err());
        assert!(editor.open_path(retained).is_err());
        assert!(editor.reserve_update_save(retained, false).is_err());

        editor.run("layer.new.layer", serde_json::json!({})).unwrap();
        save(&mut editor);
        assert_eq!(files.requests().len(), 3, "a later guarded Save still needs a fresh name");
        let next = ordinary.path().join("draft-next.pcraft");
        files.answer(craft::host::Picked::Paths(vec![next.clone()])).unwrap();
        editor.poll_file_dialog();
        let saved = photocraft_format::load_from_bytes(&std::fs::read(&next).unwrap()).unwrap();
        assert_eq!(editor.session.active().unwrap().path.as_deref(), next.to_str());
        assert_eq!(std::fs::read(draft).unwrap(), first);
        assert_eq!(saved.layers.len(), first_layers + 1);
        assert!(!editor.session.active().unwrap().is_dirty());
        assert_eq!(std::fs::read(offered).unwrap(), original_bytes);
        assert_eq!(std::fs::read(retained).unwrap(), original_bytes);
    }

    #[test]
    fn a_background_update_open_is_acknowledged_only_after_attachment() {
        let ordinary = tempfile::tempdir().unwrap();
        let coordination = tempfile::tempdir().unwrap();
        let path = ordinary.path().join("work.pcraft");
        let document = Document::with_background("Work", Size::new(6, 4), ColorMode::Rgb, SampleType::U8, Color::WHITE);
        std::fs::write(&path, photocraft_format::save_to_bytes(&document, &Default::default()).unwrap()).unwrap();
        let path = path.to_str().unwrap();
        let owner = UpdateFileOwnership::new(coordination.path()).unwrap();
        let grant = authorization(&owner, path);
        let (offer, requests) = mpsc::channel();
        let (reply, result) = mpsc::channel();
        let mut editor = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
        editor.background_jobs = true;
        editor.wait_for_explicit_update(owner, requests).unwrap();
        offer.send(already_replied(path, grant, reply)).ok().unwrap();

        let context = editor.ctx().clone();
        editor.poll_update_receiver(&context);
        assert_eq!(editor.jobs.opens.len(), 1);
        assert!(editor.session.documents().is_empty());
        assert_eq!(result.try_recv(), Err(TryRecvError::Empty));

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            crate::jobs_ui::tick(&mut editor, &context);
            match result.try_recv() {
                Ok(receipt) => {
                    assert_eq!(receipt, Ok(()));
                    break;
                }
                Err(TryRecvError::Empty) => {
                    assert!(std::time::Instant::now() < deadline, "the attached document was not acknowledged");
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(TryRecvError::Disconnected) => panic!("the open receipt was dropped before attachment"),
            }
        }
        assert_eq!(editor.session.active().unwrap().path.as_deref(), Some(path));
        assert!(editor.update_open_completion.is_none());
    }

    #[test]
    fn canceling_a_native_update_profile_prompt_refuses_the_offer_and_closes_only_an_empty_receiver() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("profile.pcraft");
        let mut document = Document::with_background("Profile", Size::new(6, 4), ColorMode::Rgb, SampleType::U8, Color::WHITE);
        document.icc_profile = Some(Arc::new(craft::cms::Builtin::from_id("adobe-rgb-compat").unwrap().profile().to_bytes().to_vec()));
        std::fs::write(&path, photocraft_format::save_to_bytes(&document, &Default::default()).unwrap()).unwrap();
        let path = path.to_str().unwrap();

        for has_other_tab in [false, true] {
            let owner = UpdateFileOwnership::new(directory.path()).unwrap();
            let (offer, requests) = mpsc::channel();
            let (reply, result) = mpsc::channel();
            let completed = Arc::new(AtomicBool::new(false));
            let reply_finished = Arc::new(AtomicBool::new(false));
            let mut editor = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
            editor.run("edit.colorSettings", serde_json::json!({"askOnMismatch": true})).unwrap();
            editor.track_update_receiver_close(Arc::clone(&completed));
            let grant = authorization(&owner, path);
            editor.wait_for_explicit_update(owner, requests).unwrap();
            offer.send(ExplicitUpdateOffer { path: path.into(), authorization: grant, reply, reply_finished: Arc::clone(&reply_finished) }).ok().unwrap();
            let context = editor.ctx().clone();
            editor.poll_update_receiver(&context);
            assert_eq!(editor.held_opens.len(), 1);
            assert_eq!(result.try_recv(), Err(TryRecvError::Empty));
            if has_other_tab {
                editor.run("file.new", serde_json::json!({"width": 8, "height": 8})).unwrap();
            }

            crate::open_prompt::answer(&mut editor, None).unwrap();
            assert!(result.try_recv().unwrap().is_err());
            assert!(editor.held_opens.is_empty());
            assert!(editor.update_open_completion.is_none());
            if has_other_tab {
                assert_eq!(editor.session.documents().len(), 1);
                assert!(!editor.update_receiver_is_parked());
                assert!(!editor.allow_close);
            } else {
                assert!(editor.session.documents().is_empty());
                editor.poll_update_receiver(&context);
                assert!(editor.update_close_waits_for_work());
                assert!(!editor.allow_close);
                assert!(!completed.load(Ordering::Acquire));

                reply_finished.store(true, Ordering::Release);
                editor.poll_update_receiver(&context);
                assert!(editor.allow_close);
                assert!(!editor.update_close_waits_for_work());
                crate::discard_ui::close_decision(&mut editor);
                editor.complete_update_close();
                assert!(completed.load(Ordering::Acquire));
            }
        }
    }

    #[test]
    fn a_failed_native_update_open_refuses_and_drains_the_receiver() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("unreadable.pcraft");
        std::fs::write(&path, b"incomplete PhotoCraft document").unwrap();
        let path = path.to_str().unwrap();
        let owner = UpdateFileOwnership::new(directory.path()).unwrap();
        let (offer, requests) = mpsc::channel();
        let (reply, result) = mpsc::channel();
        let reply_finished = Arc::new(AtomicBool::new(false));
        let mut editor = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
        editor.background_jobs = true;
        let grant = authorization(&owner, path);
        editor.wait_for_explicit_update(owner, requests).unwrap();
        offer.send(ExplicitUpdateOffer { path: path.into(), authorization: grant, reply, reply_finished: Arc::clone(&reply_finished) }).ok().unwrap();

        let context = editor.ctx().clone();
        editor.poll_update_receiver(&context);
        assert_eq!(editor.jobs.opens.len(), 1);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            crate::jobs_ui::tick(&mut editor, &context);
            match result.try_recv() {
                Ok(Err(_)) => break,
                Err(TryRecvError::Empty) => {
                    assert!(std::time::Instant::now() < deadline, "the failed open did not report its result");
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                outcome => panic!("unexpected completion: {outcome:?}"),
            }
        }
        assert!(editor.session.documents().is_empty());
        assert!(editor.update_receiver_is_parked());
        assert!(!editor.allow_close);
        reply_finished.store(true, Ordering::Release);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !editor.allow_close {
            editor.poll_update_receiver(&context);
            assert!(std::time::Instant::now() < deadline, "the refused receiver did not finish closing");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(editor.session.update_file_workers_idle());
    }

    #[test]
    fn an_empty_receiver_closes_if_its_offer_channel_ends() {
        let coordination = tempfile::tempdir().unwrap();
        let (offer, requests) = mpsc::channel();
        let owner = UpdateFileOwnership::new(coordination.path()).unwrap();
        let mut editor = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
        editor.wait_for_explicit_update(owner, requests).unwrap();
        drop(offer);
        let ctx = editor.ctx().clone();
        editor.poll_update_receiver(&ctx);
        assert!(!editor.update_receiver_is_waiting());
        assert!(editor.update_receiver_is_parked());
        assert!(editor.allow_close);
        assert!(editor.session.documents().is_empty());
    }

    #[test]
    fn a_document_with_the_wrong_granted_revision_or_name_never_reaches_the_decoder() {
        let ordinary = tempfile::tempdir().unwrap();
        let coordination = tempfile::tempdir().unwrap();
        let first = ordinary.path().join("first.pcraft");
        let separate = ordinary.path().join("separate.pcraft");
        let document = Document::with_background("Ordinary", Size::new(6, 4), ColorMode::Rgb, SampleType::U8, Color::WHITE);
        std::fs::write(&first, photocraft_format::save_to_bytes(&document, &Default::default()).unwrap()).unwrap();
        std::fs::copy(&first, &separate).unwrap();
        for use_current_revision in [false, true] {
            let (offer, requests) = mpsc::channel();
            let (reply, result) = mpsc::channel();
            let owner = UpdateFileOwnership::new(coordination.path()).unwrap();
            let separate = separate.to_str().unwrap();
            let mut granted = authorization(&owner, first.to_str().unwrap());
            if use_current_revision {
                granted.revision = authorization(&owner, separate).revision;
            }
            let mut editor = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
            editor.wait_for_explicit_update(owner, requests).unwrap();
            offer.send(already_replied(separate, granted, reply)).ok().unwrap();
            let ctx = editor.ctx().clone();
            editor.poll_update_receiver(&ctx);
            assert!(result.try_recv().unwrap().is_err());
            assert!(editor.jobs.opens.is_empty());
            assert!(editor.session.documents().is_empty());
        }
    }
}

//! The document hook for an authenticated Windows update receiver.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{Receiver, Sender, TryRecvError},
};

use crate::PhotocraftApp;
use crate::file_open::{ClaimedOpenStatus, is_native_update_document_path};
use crate::jobs_ui::OpenOrder;
use crate::update_file_ownership::{UpdateDocumentReservation, UpdateFileOwnership};

mod channel;

pub use channel::{ExplicitUpdateChannel, OfferOutcome};

/// One authorized document offer from the desktop host. The host binds this channel and the
/// reply to the verified update launch before forwarding the request to the editor thread.
pub struct ExplicitUpdateOffer {
    /// The absolute path the user selected in the existing editor.
    pub path: String,
    /// The document and revision attested by the source's durable grant.
    pub authorization: GrantedDocument,
    /// Whether the regular PhotoCraft import attached the offered document or refused it.
    pub reply: Sender<Result<ClaimedOpenStatus, String>>,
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
    Closing,
}

pub(crate) struct UpdateOpenCompletion {
    pub(crate) order: OpenOrder,
    path: String,
    identity: photocraft_io::FileIdentity,
    reply: Sender<Result<ClaimedOpenStatus, String>>,
}

pub(crate) struct CloseApproval {
    completed: Arc<AtomicBool>,
    drained: bool,
}

pub(crate) fn waiting_message() -> &'static str {
    tl!("Waiting for the update handoff.")
}

impl PhotocraftApp {
    /// Let the native host attest a close approved by the app's ordinary quit flow.
    pub fn track_update_receiver_close(&mut self, completed: Arc<AtomicBool>) {
        self.update_close = Some(CloseApproval { completed, drained: false });
    }

    pub(crate) fn update_close_waits_for_work(&self) -> bool {
        self.update_close.is_some()
            && !self.window_lost()
            && (!self.session.update_file_workers_idle()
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

    /// Restore the profile of an already delegated document before ordinary recovery starts.
    /// The desktop host holds the original transaction's target writer lease.
    pub fn restore_updated_profile(&mut self, owner: UpdateFileOwnership, authorization: GrantedDocument) -> Result<(), String> {
        self.require_empty_receiver()?;
        owner.restore_receiver(authorization.reservation, authorization.revision, authorization.grant_digest).map_err(|error| error.to_string())?;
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

    pub(crate) fn update_receiver_is_parked(&self) -> bool {
        self.update_receiver.is_some()
    }

    pub(crate) fn poll_update_receiver(&mut self, ctx: &egui::Context) {
        let (owner, offers) = match self.update_receiver.take() {
            Some(ReceiverState::Waiting { owner, offers }) => (owner, offers),
            state => {
                self.update_receiver = state;
                return;
            }
        };
        if self.window_lost() || ctx.input(|input| input.viewport().close_requested()) {
            self.close_update_receiver(ctx);
            return;
        }
        let ExplicitUpdateOffer { path, authorization, reply } = match offers.try_recv() {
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
            Ok(claim) => {
                // OpenOrder follows this attempt through the worker and its ordinary open prompts.
                let order = OpenOrder { batch: crate::jobs_ui::begin_batch(self), seq: 0 };
                self.update_open_completion = Some(UpdateOpenCompletion { order, path, identity: claim.identity(), reply });
                if let Err(reason) = self.open_claimed_native_document_in_order(claim, Some(order)) {
                    self.refuse_update_open(Some(order), reason);
                    self.close_update_receiver(ctx);
                }
                crate::jobs_ui::end_batch(self);
            }
            Err(reason) => {
                self.close_update_receiver(ctx);
                let _ = reply.send(Err(reason));
            }
        }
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
            let _ = completion.reply.send(Ok(ClaimedOpenStatus::Open));
        }
    }

    pub(crate) fn refuse_update_open(&mut self, order: Option<OpenOrder>, reason: String) {
        if let Some(completion) = self.take_update_open_completion(order) {
            let _ = completion.reply.send(Err(reason));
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
    use std::sync::mpsc;

    fn authorization(owner: &UpdateFileOwnership, path: &str) -> GrantedDocument {
        let claim = owner.claim_document(path).unwrap();
        GrantedDocument { revision: claim.handoff_revision(), grant_digest: "12".repeat(32), reservation: claim.handoff_reservation().clone() }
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
        offer.send(ExplicitUpdateOffer { path: first.clone(), authorization: first_grant, reply }).ok().unwrap();
        offer.send(ExplicitUpdateOffer { path: separate.clone(), authorization: separate_grant, reply: extra_reply }).ok().unwrap();
        editor.poll_update_receiver(&ctx);
        assert_eq!(result.try_recv().unwrap(), Ok(ClaimedOpenStatus::Open));
        assert_eq!(extra_result.try_recv(), Err(TryRecvError::Disconnected));
        assert!(!editor.update_receiver_is_parked());
        assert_eq!(editor.session.documents().len(), 1);
        assert_eq!(editor.session.active().unwrap().path.as_deref(), Some(first.as_str()));
        assert!(editor.open_path(&separate).is_err());
        assert!(editor.reserve_update_save(&separate, false).is_err());
        assert!(editor.reserve_update_save(&first, false).is_ok());
        editor.session.add_document(source, None);
        assert!(editor.reserve_update_save(&first, false).is_err());
        let source = UpdateFileOwnership::new(coordination.path()).unwrap();
        assert!(source.claim_document(&separate).is_ok());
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
        offer.send(ExplicitUpdateOffer { path: path.into(), authorization: grant, reply }).ok().unwrap();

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
                    assert_eq!(receipt, Ok(ClaimedOpenStatus::Open));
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
    fn a_recovered_profile_cannot_attach_an_autosave_to_a_changed_save_path() {
        let ordinary = tempfile::tempdir().unwrap();
        let coordination = tempfile::tempdir().unwrap();
        let selected = ordinary.path().join("selected.pcraft");
        std::fs::write(&selected, b"before update").unwrap();
        let path = selected.to_str().unwrap();
        let owner = UpdateFileOwnership::new(coordination.path()).unwrap();
        let grant = authorization(&owner, path);
        let mut editor = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
        editor.restore_updated_profile(owner.clone(), grant).unwrap();
        assert!(owner.claim_recovery_document(path, None).is_ok());
        std::fs::write(&selected, b"saved in a different revision of the document").unwrap();
        assert!(owner.claim_recovery_document(path, None).is_err());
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
            offer.send(ExplicitUpdateOffer { path: separate.into(), authorization: granted, reply }).ok().unwrap();
            let ctx = editor.ctx().clone();
            editor.poll_update_receiver(&ctx);
            assert!(result.try_recv().unwrap().is_err());
            assert!(editor.jobs.opens.is_empty());
            assert!(editor.session.documents().is_empty());
        }
    }
}

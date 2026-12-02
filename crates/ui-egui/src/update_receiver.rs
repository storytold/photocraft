//! The document hook for an authenticated Windows update receiver.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{Receiver, Sender, TryRecvError},
};

use crate::PhotocraftApp;
use crate::file_open::{ClaimedOpenStatus, is_native_update_document_path};
use crate::update_file_ownership::UpdateFileOwnership;

mod channel;

pub use channel::{ExplicitUpdateChannel, OfferOutcome};

/// One authorized document offer from the desktop host. The host binds this channel and the
/// reply to the verified update launch before forwarding the request to the editor thread.
pub struct ExplicitUpdateOffer {
    /// The absolute path the user selected in the existing editor.
    pub path: String,
    /// The file revision attested by the source's durable grant.
    pub file_revision: String,
    /// Whether the regular PhotoCraft import opened, was queued or was refused.
    pub reply: Sender<Result<ClaimedOpenStatus, String>>,
}

pub(crate) enum ReceiverState {
    Waiting { owner: UpdateFileOwnership, offers: Receiver<ExplicitUpdateOffer> },
    Closing,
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
        if self.update_receiver_is_parked()
            || self.update_file_ownership.is_some()
            || !self.session.documents().is_empty()
            || !self.session.update_file_workers_idle()
            || !self.held_opens.is_empty()
            || !self.held_memory_prompts.is_empty()
        {
            return Err(tl!("An update handoff requires an empty receiving editor.").into());
        }
        self.update_receiver = Some(ReceiverState::Waiting { owner, offers });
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
        let ExplicitUpdateOffer { path, file_revision, reply } = match offers.try_recv() {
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
        let result = if is_native_update_document_path(&path) {
            owner.claim_document(&path).map_err(|error| error.to_string()).and_then(|claim| {
                if claim.handoff_revision() != file_revision {
                    return Err(tl!("The offered document changed before the updated editor could open it.").into());
                }
                self.open_claimed_native_document(claim)
            })
        } else {
            Err(tl!("Choose a PhotoCraft document (.pcraft) to open in the updated editor.").into())
        };
        if result.is_err() {
            self.close_update_receiver(ctx);
        }
        // Once a document was accepted, it keeps its claim even if the parent misses the reply.
        let _ = reply.send(result);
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

        let first_revision = owner.claim_document(&first).unwrap().handoff_revision();
        let separate_revision = owner.claim_document(&separate).unwrap().handoff_revision();
        offer.send(ExplicitUpdateOffer { path: first.clone(), file_revision: first_revision, reply }).ok().unwrap();
        offer.send(ExplicitUpdateOffer { path: separate.clone(), file_revision: separate_revision, reply: extra_reply }).ok().unwrap();
        editor.poll_update_receiver(&ctx);
        assert_eq!(result.try_recv().unwrap(), Ok(ClaimedOpenStatus::Open));
        assert_eq!(extra_result.try_recv(), Err(TryRecvError::Disconnected));
        assert!(!editor.update_receiver_is_parked());
        assert_eq!(editor.session.documents().len(), 1);
        assert_eq!(editor.session.active().unwrap().path.as_deref(), Some(first.as_str()));
        assert!(owner.claim_document(&separate).is_ok());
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
    fn a_document_with_the_wrong_granted_revision_never_reaches_the_decoder() {
        let ordinary = tempfile::tempdir().unwrap();
        let coordination = tempfile::tempdir().unwrap();
        let first = ordinary.path().join("first.pcraft");
        let separate = ordinary.path().join("separate.pcraft");
        let document = Document::with_background("Ordinary", Size::new(6, 4), ColorMode::Rgb, SampleType::U8, Color::WHITE);
        std::fs::write(&first, photocraft_format::save_to_bytes(&document, &Default::default()).unwrap()).unwrap();
        std::fs::copy(&first, &separate).unwrap();
        let (offer, requests) = mpsc::channel();
        let (reply, result) = mpsc::channel();
        let owner = UpdateFileOwnership::new(coordination.path()).unwrap();
        let file_revision = owner.claim_document(first.to_str().unwrap()).unwrap().handoff_revision();
        let mut editor = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
        editor.wait_for_explicit_update(owner, requests).unwrap();
        offer.send(ExplicitUpdateOffer { path: separate.to_str().unwrap().into(), file_revision, reply }).ok().unwrap();
        let ctx = editor.ctx().clone();
        editor.poll_update_receiver(&ctx);
        assert!(result.try_recv().unwrap().is_err());
        assert!(editor.jobs.opens.is_empty());
        assert!(editor.session.documents().is_empty());
    }
}

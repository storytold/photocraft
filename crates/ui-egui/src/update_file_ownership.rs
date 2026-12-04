//! Apply protected file claims and verified publication to PhotoCraft tabs and update offers.

use std::collections::HashMap;
use std::fs;
use std::io::ErrorKind;
use std::sync::Arc;
use std::task::Poll;

use photocraft_doc::DocId;
use photocraft_engine::OpenTabId;

use crate::update_file_claims::UpdateSaveMode;
pub(crate) use crate::update_file_claims::{PendingUpdateFile, UpdateDestinationClaim, VerifiedUpdateSave};
pub use crate::update_file_claims::{UpdateContentPin, UpdateDocumentClaim, UpdateDocumentReservation, UpdateFileOwnership};

pub(crate) struct UnconfirmedTabSave {
    tab: OpenTabId,
    revision: u64,
    file: Arc<PendingUpdateFile>,
}

/// One clean native tab and the exact file version that PhotoCraft verified for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedUpdateDocument {
    document: DocId,
    tab: OpenTabId,
    revision: u64,
    path: String,
    identity: photocraft_io::FileIdentity,
}

/// A tab, its assented revision and the file it is allowed to save to.
pub struct UpdateSaveRequest {
    document: DocId,
    tab: OpenTabId,
    revision: u64,
    path: String,
    original: Option<String>,
}

impl UpdateSaveRequest {
    pub fn path(&self) -> &str {
        &self.path
    }

    pub(crate) fn still_matches(&self, app: &crate::PhotocraftApp) -> bool {
        app.session
            .documents()
            .iter()
            .any(|state| state.doc.id == self.document && state.open_tab_id() == self.tab && state.revision == self.revision && state.path == self.original)
    }

    fn accept_save(&self, app: &crate::PhotocraftApp, saved: Option<SavedUpdateDocument>) -> Result<SavedUpdateDocument, String> {
        let saved = saved.ok_or_else(|| tl!("Saving did not finish. The document stayed in this editor.").to_owned())?;
        if saved.document != self.document || saved.tab != self.tab || saved.revision != self.revision || saved.path != self.path() || !saved.still_matches(app)
        {
            return Err(tl!("The document changed after saving. Open it again from the current tab.").into());
        }
        Ok(saved)
    }
}

/// Waits for the exact Save's UI receipt and for the provisional ownership scope to drain.
pub struct PendingUpdateSave {
    request: UpdateSaveRequest,
    receipt: SaveReceipt,
}

enum SaveReceipt {
    Inline(SavedUpdateDocument),
    Worker(Arc<crate::jobs_ui::SaveState>),
}

impl PendingUpdateSave {
    pub fn poll(&self, app: &crate::PhotocraftApp) -> Poll<Result<SavedUpdateDocument, String>> {
        if !app.retained_update_can_release() {
            return Poll::Pending;
        }
        let saved = match &self.receipt {
            SaveReceipt::Inline(saved) => Some(saved.clone()),
            SaveReceipt::Worker(state) => state.completed_update_file(),
        };
        Poll::Ready(self.request.accept_save(app, saved))
    }
}

impl SavedUpdateDocument {
    pub fn path(&self) -> &str {
        &self.path
    }

    pub(crate) fn still_matches(&self, app: &crate::PhotocraftApp) -> bool {
        app.saved_update_document(self.document).as_ref() == Ok(self)
    }
}

/// The caller selects whether to open an independent file or offer a verified tab's saved file.
pub enum UpdateDocumentOffer<'a> {
    Unclaimed(&'a str),
    Saved(&'a SavedUpdateDocument),
}

impl crate::PhotocraftApp {
    pub(crate) fn remember_receiver_draft(&mut self, previous: Option<OpenTabId>) {
        if !self.automation_input
            && self.session.authorize.is_none()
            && !self.programmatic_playback
            && !self.update_receiver_is_parked()
            && self.update_open_completion.is_none()
            && self.update_file_ownership.as_ref().is_some_and(UpdateFileOwnership::has_receiver_grant)
            && let Some(state) = self.session.active()
            && state.path.is_none()
            && Some(state.open_tab_id()) != previous
        {
            self.receiver_drafts.insert(state.doc.id, state.open_tab_id());
        }
    }

    pub(crate) fn needs_update_draft_filename(&self, state: &photocraft_engine::DocState) -> bool {
        if let Some(path) = &state.path {
            return self
                .update_file_ownership
                .as_ref()
                .is_some_and(|owner| owner.has_receiver_grant() && self.update_document_claims.get(path).is_some_and(|claim| owner.same_scope(claim.owner())));
        }
        self.recovered_update_copies.contains(&state.doc.id) || self.receiver_drafts.get(&state.doc.id) == Some(&state.open_tab_id())
    }

    pub(crate) fn save_update_draft_file(&mut self, doc: crate::DocId, tab: OpenTabId, path: String) -> Result<serde_json::Value, String> {
        if !crate::file_open::is_native_update_document_path(&path) {
            return Err(tl!("Choose an unused PhotoCraft (.pcraft) file.").into());
        }
        self.with_document(doc, |app| {
            if !app.session.active().is_some_and(|state| state.open_tab_id() == tab && app.needs_update_draft_filename(state)) {
                return Err(tl!("The original draft is no longer open.").into());
            }
            app.update_draft_destination = Some((tab, path.clone()));
            let saved = app.save_to(path, crate::FormatChoices::default());
            app.update_draft_destination = None;
            saved
        })
    }

    /// Restore the retained editor's durable exclusion before its first document or file job.
    pub fn restore_retained_update_scope(&mut self, owner: UpdateFileOwnership) -> Result<(), String> {
        if self.update_file_ownership.is_some() || !self.session.documents().is_empty() || !self.session.update_file_workers_idle() {
            return Err(tl!("PhotoCraft must restore update ownership before opening documents.").into());
        }
        self.retained_update_writers = Some(self.enable_update_file_protection(owner));
        Ok(())
    }

    /// Whether A can take down its guard after the native host verifies B's exit and receipt.
    pub fn retained_update_can_release(&self) -> bool {
        self.retained_update_writers.is_some()
            && self.session.update_file_workers_idle()
            && !self.saving()
            && !self.printing()
            && self.held_opens.is_empty()
            && self.held_memory_prompts.is_empty()
            && self.prefs_rt.update_recovery_idle(self.services.recover.is_some())
    }

    /// Called by the native host after the exact drained grant has been retired.
    pub fn release_retained_update_scope(&mut self) {
        if let Some(previous) = self.retained_update_writers.take() {
            self.update_document_claims.clear();
            self.restore_update_file_protection(previous);
        }
    }

    /// Capture a clean native file for a source-tab offer. The caller must obtain consent and
    /// revalidate before publication. A save without a verified file identity cannot supply one.
    pub fn saved_update_document(&self, document: DocId) -> Result<SavedUpdateDocument, String> {
        let unavailable = || tl!("Save the current PhotoCraft document before opening it in the updated editor.").to_owned();
        let state = self.session.documents().iter().find(|state| state.doc.id == document && !state.is_dirty()).ok_or_else(unavailable)?;
        let path = state.path.as_deref().filter(|path| crate::file_open::is_native_update_document_path(path)).ok_or_else(unavailable)?;
        let opened = state.opened_file.as_ref().filter(|file| file.path == path && file.identity.windows_file_id.is_some()).ok_or_else(unavailable)?;
        Ok(SavedUpdateDocument { document, tab: state.open_tab_id(), revision: state.revision, path: path.to_owned(), identity: opened.identity.clone() })
    }

    pub(crate) fn update_save_as_request(
        &self,
        document: DocId,
        tab: OpenTabId,
        revision: u64,
        original: Option<String>,
        path: String,
    ) -> Result<UpdateSaveRequest, String> {
        let unused = fs::symlink_metadata(&path).is_err_and(|error| error.kind() == ErrorKind::NotFound);
        if !crate::file_open::is_native_update_document_path(&path) || original.as_deref() == Some(path.as_str()) || !unused {
            return Err(tl!("Choose an unused PhotoCraft (.pcraft) filename for Save and Open.").into());
        }
        let request = UpdateSaveRequest { document, tab, revision, path, original };
        if !request.still_matches(self) {
            return Err(tl!("The document changed. Start the open again from the current tab.").into());
        }
        Ok(request)
    }

    /// Start saving to the selected unused filename before granting the updated editor a writer.
    pub fn begin_update_save(&mut self, owner: UpdateFileOwnership, request: UpdateSaveRequest) -> Result<PendingUpdateSave, String> {
        if !request.still_matches(self) || self.update_tab_busy() {
            return Err(tl!("The document changed or is still being edited. Start the open again from the current tab.").into());
        }
        let receipt = self.admit_update_file_ownership(owner, Some(request.document), |app| app.save_update_revision(&request))?;
        Ok(PendingUpdateSave { request, receipt })
    }

    pub fn begin_live_update_save(&mut self, request: UpdateSaveRequest) -> Result<PendingUpdateSave, String> {
        self.retained_live_owner()?;
        if !request.still_matches(self) {
            return Err(tl!("The document changed or is still being edited. Start the open again from the current tab.").into());
        }
        let receipt = self.save_update_revision(&request)?;
        Ok(PendingUpdateSave { request, receipt })
    }

    fn save_update_revision(&mut self, request: &UpdateSaveRequest) -> Result<SaveReceipt, String> {
        self.with_document(request.document, |app| {
            let path = request.path().to_owned();
            app.update_save_as_destination = Some((request.document, path.clone()));
            let result = app.save_to(path, crate::FormatChoices::default());
            app.update_save_as_destination = None;
            result
        })?;
        if let Some(save) = self
            .jobs
            .saves
            .iter()
            .find(|job| job.doc == request.document && job.tab == request.tab && job.revision == request.revision && job.path == request.path())
        {
            return Ok(SaveReceipt::Worker(Arc::clone(&save.state)));
        }
        let saved = request.accept_save(self, self.saved_update_document(request.document).ok())?;
        Ok(SaveReceipt::Inline(saved))
    }

    fn update_tab_busy(&self) -> bool {
        self.dialog_open()
            || self.file_dialog_open()
            || self.discard.is_some()
            || self.window_lost()
            || self.session.has_active_file_automation()
            || self.programmatic_playback
            || self.input_queued_for.is_some()
            || self.ui.text_edit.is_some()
            || self.ui.transform.is_some()
            || self.transform_preparing.is_some()
            || self.canvas_tools.paint.stroke.is_some()
            || self.canvas_tools.mover.dragging()
            || self.canvas_tools.selection.outline_open()
            || self.canvas_tools.selection.drag_offset().is_some()
            || self.canvas_tools.retouch.press().is_some()
            || self.canvas_tools.retouch.drag_offset().is_some()
            || !self.remove_pending.is_empty()
            || crate::gradient_ui::editing(self)
            || self.distort.active()
            || self.ctx().input(|input| input.pointer.any_down() || !input.keys_down.is_empty())
    }

    /// Apply the user's assent only after this exact offer's native receiver confirms an open.
    /// Keeping the original tab is safe while the durable reservation protects the file.
    pub fn close_opened_update_document(&mut self, saved: &SavedUpdateDocument) -> bool {
        let Some(index) = self.session.documents().iter().position(|state| state.doc.id == saved.document && state.open_tab_id() == saved.tab) else {
            return true;
        };
        if !self.retained_update_can_release() || !saved.still_matches(self) || self.update_tab_busy() {
            return false;
        }
        let ctx = self.ctx().clone();
        let _ = crate::menus::invoke(self, &ctx, "file.close", serde_json::json!({"document": index}));
        self.session.documents().iter().all(|state| state.doc.id != saved.document)
    }

    /// Protect the source's live tabs before publishing an offer. A failed publication can
    /// restore the old writers only if the host knows it did not publish a durable grant.
    /// Represent ambiguous publication as a successful return carrying the uncertainty.
    /// Send the request only after confirmed publication and return from this method.
    /// The source tab stays open while the host waits for the receiver.
    pub fn admit_update_document<T>(
        &mut self,
        owner: UpdateFileOwnership,
        offer: UpdateDocumentOffer<'_>,
        publish: impl FnOnce(&UpdateDocumentClaim) -> Result<T, String>,
    ) -> Result<T, String> {
        self.admit_update_file_ownership(owner.clone(), None, |app| match offer {
            UpdateDocumentOffer::Unclaimed(path) => {
                // A separate registry tests the OS leases without re-entering a live tab's.
                let probe = owner.independent_scope().and_then(|probe| probe.claim_document(path)).map_err(|error| error.to_string())?;
                owner.publish_with_reservation(&probe, publish)
            }
            UpdateDocumentOffer::Saved(saved) => app.publish_saved_update_document(&owner, saved, publish),
        })
    }

    pub fn admit_live_update_document<T>(
        &mut self,
        offer: UpdateDocumentOffer<'_>,
        publish: impl FnOnce(&UpdateDocumentClaim) -> Result<T, String>,
    ) -> Result<T, String> {
        let owner = self.retained_live_owner()?;
        match offer {
            UpdateDocumentOffer::Unclaimed(path) => {
                let probe = owner.independent_scope().and_then(|probe| probe.claim_document(path)).map_err(|error| error.to_string())?;
                owner.publish_with_reservation(&probe, publish)
            }
            UpdateDocumentOffer::Saved(saved) => self.publish_saved_update_document(&owner, saved, publish),
        }
    }

    /// Release only a definite refusal or a file in an authenticated closed target profile.
    /// Restore a retained tab's local claim only when its exact bytes are still current.
    pub fn release_live_update_document(&mut self, reservation: &UpdateDocumentReservation) -> Result<(), String> {
        let owner = self.update_file_ownership.clone().ok_or("the retained editor has no file ownership")?;
        owner.release_delegated_document(reservation).map_err(|error| error.to_string())?;
        for state in self.session.documents() {
            let Some(opened) = &state.opened_file else { continue };
            if self.update_document_claims.contains_key(&opened.path) || state.path.as_deref() != Some(opened.path.as_str()) {
                continue;
            }
            if reservation.matches_name_at(&opened.path)
                && let Ok(claim) = owner.claim_document(&opened.path)
                && claim.identity() == opened.identity
                && claim.handoff_reservation() == reservation
            {
                self.update_document_claims.insert(opened.path.clone(), claim);
            }
        }
        Ok(())
    }

    fn retained_live_owner(&self) -> Result<UpdateFileOwnership, String> {
        if self.retained_update_can_release()
            && !self.update_tab_busy()
            && let Some(owner) = &self.update_file_ownership
            && !owner.is_receiver()?
        {
            return Ok(owner.clone());
        }
        Err(tl!("Finish the current operation before opening the updated editor.").into())
    }

    /// Install claims for the old editor before allowing a second editor to create drafts.
    pub fn admit_new_document_editor<T>(&mut self, owner: UpdateFileOwnership, publish: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
        self.admit_update_file_ownership(owner, None, |_| publish())
    }

    /// Publish from the guarded scope already established by the source's Save.
    pub fn admit_saved_document_after_update_save<T>(
        &mut self,
        owner: &UpdateFileOwnership,
        saved: &SavedUpdateDocument,
        publish: impl FnOnce(&UpdateDocumentClaim) -> Result<T, String>,
    ) -> Result<T, String> {
        if !self.retained_update_can_release()
            || !self.update_file_ownership.as_ref().is_some_and(|current| current.same_scope(owner))
            || self.update_tab_busy()
        {
            return Err(tl!("Finish the current operation before opening the updated editor.").into());
        }
        self.publish_saved_update_document(owner, saved, publish)
    }

    fn publish_saved_update_document<T>(
        &mut self,
        owner: &UpdateFileOwnership,
        saved: &SavedUpdateDocument,
        publish: impl FnOnce(&UpdateDocumentClaim) -> Result<T, String>,
    ) -> Result<T, String> {
        if !saved.still_matches(self) {
            return Err(tl!("The saved document changed before it could be offered to the updated editor.").into());
        }
        let claim = self.update_document_claims.get(&saved.path).ok_or_else(|| tl!("PhotoCraft could not verify the saved document's file.").to_owned())?;
        if claim.identity() != saved.identity {
            return Err(tl!("PhotoCraft could not verify the saved document's file.").into());
        }
        let holders = self
            .session
            .documents()
            .iter()
            .filter_map(|state| state.path.as_ref().and_then(|path| self.update_document_claims.get(path)))
            .filter(|other| other.handoff_reservation().same_physical_file(claim.handoff_reservation()))
            .count();
        if holders != 1 {
            return Err(tl!("Close the other tabs for this file before opening it in the updated editor.").into());
        }
        let result = owner.publish_with_reservation(claim, publish)?;
        // The durable exclusion is installed before A lets B acquire the file leases.
        self.update_document_claims.remove(&saved.path);
        Ok(result)
    }

    /// Claim the live source's named documents while giving the host a chance to decline.
    fn admit_update_file_ownership<T>(
        &mut self,
        owner: UpdateFileOwnership,
        save_as: Option<DocId>,
        enqueue: impl FnOnce(&mut Self) -> Result<T, String>,
    ) -> Result<T, String> {
        if self.update_file_ownership.is_some()
            || !self.session.update_file_workers_idle()
            || !self.prefs_rt.update_recovery_idle(self.services.recover.is_some())
            || self.saving()
            || self.printing()
            || self.dialog_open()
            || self.file_dialog_open()
            || !self.held_opens.is_empty()
            || !self.held_memory_prompts.is_empty()
        {
            return Err(tl!("Finish the current operation before opening the updated editor.").into());
        }
        if self.session.has_external_edit_family() {
            return Err(tl!("Close documents with linked smart objects or open smart object contents before opening the updated editor.").into());
        }
        if self.session.has_active_file_automation() {
            return Err(tl!("Turn off Script Events and Image Assets before opening the updated editor.").into());
        }
        let mut claims = HashMap::new();
        for state in self.session.documents() {
            if save_as == Some(state.doc.id) {
                continue;
            }
            let Some(path) = state.path.as_deref() else { continue };
            let claim = owner.claim_document(path).map_err(|error| error.to_string())?;
            if !state.opened_file.as_ref().is_some_and(|opened| opened.path == path && opened.identity == claim.identity()) {
                return Err(crate::i18n::fmt(tl!("PhotoCraft could not verify the open document's file: {path}"), &[("path", path)]));
            }
            claims.insert(path.to_owned(), claim);
        }

        let previous = self.enable_update_file_protection(owner);
        self.update_document_claims = claims;
        let result = enqueue(self);
        if result.is_ok() {
            self.retained_update_writers = Some(previous);
        } else {
            self.update_document_claims.clear();
            self.restore_update_file_protection(previous);
        }
        result
    }

    pub(crate) fn enable_update_file_protection(&mut self, owner: UpdateFileOwnership) -> OriginalWriters {
        self.update_file_ownership = Some(owner);
        let previous = OriginalWriters {
            engine_restricted: self.session.set_update_file_restriction(true),
            write: self.services.write.take(),
            write_new: self.services.write_new.take(),
            automation_write: self.services.automation_write.take(),
        };
        if previous.write.is_some() {
            // Ordinary Save has its own verified destination; the byte sink has no file claim.
            self.services.write = Some(Box::new(|_, _| Err(tl!("Use File > Save while an application update is managing files.").into())));
        }
        previous
    }

    pub(crate) fn restore_update_file_protection(&mut self, previous: OriginalWriters) {
        self.update_file_ownership = None;
        self.unconfirmed_update_saves.clear();
        self.session.set_update_file_restriction(previous.engine_restricted);
        self.services.write = previous.write;
        self.services.write_new = previous.write_new;
        self.services.automation_write = previous.automation_write;
    }

    pub(crate) fn reserve_update_save(&self, path: &str, automation: bool) -> Result<Option<UpdateDestinationClaim>, String> {
        if let Some(reason) = self.update_input_refusal() {
            return Err(reason.into());
        }
        let Some(owner) = &self.update_file_ownership else { return Ok(None) };
        if automation {
            return Err(tl!("Use File > Save while an application update is managing this document.").into());
        }
        if self
            .update_save_as_destination
            .as_ref()
            .is_some_and(|(doc, selected)| self.session.active().is_some_and(|state| state.doc.id == *doc) && selected == path)
        {
            return owner.reserve_save(path, None, UpdateSaveMode::NewHandoffFile).map(Some).map_err(|error| error.to_string());
        }
        if self
            .session
            .documents()
            .iter()
            .filter_map(|state| state.path.as_deref())
            .any(|bound| !self.update_document_claims.contains_key(bound) && photocraft_engine::file_cmds::same_file(bound, path))
        {
            return Err(tl!("That open tab's file is unavailable for writing during the update.").into());
        }
        if let Some(state) = self.session.active()
            && self.needs_update_draft_filename(state)
        {
            if !self.update_draft_destination.as_ref().is_some_and(|(tab, selected)| *tab == state.open_tab_id() && selected == path) {
                return Err(tl!("Use Save As to choose an unused PhotoCraft (.pcraft) file.").into());
            }
            let mode = if self.recovered_update_copies.contains(&state.doc.id) { UpdateSaveMode::RecoveredCopy } else { UpdateSaveMode::ReceiverDraft };
            return owner.reserve_save(path, None, mode).map(Some).map_err(|error| error.to_string());
        }
        let active = self.session.active().and_then(|state| state.path.as_deref()).and_then(|active| self.update_document_claims.get(active));
        let previous = if owner.is_receiver()? { active } else { self.update_document_claims.get(path).or(active) };
        owner.reserve_destination(path, previous).map(Some).map_err(|error| error.to_string())
    }

    pub(crate) fn autosave_update_file(&self, state: &photocraft_engine::DocState) -> Option<photocraft_format::autosave::UpdateRecoveryFile> {
        let owner = self.update_file_ownership.as_ref()?;
        let exact_source = state
            .path
            .as_deref()
            .and_then(|path| self.update_document_claims.get(path))
            .zip(state.opened_file.as_ref())
            .filter(|(claim, opened)| claim.path() == opened.path && claim.identity() == opened.identity)
            .and_then(|(claim, opened)| opened.content_digest.as_deref().map(|digest| (claim, digest)));
        owner.autosave_stamp(exact_source)
    }

    pub(crate) fn remember_unconfirmed_update_save(&mut self, doc: DocId, tab: OpenTabId, revision: u64, file: PendingUpdateFile) {
        if self.update_file_ownership.as_ref().is_some_and(|owner| owner.same_scope(file.owner()))
            && self.session.tracked(doc).is_some_and(|state| state.open_tab_id() == tab && state.revision == revision)
        {
            self.unconfirmed_update_saves.insert(doc, UnconfirmedTabSave { tab, revision, file: Arc::new(file) });
        }
    }

    pub(crate) fn pending_update_save(&self) -> Option<Arc<PendingUpdateFile>> {
        let owner = self.update_file_ownership.as_ref()?;
        let state = self.session.active()?;
        let pending = self.unconfirmed_update_saves.get(&state.doc.id)?;
        (state.open_tab_id() == pending.tab && state.revision == pending.revision && owner.same_scope(pending.file.owner())).then(|| Arc::clone(&pending.file))
    }

    pub(crate) fn trim_unconfirmed_update_saves(&mut self) {
        self.unconfirmed_update_saves
            .retain(|doc, pending| self.session.tracked(*doc).is_some_and(|state| state.open_tab_id() == pending.tab && state.revision == pending.revision));
    }

    pub(crate) fn remember_published_update_file(&mut self, claim: Option<UpdateDocumentClaim>) {
        if let Some(claim) = claim {
            self.update_document_claims.insert(claim.path().to_owned(), claim);
        }
    }
}

pub(crate) struct OriginalWriters {
    engine_restricted: bool,
    write: Option<crate::services::WriteFn>,
    write_new: Option<crate::services::WriteFn>,
    automation_write: Option<crate::services::AutomationWriteFn>,
}

//! Durable per-file offers for the admitted draft profile. Silence keeps the exclusion.

use std::{
    io::{BufReader, Write},
    net::TcpStream,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, SyncSender, TryRecvError},
    task::Poll,
    time::Instant,
};

use craft::platform::owner_only;
use photocraft_ui_egui::{
    PhotocraftApp, UPDATE_APP,
    file_open::is_native_update_document_path,
    update_file_ownership::{PendingUpdateSave, SavedUpdateDocument, UpdateDocumentClaim, UpdateDocumentOffer, UpdateDocumentReservation},
    update_receiver::{GrantedDocument, LiveFileOffer, OfferOutcome, UpdateSessionRequest},
    updates_ui::ExplicitUpdateOpen,
};
use serde::{Deserialize, Serialize};

use super::{
    Ready,
    admission::{Publication, RecoveredClose, path_exists, publish_once, read_record},
    bootstrap_frame, lower_hex, problem, read_bootstrap,
};

const DIR: &str = "live-documents";
const OFFER: &str = "offer-";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct WireOffer {
    id: String,
    content_digest: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    id: String,
    outcome: Result<(), String>,
}

pub(super) struct FileOffers {
    directory: PathBuf,
    profile: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FileOffer {
    pub(super) id: String,
    pub(super) path: String,
    profile: String,
    revision: String,
    reservation: UpdateDocumentReservation,
}

impl FileOffer {
    pub(super) fn authority(&self) -> GrantedDocument {
        GrantedDocument { revision: self.revision.clone(), grant_digest: self.profile.clone(), reservation: self.reservation.clone() }
    }

    pub(super) fn reservation(&self) -> &UpdateDocumentReservation {
        &self.reservation
    }

    fn digest(&self) -> Result<String, String> {
        Ok(blake3::hash(&bootstrap_frame(self)?).to_hex().to_string())
    }
}

pub(super) fn register(app: &mut PhotocraftApp, close: RecoveredClose) {
    if !close.supports_live_file() {
        return;
    }
    app.enable_live_file(close.version().to_owned(), move |app, request| {
        require_stable_policy()?;
        let phase = match request {
            ExplicitUpdateOpen::Save(request) => Phase::Saving(app.begin_live_update_save(request)?),
            request => connect(app, &close, request)?,
        };
        let mut transfer = Transfer { close: close.clone(), phase };
        app.observe_live_file(move |app| transfer.poll(app));
        Ok(())
    });
}

type Connection = Receiver<Result<(FileOffers, TcpStream), String>>;

enum Phase {
    Saving(PendingUpdateSave),
    Connecting { request: ExplicitUpdateOpen, ready: Connection },
    Sending { result: Receiver<OfferOutcome>, reservation: UpdateDocumentReservation, saved: Option<SavedUpdateDocument> },
    Finished,
}

struct Transfer {
    close: RecoveredClose,
    phase: Phase,
}

impl Transfer {
    fn poll(&mut self, app: &mut PhotocraftApp) -> bool {
        let phase = std::mem::replace(&mut self.phase, Phase::Finished);
        self.phase = self.advance(app, phase).unwrap_or_else(|error| {
            app.report_explicit_update(OfferOutcome::NotSent(error));
            Phase::Finished
        });
        !matches!(self.phase, Phase::Finished)
    }

    fn advance(&self, app: &mut PhotocraftApp, phase: Phase) -> Result<Phase, String> {
        match phase {
            Phase::Saving(save) => match save.poll(app) {
                Poll::Ready(saved) => connect(app, &self.close, ExplicitUpdateOpen::Saved(saved?)),
                Poll::Pending => {
                    app.ctx().request_repaint_after(super::STARTUP_POLL);
                    Ok(Phase::Saving(save))
                }
            },
            Phase::Connecting { request, ready } => match ready.try_recv() {
                Ok(result) => deliver(app, request, result?),
                Err(TryRecvError::Empty) => Ok(Phase::Connecting { request, ready }),
                Err(TryRecvError::Disconnected) => Err("the running updated editor did not establish a file route".into()),
            },
            Phase::Sending { result, reservation, saved } => match result.try_recv() {
                Ok(outcome) => {
                    if matches!(outcome, OfferOutcome::Refused(_)) {
                        app.release_live_update_document(&reservation)?;
                    } else if matches!(outcome, OfferOutcome::Open)
                        && let Some(saved) = &saved
                        && !app.close_opened_update_document(saved)
                    {
                        app.report_update_source_tab_retained();
                        return Ok(Phase::Finished);
                    }
                    app.report_explicit_update(outcome);
                    Ok(Phase::Finished)
                }
                Err(TryRecvError::Empty) => Ok(Phase::Sending { result, reservation, saved }),
                Err(TryRecvError::Disconnected) => {
                    app.report_explicit_update(OfferOutcome::Indeterminate("PhotoCraft could not confirm the updated editor received the file.".into()));
                    Ok(Phase::Finished)
                }
            },
            Phase::Finished => Ok(Phase::Finished),
        }
    }
}

fn require_stable_policy() -> Result<(), String> {
    use craft_update::pins::{Choice, Pins};
    if Pins::load_default().choice(UPDATE_APP.id) != Choice::Stable {
        return Err(photocraft_ui_egui::i18n::t("The launcher now manages PhotoCraft's version.").into());
    }
    Ok(())
}

fn connect(app: &PhotocraftApp, close: &RecoveredClose, request: ExplicitUpdateOpen) -> Result<Phase, String> {
    let close = close.clone();
    let (send, ready) = mpsc::sync_channel(1);
    let ctx = app.ctx().clone();
    std::thread::Builder::new()
        .name("photocraft-live-file-connect".into())
        .spawn(move || {
            let result = close.connect_new_documents().and_then(|live| live.connect_file(&close.directory()));
            let _ = send.send(result);
            ctx.request_repaint();
        })
        .map_err(problem)?;
    Ok(Phase::Connecting { request, ready })
}

fn deliver(app: &mut PhotocraftApp, request: ExplicitUpdateOpen, (scope, stream): (FileOffers, TcpStream)) -> Result<Phase, String> {
    require_stable_policy()?;
    if app.ctx().input(|input| input.viewport().close_requested()) || !is_native_update_document_path(request.path()) {
        return Err("the original editor is closing or the selection is not a PhotoCraft document".into());
    }
    let offer = match &request {
        ExplicitUpdateOpen::File(path) => UpdateDocumentOffer::Unclaimed(path),
        ExplicitUpdateOpen::Saved(saved) => UpdateDocumentOffer::Saved(saved),
        ExplicitUpdateOpen::Save(_) => return Err("the chosen document must finish saving before the handoff".into()),
    };

    // Reserve the waiting worker before creating any state that could fence a source file.
    let (ready, pending) = mpsc::sync_channel::<(FileOffers, FileOffer)>(1);
    let (outcome, result) = mpsc::sync_channel(1);
    let ctx = app.ctx().clone();
    std::thread::Builder::new()
        .name("photocraft-live-file-offer".into())
        .spawn(move || {
            if let Ok((scope, offer)) = pending.recv() {
                let _ = outcome.send(send(&scope, &offer, stream));
                ctx.request_repaint();
            }
        })
        .map_err(problem)?;

    let (offer, publication) = app.admit_live_update_document(offer, |claim| scope.publish(claim))?;
    if let Publication::Indeterminate(error) = publication {
        app.report_explicit_update(OfferOutcome::Indeterminate(error));
        return Ok(Phase::Finished);
    }
    let reservation = offer.reservation().clone();
    if ready.send((scope, offer)).is_err() {
        app.report_explicit_update(OfferOutcome::Indeterminate("PhotoCraft could not confirm the updated editor received the file.".into()));
        return Ok(Phase::Finished);
    }
    let saved = match request {
        ExplicitUpdateOpen::Saved(saved) => Some(saved),
        _ => None,
    };
    Ok(Phase::Sending { result, reservation, saved })
}

fn send(scope: &FileOffers, offer: &FileOffer, mut stream: TcpStream) -> OfferOutcome {
    let (_pinned, digest) = match UpdateDocumentClaim::pin_offer_content(&offer.path, &offer.revision) {
        Ok(pinned) => pinned,
        Err(error) => {
            if let Err(unconfirmed) = scope.record_refusal(offer) {
                return OfferOutcome::Indeterminate(unconfirmed);
            }
            return OfferOutcome::Refused(error.to_string());
        }
    };
    let result = (|| -> Result<Result<(), String>, String> {
        let wait = super::session_rehearsal::REPLAY_LIMIT;
        stream.set_read_timeout(Some(wait)).and_then(|()| stream.set_write_timeout(Some(wait))).map_err(problem)?;
        let wire = WireOffer { id: offer.id.clone(), content_digest: digest };
        stream.write_all(&bootstrap_frame(&wire)?).and_then(|()| stream.flush()).map_err(problem)?;
        let receipt: Receipt = read_bootstrap(&mut BufReader::new(stream))?;
        if receipt.id != offer.id {
            return Err("the reply belongs to another offered document".into());
        }
        Ok(receipt.outcome)
    })();
    match result {
        Ok(Ok(())) => OfferOutcome::Open,
        Ok(Err(reason)) => OfferOutcome::Refused(reason),
        Err(_) if scope.was_refused(offer).is_ok_and(|refused| refused) => {
            OfferOutcome::Refused(photocraft_ui_egui::i18n::t("The updated editor refused the file. It stayed in the original editor.").into())
        }
        Err(_) => OfferOutcome::Indeterminate(
            photocraft_ui_egui::i18n::t("PhotoCraft could not confirm the file opened. Check the updated editor before trying again.").into(),
        ),
    }
}

pub(super) fn receive(directory: &Path, ready: &Ready, sessions: &SyncSender<UpdateSessionRequest>, ctx: &egui::Context, mut stream: TcpStream) {
    let result = (|| -> Result<(), String> {
        let wait = super::session_rehearsal::REPLAY_LIMIT;
        stream.set_read_timeout(Some(wait)).and_then(|()| stream.set_write_timeout(Some(wait))).map_err(problem)?;
        let WireOffer { id, content_digest } = read_bootstrap(&mut BufReader::new(stream.try_clone().map_err(problem)?))?;
        let scope = super::admission::verify_live_files(directory, ready)?.ok_or("the updated editor does not own this file route")?;
        if super::TARGET_WRITER.get().is_none() {
            return Err("the updated editor no longer holds the writer lease".into());
        }
        let record = scope.load(&id)?.ok_or("the saved file offer was already refused")?;
        scope.begin_receive(&record)?;
        let outcome = match UpdateDocumentClaim::pin_offer_content(&record.path, &record.revision) {
            Ok((_pinned, current)) if current == content_digest => {
                let (reply, result) = mpsc::channel();
                let offer = LiveFileOffer { path: record.path.clone(), authorization: record.authority(), expires: Instant::now() + wait, reply };
                if sessions.try_send(UpdateSessionRequest::OpenLiveFile(offer)).is_err() {
                    Err(photocraft_ui_egui::i18n::t("The updated editor is not accepting another file right now.").into())
                } else {
                    ctx.request_repaint();
                    result.recv_timeout(wait).map_err(|error| error.to_string())?
                }
            }
            Ok(_) => Err(photocraft_ui_egui::i18n::t("The saved file changed before the updated editor could open it.").into()),
            Err(error) => Err(error.to_string()),
        };
        if outcome.is_err() {
            scope.record_refusal(&record)?;
        }
        stream.write_all(&bootstrap_frame(&Receipt { id, outcome })?).and_then(|()| stream.flush()).map_err(problem)
    })();
    if let Err(error) = result {
        log::warn!("Live PhotoCraft document offer ended without a confirmed receipt: {error}");
    }
}

impl FileOffers {
    pub(super) fn new(profile: &Path, digest: String) -> Self {
        Self { directory: profile.join(DIR), profile: digest }
    }

    pub(super) fn publish(&self, claim: &UpdateDocumentClaim) -> Result<(FileOffer, Publication), String> {
        let user = owner_only::current_user_sid().map_err(problem)?;
        if !path_exists(&self.directory)? {
            owner_only::create_private_dir(&self.directory, &user).map_err(problem)?;
        }
        super::verify_private_directory(&self.directory, &user)?;
        let record = FileOffer {
            id: photocraft_automation::security::generate_token().map_err(|error| error.to_string())?,
            path: claim.path().to_owned(),
            profile: self.profile.clone(),
            revision: claim.handoff_revision(),
            reservation: claim.handoff_reservation().clone(),
        };
        let path = self.offer_path(&record.id)?;
        let publication = publish_once(&path, &record)?;
        Ok((record, publication))
    }

    pub(super) fn load(&self, id: &str) -> Result<Option<FileOffer>, String> {
        let record = self.read_offer(id)?;
        if self.was_refused(&record)? {
            return Ok(None);
        }
        Ok(Some(record))
    }

    fn read_offer(&self, id: &str) -> Result<FileOffer, String> {
        let user = owner_only::current_user_sid().map_err(problem)?;
        super::verify_private_directory(&self.directory, &user)?;
        let record: FileOffer = read_record(&self.offer_path(id)?)?;
        if record.id != id
            || record.profile != self.profile
            || !is_native_update_document_path(&record.path)
            || !lower_hex(&record.revision)
            || !record.reservation.is_valid()
        {
            return Err("the file offer does not match this updated profile".into());
        }
        Ok(record)
    }

    fn was_refused(&self, record: &FileOffer) -> Result<bool, String> {
        let refused = self.refusal_path(&record.id);
        if !path_exists(&refused)? {
            return Ok(false);
        }
        let digest: String = read_record(&refused)?;
        if digest != record.digest()? {
            return Err("the refusal does not match this file offer".into());
        }
        Ok(true)
    }

    pub(super) fn begin_receive(&self, record: &FileOffer) -> Result<(), String> {
        let destination = self.directory.join(format!("attempted-{}.json", record.id));
        if path_exists(&destination)? {
            return Err("the updated editor already received this file offer".into());
        }
        match publish_once(&destination, &record.digest()?)? {
            Publication::Published => Ok(()),
            Publication::Indeterminate(error) => Err(error),
        }
    }

    pub(super) fn record_refusal(&self, record: &FileOffer) -> Result<(), String> {
        if self.load(&record.id)?.is_none() {
            return Err("the file offer was already refused".into());
        }
        match publish_once(&self.refusal_path(&record.id), &record.digest()?)? {
            Publication::Published => Ok(()),
            Publication::Indeterminate(error) => Err(error),
        }
    }

    pub(super) fn reservations(&self) -> Result<Vec<UpdateDocumentReservation>, String> {
        let mut result: Vec<UpdateDocumentReservation> = Vec::new();
        for (offer, refused) in self.read_all()? {
            if refused {
                continue;
            }
            if result.iter().any(|previous| previous.overlaps(&offer.reservation)) {
                return Err("the saved file offers contain overlapping reservations".into());
            }
            result.push(offer.reservation);
        }
        Ok(result)
    }

    pub(super) fn closed_reservations(&self) -> Result<Vec<UpdateDocumentReservation>, String> {
        Ok(self.read_all()?.into_iter().map(|(offer, _)| offer.reservation).collect())
    }

    fn read_all(&self) -> Result<Vec<(FileOffer, bool)>, String> {
        if !path_exists(&self.directory)? {
            return Ok(Vec::new());
        }
        let user = owner_only::current_user_sid().map_err(problem)?;
        super::verify_private_directory(&self.directory, &user)?;
        let mut result = Vec::new();
        for entry in std::fs::read_dir(&self.directory).map_err(problem)? {
            let entry = entry.map_err(problem)?;
            let name = entry.file_name();
            let Some(id) = name.to_str().and_then(|name| name.strip_prefix(OFFER)).and_then(|name| name.strip_suffix(".json")) else { continue };
            let offer = self.read_offer(id)?;
            let refused = self.was_refused(&offer)?;
            result.push((offer, refused));
        }
        Ok(result)
    }

    fn offer_path(&self, id: &str) -> Result<PathBuf, String> {
        if !lower_hex(id) {
            return Err("the native file offer ID is invalid".into());
        }
        Ok(self.directory.join(format!("{OFFER}{id}.json")))
    }

    fn refusal_path(&self, id: &str) -> PathBuf {
        self.directory.join(format!("refused-{id}.json"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_ui_egui::update_file_ownership::UpdateFileOwnership;

    #[test]
    fn live_file_records_preserve_other_reservations_and_disallow_duplicate_delivery() {
        let work = tempfile::tempdir().unwrap();
        let first = work.path().join("first.pcraft");
        let second = work.path().join("second.pcraft");
        std::fs::write(&first, "first saved fixture").unwrap();
        std::fs::write(&second, "second saved fixture").unwrap();
        let ownership = UpdateFileOwnership::new(work.path()).unwrap();
        let first = ownership.claim_document(first.to_str().unwrap()).unwrap();
        let second = ownership.claim_document(second.to_str().unwrap()).unwrap();
        let profile = "ab".repeat(32);
        let scope = FileOffers::new(work.path(), profile.clone());
        let (offer, published) = scope.publish(&first).unwrap();
        assert!(matches!(published, Publication::Published));
        let (other, published) = scope.publish(&second).unwrap();
        assert!(matches!(published, Publication::Published));
        assert!(scope.begin_receive(&offer).is_ok());
        assert!(scope.begin_receive(&offer).is_err());
        assert_eq!(scope.reservations().unwrap().len(), 2);
        assert!(FileOffers::new(work.path(), "cd".repeat(32)).load(&offer.id).is_err());

        scope.record_refusal(&offer).unwrap();
        let restarted = FileOffers::new(work.path(), profile);
        assert!(restarted.load(&offer.id).unwrap().is_none());
        assert_eq!(restarted.reservations().unwrap(), vec![other.reservation().clone()]);
        assert_eq!(restarted.closed_reservations().unwrap().len(), 2);
        ownership.reserve_for_updated_editor(offer.reservation().clone()).unwrap();
        ownership.reserve_for_updated_editor(other.reservation().clone()).unwrap();
        drop((first, second));
        assert!(ownership.claim_document(&offer.path).is_err());
        assert!(ownership.claim_document(&other.path).is_err());
        ownership.release_delegated_document(offer.reservation()).unwrap();
        assert!(ownership.claim_document(&offer.path).is_ok());
        assert!(ownership.claim_document(&other.path).is_err());

        let (pinned, digest) = UpdateDocumentClaim::pin_offer_content(&offer.path, &offer.revision).unwrap();
        assert_eq!(digest, blake3::hash(b"first saved fixture").to_hex().to_string());
        assert!(std::fs::write(&offer.path, "changed bytes").is_err());
        drop(pinned);
        std::fs::write(&offer.path, "longer replacement bytes").unwrap();
        assert!(UpdateDocumentClaim::pin_offer_content(&offer.path, &offer.revision).is_err());
    }
}

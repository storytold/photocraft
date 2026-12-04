//! Durable authority for a retained update editor. File transfers carry a separate exact reservation.

use std::ffi::OsStr;
use std::fs::{File, TryLockError};
use std::io::{self, BufReader, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, ChildStdout};
use std::sync::mpsc::{Receiver, SyncSender};

use super::draft_profile::DraftProfile;
use craft::platform::owner_only;
use craft_update::{
    Stop,
    http::sha256_file,
    pins::{Choice as UpdatePolicy, Pins},
    self_update::StagedWindowsChild,
    updater::InstallHold,
};
use photocraft_ui_egui::file_open::is_native_update_document_path;
use photocraft_ui_egui::update_file_ownership::{SavedUpdateDocument, UpdateDocumentOffer, UpdateDocumentReservation};
use photocraft_ui_egui::update_receiver::{GrantedDocument, OfferOutcome, UpdateNewDocumentRequest};
use photocraft_ui_egui::updates_ui::ExplicitUpdateOpen;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use super::{
    ExplicitUpdateChannel, Launch, PhotocraftApp, Ready, ReadySource, UpdateFileOwnership, bootstrap_frame, confirm_target_writer, lower_hex,
    pinned_regular_file, problem,
};

pub(super) const GRANT_NAME: &str = "explicit-open-grant.json";
const FILE_GRANT_SCHEMA: u32 = 1;
const NEW_DOCUMENT_GRANT_SCHEMA: u32 = 2;
const CLOSE_NAME: &str = "explicit-open-close.json";
const RETIRED_NAME: &str = "explicit-open-grant.closed.json";
pub(super) const OPEN_FOR_NEW_DOCUMENTS: u8 = b'N';

pub(super) enum RecoveryGrant {
    File(GrantedDocument),
    NewDocuments { grant_digest: String, profile: PathBuf, files: Vec<UpdateDocumentReservation> },
}

/// Prepared on the original editor's startup before opening or recovering documents.
pub(crate) struct SourceRecovery {
    owner: UpdateFileOwnership,
    close: RecoveredClose,
}

#[derive(Clone)]
pub(crate) struct RecoveredClose {
    root: PathBuf,
    grant: Grant,
}

pub(crate) struct ReopenedChild {
    pub(crate) child: StagedWindowsChild,
    pub(crate) confirmation: Result<Option<ReopenedNewDocumentPipe>, String>,
}

pub(crate) struct ReopenedNewDocumentPipe {
    pub(crate) version: String,
    channel: ExplicitUpdateChannel,
    input: BufReader<ChildStdout>,
    output: ChildStdin,
}

impl ReopenedNewDocumentPipe {
    pub(crate) fn serve(mut self, ready: SyncSender<Result<(), String>>, requests: Receiver<UpdateNewDocumentRequest>, context: &egui::Context) {
        let result = self.channel.await_recovered_new_document_route(&mut self.input);
        let drained = result.is_ok();
        let delivered = ready.send(result).is_ok();
        context.request_repaint();
        if drained && delivered {
            self.channel.send_new_documents(requests, &mut self.output, &mut self.input, context);
        }
    }
}

impl RecoveredClose {
    pub(crate) fn keeps_new_document_default(&self) -> bool {
        self.grant.keeps_new_document_default
    }

    pub(crate) fn version(&self) -> &str {
        &self.grant.receiver.launch.version
    }

    pub(super) fn supports_live_file(&self) -> bool {
        self.grant.live_file_protocol
    }

    pub(super) fn file_offers(&self) -> Result<super::live_document::FileOffers, String> {
        let current = read_grant(&self.root)?;
        let digest = grant_digest(&self.grant)?;
        if !current.live_file_protocol || grant_digest(&current)? != digest {
            return Err("the running editor no longer owns the file offer route".into());
        }
        live_file_offers(&self.directory(), &current)
    }

    pub(super) fn directory(&self) -> PathBuf {
        self.root.join(&self.grant.launch_directory)
    }

    pub(super) fn connect_new_documents(&self) -> Result<super::live_files::LiveNewDocuments, String> {
        let directory = self.directory();
        let digest = grant_digest(&self.grant)?;
        super::live_files::connect_new_documents(&directory, &digest)
    }

    pub(crate) fn try_release(&self, app: &mut PhotocraftApp) -> Result<ReleaseCheck, String> {
        if !app.retained_update_can_release() {
            return Ok(ReleaseCheck::Waiting);
        }
        let result = retire_if_drained(&self.root, &self.grant)?;
        if matches!(result, ReleaseCheck::Released) {
            app.release_retained_update_scope();
        } else if matches!(result, ReleaseCheck::ClosedDefault) && self.supports_live_file() {
            for reservation in self.file_offers()?.closed_reservations()? {
                app.release_live_update_document(&reservation)?;
            }
        }
        Ok(result)
    }

    /// Reopen the original profile without offering a document. The child independently
    /// authenticates this launch and acquires its writer lease before acknowledging readiness.
    pub(crate) fn reopen(&self, stop: &Stop) -> Result<ReopenedChild, String> {
        stop.check()?;
        let directory = self.root.join(&self.grant.launch_directory);
        let user = owner_only::current_user_sid().map_err(problem)?;
        for path in [&self.root, &directory] {
            super::verify_private_directory(path, &user)?;
        }
        let probe = super::writer_handle(&self.root, false)?;
        probe.try_lock().map_err(|error| error.to_string())?;
        let current = read_grant(&self.root)?;
        let digest = grant_digest(&current)?;
        if digest != grant_digest(&self.grant)? {
            return Err("the saved update changed before reopening".into());
        }
        let source = std::env::current_exe().map_err(problem)?;
        let _pin = pinned_regular_file(&source)?;
        let source_sha256 = sha256_file(&source)?;
        if source_sha256 != current.receiver.launch.source_sha256 {
            return Err("the saved update belongs to a different source executable".into());
        }
        let profile = profile_for_restart(&directory, &current, &digest, &user, || {
            if Pins::load_default().choice(photocraft_ui_egui::UPDATE_APP.id) != UpdatePolicy::Stable {
                return Err("the launcher now manages PhotoCraft's version".into());
            }
            Ok(())
        })?;
        let process = winsafe::HPROCESS::GetCurrentProcess();
        let launch = Launch {
            nonce: photocraft_automation::security::generate_token().map_err(|error| error.to_string())?,
            source_pid: std::process::id(),
            source_created: super::creation_time(&process)?,
            source_sha256,
            package_sha256: current.receiver.launch.package_sha256.clone(),
            target_sha256: current.receiver.launch.target_sha256.clone(),
            version: current.receiver.launch.version.clone(),
            recovery_grant: Some(profile.recovery_digest(&digest)),
            recovery_launcher_version: None,
        };
        verify_recovery_grant(&directory, &current, &profile, &launch)?;
        let image = directory.join(format!("{}.exe", photocraft_ui_egui::UPDATE_APP.id));
        // The receiver must acquire this same lock. If another writer took it first, the
        // bootstrap refuses without opening the profile.
        drop(probe);
        let mut new_document_protocol = super::has_recovery_new_document_protocol(&source);
        let mut child = StagedWindowsChild::restart_isolated(&self.root, &image, &launch.target_sha256, OsStr::new(super::SWITCH), stop, |image| {
            super::verify_capability(image)?;
            if current.keeps_new_document_default && !super::has_draft_reopen_protocol(image) {
                return Err("the verified editor cannot reopen a fresh default profile".into());
            }
            new_document_protocol &= super::has_recovery_new_document_protocol(image);
            Ok(())
        })?;
        // A delayed child can still take the writer lease after the readiness timeout.
        // Give the source its process handle even if it cannot confirm the startup.
        child.retain_for_recovery();
        let confirmation = (|| {
            let (output, input) = child.take_pipes().ok_or("the reopened editor has no startup pipes")?;
            let (ready, input, output) = super::await_ready(&mut child, &launch, BufReader::new(input), output, stop)?;
            confirm_target_writer(&self.root)?;
            if child.try_wait().map_err(problem)?.is_some() {
                return Err("the reopened editor exited before it could restore its work".into());
            }
            if !new_document_protocol {
                return Ok(None);
            }
            let channel = ExplicitUpdateChannel::new(ready.launch.nonce)?;
            Ok(Some(ReopenedNewDocumentPipe { version: ready.launch.version, channel, input, output }))
        })();
        Ok(ReopenedChild { child, confirmation })
    }
}

impl SourceRecovery {
    /// Suppress ordinary updater completion while the broker starts a retained editor.
    /// The grant is authenticated again after joining the editor activity registry.
    pub(crate) fn pending(root: &Path) -> Result<bool, String> {
        Ok(path_exists(&root.join(GRANT_NAME))? || super::session_adoption::pending(root)?)
    }

    /// Recover A's exclusion even when B is no longer alive, so its unsaved recovery can be
    /// handled before an ordinary open or save takes that file. Missing state has no effect.
    pub(crate) fn load(root: &Path) -> Result<Option<Self>, String> {
        if super::session_adoption::pending(root)? {
            return Err("PhotoCraft must recover the session in the updated editor before this editor can open documents.".into());
        }
        if !path_exists(&root.join(GRANT_NAME))? {
            return Ok(None);
        }
        let user = owner_only::current_user_sid().map_err(problem)?;
        super::verify_private_directory(root, &user)?;
        Self::load_grant(
            root,
            || {
                let image = std::env::current_exe().map_err(problem)?;
                let _image_pin = pinned_regular_file(&image)?;
                craft_update::http::sha256_file(&image)
            },
            &user,
        )
    }

    fn load_grant(root: &Path, source_sha256: impl FnOnce() -> Result<String, String>, user: &str) -> Result<Option<Self>, String> {
        let grant = match read_grant(root) {
            Ok(grant) => grant,
            Err(_) if !path_exists(&root.join(GRANT_NAME))? => return Ok(None),
            Err(error) => return Err(error),
        };
        let release = retire_if_drained(root, &grant)?;
        if matches!(release, ReleaseCheck::Released) {
            return Ok(None);
        }
        let ownership = root.join("ownership");
        super::verify_private_directory(&ownership, user)?;
        let owner = Self::restore_files(&ownership, &grant, &source_sha256()?)?;
        if grant.live_file_protocol && !matches!(release, ReleaseCheck::ClosedDefault) {
            let scope = live_file_offers(&root.join(&grant.launch_directory), &grant)?;
            for file in scope.reservations()? {
                owner.reserve_for_updated_editor(file).map_err(problem)?;
            }
        }
        Ok(Some(Self { owner, close: RecoveredClose { root: root.to_path_buf(), grant } }))
    }

    /// Install the protected scope and keep the old updater suspended before ordinary startup work.
    pub(crate) fn attach(self, app: &mut PhotocraftApp) -> Result<(InstallHold, RecoveredClose), String> {
        let hold = app.hold_update_installer()?;
        app.restore_retained_update_scope(self.owner)?;
        Ok((hold, self.close))
    }

    fn restore_files(ownership: &Path, grant: &Grant, source_sha256: &str) -> Result<UpdateFileOwnership, String> {
        if grant.receiver.launch.source_sha256 != source_sha256 {
            return Err("The saved update belongs to a different source executable.".into());
        }
        let owner = UpdateFileOwnership::new(ownership).map_err(problem)?;
        if let Some(reserved) = &grant.reserved {
            owner.reserve_for_updated_editor(reserved.clone()).map_err(problem)?;
        }
        Ok(owner)
    }
}

pub(super) fn path_exists(path: &Path) -> Result<bool, String> {
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(problem(error)),
        Ok(_) => Ok(true),
    }
}

/// Once a grant path exists, only recovery may take the writer lease, including when
/// the record is malformed. This check runs while the fresh receiver holds that lease.
pub(super) fn require_uncommitted(root: &Path) -> Result<(), String> {
    if SourceRecovery::pending(root)? {
        return Err("The prior update must be recovered before starting another editor.".into());
    }
    Ok(())
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Grant {
    schema: u32,
    receiver: Ready,
    launch_directory: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    path_digest: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    file_revision: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reserved: Option<UpdateDocumentReservation>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    keeps_new_document_default: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    live_file_protocol: bool,
}

#[derive(Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
struct CloseReceipt {
    schema: u32,
    grant_digest: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    profile_nonce: Option<String>,
}

fn grant_digest(grant: &Grant) -> Result<String, String> {
    Ok(blake3::hash(&bootstrap_frame(grant)?).to_hex().to_string())
}

fn close_receipt(grant: &Grant, profile: &DraftProfile) -> Result<CloseReceipt, String> {
    Ok(CloseReceipt { schema: grant.schema, grant_digest: grant_digest(grant)?, profile_nonce: profile.nonce().map(str::to_owned) })
}

// The target writer lease spans the close validation and any change of the current profile.
fn profile_for_restart(
    directory: &Path,
    grant: &Grant,
    digest: &str,
    user: &str,
    permit_new: impl FnOnce() -> Result<(), String>,
) -> Result<DraftProfile, String> {
    let profile = DraftProfile::current(directory, digest, grant.keeps_new_document_default)?;
    super::verify_private_directory(&profile.path(directory), user)?;
    let closed = profile.close_path(directory, CLOSE_NAME);
    if !path_exists(&closed)? {
        return Ok(profile);
    }
    if !grant.keeps_new_document_default || read_record::<CloseReceipt>(&closed)? != close_receipt(grant, &profile)? {
        return Err("the saved update has no matching close to start a fresh profile".into());
    }
    permit_new()?;
    DraftProfile::open_next(directory, digest, user)
}

fn verify_recovery_grant(directory: &Path, grant: &Grant, profile: &DraftProfile, launch: &Launch) -> Result<(), String> {
    let original = &grant.receiver.launch;
    if launch.recovery_grant.as_deref() != Some(profile.recovery_digest(&grant_digest(grant)?).as_str())
        || launch.nonce == original.nonce
        || launch.recovery_launcher_version.is_some()
        || launch.source_sha256 != original.source_sha256
        || launch.target_sha256 != original.target_sha256
        || launch.package_sha256 != original.package_sha256
        || launch.version != original.version
        || grant.launch_directory != directory_name(directory)?
        || path_exists(&profile.close_path(directory, CLOSE_NAME))?
    {
        return Err("the recovery launch does not match the active update and private profile".into());
    }
    Ok(())
}

/// Read the original decision after the recovered receiver takes the target writer lease.
/// Recovery uses its preserved autosaves and receives no document offer from the source.
pub(super) fn authorize_recovery(directory: &Path, launch: &Launch) -> Result<RecoveryGrant, String> {
    let root = directory.parent().ok_or("the update has no private transaction directory")?;
    let grant = read_grant(root)?;
    let digest = grant_digest(&grant)?;
    let profile = DraftProfile::current(directory, &digest, grant.keeps_new_document_default)?;
    verify_recovery_grant(directory, &grant, &profile, launch)?;
    if grant.reserved.is_some() {
        return document_grant(grant).map(RecoveryGrant::File);
    }
    let profile_path = profile.path(directory);
    let profile_digest = profile.recovery_digest(&digest);
    let files =
        if grant.live_file_protocol { super::live_document::FileOffers::new(&profile_path, profile_digest.clone()).reservations()? } else { Vec::new() };
    Ok(RecoveryGrant::NewDocuments { grant_digest: profile_digest, profile: profile_path, files })
}

/// A private reconnect route can be published and used only for the exact admitted draft generation.
pub(super) fn verify_live_draft(directory: &Path, ready: &Ready, expected_digest: Option<&str>) -> Result<bool, String> {
    let root = directory.parent().ok_or("the update has no private transaction directory")?;
    let grant = read_grant(root)?;
    if !grant.keeps_new_document_default {
        return Ok(false);
    }
    let digest = grant_digest(&grant)?;
    if expected_digest.is_some_and(|expected| expected != digest) {
        return Err("the running editor belongs to another update decision".into());
    }
    let profile = DraftProfile::current(directory, &digest, true)?;
    if ready.launch.recovery_grant.is_some() {
        verify_recovery_grant(directory, &grant, &profile, &ready.launch)?;
    } else if &grant.receiver != ready
        || grant.launch_directory != directory_name(directory)?
        || profile.nonce().is_some()
        || path_exists(&profile.close_path(directory, CLOSE_NAME))?
    {
        return Err("the running editor does not match the admitted draft profile".into());
    }
    Ok(true)
}

fn live_file_offers(directory: &Path, grant: &Grant) -> Result<super::live_document::FileOffers, String> {
    let digest = grant_digest(grant)?;
    let profile = DraftProfile::current(directory, &digest, true)?;
    Ok(super::live_document::FileOffers::new(&profile.path(directory), profile.recovery_digest(&digest)))
}

pub(super) fn verify_live_files(directory: &Path, ready: &Ready) -> Result<Option<super::live_document::FileOffers>, String> {
    let root = directory.parent().ok_or("the update has no private transaction directory")?;
    let grant = read_grant(root)?;
    if !grant.live_file_protocol {
        return Ok(None);
    }
    verify_live_draft(directory, ready, Some(&grant_digest(&grant)?))?;
    live_file_offers(directory, &grant).map(Some)
}

/// Called by the original or recovered target after a guarded, drained native window close. The process
/// still holds the profile writer lease, which prevents the source from acting on the receipt.
pub(super) fn record_native_close(directory: &Path, expected: &Ready) -> Result<(), String> {
    let root = directory.parent().ok_or("the update has no private transaction directory")?;
    if !path_exists(&root.join(GRANT_NAME))? {
        return Ok(());
    }
    let grant = read_grant(root)?;
    let profile = DraftProfile::current(directory, &grant_digest(&grant)?, grant.keeps_new_document_default)?;
    if expected.launch.recovery_grant.is_some() {
        verify_recovery_grant(directory, &grant, &profile, &expected.launch)?;
    } else if &grant.receiver != expected || grant.launch_directory != directory_name(directory)? || profile.nonce().is_some() {
        return Err("the closing editor does not match the durable writer grant".into());
    }
    let destination = profile.close_path(directory, CLOSE_NAME);
    match publish_once(&destination, &close_receipt(&grant, &profile)?)? {
        Publication::Published => Ok(()),
        Publication::Indeterminate(error) => Err(error),
    }
}

pub(super) fn idle_target_writer(root: &Path) -> Result<Option<File>, String> {
    let writer = match super::open_writer_lease(root, false) {
        Ok(writer) => writer,
        // Windows can report a sharing conflict before we can check the
        // byte-range lock. Either kind of contention requires another check.
        Err(error) if error.raw_os_error() == Some(winsafe::co::ERROR::SHARING_VIOLATION.raw() as i32) => return Ok(None),
        Err(error) => return Err(problem(error)),
    };
    match writer.try_lock() {
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(problem(error)),
        Ok(()) => Ok(Some(writer)),
    }
}

/// The original receiver has exited and no offer could have been sent. Keep the lease while
/// releasing the provisional scope. Any existing grant still needs ordinary durable recovery.
pub(super) fn release_unpublished(root: &Path, release: impl FnOnce()) -> Result<Option<ReleaseCheck>, String> {
    let Some(_writer) = idle_target_writer(root)? else { return Ok(Some(ReleaseCheck::Waiting)) };
    if SourceRecovery::pending(root)? {
        return Ok(None);
    }
    release();
    Ok(Some(ReleaseCheck::Released))
}

fn retire_if_drained(root: &Path, expected: &Grant) -> Result<ReleaseCheck, String> {
    let directory = root.join(&expected.launch_directory);
    let Some(_writer) = idle_target_writer(root)? else { return Ok(ReleaseCheck::Waiting) };
    let user = owner_only::current_user_sid().map_err(problem)?;
    super::verify_private_directory(&directory, &user)?;
    let grant_path = root.join(GRANT_NAME);
    let retired_path = directory.join(RETIRED_NAME);
    // A vanished active record is not a release. Check the same grant and profile close
    // whether this source is retiring it or another source has already done so.
    let active = path_exists(&grant_path)?;
    let actual = if active { read_grant(root)? } else { read_record(&retired_path)? };
    let digest = grant_digest(expected)?;
    if grant_digest(&actual)? != digest {
        return Err("the saved update differs from the current writer grant".into());
    }
    if !has_clean_close(&directory, &actual)? {
        return Ok(ReleaseCheck::RecoveryRequired);
    }
    if !active {
        return Ok(ReleaseCheck::Released);
    }
    if actual.keeps_new_document_default {
        return Ok(ReleaseCheck::ClosedDefault);
    }
    match rename_record_without_replace(&grant_path, &retired_path) {
        Ok(()) => Ok(ReleaseCheck::Released),
        Err(error)
            if matches!(
                error.raw_os_error(),
                Some(code) if code == winsafe::co::ERROR::SHARING_VIOLATION.raw() as i32 || code == winsafe::co::ERROR::LOCK_VIOLATION.raw() as i32
            ) =>
        {
            Ok(ReleaseCheck::Waiting)
        }
        Err(error) => Err(format!("could not retire the closed update writer grant: {error}")),
    }
}

fn has_clean_close(directory: &Path, grant: &Grant) -> Result<bool, String> {
    let profile = DraftProfile::current(directory, &grant_digest(grant)?, grant.keeps_new_document_default)?;
    let receipt = profile.close_path(directory, CLOSE_NAME);
    if !path_exists(&receipt)? {
        return Ok(false);
    }
    if read_record::<CloseReceipt>(&receipt)? != close_receipt(grant, &profile)? {
        return Err("the update close receipt does not match the current writer grant and profile".into());
    }
    Ok(true)
}

/// The caller holds the exclusive stable source and idle target writer leases.
pub(super) fn retire_superseded_close(root: &Path, user: &str, compatible: impl FnOnce(&Path, &Ready) -> Result<bool, String>) -> Result<(), String> {
    let grant = read_grant(root)?;
    if !grant.keeps_new_document_default {
        return Ok(());
    }
    let directory = root.join(&grant.launch_directory);
    super::verify_private_directory(&directory, user)?;
    if has_clean_close(&directory, &grant)? && compatible(&directory, &grant.receiver)? {
        move_without_replace(&root.join(GRANT_NAME), &directory.join(RETIRED_NAME))?;
    }
    Ok(())
}

#[derive(Debug)]
pub(super) enum Publication {
    Published,
    Indeterminate(String),
}

/// Keep this alive in the retained source until the admitted writer is recovered or drained.
/// An indeterminate publication keeps the original claims and installer hold and sends nothing.
#[must_use = "retain the installer and child ownership while the writer decision is live"]
pub(crate) struct AdmittedSource {
    child: StagedWindowsChild,
    ready: Ready,
    _install_hold: InstallHold,
    offer: Result<Option<PendingOffer>, String>,
    saved_source: Option<SavedUpdateDocument>,
}

#[derive(Clone, Copy)]
pub(crate) enum ReleaseCheck {
    Waiting,
    RecoveryRequired,
    ClosedDefault,
    Released,
}

/// The single permitted file offer, for the source's background transport worker.
pub(crate) struct PendingOffer {
    channel: ExplicitUpdateChannel,
    input: std::io::BufReader<std::process::ChildStdout>,
    output: std::process::ChildStdin,
    path: Option<String>,
    pub(crate) new_document_protocol: bool,
}

impl PendingOffer {
    pub(crate) fn send(&mut self) -> OfferOutcome {
        if let Some(path) = self.path.take() {
            return self.channel.offer(path, &mut self.output, &mut self.input);
        }
        let sent = self.output.write_all(&[OPEN_FOR_NEW_DOCUMENTS]).and_then(|()| self.output.flush()).map_err(problem);
        let confirmed = sent.and_then(|()| self.channel.await_recovered_new_document_route(&mut self.input));
        match confirmed {
            Ok(()) => OfferOutcome::Open,
            Err(error) => OfferOutcome::Indeterminate(error),
        }
    }

    pub(crate) fn serve_new_documents(mut self, requests: std::sync::mpsc::Receiver<UpdateNewDocumentRequest>, ctx: &egui::Context) {
        self.channel.send_new_documents(requests, &mut self.output, &mut self.input, ctx);
    }
}

impl AdmittedSource {
    /// Keep the tab on legacy Pending, refusal, and uncertain receipts.
    pub(crate) fn finish_offer(&mut self, app: &mut PhotocraftApp, outcome: &OfferOutcome) -> bool {
        if let Some(saved) = self.saved_source.take()
            && matches!(outcome, OfferOutcome::Open)
            && !app.close_opened_update_document(&saved)
        {
            app.report_update_source_tab_retained();
            return false;
        }
        true
    }

    pub(crate) fn version(&self) -> &str {
        &self.ready.launch.version
    }

    pub(crate) fn take_offer(&mut self) -> Result<Option<PendingOffer>, String> {
        match &mut self.offer {
            Ok(offer) => {
                if self.child.try_wait().map_err(problem)?.is_some() {
                    return Err("the admitted editor exited before the document offer".into());
                }
                Ok(offer.take())
            }
            Err(error) => Err(error.clone()),
        }
    }

    /// A live source must observe its original child exit as well as the durable close.
    pub(crate) fn try_release(&mut self, app: &mut PhotocraftApp) -> Result<ReleaseCheck, String> {
        if self.child.try_wait().map_err(problem)?.is_none() {
            return Ok(ReleaseCheck::Waiting);
        }
        if !app.retained_update_can_release() {
            app.update_new_document_route_unavailable();
            return Ok(ReleaseCheck::Waiting);
        }
        if self.offer.is_err() {
            app.update_new_document_route_unavailable();
            let root = self.child.directory().parent().ok_or("the update has no private transaction directory")?;
            if let Some(result) = release_unpublished(root, || app.release_retained_update_scope())? {
                return Ok(result);
            }
        }
        let release = self.recovery_grant().and_then(|grant| grant.try_release(app));
        if !matches!(release, Ok(ReleaseCheck::Released | ReleaseCheck::ClosedDefault)) {
            app.update_new_document_route_unavailable();
        }
        release
    }

    pub(crate) fn recovery_grant(&self) -> Result<RecoveredClose, String> {
        let directory = self.child.directory();
        let root = directory.parent().ok_or("the update has no private transaction directory")?;
        let grant = read_grant(root)?;
        if grant.receiver != self.ready || grant.launch_directory != directory_name(directory)? {
            return Err("the closing editor does not match the source's admitted writer".into());
        }
        Ok(RecoveredClose { root: root.to_path_buf(), grant })
    }
}

impl ReadySource {
    pub(crate) fn admit(mut self, app: &mut PhotocraftApp, request: ExplicitUpdateOpen, after_save: bool) -> Result<AdmittedSource, String> {
        let path = request.path().to_owned();
        if !is_native_update_document_path(&path) {
            return Err("choose an absolute PhotoCraft document path for the update".into());
        }
        if self.child.try_wait().map_err(problem)?.is_some() {
            return Err("the receiving editor exited before admission".into());
        }
        let directory = self.child.directory();
        let root = directory.parent().ok_or("the update has no private transaction directory")?;
        let launch_directory = directory_name(directory)?;
        confirm_target_writer(root)?;
        let (input, output) = self.pipes.take().ok_or("the verified update channel is unavailable")?;
        let selected = match &request {
            ExplicitUpdateOpen::File(path) => UpdateDocumentOffer::Unclaimed(path),
            ExplicitUpdateOpen::Saved(saved) => UpdateDocumentOffer::Saved(saved),
            ExplicitUpdateOpen::Save(_) => return Err("the document must finish saving before the offer".into()),
        };
        let publish_grant = |candidate: &photocraft_ui_egui::update_file_ownership::UpdateDocumentClaim| {
            let grant = Grant {
                schema: FILE_GRANT_SCHEMA,
                receiver: self.ready.clone(),
                launch_directory: launch_directory.into(),
                path_digest: Some(path_digest(&path)),
                file_revision: Some(candidate.handoff_revision()),
                reserved: Some(candidate.handoff_reservation().clone()),
                keeps_new_document_default: false,
                live_file_protocol: false,
            };
            publish(root, &grant)
        };
        let publication = if after_save {
            let UpdateDocumentOffer::Saved(saved) = selected else { return Err("the saved update offer has no receipt".into()) };
            app.admit_saved_document_after_update_save(&self.owner, saved, publish_grant)?
        } else {
            app.admit_update_document(self.owner.clone(), selected, publish_grant)?
        };
        self.child.retain_for_recovery();
        let offer = match publication {
            Publication::Published => {
                Ok(Some(PendingOffer { channel: self.channel, input, output, path: Some(path), new_document_protocol: self.new_document_protocol }))
            }
            Publication::Indeterminate(error) => Err(error),
        };
        let saved_source = match request {
            ExplicitUpdateOpen::Saved(saved) => Some(saved),
            ExplicitUpdateOpen::File(_) | ExplicitUpdateOpen::Save(_) => None,
        };
        Ok(AdmittedSource { child: self.child, ready: self.ready, _install_hold: self.install_hold, offer, saved_source })
    }

    pub(super) fn admit_new_documents(mut self, app: &mut PhotocraftApp) -> Result<AdmittedSource, String> {
        if !self.new_documents_only_protocol || self.child.try_wait().map_err(problem)?.is_some() {
            return Err("the verified editor cannot be used for new documents".into());
        }
        let directory = self.child.directory();
        let root = directory.parent().ok_or("the update has no private transaction directory")?;
        confirm_target_writer(root)?;
        let (input, output) = self.pipes.take().ok_or("the verified update channel is unavailable")?;
        let grant = Grant {
            schema: NEW_DOCUMENT_GRANT_SCHEMA,
            receiver: self.ready.clone(),
            launch_directory: directory_name(directory)?.into(),
            path_digest: None,
            file_revision: None,
            reserved: None,
            keeps_new_document_default: self.draft_reopen_protocol,
            live_file_protocol: self.live_file_protocol,
        };
        let publication = app.admit_new_document_editor(self.owner.clone(), || publish(root, &grant))?;
        self.child.retain_for_recovery();
        let offer = match publication {
            Publication::Published => Ok(Some(PendingOffer { channel: self.channel, input, output, path: None, new_document_protocol: true })),
            Publication::Indeterminate(error) => Err(error),
        };
        Ok(AdmittedSource { child: self.child, ready: self.ready, _install_hold: self.install_hold, offer, saved_source: None })
    }
}

fn publish(root: &Path, grant: &Grant) -> Result<Publication, String> {
    publish_once(&root.join(GRANT_NAME), grant)
}

pub(super) fn publish_once(destination: &Path, record: &impl Serialize) -> Result<Publication, String> {
    publish_bytes_once(destination, &bootstrap_frame(record)?)
}

pub(super) fn publish_bytes_once(destination: &Path, bytes: &[u8]) -> Result<Publication, String> {
    let parent = destination.parent().ok_or("the update record has no private transaction directory")?;
    let mut staged = tempfile::NamedTempFile::new_in(parent).map_err(problem)?;
    staged.write_all(bytes).map_err(problem)?;
    staged.as_file().sync_all().map_err(problem)?;
    let staged = staged.into_temp_path();
    // Keep source ownership on any ambiguous failure after requesting publication. The
    // durable path is never replaced, and neither a partial write nor a conflict can send.
    Ok(match move_without_replace(&staged, destination) {
        Ok(()) => Publication::Published,
        Err(error) => Publication::Indeterminate(format!("PhotoCraft could not confirm the update record: {error}")),
    })
}

pub(super) fn move_without_replace(from: &Path, to: &Path) -> Result<(), String> {
    rename_record_without_replace(from, to).map_err(problem)
}

fn rename_record_without_replace(from: &Path, to: &Path) -> io::Result<()> {
    let from = from.to_str().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "the update record staging path is not Unicode"))?;
    let to = to.to_str().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "the update record path is not Unicode"))?;
    winsafe::MoveFileEx(from, Some(to), winsafe::co::MOVEFILE::WRITE_THROUGH).map_err(|error| io::Error::from_raw_os_error(error.raw() as i32))
}

pub(super) fn authorize_offer(directory: &Path, expected: &Ready, path: &str) -> Result<GrantedDocument, String> {
    let root = directory.parent().ok_or("the update has no private transaction directory")?;
    let grant = read_grant(root)?;
    if &grant.receiver != expected || grant.launch_directory != directory_name(directory)? || grant.path_digest.as_ref() != Some(&path_digest(path)) {
        return Err("the persisted update writer grant does not match this document offer".into());
    }
    document_grant(grant)
}

pub(super) fn authorize_new_documents(directory: &Path, expected: &Ready) -> Result<String, String> {
    let root = directory.parent().ok_or("the update has no private transaction directory")?;
    let grant = read_grant(root)?;
    if &grant.receiver != expected || grant.launch_directory != directory_name(directory)? || grant.reserved.is_some() {
        return Err("the persisted update grant does not authorize a new document editor".into());
    }
    grant_digest(&grant)
}

fn document_grant(grant: Grant) -> Result<GrantedDocument, String> {
    let grant_digest = grant_digest(&grant)?;
    let revision = grant.file_revision.ok_or("the update grant has no file revision")?;
    let reservation = grant.reserved.ok_or("the update grant has no file reservation")?;
    Ok(GrantedDocument { grant_digest, revision, reservation })
}

fn read_grant(root: &Path) -> Result<Grant, String> {
    let grant: Grant = read_record(&root.join(GRANT_NAME))?;
    let launch = &grant.receiver.launch;
    let valid_scope = match (grant.schema, &grant.path_digest, &grant.file_revision, &grant.reserved) {
        (FILE_GRANT_SCHEMA, Some(path), Some(revision), Some(reserved)) => {
            lower_hex(path) && lower_hex(revision) && reserved.is_valid() && !grant.keeps_new_document_default
        }
        (NEW_DOCUMENT_GRANT_SCHEMA, None, None, None) => true,
        _ => false,
    };
    if !valid_scope
        || (grant.live_file_protocol && !grant.keeps_new_document_default)
        || launch.recovery_grant.is_some()
        || launch.recovery_launcher_version.is_some()
        || ![&launch.nonce, &launch.source_sha256, &launch.target_sha256, &launch.package_sha256].into_iter().all(|value| lower_hex(value))
        || craft_update::parse_version(&launch.version).is_none_or(|version| !version.pre.is_empty())
        || launch.source_pid == 0
        || launch.source_pid == grant.receiver.target_pid
        || grant.receiver.target_pid == 0
        || launch.source_created == 0
        || grant.receiver.target_created < launch.source_created
    {
        return Err("the persisted update writer grant is invalid or unsupported".into());
    }
    let prefix = format!(".standby-{}-", &launch.nonce[..32]);
    let suffix = grant.launch_directory.strip_prefix(&prefix).ok_or("the update grant names the wrong private launch directory")?;
    if suffix.is_empty() || !suffix.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return Err("the update grant does not name an ordinary launch directory".into());
    }
    Ok(grant)
}

pub(super) fn read_record<T: DeserializeOwned>(path: &Path) -> Result<T, String> {
    let file = pinned_regular_file(path)?;
    let mut input = std::io::BufReader::new(file.take((super::MAX_BOOTSTRAP_BYTES + 1) as u64));
    let record = super::read_bootstrap(&mut input)?;
    let mut trailing = [0];
    if input.read(&mut trailing).map_err(problem)? != 0 {
        return Err("the update record has trailing data".into());
    }
    Ok(record)
}

pub(super) fn directory_name(directory: &Path) -> Result<&str, String> {
    directory.file_name().and_then(std::ffi::OsStr::to_str).ok_or_else(|| "the update launch directory cannot be identified".into())
}

fn path_digest(path: &str) -> String {
    blake3::hash(path.as_bytes()).to_hex().to_string()
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::windows::fs::OpenOptionsExt as _;

    use super::*;

    #[test]
    fn a_failed_publication_releases_only_when_the_writer_is_gone_and_the_grant_is_absent() {
        let root = tempfile::tempdir().unwrap();
        let writer = super::super::acquire_target_writer(root.path()).unwrap();
        assert!(matches!(release_unpublished(root.path(), || panic!("the receiver still holds the lease")), Ok(Some(ReleaseCheck::Waiting))));
        drop(writer);

        let lease_file = root.path().join(super::super::TARGET_WRITER_NAME);
        let exclusive = fs::OpenOptions::new().read(true).write(true).share_mode(0).open(&lease_file).unwrap();
        assert!(matches!(release_unpublished(root.path(), || panic!("the lease cannot be observed")), Ok(Some(ReleaseCheck::Waiting))));
        drop(exclusive);

        fs::write(&lease_file, b"corrupt lease").unwrap();
        assert!(release_unpublished(root.path(), || panic!("the lease must be valid")).is_err());
        fs::write(&lease_file, []).unwrap();

        let grant = root.path().join(GRANT_NAME);
        fs::write(&grant, b"unverified grant").unwrap();
        assert!(matches!(release_unpublished(root.path(), || panic!("the grant still exists")), Ok(None)));
        fs::remove_file(grant).unwrap();

        let mut released = false;
        let result = release_unpublished(root.path(), || {
            assert!(idle_target_writer(root.path()).unwrap().is_none(), "release must keep the writer lease held");
            released = true;
        });
        assert!(matches!(result, Ok(Some(ReleaseCheck::Released))) && released);
    }

    #[test]
    fn a_clean_draft_default_reopens_empty_but_an_interruption_preserves_the_current_profile() {
        let root = tempfile::tempdir().unwrap();
        let nonce = "12".repeat(32);
        let launch_directory = format!(".standby-{}-receiver", &nonce[..32]);
        let directory = root.path().join(&launch_directory);
        let user = owner_only::current_user_sid().unwrap();
        owner_only::create_private_dir(&directory, &user).unwrap();
        owner_only::create_private_dir(&directory.join("profile"), &user).unwrap();
        owner_only::create_private_dir(&root.path().join("ownership"), &user).unwrap();
        let writer = super::super::acquire_target_writer(root.path()).unwrap();
        let ready = Ready {
            launch: Launch {
                nonce,
                source_pid: 100,
                source_created: 10,
                source_sha256: "23".repeat(32),
                package_sha256: "34".repeat(32),
                target_sha256: "45".repeat(32),
                version: "1.2.3".into(),
                recovery_grant: None,
                recovery_launcher_version: None,
            },
            target_pid: 200,
            target_created: 20,
        };
        let grant = Grant {
            schema: NEW_DOCUMENT_GRANT_SCHEMA,
            receiver: ready.clone(),
            launch_directory,
            path_digest: None,
            file_revision: None,
            reserved: None,
            keeps_new_document_default: true,
            live_file_protocol: false,
        };
        assert!(matches!(publish(root.path(), &grant), Ok(Publication::Published)));
        let digest = grant_digest(&grant).unwrap();
        assert_eq!(verify_live_draft(&directory, &ready, Some(&digest)), Ok(true));
        assert!(verify_live_draft(&directory, &ready, Some("another update decision")).is_err());
        let old_data = directory.join("profile").join("fixture-old-tabs");
        fs::write(&old_data, b"older closed-session data").unwrap();
        record_native_close(&directory, &ready).unwrap();
        assert!(matches!(retire_if_drained(root.path(), &grant), Ok(ReleaseCheck::Waiting)));
        drop(writer);
        assert!(matches!(retire_if_drained(root.path(), &grant), Ok(ReleaseCheck::ClosedDefault)));
        assert!(SourceRecovery::load_grant(root.path(), || Ok(ready.launch.source_sha256.clone()), &user).unwrap().is_some());
        let idle = idle_target_writer(root.path()).unwrap().unwrap();
        assert!(profile_for_restart(&directory, &grant, &digest, &user, || Err("policy refused".into())).is_err());
        let new = profile_for_restart(&directory, &grant, &digest, &user, || Ok(())).unwrap();
        assert_eq!(fs::read(&old_data).unwrap(), b"older closed-session data");
        assert!(fs::read_dir(new.path(&directory)).unwrap().next().is_none());
        drop(idle);

        assert_interrupted_draft_recovers_current_profile(root.path(), &directory, &user, &grant, &digest, &new);
    }

    fn assert_interrupted_draft_recovers_current_profile(root: &Path, directory: &Path, user: &str, grant: &Grant, digest: &str, new: &DraftProfile) {
        let ready = &grant.receiver;
        let mut recovered = ready.clone();
        recovered.launch.nonce = "ab".repeat(32);
        recovered.launch.recovery_grant = Some(digest.to_owned());
        assert!(authorize_recovery(directory, &recovered.launch).is_err(), "the old profile cannot be reattached");
        assert!(verify_live_draft(directory, &recovered, Some(digest)).is_err());
        assert!(verify_live_draft(directory, ready, Some(digest)).is_err());
        recovered.launch.recovery_grant = Some(new.recovery_digest(digest));
        assert_eq!(verify_live_draft(directory, &recovered, Some(digest)), Ok(true));
        let recovery = authorize_recovery(directory, &recovered.launch).unwrap();
        assert!(matches!(recovery, RecoveryGrant::NewDocuments { profile, .. } if profile == new.path(directory)));
        assert!(record_native_close(directory, ready).is_err());
        assert!(matches!(retire_if_drained(root, grant), Ok(ReleaseCheck::RecoveryRequired)));
        let new_data = new.path(directory).join("current-draft");
        fs::write(&new_data, b"new durable editing").unwrap();
        let idle = idle_target_writer(root).unwrap().unwrap();
        let interrupted = profile_for_restart(directory, grant, digest, user, || panic!("an interruption never starts a fresh profile")).unwrap();
        assert_eq!(interrupted.nonce(), new.nonce());
        assert_eq!(fs::read(&new_data).unwrap(), b"new durable editing");
        drop(idle);
        let writer = idle_target_writer(root).unwrap().unwrap();
        record_native_close(directory, &recovered).unwrap();
        drop(writer);
        assert!(matches!(retire_if_drained(root, grant), Ok(ReleaseCheck::ClosedDefault)));
        let idle = idle_target_writer(root).unwrap().unwrap();
        let next = profile_for_restart(directory, grant, digest, user, || Ok(())).unwrap();
        drop(idle);
        assert_ne!(next.nonce(), new.nonce());
        assert!(fs::read_dir(next.path(directory)).unwrap().next().is_none());
        assert_eq!(fs::read(&new_data).unwrap(), b"new durable editing");
        assert!(authorize_recovery(directory, &recovered.launch).is_err());
        assert!(verify_live_draft(directory, &recovered, Some(digest)).is_err());

        assert_latest_draft_can_retire(root, directory, user, ready, digest, recovered, next.recovery_digest(digest));
        assert_eq!(fs::read(&new_data).unwrap(), b"new durable editing");
    }

    fn assert_latest_draft_can_retire(root: &Path, directory: &Path, user: &str, ready: &Ready, digest: &str, mut recovered: Ready, next_digest: String) {
        let _idle = idle_target_writer(root).unwrap().unwrap();
        retire_superseded_close(root, user, |_, _| panic!("the previous profile's close cannot retire an open generation")).unwrap();
        assert!(path_exists(&root.join(GRANT_NAME)).unwrap());
        recovered.launch.nonce = "ac".repeat(32);
        recovered.launch.recovery_grant = Some(next_digest);
        record_native_close(directory, &recovered).unwrap();
        retire_superseded_close(root, user, |_, _| Ok(false)).unwrap();
        assert!(path_exists(&root.join(GRANT_NAME)).unwrap());
        retire_superseded_close(root, user, |target, original| {
            assert_eq!(target, directory);
            assert!(original == ready);
            Ok(true)
        })
        .unwrap();
        assert!(!path_exists(&root.join(GRANT_NAME)).unwrap());
        let retired: Grant = read_record(&directory.join(RETIRED_NAME)).unwrap();
        assert_eq!(grant_digest(&retired).unwrap(), digest);
    }

    #[test]
    fn a_new_document_grant_reopens_only_its_own_profile_without_a_source_file() {
        let root = tempfile::tempdir().unwrap();
        let nonce = "12".repeat(32);
        let launch_directory = format!(".standby-{}-receiver", &nonce[..32]);
        let directory = root.path().join(&launch_directory);
        let user = owner_only::current_user_sid().unwrap();
        owner_only::create_private_dir(&directory, &user).unwrap();
        let writer = super::super::acquire_target_writer(root.path()).unwrap();
        let ready = Ready {
            launch: Launch {
                nonce,
                source_pid: 100,
                source_created: 10,
                source_sha256: "23".repeat(32),
                package_sha256: "34".repeat(32),
                target_sha256: "45".repeat(32),
                version: "1.2.3".into(),
                recovery_grant: None,
                recovery_launcher_version: None,
            },
            target_pid: 200,
            target_created: 20,
        };
        let mut grant = Grant {
            schema: NEW_DOCUMENT_GRANT_SCHEMA,
            receiver: ready.clone(),
            launch_directory,
            path_digest: None,
            file_revision: None,
            reserved: None,
            keeps_new_document_default: false,
            live_file_protocol: false,
        };
        assert!(authorize_new_documents(&directory, &ready).is_err());
        assert!(matches!(publish(root.path(), &grant), Ok(Publication::Published)));
        let digest = authorize_new_documents(&directory, &ready).unwrap();
        assert!(authorize_offer(&directory, &ready, r"C:\fixtures\old.pcraft").is_err());
        let mut other = ready.clone();
        other.target_created += 1;
        assert!(authorize_new_documents(&directory, &other).is_err());

        other.launch.nonce = "ab".repeat(32);
        other.launch.recovery_grant = Some(digest.clone());
        assert!(matches!(authorize_recovery(&directory, &other.launch), Ok(RecoveryGrant::NewDocuments { grant_digest, .. }) if grant_digest == digest));
        other.launch.target_sha256 = "ff".repeat(32);
        assert!(authorize_recovery(&directory, &other.launch).is_err());
        record_native_close(&directory, &ready).unwrap();
        assert!(matches!(retire_if_drained(root.path(), &grant), Ok(ReleaseCheck::Waiting)));
        drop(writer);
        assert!(matches!(retire_if_drained(root.path(), &grant), Ok(ReleaseCheck::Released)));

        grant.path_digest = Some("fe".repeat(32));
        assert!(matches!(publish(root.path(), &grant), Ok(Publication::Published)));
        assert!(authorize_new_documents(&directory, &ready).is_err(), "a partial file reservation is invalid");
        grant.path_digest = None;
        grant.schema = FILE_GRANT_SCHEMA;
        fs::write(root.path().join(GRANT_NAME), bootstrap_frame(&grant).unwrap()).unwrap();
        assert!(authorize_new_documents(&directory, &ready).is_err(), "a legacy grant missing its file fields must not admit an editor");
    }

    #[test]
    fn published_grants_only_authorize_the_matching_receiver_and_document() {
        let root = tempfile::tempdir().unwrap();
        let launch_directory = format!(".standby-{}-receiver", "12".repeat(16));
        let directory = root.path().join(&launch_directory);
        let user = owner_only::current_user_sid().unwrap();
        owner_only::create_private_dir(&directory, &user).unwrap();
        let writer = super::super::acquire_target_writer(root.path()).unwrap();
        let path = r"C:\fixtures\ordinary.pcraft";
        let selected = root.path().join("ordinary.pcraft");
        fs::write(&selected, b"selected document").unwrap();
        let owner = UpdateFileOwnership::new(root.path()).unwrap();
        let claim = owner.claim_document(selected.to_str().unwrap()).unwrap();
        let mut ready = Ready {
            launch: Launch {
                nonce: "12".repeat(32),
                source_pid: 100,
                source_created: 10,
                source_sha256: "23".repeat(32),
                package_sha256: "34".repeat(32),
                target_sha256: "45".repeat(32),
                version: "1.2.3".into(),
                recovery_grant: None,
                recovery_launcher_version: None,
            },
            target_pid: 200,
            target_created: 20,
        };
        let grant = Grant {
            schema: FILE_GRANT_SCHEMA,
            receiver: ready.clone(),
            launch_directory,
            path_digest: Some(path_digest(path)),
            file_revision: Some("56".repeat(32)),
            reserved: Some(claim.handoff_reservation().clone()),
            keeps_new_document_default: false,
            live_file_protocol: false,
        };
        assert!(authorize_offer(&directory, &ready, path).is_err());
        assert!(matches!(publish(root.path(), &grant), Ok(Publication::Published)));
        assert_eq!(
            authorize_offer(&directory, &ready, path).unwrap(),
            GrantedDocument {
                grant_digest: grant_digest(&grant).unwrap(),
                revision: grant.file_revision.clone().unwrap(),
                reservation: grant.reserved.clone().unwrap(),
            }
        );
        assert!(matches!(publish(root.path(), &grant), Ok(Publication::Indeterminate(_))));
        assert!(authorize_offer(&directory, &ready, r"C:\fixtures\separate.pcraft").is_err());
        ready.target_created += 1;
        assert!(authorize_offer(&directory, &ready, path).is_err());
        drop(claim);
        assert!(SourceRecovery::restore_files(root.path(), &read_grant(root.path()).unwrap(), &"ff".repeat(32)).is_err());
        let restored = SourceRecovery::restore_files(root.path(), &read_grant(root.path()).unwrap(), &ready.launch.source_sha256).unwrap();
        assert!(matches!(restored.claim_document(selected.to_str().unwrap()), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock));

        let mut recovery = grant.receiver.launch.clone();
        recovery.recovery_grant = Some(grant_digest(&grant).unwrap());
        assert!(authorize_recovery(&directory, &recovery).is_err(), "a restart requires a fresh readiness nonce");
        recovery.nonce = "ab".repeat(32);
        assert!(authorize_recovery(&directory, &recovery).is_ok());
        recovery.target_sha256 = "cd".repeat(32);
        assert!(authorize_recovery(&directory, &recovery).is_err());
        recovery.target_sha256 = grant.receiver.launch.target_sha256.clone();

        assert!(matches!(retire_if_drained(root.path(), &grant), Ok(ReleaseCheck::Waiting)));
        assert!(record_native_close(&directory, &ready).is_err());
        let recovered = Ready { launch: recovery, target_pid: 300, target_created: 30 };
        record_native_close(&directory, &recovered).unwrap();
        assert!(authorize_recovery(&directory, &recovered.launch).is_err(), "a closed receiver cannot restart its profile");
        assert!(matches!(retire_if_drained(root.path(), &grant), Ok(ReleaseCheck::Waiting)), "the live target still holds its lease");
        drop(writer);
        let close_path = directory.join(CLOSE_NAME);
        let mismatched = CloseReceipt { schema: FILE_GRANT_SCHEMA, grant_digest: "00".repeat(32), profile_nonce: None };
        fs::write(&close_path, bootstrap_frame(&mismatched).unwrap()).unwrap();
        assert!(retire_if_drained(root.path(), &grant).is_err());
        assert!(root.path().join(GRANT_NAME).is_file());
        let profile = DraftProfile::current(&directory, &grant_digest(&grant).unwrap(), false).unwrap();
        fs::write(&close_path, bootstrap_frame(&close_receipt(&grant, &profile).unwrap()).unwrap()).unwrap();
        let grant_path = root.path().join(GRANT_NAME);
        let reader = pinned_regular_file(&grant_path).unwrap();
        assert!(matches!(retire_if_drained(root.path(), &grant), Ok(ReleaseCheck::Waiting)));
        assert!(grant_path.is_file());
        drop(reader);

        assert!(SourceRecovery::load_grant(root.path(), || panic!("an authentic closed grant needs no source digest check"), &user).unwrap().is_none());
        assert!(!grant_path.exists());
        let retired = directory.join(RETIRED_NAME);
        assert!(retired.is_file());
        assert!(matches!(retire_if_drained(root.path(), &grant), Ok(ReleaseCheck::Released)));
        fs::write(retired, b"invalid retired grant").unwrap();
        assert!(retire_if_drained(root.path(), &grant).is_err());
    }
}

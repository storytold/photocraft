//! Durable authority for the one document offer. The path is sent only by the admitted source.

use std::ffi::OsStr;
use std::fs::{File, TryLockError};
use std::io::{BufReader, Read as _, Write as _};
use std::path::{Path, PathBuf};

use craft::platform::owner_only;
use craft_update::{Stop, http::sha256_file, self_update::StagedWindowsChild, updater::InstallHold};
use photocraft_ui_egui::file_open::is_native_update_document_path;
use photocraft_ui_egui::update_file_ownership::UpdateDocumentReservation;
use photocraft_ui_egui::update_receiver::{GrantedDocument, OfferOutcome};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use super::{
    ExplicitUpdateChannel, Launch, PhotocraftApp, Ready, ReadySource, UpdateFileOwnership, bootstrap_frame, confirm_target_writer, lower_hex,
    pinned_regular_file, problem,
};

pub(super) const GRANT_NAME: &str = "explicit-open-grant.json";
const SCHEMA: u32 = 1;
const CLOSE_NAME: &str = "explicit-open-close.json";
const RETIRED_NAME: &str = "explicit-open-grant.closed.json";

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
    pub(crate) confirmation: Result<(), String>,
}

impl RecoveredClose {
    pub(crate) fn try_release(&self, app: &mut PhotocraftApp) -> Result<ReleaseCheck, String> {
        if !app.retained_update_can_release() {
            return Ok(ReleaseCheck::Waiting);
        }
        let result = retire_if_drained(&self.root, &self.grant)?;
        if matches!(result, ReleaseCheck::Released) {
            app.release_retained_update_scope();
        }
        Ok(result)
    }

    /// Reopen the original profile without offering a document. The child independently
    /// authenticates this launch and acquires its writer lease before acknowledging readiness.
    pub(crate) fn reopen(&self, stop: &Stop) -> Result<ReopenedChild, String> {
        stop.check()?;
        let directory = self.root.join(&self.grant.launch_directory);
        let user = owner_only::current_user_sid().map_err(problem)?;
        for path in [&self.root, &directory, &directory.join("profile")] {
            super::verify_private_directory(path, &user)?;
        }
        let probe = super::writer_handle(&self.root, false)?;
        probe.try_lock().map_err(|error| error.to_string())?;
        let current = read_grant(&self.root)?;
        if close_receipt(&current)? != close_receipt(&self.grant)? || path_exists(&directory.join(CLOSE_NAME))? {
            return Err("the saved update changed or already closed".into());
        }
        let source = std::env::current_exe().map_err(problem)?;
        let _pin = pinned_regular_file(&source)?;
        let source_sha256 = sha256_file(&source)?;
        let process = winsafe::HPROCESS::GetCurrentProcess();
        let launch = Launch {
            nonce: photocraft_automation::security::generate_token().map_err(|error| error.to_string())?,
            source_pid: std::process::id(),
            source_created: super::creation_time(&process)?,
            source_sha256,
            package_sha256: current.receiver.launch.package_sha256.clone(),
            target_sha256: current.receiver.launch.target_sha256.clone(),
            version: current.receiver.launch.version.clone(),
            recovery_grant: Some(close_receipt(&current)?.grant_digest),
        };
        verify_recovery_grant(&directory, &current, &launch)?;
        let image = directory.join(format!("{}.exe", photocraft_ui_egui::UPDATE_APP.id));
        // The receiver must acquire this same lock. If another writer took it first, the
        // bootstrap refuses without opening the profile.
        drop(probe);
        let mut child =
            StagedWindowsChild::restart_isolated(&self.root, &image, &launch.target_sha256, OsStr::new(super::SWITCH), stop, super::verify_capability)?;
        // A delayed child can still take the writer lease after the readiness timeout.
        // Give the source its process handle even if it cannot confirm the startup.
        child.retain_for_recovery();
        let confirmation = (|| {
            let (output, input) = child.take_pipes().ok_or("the reopened editor has no startup pipes")?;
            let _ = super::await_ready(&mut child, &launch, BufReader::new(input), output, stop)?;
            confirm_target_writer(&self.root)?;
            if child.try_wait().map_err(problem)?.is_some() {
                return Err("the reopened editor exited before it could restore its work".into());
            }
            Ok(())
        })();
        Ok(ReopenedChild { child, confirmation })
    }
}

impl SourceRecovery {
    /// Suppress ordinary updater completion while the broker starts a retained editor.
    /// The grant is authenticated again after joining the editor activity registry.
    pub(crate) fn pending(root: &Path) -> Result<bool, String> {
        path_exists(&root.join(GRANT_NAME))
    }

    /// Recover A's exclusion even when B is no longer alive, so its unsaved recovery can be
    /// handled before an ordinary open or save takes that file. Missing state has no effect.
    pub(crate) fn load(root: &Path) -> Result<Option<Self>, String> {
        if !Self::pending(root)? {
            return Ok(None);
        }
        let user = owner_only::current_user_sid().map_err(problem)?;
        super::verify_private_directory(root, &user)?;
        let grant = read_grant(root)?;
        let image = std::env::current_exe().map_err(problem)?;
        let _image_pin = pinned_regular_file(&image)?;
        let source_sha256 = craft_update::http::sha256_file(&image)?;
        let ownership = root.join("ownership");
        super::verify_private_directory(&ownership, &user)?;
        let owner = Self::restore_files(&ownership, &grant, &source_sha256)?;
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
        owner.reserve_for_updated_editor(grant.reserved.clone()).map_err(problem)?;
        Ok(owner)
    }
}

fn path_exists(path: &Path) -> Result<bool, String> {
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(problem(error)),
        Ok(_) => Ok(true),
    }
}

/// Once a grant path exists, only recovery may take the writer lease, including when
/// the record is malformed. This check runs while the fresh receiver holds that lease.
pub(super) fn require_uncommitted(root: &Path) -> Result<(), String> {
    if path_exists(&root.join(GRANT_NAME))? {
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
    path_digest: String,
    file_revision: String,
    reserved: UpdateDocumentReservation,
}

#[derive(Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
struct CloseReceipt {
    schema: u32,
    grant_digest: String,
}

fn close_receipt(grant: &Grant) -> Result<CloseReceipt, String> {
    Ok(CloseReceipt { schema: SCHEMA, grant_digest: blake3::hash(&bootstrap_frame(grant)?).to_hex().to_string() })
}

fn verify_recovery_grant(directory: &Path, grant: &Grant, launch: &Launch) -> Result<(), String> {
    let original = &grant.receiver.launch;
    if launch.recovery_grant.as_deref() != Some(close_receipt(grant)?.grant_digest.as_str())
        || launch.nonce == original.nonce
        || launch.source_sha256 != original.source_sha256
        || launch.target_sha256 != original.target_sha256
        || launch.package_sha256 != original.package_sha256
        || launch.version != original.version
        || grant.launch_directory != directory_name(directory)?
        || path_exists(&directory.join(CLOSE_NAME))?
    {
        return Err("the recovery launch does not match the active update and private profile".into());
    }
    Ok(())
}

/// Read the original decision after the recovered receiver takes the target writer lease.
/// Recovery uses its preserved autosaves and receives no document offer from the source.
pub(super) fn authorize_recovery(directory: &Path, launch: &Launch) -> Result<GrantedDocument, String> {
    let root = directory.parent().ok_or("the update has no private transaction directory")?;
    let grant = read_grant(root)?;
    verify_recovery_grant(directory, &grant, launch)?;
    Ok(GrantedDocument { grant_digest: close_receipt(&grant)?.grant_digest, revision: grant.file_revision, reservation: grant.reserved })
}

/// Called by the original or recovered target after a guarded, drained native window close. The process
/// still holds the profile writer lease, which prevents the source from acting on the receipt.
pub(super) fn record_native_close(directory: &Path, expected: &Ready) -> Result<(), String> {
    let root = directory.parent().ok_or("the update has no private transaction directory")?;
    if !path_exists(&root.join(GRANT_NAME))? {
        return Ok(());
    }
    let grant = read_grant(root)?;
    if expected.launch.recovery_grant.is_some() {
        verify_recovery_grant(directory, &grant, &expected.launch)?;
    } else if &grant.receiver != expected || grant.launch_directory != directory_name(directory)? {
        return Err("the closing editor does not match the durable writer grant".into());
    }
    let destination = directory.join(CLOSE_NAME);
    match publish_once(&destination, &close_receipt(&grant)?)? {
        Publication::Published => Ok(()),
        Publication::Indeterminate(error) => Err(error),
    }
}

fn idle_target_writer(root: &Path) -> Result<Option<File>, String> {
    let writer = super::writer_handle(root, false)?;
    match writer.try_lock() {
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(problem(error)),
        Ok(()) => Ok(Some(writer)),
    }
}

/// The original receiver has exited and no offer could have been sent. Keep the lease while
/// releasing the provisional scope. Any existing grant still needs ordinary durable recovery.
fn release_unpublished(root: &Path, release: impl FnOnce()) -> Result<Option<ReleaseCheck>, String> {
    let Some(_writer) = idle_target_writer(root)? else { return Ok(Some(ReleaseCheck::Waiting)) };
    if path_exists(&root.join(GRANT_NAME))? {
        return Ok(None);
    }
    release();
    Ok(Some(ReleaseCheck::Released))
}

fn retire_if_drained(root: &Path, expected: &Grant) -> Result<ReleaseCheck, String> {
    let directory = root.join(&expected.launch_directory);
    let receipt = directory.join(CLOSE_NAME);
    let Some(_writer) = idle_target_writer(root)? else { return Ok(ReleaseCheck::Waiting) };
    if !path_exists(&receipt)? {
        return Ok(ReleaseCheck::RecoveryRequired);
    }
    let user = owner_only::current_user_sid().map_err(problem)?;
    super::verify_private_directory(&directory, &user)?;
    // Re-read under the lease. A previous participant may already have retired this grant.
    let actual = read_grant(root)?;
    let expected = close_receipt(expected)?;
    if close_receipt(&actual)? != expected || read_record::<CloseReceipt>(&receipt)? != expected {
        return Err("the update close receipt does not match the current writer grant".into());
    }
    move_without_replace(&root.join(GRANT_NAME), &directory.join(RETIRED_NAME))
        .map_err(|error| format!("could not retire the closed update writer grant: {error}"))?;
    Ok(ReleaseCheck::Released)
}

#[derive(Debug)]
enum Publication {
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
}

#[derive(Clone, Copy)]
pub(crate) enum ReleaseCheck {
    Waiting,
    RecoveryRequired,
    Released,
}

/// The single permitted file offer, for the source's background transport worker.
pub(crate) struct PendingOffer {
    channel: ExplicitUpdateChannel,
    input: std::io::BufReader<std::process::ChildStdout>,
    output: std::process::ChildStdin,
    path: String,
}

impl PendingOffer {
    pub(crate) fn send(mut self) -> OfferOutcome {
        self.channel.offer(self.path, &mut self.output, &mut self.input)
    }
}

impl AdmittedSource {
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
        if self.child.try_wait().map_err(problem)?.is_none() || !app.retained_update_can_release() {
            return Ok(ReleaseCheck::Waiting);
        }
        if self.offer.is_err() {
            let root = self.child.directory().parent().ok_or("the update has no private transaction directory")?;
            if let Some(result) = release_unpublished(root, || app.release_retained_update_scope())? {
                return Ok(result);
            }
        }
        self.recovery_grant()?.try_release(app)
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
    pub(crate) fn admit(mut self, app: &mut PhotocraftApp, path: String) -> Result<AdmittedSource, String> {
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
        // A separate registry must try the OS locks after the source's live tabs have acquired
        // their claims. Reusing the source registry would re-enter its own document leases.
        let probe = UpdateFileOwnership::new(&root.join("ownership")).map_err(problem)?;
        let publication = app.admit_update_file_ownership(self.owner.clone(), || {
            let candidate = probe.claim_document(&path).map_err(problem)?;
            let grant = Grant {
                schema: SCHEMA,
                receiver: self.ready.clone(),
                launch_directory: launch_directory.into(),
                path_digest: path_digest(&path),
                file_revision: candidate.handoff_revision(),
                reserved: candidate.handoff_reservation().clone(),
            };
            self.owner.reserve_for_updated_editor(grant.reserved.clone()).map_err(problem)?;
            publish(root, &grant)
        })?;
        self.child.retain_for_recovery();
        let offer = match publication {
            Publication::Published => Ok(Some(PendingOffer { channel: self.channel, input: self.input, output: self.output, path })),
            Publication::Indeterminate(error) => Err(error),
        };
        Ok(AdmittedSource { child: self.child, ready: self.ready, _install_hold: self.install_hold, offer })
    }
}

fn publish(root: &Path, grant: &Grant) -> Result<Publication, String> {
    publish_once(&root.join(GRANT_NAME), grant)
}

fn publish_once(destination: &Path, record: &impl Serialize) -> Result<Publication, String> {
    let frame = bootstrap_frame(record)?;
    let parent = destination.parent().ok_or("the update record has no private transaction directory")?;
    let mut staged = tempfile::NamedTempFile::new_in(parent).map_err(problem)?;
    staged.write_all(&frame).map_err(problem)?;
    staged.as_file().sync_all().map_err(problem)?;
    let staged = staged.into_temp_path();
    // Keep source ownership on any ambiguous failure after requesting publication. The
    // durable path is never replaced, and neither a partial write nor a conflict can send.
    Ok(match move_without_replace(&staged, destination) {
        Ok(()) => Publication::Published,
        Err(error) => Publication::Indeterminate(format!("PhotoCraft could not confirm the update record: {error}")),
    })
}

fn move_without_replace(from: &Path, to: &Path) -> Result<(), String> {
    let from = from.to_str().ok_or("the update record staging path is not Unicode")?;
    let to = to.to_str().ok_or("the update record path is not Unicode")?;
    winsafe::MoveFileEx(from, Some(to), winsafe::co::MOVEFILE::WRITE_THROUGH).map_err(|error| error.to_string())
}

pub(super) fn authorize_offer(directory: &Path, expected: &Ready, path: &str) -> Result<GrantedDocument, String> {
    let root = directory.parent().ok_or("the update has no private transaction directory")?;
    let grant = read_grant(root)?;
    if &grant.receiver != expected || grant.launch_directory != directory_name(directory)? || grant.path_digest != path_digest(path) {
        return Err("the persisted update writer grant does not match this document offer".into());
    }
    Ok(GrantedDocument { grant_digest: close_receipt(&grant)?.grant_digest, revision: grant.file_revision, reservation: grant.reserved })
}

fn read_grant(root: &Path) -> Result<Grant, String> {
    let grant: Grant = read_record(&root.join(GRANT_NAME))?;
    let launch = &grant.receiver.launch;
    if grant.schema != SCHEMA
        || launch.recovery_grant.is_some()
        || ![&launch.nonce, &launch.source_sha256, &launch.target_sha256, &launch.package_sha256, &grant.file_revision, &grant.path_digest]
            .into_iter()
            .all(|value| lower_hex(value))
        || craft_update::parse_version(&launch.version).is_none_or(|version| !version.pre.is_empty())
        || launch.source_pid == 0
        || launch.source_pid == grant.receiver.target_pid
        || grant.receiver.target_pid == 0
        || launch.source_created == 0
        || grant.receiver.target_created < launch.source_created
        || !grant.reserved.is_valid()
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

fn read_record<T: DeserializeOwned>(path: &Path) -> Result<T, String> {
    let file = pinned_regular_file(path)?;
    let mut input = std::io::BufReader::new(file.take((super::MAX_BOOTSTRAP_BYTES + 1) as u64));
    let record = super::read_bootstrap(&mut input)?;
    let mut trailing = [0];
    if input.read(&mut trailing).map_err(problem)? != 0 {
        return Err("the update record has trailing data".into());
    }
    Ok(record)
}

fn directory_name(directory: &Path) -> Result<&str, String> {
    directory.file_name().and_then(std::ffi::OsStr::to_str).ok_or_else(|| "the update launch directory cannot be identified".into())
}

fn path_digest(path: &str) -> String {
    blake3::hash(path.as_bytes()).to_hex().to_string()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn a_failed_publication_releases_only_when_the_writer_is_gone_and_the_grant_is_absent() {
        let root = tempfile::tempdir().unwrap();
        let writer = super::super::acquire_target_writer(root.path()).unwrap();
        assert!(matches!(release_unpublished(root.path(), || panic!("the receiver still holds the lease")), Ok(Some(ReleaseCheck::Waiting))));
        drop(writer);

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
            },
            target_pid: 200,
            target_created: 20,
        };
        let grant = Grant {
            schema: SCHEMA,
            receiver: ready.clone(),
            launch_directory,
            path_digest: path_digest(path),
            file_revision: "56".repeat(32),
            reserved: claim.handoff_reservation().clone(),
        };
        assert!(authorize_offer(&directory, &ready, path).is_err());
        assert!(matches!(publish(root.path(), &grant), Ok(Publication::Published)));
        assert_eq!(
            authorize_offer(&directory, &ready, path).unwrap(),
            GrantedDocument {
                grant_digest: close_receipt(&grant).unwrap().grant_digest,
                revision: grant.file_revision.clone(),
                reservation: grant.reserved.clone(),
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
        recovery.recovery_grant = Some(close_receipt(&grant).unwrap().grant_digest);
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
        let mismatched = CloseReceipt { schema: SCHEMA, grant_digest: "00".repeat(32) };
        fs::write(&close_path, bootstrap_frame(&mismatched).unwrap()).unwrap();
        assert!(retire_if_drained(root.path(), &grant).is_err());
        assert!(root.path().join(GRANT_NAME).is_file());
        fs::write(&close_path, bootstrap_frame(&close_receipt(&grant).unwrap()).unwrap()).unwrap();
        assert!(matches!(retire_if_drained(root.path(), &grant), Ok(ReleaseCheck::Released)));
        assert!(!root.path().join(GRANT_NAME).exists());
        assert!(directory.join(RETIRED_NAME).is_file());
    }
}

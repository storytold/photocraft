//! Durable authority for the one document offer. The path is sent only by the admitted source.

use std::io::{Read as _, Write as _};
use std::path::Path;

use craft::platform::owner_only;
use craft_update::{self_update::StagedWindowsChild, updater::InstallHold};
use photocraft_ui_egui::file_open::is_native_update_document_path;
use photocraft_ui_egui::update_file_ownership::UpdateDocumentReservation;
use photocraft_ui_egui::update_receiver::OfferOutcome;
use serde::{Deserialize, Serialize};

use super::{
    ExplicitUpdateChannel, PhotocraftApp, Ready, ReadySource, UpdateFileOwnership, bootstrap_frame, confirm_target_writer, lower_hex, pinned_regular_file,
    problem,
};

pub(super) const GRANT_NAME: &str = "explicit-open-grant.json";
const SCHEMA: u32 = 1;

/// Prepared on the original editor's startup before opening or recovering documents.
pub(crate) struct SourceRecovery {
    owner: UpdateFileOwnership,
}

impl SourceRecovery {
    /// Recover A's exclusion even when B is no longer alive, so its unsaved recovery can be
    /// handled before an ordinary open or save takes that file. Missing state has no effect.
    pub(crate) fn load(root: &Path) -> Result<Option<Self>, String> {
        if !path_exists(root)? {
            return Ok(None);
        }
        let user = owner_only::current_user_sid().map_err(problem)?;
        super::verify_private_directory(root, &user)?;
        if !path_exists(&root.join(GRANT_NAME))? {
            return Ok(None);
        }
        let grant = read_grant(root)?;
        let image = std::env::current_exe().map_err(problem)?;
        let _image_pin = pinned_regular_file(&image)?;
        let source_sha256 = craft_update::http::sha256_file(&image)?;
        let ownership = root.join("ownership");
        super::verify_private_directory(&ownership, &user)?;
        Self::restore_files(&ownership, grant, &source_sha256).map(Some)
    }

    /// Install the protected scope and keep the old updater suspended before ordinary startup work.
    pub(crate) fn attach(self, app: &mut PhotocraftApp) -> Result<InstallHold, String> {
        let hold = app.hold_update_installer()?;
        app.restore_retained_update_scope(self.owner)?;
        Ok(hold)
    }

    fn restore_files(ownership: &Path, grant: Grant, source_sha256: &str) -> Result<Self, String> {
        if grant.receiver.launch.source_sha256 != source_sha256 {
            return Err("The saved update belongs to a different source executable.".into());
        }
        let owner = UpdateFileOwnership::new(ownership).map_err(problem)?;
        owner.reserve_for_updated_editor(grant.reserved).map_err(problem)?;
        Ok(Self { owner })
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

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Grant {
    schema: u32,
    receiver: Ready,
    launch_directory: String,
    path_digest: String,
    file_revision: String,
    reserved: UpdateDocumentReservation,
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
    _install_hold: InstallHold,
    offer: Result<Option<PendingOffer>, String>,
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
        Ok(AdmittedSource { child: self.child, _install_hold: self.install_hold, offer })
    }
}

fn publish(root: &Path, grant: &Grant) -> Result<Publication, String> {
    let frame = bootstrap_frame(grant)?;
    let mut staged = tempfile::NamedTempFile::new_in(root).map_err(problem)?;
    staged.write_all(&frame).map_err(problem)?;
    staged.as_file().sync_all().map_err(problem)?;
    let staged = staged.into_temp_path();
    let target = root.join(GRANT_NAME);
    let old = staged.to_str().ok_or("the update grant staging path is not Unicode")?;
    let target = target.to_str().ok_or("the update grant path is not Unicode")?;
    // Keep source ownership on any ambiguous failure after requesting publication. The
    // durable path is never replaced, and neither a partial write nor a conflict can send.
    Ok(match winsafe::MoveFileEx(old, Some(target), winsafe::co::MOVEFILE::WRITE_THROUGH) {
        Ok(()) => Publication::Published,
        Err(error) => Publication::Indeterminate(format!("PhotoCraft could not confirm the update writer grant: {error}")),
    })
}

pub(super) fn authorize_offer(directory: &Path, expected: &Ready, path: &str) -> Result<String, String> {
    let root = directory.parent().ok_or("the update has no private transaction directory")?;
    let grant = read_grant(root)?;
    if &grant.receiver != expected || grant.launch_directory != directory_name(directory)? || grant.path_digest != path_digest(path) {
        return Err("the persisted update writer grant does not match this document offer".into());
    }
    Ok(grant.file_revision)
}

fn read_grant(root: &Path) -> Result<Grant, String> {
    let file = pinned_regular_file(&root.join(GRANT_NAME))?;
    let mut input = std::io::BufReader::new(file.take((super::MAX_BOOTSTRAP_BYTES + 1) as u64));
    let grant: Grant = super::read_bootstrap(&mut input)?;
    let launch = &grant.receiver.launch;
    let mut trailing = [0];
    if input.read(&mut trailing).map_err(problem)? != 0
        || grant.schema != SCHEMA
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
    use crate::update_launch::Launch;

    #[test]
    fn published_grants_only_authorize_the_matching_receiver_and_document() {
        let root = tempfile::tempdir().unwrap();
        let launch_directory = format!(".standby-{}-receiver", "12".repeat(16));
        let directory = root.path().join(&launch_directory);
        fs::create_dir(&directory).unwrap();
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
        assert_eq!(authorize_offer(&directory, &ready, path).unwrap(), grant.file_revision);
        assert!(matches!(publish(root.path(), &grant), Ok(Publication::Indeterminate(_))));
        assert!(authorize_offer(&directory, &ready, r"C:\fixtures\separate.pcraft").is_err());
        ready.target_created += 1;
        assert!(authorize_offer(&directory, &ready, path).is_err());
        drop(claim);
        assert!(SourceRecovery::restore_files(root.path(), read_grant(root.path()).unwrap(), &"ff".repeat(32)).is_err());
        let restored = SourceRecovery::restore_files(root.path(), read_grant(root.path()).unwrap(), &ready.launch.source_sha256).unwrap();
        assert!(matches!(restored.owner.claim_document(selected.to_str().unwrap()), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock));
    }
}

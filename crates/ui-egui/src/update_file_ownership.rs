//! File claims for the cooperating editors of one Windows update.
//!
//! The update host supplies an already authorized, owner-only coordination directory. A name
//! lease survives file replacement and the file-ID lease covers aliases of an existing file.
//! These leases coordinate participating editors, and do not authorize an update or a write.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};

use serde::{Deserialize, Serialize};
use winsafe::{HFILE, co, guard::CloseHandleGuard};

/// The file-claim namespace of one admitted update.
#[derive(Clone)]
pub struct UpdateFileOwnership(Arc<Mutex<Registry>>);

struct Registry {
    root: PathBuf,
    held: HashMap<String, Weak<File>>,
    updated_editor: Option<UpdateDocumentReservation>,
    receiver_name: Option<String>,
    receiver_grant: Option<String>,
    recovery_revision: Option<String>,
}

/// Stable name and physical-file lease keys for the document delegated to the updated
/// editor. The retained editor refuses these keys while the durable grant needs recovery.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateDocumentReservation {
    name: String,
    file: String,
}

impl UpdateDocumentReservation {
    /// Check the on-disk representation before applying the reservation after a restart.
    pub fn is_valid(&self) -> bool {
        let is_key = |key: &str| key.len() == 32 && key.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
        self.name != self.file && is_key(&self.name) && is_key(&self.file)
    }
}

/// A native document whose name and physical file remain reserved until this value is dropped.
pub struct UpdateDocumentClaim {
    owner: UpdateFileOwnership,
    path: String,
    resolved: PathBuf,
    identity: photocraft_io::FileIdentity,
    reservation: UpdateDocumentReservation,
    recovery_copy: bool,
    _name_lease: Arc<File>,
    _file_lease: Arc<File>,
    _file: File,
}

impl std::fmt::Debug for UpdateDocumentClaim {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("UpdateDocumentClaim").finish_non_exhaustive()
    }
}

pub(crate) struct UpdateDestinationClaim {
    owner: UpdateFileOwnership,
    path: String,
    resolved: PathBuf,
    parent: (u64, u64),
    _directory: Arc<File>,
    _parents: Vec<CloseHandleGuard<HFILE>>,
    name: Arc<File>,
    original: Option<UpdateDocumentClaim>,
    new_recovery_copy: bool,
}

impl UpdateDocumentClaim {
    pub(crate) fn path(&self) -> &str {
        &self.path
    }

    pub(crate) fn identity(&self) -> photocraft_io::FileIdentity {
        self.identity.clone()
    }

    /// Bind the offered revision to the name's actual open file, independently of the path.
    pub fn handoff_revision(&self) -> String {
        let mut hash = blake3::Hasher::new();
        hash.update(b"PhotoCraft update file revision v1");
        let (volume, index) = self.identity.windows_file_id.unwrap_or_default();
        hash.update(&volume.to_le_bytes());
        hash.update(&index.to_le_bytes());
        hash.update(&self.identity.len.to_le_bytes());
        let (before_epoch, offset) = match self.identity.modified.duration_since(std::time::UNIX_EPOCH) {
            Ok(offset) => (0, offset),
            Err(offset) => (1, offset.duration()),
        };
        hash.update(&[before_epoch]);
        hash.update(&offset.as_secs().to_le_bytes());
        hash.update(&offset.subsec_nanos().to_le_bytes());
        hash.finalize().to_hex().to_string()
    }

    pub(crate) fn owner(&self) -> &UpdateFileOwnership {
        &self.owner
    }

    /// The two lease identities already held by this document claim.
    pub fn handoff_reservation(&self) -> &UpdateDocumentReservation {
        &self.reservation
    }

    /// Keep the receiving registry on this canonical name, including after its own Save
    /// replaces the original file ID. Verify both keys before enabling the editor.
    pub(crate) fn restrict_receiver(&self, expected: &UpdateDocumentReservation, grant_digest: String) -> io::Result<()> {
        if self.handoff_reservation() != expected {
            return Err(invalid("the offered document does not match its file reservation"));
        }
        let mut registry = self.owner.0.lock().map_err(|_| io::Error::other("the update file registry stopped"))?;
        if registry.updated_editor.is_some() || registry.receiver_name.is_some() {
            return Err(invalid("the update file registry already has an editor scope"));
        }
        registry.receiver_name = Some(expected.name.clone());
        registry.receiver_grant = Some(grant_digest);
        Ok(())
    }
}

impl UpdateFileOwnership {
    /// Uses the existing private directory verified by the update host for this transaction.
    pub fn new(private_directory: &Path) -> io::Result<Self> {
        check_directory(private_directory)?;
        let root = fs::canonicalize(private_directory)?;
        Ok(Self(Arc::new(Mutex::new(Registry {
            root,
            held: HashMap::new(),
            updated_editor: None,
            receiver_name: None,
            receiver_grant: None,
            recovery_revision: None,
        }))))
    }

    pub(crate) fn restore_receiver(&self, reservation: UpdateDocumentReservation, revision: String, grant_digest: String) -> io::Result<()> {
        if !reservation.is_valid() {
            return Err(invalid("the recovered file reservation is invalid"));
        }
        let mut registry = self.0.lock().map_err(|_| io::Error::other("the update file registry stopped"))?;
        if registry.updated_editor.is_some() || registry.receiver_name.is_some() {
            return Err(invalid("the update file registry already has an editor scope"));
        }
        registry.receiver_name = Some(reservation.name);
        registry.receiver_grant = Some(grant_digest);
        registry.recovery_revision = Some(revision);
        Ok(())
    }

    pub(crate) fn claim_recovery_document(
        &self,
        path: &str,
        update_file: Option<&photocraft_format::autosave::UpdateRecoveryFile>,
    ) -> io::Result<UpdateDocumentClaim> {
        use photocraft_format::autosave::UpdateRecoveryFile;
        let claim = self.claim_document(path)?;
        let registry = self.0.lock().map_err(|_| io::Error::other("the update file registry stopped"))?;
        let matches_file = match update_file {
            Some(UpdateRecoveryFile::Detached) => false,
            Some(UpdateRecoveryFile::Claimed { grant_digest, file_revision }) => {
                registry.receiver_grant.as_ref() == Some(grant_digest) && claim.handoff_revision() == *file_revision
            }
            None => registry.recovery_revision.as_ref().is_none_or(|revision| claim.handoff_revision() == *revision),
        };
        if !matches_file {
            return Err(invalid("the saved document differs from the revision protected by the update"));
        }
        Ok(claim)
    }

    /// Refuse the granted name and file aliases even if the updated editor's process
    /// crashed and the OS has released its in-memory locks.
    pub fn reserve_for_updated_editor(&self, reservation: UpdateDocumentReservation) -> io::Result<()> {
        if !reservation.is_valid() {
            return Err(invalid("the update document reservation is invalid"));
        }
        let mut registry = self.0.lock().map_err(|_| io::Error::other("the update file registry stopped"))?;
        if registry.updated_editor.is_some() || registry.receiver_name.is_some() {
            return Err(invalid("the update file registry already has a reserved document"));
        }
        registry.updated_editor = Some(reservation);
        Ok(())
    }

    /// Reserves an existing regular file. Its original spelling is kept for the document's path,
    /// and the decoder will verify the captured identity on the handle it actually reads.
    pub fn claim_document(&self, path: &str) -> io::Result<UpdateDocumentClaim> {
        let (resolved, parent) = resolve(path)?;
        let _directory = self.lease(parent, "directory", "")?;
        let name = self.lease(parent, "name", &ordinary_name(&resolved)?.to_uppercase())?;
        let (file, identity) = read_document(&resolved)?;
        self.pin_document(path, &resolved, parent, name, file, identity)
    }

    pub(crate) fn same_scope(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    fn is_receiver(&self) -> Result<bool, String> {
        self.0.lock().map(|registry| registry.receiver_name.is_some()).map_err(|_| "the update file registry stopped".into())
    }

    pub(crate) fn is_recovering_receiver(&self) -> bool {
        self.0.lock().is_ok_and(|registry| registry.recovery_revision.is_some())
    }

    pub(crate) fn reserve_destination(&self, path: &str, previous: Option<&UpdateDocumentClaim>) -> io::Result<UpdateDestinationClaim> {
        self.reserve_save(path, previous, false)
    }

    fn reserve_recovery_copy(&self, path: &str) -> io::Result<UpdateDestinationClaim> {
        if !crate::file_open::is_native_update_document_path(path) {
            return Err(invalid("choose a new PhotoCraft (.pcraft) file for the recovered draft"));
        }
        self.reserve_save(path, None, true)
    }

    fn reserve_save(&self, path: &str, previous: Option<&UpdateDocumentClaim>, new_recovery_copy: bool) -> io::Result<UpdateDestinationClaim> {
        let (resolved, parent) = resolve(path)?;
        let name = ordinary_name(&resolved)?.to_uppercase();
        // A recovered copy has its own physical lease. It may be saved back only through
        // that live claim, even though it is outside the original receiver's open scope.
        let saved_copy = previous.is_some_and(|claim| claim.recovery_copy && self.same_scope(claim.owner()) && claim.resolved == resolved);
        {
            let registry = self.0.lock().map_err(|_| io::Error::other("the update file registry stopped"))?;
            if new_recovery_copy {
                let key = lease_key(parent, "name", &name);
                if registry.recovery_revision.is_none() || registry.receiver_name.as_ref().is_none_or(|original| original == &key) {
                    return Err(invalid("choose a different name for the recovered draft"));
                }
            } else if let Some(name) = &registry.receiver_name
                && !saved_copy
                && !previous.is_some_and(|claim| self.same_scope(claim.owner()) && &claim.reservation.name == name)
            {
                return Err(invalid("only the handed-off document can be saved in the updated editor"));
            }
        }
        let parents = pin_parent(&resolved, parent)?;
        let directory = self.lease(parent, "directory", "")?;
        let name = self.lease_scoped(parent, "name", &name, saved_copy || new_recovery_copy)?;
        if new_recovery_copy {
            match fs::symlink_metadata(&resolved) {
                Ok(_) => return Err(io::Error::new(ErrorKind::AlreadyExists, "the recovered copy must use an unused filename")),
                Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
                Err(_) => {}
            }
        }
        let original = if new_recovery_copy {
            None
        } else {
            match read_document(&resolved) {
                Ok((file, identity)) => {
                    let mut claim = self.pin_document(path, &resolved, parent, Arc::clone(&name), file, identity)?;
                    claim.recovery_copy = saved_copy;
                    Some(claim)
                }
                Err(error) if error.kind() == ErrorKind::NotFound => None,
                Err(error) => return Err(error),
            }
        };
        if let Some(previous) = previous
            && (path == previous.path || resolved == previous.resolved)
            && original.as_ref().is_none_or(|claim| claim.identity != previous.identity)
        {
            return Err(invalid("the open document's file changed on disk"));
        }
        let claim = UpdateDestinationClaim {
            owner: self.clone(),
            path: path.to_owned(),
            resolved,
            parent,
            _directory: directory,
            _parents: parents,
            name,
            original,
            new_recovery_copy,
        };
        claim.check()?;
        Ok(claim)
    }

    fn pin_document(
        &self,
        path: &str,
        resolved: &Path,
        parent: (u64, u64),
        name: Arc<File>,
        file: File,
        identity: photocraft_io::FileIdentity,
    ) -> io::Result<UpdateDocumentClaim> {
        let file_id = identity.windows_file_id.filter(|(volume, _)| *volume == parent.0).ok_or_else(|| invalid("the document has no usable file ID"))?;
        let file_lease = self.lease(file_id, "file", "")?;
        let reservation =
            UpdateDocumentReservation { name: lease_key(parent, "name", &ordinary_name(resolved)?.to_uppercase()), file: lease_key(file_id, "file", "") };
        Ok(UpdateDocumentClaim {
            owner: self.clone(),
            path: path.to_owned(),
            resolved: resolved.to_owned(),
            identity,
            reservation,
            recovery_copy: false,
            _name_lease: name,
            _file_lease: file_lease,
            _file: file,
        })
    }

    fn lease(&self, identity: (u64, u64), kind: &str, name: &str) -> io::Result<Arc<File>> {
        self.lease_scoped(identity, kind, name, false)
    }

    fn lease_scoped(&self, identity: (u64, u64), kind: &str, name: &str, allow_recovery_name: bool) -> io::Result<Arc<File>> {
        let key = lease_key(identity, kind, name);
        let mut registry = self.0.lock().map_err(|_| io::Error::other("the update file registry stopped"))?;
        if registry.updated_editor.as_ref().is_some_and(|reserved| reserved.name == key || reserved.file == key) {
            return Err(io::Error::new(ErrorKind::WouldBlock, "the document is reserved by the updated editor"));
        }
        if kind == "name" && !allow_recovery_name && registry.receiver_name.as_ref().is_some_and(|name| name != &key) {
            return Err(invalid("the updated editor can use only the handed-off document"));
        }
        // A save can reacquire its document's name and file ID. The directory gate still
        // serializes overlapping operations between threads in that same editor.
        if kind != "directory"
            && let Some(held) = registry.held.get(&key).and_then(Weak::upgrade)
        {
            return Ok(held);
        }
        check_directory(&registry.root)?;
        if fs::canonicalize(&registry.root)? != registry.root {
            return Err(invalid("the update file registry changed"));
        }
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode((co::FILE_SHARE::READ | co::FILE_SHARE::WRITE).raw())
            .custom_flags(co::FILE_FLAG::OPEN_REPARSE_POINT.raw())
            .open(registry.root.join(format!("{key}.lock")))?;
        let metadata = file.metadata()?;
        if !metadata.is_file() || metadata.len() != 0 || is_reparse_point(&metadata) {
            return Err(invalid("an update file lease must be an empty regular file"));
        }
        match file.try_lock() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) if kind == "directory" => {
                return Err(io::Error::new(ErrorKind::WouldBlock, tl!("Another file operation is using this folder. Try again after it finishes.")));
            }
            Err(std::fs::TryLockError::WouldBlock) => return Err(io::Error::new(ErrorKind::WouldBlock, "the file is reserved by another editor")),
            Err(std::fs::TryLockError::Error(error)) => return Err(error),
        }
        let file = Arc::new(file);
        if kind != "directory" {
            registry.held.retain(|_, lease| lease.strong_count() != 0);
            registry.held.insert(key, Arc::downgrade(&file));
        }
        Ok(file)
    }
}

fn lease_key((volume, index): (u64, u64), kind: &str, name: &str) -> String {
    blake3::hash(format!("{kind}:{volume}:{index}:{name}").as_bytes()).to_hex()[..32].to_owned()
}

impl UpdateDestinationClaim {
    fn check_mapping(&self) -> io::Result<()> {
        let found = photocraft_engine::file_cmds::destination_identity(Path::new(&self.path));
        let parent = self.resolved.parent().ok_or_else(|| invalid("the save destination has no parent directory"))?;
        let handle = open_directory(parent, true)?;
        if found.as_deref() != Some(self.resolved.as_path()) || directory_id(&handle)? != self.parent {
            return Err(invalid("the reserved save path changed"));
        }
        Ok(())
    }

    fn check(&self) -> io::Result<()> {
        self.check_mapping()?;
        let found = match read_document(&self.resolved) {
            Ok((_, identity)) => Some(identity),
            Err(error) if error.kind() == ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        if found.as_ref() != self.original.as_ref().map(|claim| &claim.identity) {
            return Err(invalid("the save destination changed while it was reserved"));
        }
        Ok(())
    }

    pub(crate) fn write_bytes(&self, bytes: &[u8], progress: &dyn Fn(f32)) -> io::Result<()> {
        if self.new_recovery_copy {
            self.check()?;
            // The check alone cannot protect against a name appearing during the write.
            photocraft_format::write_noreplace(&self.resolved, bytes).map_err(|error| io::Error::new(error.error.kind(), error))?;
            progress(1.0);
            return Ok(());
        }
        photocraft_format::atomic::atomic_write_guarded(&self.resolved, bytes, progress, &|| self.check())
    }

    pub(crate) fn write_encoded(&self, encoded: &photocraft_io::Encoded, progress: &dyn Fn(f32)) -> io::Result<()> {
        match encoded {
            photocraft_io::Encoded::Bytes(bytes) => self.write_bytes(bytes, progress),
            photocraft_io::Encoded::Psd(_) if self.new_recovery_copy => Err(invalid("the recovered copy must use PhotoCraft format")),
            photocraft_io::Encoded::Psd(_) => photocraft_format::atomic::atomic_write_stream_guarded(
                &self.resolved,
                encoded.encoded_len().unwrap_or(0),
                progress,
                &mut |file| encoded.write_to(file),
                &|| self.check(),
            ),
        }
    }

    pub(crate) fn published(&self) -> Result<UpdateDocumentClaim, String> {
        let report = |error: io::Error| {
            crate::i18n::fmt(tl!("The file was written. PhotoCraft could not renew its update claim: {error}"), &[("error", &error.to_string())])
        };
        self.check_mapping().map_err(report)?;
        let (file, identity) = read_document(&self.resolved).map_err(report)?;
        let mut claim = self.owner.pin_document(&self.path, &self.resolved, self.parent, Arc::clone(&self.name), file, identity).map_err(report)?;
        claim.recovery_copy = self.new_recovery_copy || self.original.as_ref().is_some_and(|original| original.recovery_copy);
        Ok(claim)
    }
}

impl crate::PhotocraftApp {
    pub(crate) fn save_recovered_update_copy(&mut self, doc: crate::DocId, path: String) -> Result<serde_json::Value, String> {
        if !self.recovered_update_copies.contains(&doc) || !crate::file_open::is_native_update_document_path(&path) {
            return Err(tl!("Choose a new PhotoCraft (.pcraft) file for the recovered draft.").into());
        }
        self.with_document(doc, |app| {
            app.recovery_copy_destination = Some((doc, path.clone()));
            let saved = app.save_to(path, crate::FormatChoices::default());
            app.recovery_copy_destination = None;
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

    /// Claim the live source's named documents before offering work to the updated process.
    /// `enqueue` may return an error only when it is certain that it did not send the offer.
    /// The receiver's eventual reply is a separate result and never causes local rollback here.
    pub fn admit_update_file_ownership<T>(&mut self, owner: UpdateFileOwnership, enqueue: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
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
            let Some(path) = state.path.as_deref() else { continue };
            let claim = owner.claim_document(path).map_err(|error| error.to_string())?;
            if !state.opened_file.as_ref().is_some_and(|opened| opened.path == path && opened.identity == claim.identity) {
                return Err(crate::i18n::fmt(tl!("PhotoCraft could not verify the open document's file: {path}"), &[("path", path)]));
            }
            claims.insert(path.to_owned(), claim);
        }

        let previous = self.enable_update_file_protection(owner);
        self.update_document_claims = claims;
        let result = enqueue();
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
        self.session.set_update_file_restriction(previous.engine_restricted);
        self.services.write = previous.write;
        self.services.write_new = previous.write_new;
        self.services.automation_write = previous.automation_write;
    }

    pub(crate) fn reserve_update_save(&self, path: &str, automation: bool) -> Result<Option<UpdateDestinationClaim>, String> {
        let Some(owner) = &self.update_file_ownership else { return Ok(None) };
        if automation {
            return Err(tl!("Use File > Save while an application update is managing this document.").into());
        }
        if let Some(state) = self.session.active()
            && state.path.is_none()
            && self.recovered_update_copies.contains(&state.doc.id)
        {
            if !self.recovery_copy_destination.as_ref().is_some_and(|(doc, selected)| *doc == state.doc.id && selected == path) {
                return Err(tl!("Use Save As to choose a new file for the recovered draft.").into());
            }
            return owner.reserve_recovery_copy(path).map(Some).map_err(|error| error.to_string());
        }
        let active = self.session.active().and_then(|state| state.path.as_deref()).and_then(|active| self.update_document_claims.get(active));
        let previous = if owner.is_receiver()? { active } else { self.update_document_claims.get(path).or(active) };
        owner.reserve_destination(path, previous).map(Some).map_err(|error| error.to_string())
    }

    pub(crate) fn autosave_update_file(&self, path: Option<&str>) -> Option<photocraft_format::autosave::UpdateRecoveryFile> {
        use photocraft_format::autosave::UpdateRecoveryFile;
        let owner = self.update_file_ownership.as_ref()?;
        let registry = owner.0.lock().ok()?;
        let grant_digest = registry.receiver_grant.as_ref()?;
        let claim = path.and_then(|path| self.update_document_claims.get(path));
        Some(match claim {
            Some(claim) if owner.same_scope(claim.owner()) && registry.receiver_name.as_ref() == Some(&claim.reservation.name) => {
                UpdateRecoveryFile::Claimed { grant_digest: grant_digest.clone(), file_revision: claim.handoff_revision() }
            }
            _ => UpdateRecoveryFile::Detached,
        })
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

fn resolve(path: &str) -> io::Result<(PathBuf, (u64, u64))> {
    let requested = Path::new(path);
    if !requested.is_absolute() {
        return Err(invalid("an update file claim requires an absolute path"));
    }
    let _ = ordinary_name(requested)?;
    let resolved = photocraft_engine::file_cmds::destination_identity(requested).ok_or_else(|| invalid("the document path could not be resolved"))?;
    let parent = resolved.parent().ok_or_else(|| invalid("the document has no parent directory"))?;
    let id = local_directory_id(parent)?;
    Ok((resolved, id))
}

fn read_document(path: &Path) -> io::Result<(File, photocraft_io::FileIdentity)> {
    let file = OpenOptions::new().read(true).custom_flags(co::FILE_FLAG::OPEN_REPARSE_POINT.raw()).open(path)?;
    if is_reparse_point(&file.metadata()?) {
        return Err(invalid("the claimed document must be a regular file"));
    }
    let identity = photocraft_io::FileIdentity::of_handle(&file)?;
    Ok((file, identity))
}

fn ordinary_name(path: &Path) -> io::Result<&str> {
    path.file_name()
        .and_then(std::ffi::OsStr::to_str)
        .filter(|name| !name.contains([':', '\0']) && !name.ends_with([' ', '.']))
        .ok_or_else(|| invalid("the update path does not name an ordinary file"))
}

fn pin_parent(path: &Path, expected: (u64, u64)) -> io::Result<Vec<CloseHandleGuard<HFILE>>> {
    let parent = path.parent().ok_or_else(|| invalid("the save destination has no parent directory"))?;
    let ancestors: Vec<_> = parent.ancestors().filter(|path| path.is_absolute()).collect();
    let mut pinned = Vec::with_capacity(ancestors.len());
    for directory in ancestors.into_iter().rev() {
        let handle = open_directory(directory, false)?;
        let identity = directory_id(&handle)?;
        if directory == parent && identity != expected {
            return Err(invalid("the reserved save directory changed"));
        }
        pinned.push(handle);
    }
    Ok(pinned)
}

fn open_directory(path: &Path, share_delete: bool) -> io::Result<CloseHandleGuard<HFILE>> {
    let path = path.to_str().ok_or_else(|| invalid("file identity requires a Unicode directory"))?;
    let mut share = co::FILE_SHARE::READ | co::FILE_SHARE::WRITE;
    if share_delete {
        share |= co::FILE_SHARE::DELETE;
    }
    HFILE::CreateFile(
        path,
        co::GENERIC::default(),
        Some(share),
        None,
        co::DISPOSITION::OPEN_EXISTING,
        co::FILE_ATTRIBUTE::NORMAL,
        Some(co::FILE_FLAG::BACKUP_SEMANTICS | co::FILE_FLAG::OPEN_REPARSE_POINT),
        None,
        None,
    )
    .map(|(file, _)| file)
    .map_err(os_error)
}

fn directory_id(file: &HFILE) -> io::Result<(u64, u64)> {
    let info = file.GetFileInformationByHandle().map_err(os_error)?;
    if !info.dwFileAttributes.has(co::FILE_ATTRIBUTE::DIRECTORY) || info.dwFileAttributes.has(co::FILE_ATTRIBUTE::REPARSE_POINT) || info.nFileIndex() == 0 {
        return Err(invalid("the document's directory has no usable identity"));
    }
    Ok((u64::from(info.dwVolumeSerialNumber), info.nFileIndex()))
}

fn local_directory_id(path: &Path) -> io::Result<(u64, u64)> {
    let handle = open_directory(path, true)?;
    let identity = directory_id(&handle)?;
    let path = path.to_str().ok_or_else(|| invalid("file identity requires a Unicode directory"))?;
    // Use the 64-bit file index only on fixed NTFS volumes.
    let volume = winsafe::GetVolumePathName(path).map_err(os_error)?;
    if winsafe::GetDriveType(Some(&volume)) != co::DRIVE::FIXED {
        return Err(invalid("update file ownership requires a fixed NTFS volume"));
    }
    let mut serial = 0;
    let mut filesystem = String::new();
    winsafe::GetVolumeInformation(Some(&volume), None, Some(&mut serial), None, None, Some(&mut filesystem)).map_err(os_error)?;
    if !filesystem.eq_ignore_ascii_case("NTFS") || u64::from(serial) != identity.0 {
        return Err(invalid("update file ownership requires a fixed NTFS volume"));
    }
    Ok(identity)
}

fn check_directory(path: &Path) -> io::Result<()> {
    if !path.is_absolute() {
        return Err(invalid("the update file registry requires an absolute directory"));
    }
    for directory in path.ancestors() {
        let meta = fs::symlink_metadata(directory)?;
        if !meta.is_dir() || is_reparse_point(&meta) {
            return Err(invalid("the update file registry must use plain directories"));
        }
    }
    Ok(())
}

fn is_reparse_point(meta: &fs::Metadata) -> bool {
    meta.file_attributes() & co::FILE_ATTRIBUTE::REPARSE_POINT.raw() != 0
}

fn os_error(error: co::ERROR) -> io::Error {
    io::Error::from_raw_os_error(error.raw() as i32)
}

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(ErrorKind::InvalidInput, reason)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_matches_a_later_saved_file_only_for_its_own_grant_and_claim() -> Result<(), Box<dyn std::error::Error>> {
        use photocraft_format::autosave::UpdateRecoveryFile;
        let directory = tempfile::tempdir()?;
        let original = directory.path().join("original.pcraft");
        let path = original.to_str().unwrap();
        fs::write(&original, b"original document")?;
        let receiver = UpdateFileOwnership::new(directory.path())?;
        let claim = receiver.claim_document(path)?;
        let reservation = claim.handoff_reservation().clone();
        let before = claim.handoff_revision();
        let grant_digest = "12".repeat(32);
        drop(claim);
        let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.restore_updated_profile(
            receiver.clone(),
            crate::update_receiver::GrantedDocument { reservation: reservation.clone(), revision: before.clone(), grant_digest: grant_digest.clone() },
        )
        .map_err(io::Error::other)?;
        let claim = receiver.claim_recovery_document(path, None)?;
        let destination = receiver.reserve_destination(path, Some(&claim))?;
        destination.write_bytes(b"document saved by the updated editor", &|_| {})?;
        let published = destination.published()?;
        let after = published.handoff_revision();
        assert_ne!(before, after);
        app.remember_published_update_file(Some(published));
        let current = app.autosave_update_file(Some(path)).unwrap();
        let wrong_grant = UpdateRecoveryFile::Claimed { grant_digest: "34".repeat(32), file_revision: after };
        drop(destination);
        drop(claim);
        drop(app);
        drop(receiver);

        let reopened = UpdateFileOwnership::new(directory.path())?;
        reopened.restore_receiver(reservation, before, grant_digest)?;
        assert!(reopened.claim_recovery_document(path, None).is_err());
        assert!(reopened.claim_recovery_document(path, Some(&wrong_grant)).is_err());
        assert!(reopened.claim_recovery_document(path, Some(&current)).is_ok());
        fs::write(&original, b"changed later outside the update")?;
        assert!(reopened.claim_recovery_document(path, Some(&current)).is_err());
        Ok(())
    }

    #[test]
    fn a_recovered_copy_writes_only_a_fresh_name_and_keeps_its_own_claim() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let original = directory.path().join("original.pcraft");
        let existing = directory.path().join("existing.pcraft");
        let copy = directory.path().join("recovered.pcraft");
        let arrived = directory.path().join("arrived.pcraft");
        let path = |path: &Path| path.to_string_lossy().into_owned();
        fs::write(&original, b"current original")?;
        fs::write(&existing, b"other file")?;
        let receiver = UpdateFileOwnership::new(directory.path())?;
        let claim = receiver.claim_document(&path(&original))?;
        receiver.restore_receiver(claim.handoff_reservation().clone(), claim.handoff_revision(), "12".repeat(32))?;
        drop(claim);

        assert!(receiver.reserve_recovery_copy(&path(&original)).is_err());
        assert!(receiver.reserve_recovery_copy(&path(&existing)).is_err());
        let destination = receiver.reserve_recovery_copy(&path(&arrived))?;
        let peer = UpdateFileOwnership::new(directory.path())?;
        let busy = peer.claim_document(&path(&existing)).unwrap_err();
        assert_eq!(busy.kind(), ErrorKind::WouldBlock);
        assert_eq!(busy.to_string(), tl!("Another file operation is using this folder. Try again after it finishes."));
        fs::write(&arrived, b"separate file arrived")?;
        assert!(destination.write_bytes(b"must not replace", &|_| {}).is_err());
        assert_eq!(fs::read(arrived)?, b"separate file arrived");
        drop(destination);

        let destination = receiver.reserve_recovery_copy(&path(&copy))?;
        destination.write_bytes(b"recovered draft", &|_| {})?;
        let claim = destination.published().map_err(io::Error::other)?;
        drop(destination);
        assert!(receiver.reserve_destination(&path(&existing), Some(&claim)).is_err());
        let reserved = peer.claim_document(&path(&copy)).unwrap_err();
        assert_eq!(reserved.kind(), ErrorKind::WouldBlock);
        assert_eq!(reserved.to_string(), "the file is reserved by another editor");

        let destination = receiver.reserve_destination(&path(&copy), Some(&claim))?;
        destination.write_bytes(b"continued edits", &|_| {})?;
        let claim = destination.published().map_err(io::Error::other)?;
        drop(destination);
        assert!(receiver.reserve_destination(&path(&copy), Some(&claim)).is_ok());
        assert_eq!(fs::read(copy)?, b"continued edits");
        assert_eq!(fs::read(original)?, b"current original");
        assert_eq!(fs::read(existing)?, b"other file");
        Ok(())
    }

    #[test]
    fn a_retained_reservation_refuses_the_name_and_original_file_without_a_live_target() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let original = directory.path().join("selected.pcraft");
        let renamed = directory.path().join("original-file.pcraft");
        let separate = directory.path().join("separate.pcraft");
        fs::write(&original, b"original document")?;
        fs::write(&separate, b"separate document")?;
        let path = |path: &Path| path.to_string_lossy().into_owned();

        let updated = UpdateFileOwnership::new(directory.path())?;
        let claim = updated.claim_document(&path(&original))?;
        let retained = UpdateFileOwnership::new(directory.path())?;
        retained.reserve_for_updated_editor(claim.handoff_reservation().clone())?;
        drop(claim);
        drop(updated);

        fs::rename(&original, &renamed)?;
        fs::write(&original, b"replacement document")?;
        for file in [&original, &renamed] {
            assert!(matches!(retained.claim_document(&path(file)), Err(error) if error.kind() == ErrorKind::WouldBlock));
            assert!(matches!(retained.reserve_destination(&path(file), None), Err(error) if error.kind() == ErrorKind::WouldBlock));
        }
        assert!(retained.claim_document(&path(&separate)).is_ok());
        assert!(retained.reserve_destination(&path(&separate), None).is_ok());
        let recovery_writer = UpdateFileOwnership::new(directory.path())?;
        assert!(recovery_writer.claim_document(&path(&original)).is_ok());
        Ok(())
    }
}

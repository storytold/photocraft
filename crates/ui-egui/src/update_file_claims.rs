//! File claims for the cooperating editors of one Windows update.
//!
//! The update host supplies an already authorized, owner-only coordination directory. A name
//! lease survives file replacement and the file-ID lease covers aliases of an existing file.
//! These leases coordinate participating editors, and do not authorize an update or a write.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read, Seek, SeekFrom};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};

use photocraft_format::atomic::{AtomicFs, GuardedPublication, RealFs};
use serde::{Deserialize, Serialize};
use winsafe::{HFILE, co, guard::CloseHandleGuard};

/// The file-claim namespace of one admitted update.
#[derive(Clone)]
pub struct UpdateFileOwnership(Arc<Mutex<Registry>>);

struct Registry {
    root: PathBuf,
    held: HashMap<String, Weak<File>>,
    delegated: Vec<UpdateDocumentReservation>,
    receiver_name: Option<String>,
    receiver_files: Vec<UpdateDocumentReservation>,
    receiver_grant: Option<String>,
    recovering_receiver: bool,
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
    pub fn overlaps(&self, other: &Self) -> bool {
        self.name == other.name || self.file == other.file
    }

    pub fn same_physical_file(&self, other: &Self) -> bool {
        self.file == other.file
    }

    pub fn matches_name_at(&self, path: &str) -> bool {
        let Ok((resolved, parent)) = resolve(path) else { return false };
        ordinary_name(&resolved).is_ok_and(|name| lease_key(parent, "name", &name.to_uppercase()) == self.name)
    }

    fn contains_key(&self, key: &str) -> bool {
        self.name == key || self.file == key
    }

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
    receiver_draft: bool,
    _name_lease: Arc<File>,
    _file_lease: Arc<File>,
    _file: File,
}

pub struct UpdateContentPin {
    _file: File,
    _parents: Vec<CloseHandleGuard<HFILE>>,
}

#[derive(Debug)]
pub enum VerifiedUpdateSave {
    Durable(UpdateDocumentClaim),
    Unconfirmed { file: PendingUpdateFile, error: String },
}

#[derive(Debug)]
pub struct PendingUpdateFile {
    claim: UpdateDocumentClaim,
    parent: (u64, u64),
    digest: blake3::Hash,
}

impl PendingUpdateFile {
    pub fn owner(&self) -> &UpdateFileOwnership {
        self.claim.owner()
    }

    pub fn path(&self) -> &str {
        self.claim.path()
    }

    pub fn confirm(&self) -> Result<UpdateDocumentClaim, String> {
        self.confirm_file().map_err(|error| {
            crate::i18n::fmt(
                tl!("PhotoCraft could not confirm the saved file: {error}. Use Save As to choose an unused filename."),
                &[("error", &error.to_string())],
            )
        })
    }

    fn confirm_file(&self) -> io::Result<UpdateDocumentClaim> {
        let claim = &self.claim;
        let (resolved, parent) = resolve(claim.path())?;
        if resolved != claim.resolved || parent != self.parent {
            return Err(invalid("the published file no longer has the same location"));
        }
        let _parents = pin_parent(&resolved, parent)?;
        let _directory = claim.owner.lease(parent, "directory", "")?;
        let (reader, identity) = read_protected_document(&resolved)?;
        if identity != claim.identity || content_digest(&reader)? != self.digest {
            return Err(invalid("the file changed after PhotoCraft published it"));
        }
        if photocraft_engine::file_cmds::destination_identity(Path::new(claim.path())).as_deref() != Some(resolved.as_path()) {
            return Err(invalid("the published file no longer has the same location"));
        }
        RealFs.sync_dir(resolved.parent().ok_or_else(|| invalid("the save destination has no parent directory"))?)?;
        let (file, identity) = read_document(&resolved)?;
        if identity != claim.identity {
            return Err(invalid("the file changed after PhotoCraft published it"));
        }
        let mut confirmed = claim.owner.pin_document(claim.path(), &resolved, parent, Arc::clone(&claim._name_lease), file, claim.identity.clone())?;
        confirmed.receiver_draft = claim.receiver_draft;
        Ok(confirmed)
    }
}

fn content_digest(mut file: &File) -> io::Result<blake3::Hash> {
    file.seek(SeekFrom::Start(0))?;
    let mut hasher = blake3::Hasher::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        let length = file.read(&mut buffer)?;
        if length == 0 {
            return Ok(hasher.finalize());
        }
        hasher.update(&buffer[..length]);
    }
}

impl std::fmt::Debug for UpdateDocumentClaim {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("UpdateDocumentClaim").finish_non_exhaustive()
    }
}

pub struct UpdateDestinationClaim {
    owner: UpdateFileOwnership,
    path: String,
    resolved: PathBuf,
    parent: (u64, u64),
    directory: Mutex<Option<Arc<File>>>,
    _parents: Vec<CloseHandleGuard<HFILE>>,
    name: Arc<File>,
    original: Option<UpdateDocumentClaim>,
    mode: UpdateSaveMode,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum UpdateSaveMode {
    Ordinary,
    NewHandoffFile,
    RecoveredCopy,
    ReceiverDraft,
}

impl UpdateSaveMode {
    fn creates_receiver_file(self) -> bool {
        matches!(self, Self::RecoveredCopy | Self::ReceiverDraft)
    }
}

impl UpdateDocumentClaim {
    /// The path associated with this exact retained document claim.
    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn identity(&self) -> photocraft_io::FileIdentity {
        self.identity.clone()
    }

    /// Bind the offered revision to the name's actual open file, independently of the path.
    pub fn handoff_revision(&self) -> String {
        Self::revision_of(&self.identity)
    }

    fn revision_of(identity: &photocraft_io::FileIdentity) -> String {
        let mut hash = blake3::Hasher::new();
        hash.update(b"PhotoCraft update file revision v1");
        let (volume, index) = identity.windows_file_id.unwrap_or_default();
        hash.update(&volume.to_le_bytes());
        hash.update(&index.to_le_bytes());
        hash.update(&identity.len.to_le_bytes());
        let (before_epoch, offset) = match identity.modified.duration_since(std::time::UNIX_EPOCH) {
            Ok(offset) => (0, offset),
            Err(offset) => (1, offset.duration()),
        };
        hash.update(&[before_epoch]);
        hash.update(&offset.as_secs().to_le_bytes());
        hash.update(&offset.subsec_nanos().to_le_bytes());
        hash.finalize().to_hex().to_string()
    }

    /// Hold the exact read-only file and its parent path through the wire offer.
    pub fn pin_offer_content(path: &str, revision: &str) -> io::Result<(UpdateContentPin, String)> {
        let (resolved, parent) = resolve(path)?;
        let parents = pin_parent(&resolved, parent)?;
        let (file, identity) = read_protected_document(&resolved)?;
        if Self::revision_of(&identity) != revision
            || photocraft_engine::file_cmds::destination_identity(Path::new(path)).as_deref() != Some(resolved.as_path())
        {
            return Err(invalid("the offered document no longer has its exact saved revision"));
        }
        let digest = content_digest(&file)?.to_hex().to_string();
        Ok((UpdateContentPin { _file: file, _parents: parents }, digest))
    }

    pub fn owner(&self) -> &UpdateFileOwnership {
        &self.owner
    }

    /// The two lease identities already held by this document claim.
    pub fn handoff_reservation(&self) -> &UpdateDocumentReservation {
        &self.reservation
    }

    /// Keep the receiving registry on this canonical name, including after its own Save
    /// replaces the original file ID. Verify both keys before enabling the editor.
    pub fn restrict_receiver(&self, expected: &UpdateDocumentReservation, grant_digest: String) -> io::Result<()> {
        if self.handoff_reservation() != expected {
            return Err(invalid("the offered document does not match its file reservation"));
        }
        let mut registry = self.owner.0.lock().map_err(|_| io::Error::other("the update file registry stopped"))?;
        if !registry.delegated.is_empty() || registry.receiver_grant.is_some() {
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
            delegated: Vec::new(),
            receiver_name: None,
            receiver_files: Vec::new(),
            receiver_grant: None,
            recovering_receiver: false,
        }))))
    }

    pub fn restore_receiver(&self, reservation: UpdateDocumentReservation, grant_digest: String) -> io::Result<()> {
        if !reservation.is_valid() {
            return Err(invalid("the recovered file reservation is invalid"));
        }
        self.configure_receiver(Some(reservation.name), grant_digest, true)
    }

    pub fn configure_receiver(&self, name: Option<String>, grant_digest: String, recovering: bool) -> io::Result<()> {
        let mut registry = self.0.lock().map_err(|_| io::Error::other("the update file registry stopped"))?;
        if !registry.delegated.is_empty() || registry.receiver_grant.is_some() {
            return Err(invalid("the update file registry already has an editor scope"));
        }
        registry.receiver_name = name;
        registry.receiver_grant = Some(grant_digest);
        registry.recovering_receiver = recovering;
        Ok(())
    }

    pub fn claim_recovery_document(
        &self,
        path: &str,
        update_file: Option<&photocraft_format::autosave::UpdateRecoveryFile>,
    ) -> io::Result<(UpdateDocumentClaim, Option<String>)> {
        use photocraft_format::autosave::UpdateRecoveryFile;

        let (grant, admitted) = {
            let registry = self.0.lock().map_err(|_| io::Error::other("the update file registry stopped"))?;
            (registry.receiver_grant.clone(), registry.receiver_files.clone())
        };
        let Some(grant) = grant else {
            // The retained source still recovers its own documents through its ordinary claims.
            return self.claim_document(path).map(|claim| (claim, None));
        };
        let Some(UpdateRecoveryFile::Claimed { grant_digest, file_revision, content_digest: Some(digest) }) = update_file else {
            return Err(invalid("the recovery data has no content proof for this save location"));
        };
        if *grant_digest != grant {
            return Err(invalid("the recovery data belongs to a different update"));
        }
        let expected = blake3::Hash::from_hex(digest).map_err(|_| invalid("the recovery content proof is invalid"))?;
        let (resolved, parent) = resolve(path)?;
        let name = lease_key(parent, "name", &ordinary_name(&resolved)?.to_uppercase());
        let admitted = admitted.iter().find(|admitted| admitted.name == name);
        let claim = self.claim_scoped_document(path, admitted)?;
        if resolved != claim.resolved || claim.handoff_revision() != *file_revision {
            return Err(invalid("the saved document differs from the revision protected by the update"));
        }
        let _parents = pin_parent(&resolved, parent)?;
        let (file, identity) = read_protected_document(&resolved)?;
        if identity != claim.identity
            || content_digest(&file)? != expected
            || photocraft_engine::file_cmds::destination_identity(Path::new(path)).as_deref() != Some(resolved.as_path())
        {
            return Err(invalid("the saved document contents changed since the update opened it"));
        }
        Ok((claim, Some(digest.clone())))
    }

    /// Refuse the granted name and file aliases even if the updated editor's process
    /// crashed and the OS has released its in-memory locks.
    pub fn reserve_for_updated_editor(&self, reservation: UpdateDocumentReservation) -> io::Result<()> {
        if !reservation.is_valid() {
            return Err(invalid("the update document reservation is invalid"));
        }
        let mut registry = self.0.lock().map_err(|_| io::Error::other("the update file registry stopped"))?;
        if registry.receiver_grant.is_some() || registry.delegated.iter().any(|held| held.overlaps(&reservation)) {
            return Err(invalid("the update file registry already has a matching reservation"));
        }
        registry.delegated.push(reservation);
        Ok(())
    }

    pub fn publish_with_reservation<T>(
        &self,
        claim: &UpdateDocumentClaim,
        publish: impl FnOnce(&UpdateDocumentClaim) -> Result<T, String>,
    ) -> Result<T, String> {
        self.reserve_for_updated_editor(claim.handoff_reservation().clone()).map_err(|error| error.to_string())?;
        let result = publish(claim);
        if result.is_err() {
            self.release_delegated_document(claim.handoff_reservation()).map_err(|error| error.to_string())?;
        }
        result
    }

    pub fn release_delegated_document(&self, reservation: &UpdateDocumentReservation) -> io::Result<()> {
        let mut registry = self.0.lock().map_err(|_| io::Error::other("the update file registry stopped"))?;
        registry.delegated.retain(|held| held != reservation);
        Ok(())
    }

    /// Install an exact grant in the already-admitted draft profile. This allowlist is
    /// for explicit offers and recovery; ordinary Open retains its original restrictions.
    pub fn admit_receiver_file(&self, reservation: UpdateDocumentReservation, profile: &str) -> io::Result<()> {
        if !reservation.is_valid() {
            return Err(invalid("the received file reservation is invalid"));
        }
        let mut registry = self.0.lock().map_err(|_| io::Error::other("the update file registry stopped"))?;
        if registry.receiver_grant.as_deref() != Some(profile) || registry.receiver_name.is_some() {
            return Err(invalid("the file belongs to another draft profile"));
        }
        if registry.receiver_files.iter().any(|held| held.overlaps(&reservation)) {
            return Err(invalid("the updated editor already owns this document"));
        }
        registry.receiver_files.push(reservation);
        Ok(())
    }

    pub fn forget_receiver_file(&self, reservation: &UpdateDocumentReservation) {
        if let Ok(mut registry) = self.0.lock() {
            registry.receiver_files.retain(|held| held != reservation);
        }
    }

    pub fn independent_scope(&self) -> io::Result<Self> {
        let root = self.0.lock().map_err(|_| io::Error::other("the update file registry stopped"))?.root.clone();
        Self::new(&root)
    }

    /// Reserves an existing regular file. Its original spelling is kept for the document's path,
    /// and the decoder will verify the captured identity on the handle it actually reads.
    pub fn claim_document(&self, path: &str) -> io::Result<UpdateDocumentClaim> {
        self.claim_scoped_document(path, None)
    }

    pub fn claim_receiver_file(&self, path: &str, reservation: &UpdateDocumentReservation) -> io::Result<UpdateDocumentClaim> {
        if !self.0.lock().map_err(|_| io::Error::other("the update file registry stopped"))?.receiver_files.contains(reservation) {
            return Err(invalid("the updated editor has no matching file authorization"));
        }
        self.claim_scoped_document(path, Some(reservation))
    }

    fn claim_scoped_document(&self, path: &str, expected: Option<&UpdateDocumentReservation>) -> io::Result<UpdateDocumentClaim> {
        let (resolved, parent) = resolve(path)?;
        let filename = ordinary_name(&resolved)?.to_uppercase();
        if expected.is_some_and(|expected| expected.name != lease_key(parent, "name", &filename)) {
            return Err(invalid("the offered name does not match the reserved document"));
        }
        let _directory = self.lease(parent, "directory", "")?;
        let name = self.lease_scoped(parent, "name", &filename, expected.is_some())?;
        let (file, identity) = read_document(&resolved)?;
        let claim = self.pin_document(path, &resolved, parent, name, file, identity)?;
        if expected.is_some_and(|expected| claim.handoff_reservation() != expected) {
            return Err(invalid("the offered file does not match the reserved document"));
        }
        Ok(claim)
    }

    pub fn same_scope(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    pub fn is_receiver(&self) -> Result<bool, String> {
        self.0.lock().map(|registry| registry.receiver_grant.is_some()).map_err(|_| "the update file registry stopped".into())
    }

    pub fn receives_only_new_documents(&self) -> bool {
        self.0.lock().is_ok_and(|registry| registry.receiver_grant.is_some() && registry.receiver_name.is_none())
    }

    pub fn is_recovering_receiver(&self) -> bool {
        self.0.lock().is_ok_and(|registry| registry.recovering_receiver)
    }

    pub fn reserve_destination(&self, path: &str, previous: Option<&UpdateDocumentClaim>) -> io::Result<UpdateDestinationClaim> {
        self.reserve_save(path, previous, UpdateSaveMode::Ordinary)
    }

    pub fn has_receiver_grant(&self) -> bool {
        self.0.lock().is_ok_and(|registry| registry.receiver_grant.is_some())
    }

    pub fn autosave_stamp(&self, exact_source: Option<(&UpdateDocumentClaim, &str)>) -> Option<photocraft_format::autosave::UpdateRecoveryFile> {
        use photocraft_format::autosave::UpdateRecoveryFile;
        let registry = self.0.lock().ok()?;
        let grant_digest = registry.receiver_grant.as_ref()?;
        let granted = exact_source.filter(|(claim, _)| {
            self.same_scope(claim.owner())
                && (registry.receiver_name.as_ref() == Some(&claim.reservation.name) || registry.receiver_files.contains(&claim.reservation))
        });
        Some(match granted {
            Some((claim, digest)) => UpdateRecoveryFile::Claimed {
                grant_digest: grant_digest.clone(),
                file_revision: claim.handoff_revision(),
                content_digest: Some(digest.to_owned()),
            },
            None => UpdateRecoveryFile::Detached,
        })
    }

    pub fn reserve_save(&self, path: &str, previous: Option<&UpdateDocumentClaim>, mode: UpdateSaveMode) -> io::Result<UpdateDestinationClaim> {
        let (resolved, parent) = resolve(path)?;
        let name = ordinary_name(&resolved)?.to_uppercase();
        // A draft created by the receiver has its own lease. A save to the draft's own path still
        // fails in every mode (an existing file is refused below, a missing one reads as the open
        // document changed on disk); `saved_copy` only picks which of those errors it gets, by
        // skipping the handed-off-document check and asking for the draft's scoped name lease.
        let saved_copy = previous.is_some_and(|claim| claim.receiver_draft && self.same_scope(claim.owner()) && claim.resolved == resolved);
        {
            let registry = self.0.lock().map_err(|_| io::Error::other("the update file registry stopped"))?;
            if mode.creates_receiver_file() {
                let key = lease_key(parent, "name", &name);
                if registry.receiver_grant.is_none()
                    || (mode == UpdateSaveMode::RecoveredCopy && !registry.recovering_receiver)
                    || registry.receiver_name.as_ref().is_some_and(|original| original == &key)
                    || !is_native_update_document_path(path)
                {
                    return Err(invalid("choose an unused PhotoCraft (.pcraft) file for the draft"));
                }
            } else if mode == UpdateSaveMode::NewHandoffFile && registry.receiver_grant.is_some() {
                return Err(invalid("only the source can save a new file for an uncommitted update"));
            } else if registry.receiver_grant.is_some()
                && !saved_copy
                && !previous.is_some_and(|claim| self.same_scope(claim.owner()) && registry.receiver_name.as_ref() == Some(&claim.reservation.name))
            {
                return Err(invalid("only the handed-off document can be saved in the updated editor"));
            }
        }
        let parents = pin_parent(&resolved, parent)?;
        let directory = self.lease(parent, "directory", "")?;
        let name = self.lease_scoped(parent, "name", &name, saved_copy || mode.creates_receiver_file())?;
        if mode != UpdateSaveMode::Ordinary {
            match fs::symlink_metadata(&resolved) {
                Ok(_) => {
                    let reason =
                        if mode.creates_receiver_file() { "the draft must use an unused filename" } else { "Save and Open must use an unused filename" };
                    return Err(io::Error::new(ErrorKind::AlreadyExists, reason));
                }
                Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
                Err(_) => {}
            }
        }
        let original = if mode != UpdateSaveMode::Ordinary {
            None
        } else {
            match read_document(&resolved) {
                Ok((file, identity)) => {
                    let mut claim = self.pin_document(path, &resolved, parent, Arc::clone(&name), file, identity)?;
                    claim.receiver_draft = saved_copy;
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
            directory: Mutex::new(Some(directory)),
            _parents: parents,
            name,
            original,
            mode,
        };
        claim.check()?;
        if claim.has_existing_file() {
            return Err(io::Error::new(ErrorKind::AlreadyExists, tl!("Choose an unused filename with Save As while the update is active.")));
        }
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
            receiver_draft: false,
            _name_lease: name,
            _file_lease: file_lease,
            _file: file,
        })
    }

    fn lease(&self, identity: (u64, u64), kind: &str, name: &str) -> io::Result<Arc<File>> {
        self.lease_scoped(identity, kind, name, false)
    }

    fn lease_scoped(&self, identity: (u64, u64), kind: &str, name: &str, allow_receiver_draft: bool) -> io::Result<Arc<File>> {
        let key = lease_key(identity, kind, name);
        let mut registry = self.0.lock().map_err(|_| io::Error::other("the update file registry stopped"))?;
        if registry.delegated.iter().any(|reserved| reserved.contains_key(&key)) {
            return Err(io::Error::new(ErrorKind::WouldBlock, "the document is reserved by the updated editor"));
        }
        if kind == "name" && !allow_receiver_draft && registry.receiver_grant.is_some() && registry.receiver_name.as_ref() != Some(&key) {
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
            Err(std::fs::TryLockError::WouldBlock) => {
                let message = if kind == "directory" {
                    tl!("Another file operation is active in this folder. Try again when it finishes.")
                } else {
                    tl!("The file is reserved by another editor.")
                };
                return Err(io::Error::new(ErrorKind::WouldBlock, message.to_owned()));
            }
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
    pub fn has_existing_file(&self) -> bool {
        self.original.is_some()
    }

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

    fn with_directory<T>(&self, operation: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
        let directory = self.directory.lock().map_err(|_| io::Error::other("the update save reservation stopped"))?;
        if directory.is_none() {
            return Err(invalid("the reserved save was already published"));
        }
        operation()
    }

    pub fn write_bytes(&self, bytes: &[u8], progress: &dyn Fn(f32)) -> io::Result<GuardedPublication> {
        let restricted = self.mode != UpdateSaveMode::Ordinary;
        if restricted && !photocraft_format::is_pcraft(bytes) {
            return Err(invalid("the new file must use PhotoCraft format"));
        }
        self.with_directory(|| photocraft_format::atomic::atomic_write_guarded(&self.resolved, bytes, progress, &|| self.check(), restricted))
    }

    pub fn write_encoded(&self, encoded: &photocraft_io::Encoded, progress: &dyn Fn(f32)) -> io::Result<GuardedPublication> {
        match encoded {
            photocraft_io::Encoded::Bytes(bytes) => self.write_bytes(bytes, progress),
            photocraft_io::Encoded::Psd(_) if self.mode != UpdateSaveMode::Ordinary => Err(invalid("the new file must use PhotoCraft format")),
            photocraft_io::Encoded::Psd(_) => self.with_directory(|| {
                photocraft_format::atomic::atomic_write_stream_guarded(
                    &self.resolved,
                    encoded.encoded_len().unwrap_or(0),
                    progress,
                    &mut |file| encoded.write_to(file),
                    &|| self.check(),
                )
            }),
        }
    }

    pub fn published(&self, publication: GuardedPublication) -> Result<VerifiedUpdateSave, String> {
        let report = |error: io::Error| {
            crate::i18n::fmt(tl!("The file was written. PhotoCraft could not renew its update claim: {error}"), &[("error", &error.to_string())])
        };
        let mut directory = self.directory.lock().map_err(|_| report(io::Error::other("the update save reservation stopped")))?;
        if directory.is_none() {
            return Err(report(invalid("the reserved save was already published")));
        }
        let GuardedPublication { file: writer, durability } = publication;
        let written = photocraft_io::FileIdentity::of_handle(&writer).map_err(report)?;
        self.check_mapping().map_err(report)?;
        let (file, observed) = read_document(&self.resolved).map_err(report)?;
        if written.windows_file_id.is_none() || written.windows_file_id != observed.windows_file_id || written.len != observed.len {
            return Err(report(invalid("the destination no longer names the file PhotoCraft wrote")));
        }
        // A guarded writer denies other writers until we have captured the content proof.
        let digest = content_digest(&writer).map_err(report)?;
        // The verified reader keeps the same physical file live when the writer closes
        // and Windows finishes updating its write timestamp.
        drop(writer);
        let (protected, identity) = protect_published_document(&self.resolved, written, &file, digest).map_err(report)?;
        let mut claim = self.owner.pin_document(&self.path, &self.resolved, self.parent, Arc::clone(&self.name), file, identity).map_err(report)?;
        // The claim retains the ordinary-share observer for subsequent saves.
        drop(protected);
        claim.receiver_draft = self.mode.creates_receiver_file() || self.original.as_ref().is_some_and(|original| original.receiver_draft);
        // Keep the document's claim, but allow a durability retry to take the directory lease.
        drop(directory.take());
        Ok(match durability {
            Ok(()) => VerifiedUpdateSave::Durable(claim),
            Err(error) => {
                let file = PendingUpdateFile { claim, digest, parent: self.parent };
                VerifiedUpdateSave::Unconfirmed { file, error: error.to_string() }
            }
        })
    }
}

/// Whether an explicit update offer names an absolute native document path.
pub fn is_native_update_document_path(path: &str) -> bool {
    let path = std::path::Path::new(path);
    path.is_absolute() && path.extension().and_then(std::ffi::OsStr::to_str).is_some_and(|ext| ext.eq_ignore_ascii_case(photocraft_format::EXTENSION))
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

/// Keep a protected read lease through claim creation and verify the bytes written by the editor.
fn protect_published_document(
    path: &Path,
    written: photocraft_io::FileIdentity,
    file: &File,
    digest: blake3::Hash,
) -> io::Result<(File, photocraft_io::FileIdentity)> {
    let (protected, protected_identity) = read_protected_document(path)?;
    let identity = photocraft_io::FileIdentity::of_handle(file)?;
    if written.windows_file_id != protected_identity.windows_file_id
        || written.len != protected_identity.len
        || identity != protected_identity
        || content_digest(&protected)? != digest
    {
        return Err(invalid("the published document changed before its protected claim was established"));
    }
    Ok((protected, identity))
}

fn read_document(path: &Path) -> io::Result<(File, photocraft_io::FileIdentity)> {
    open_document(OpenOptions::new().read(true), path)
}

fn read_protected_document(path: &Path) -> io::Result<(File, photocraft_io::FileIdentity)> {
    open_document(OpenOptions::new().read(true).share_mode(co::FILE_SHARE::READ.raw()), path)
}

fn open_document(options: &OpenOptions, path: &Path) -> io::Result<(File, photocraft_io::FileIdentity)> {
    let file = options.clone().custom_flags(co::FILE_FLAG::OPEN_REPARSE_POINT.raw()).open(path)?;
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
    fn protected_publication_requires_the_saved_content_digest() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("document.pcraft");
        let saved = b"editor bytes";
        let different = b"changed data";
        fs::write(&path, saved)?;
        let written = photocraft_io::FileIdentity::of_path(&path)?;
        fs::write(&path, different)?;
        let (reader, observed) = read_document(&path)?;
        assert_eq!(observed.windows_file_id, written.windows_file_id);
        assert_eq!(observed.len, written.len);
        let error = protect_published_document(&path, written.clone(), &reader, blake3::hash(saved)).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidInput);
        assert!(protect_published_document(&path, written, &reader, blake3::hash(different)).is_ok());
        Ok(())
    }

    #[test]
    fn successive_publications_keep_the_first_ordinary_claim_alive() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let first_target = directory.path().join("first-document.pcraft");
        let second_target = directory.path().join("second-document.pcraft");
        let owner = UpdateFileOwnership::new(directory.path())?;
        let first = owner.reserve_destination(first_target.to_str().unwrap(), None)?;
        let publication = first.write_bytes(b"first document", &|_| {})?;
        let VerifiedUpdateSave::Durable(first_claim) = first.published(publication).map_err(io::Error::other)? else {
            panic!("first publication was not durable");
        };
        // Ordinary reservations create a new destination and reject an occupied name. Keep the
        // first file claim alive while publishing to another fresh path, matching that contract.
        let second = owner.reserve_destination(second_target.to_str().unwrap(), None)?;
        let publication = second.write_bytes(b"second document", &|_| {})?;
        let VerifiedUpdateSave::Durable(second_claim) = second.published(publication).map_err(io::Error::other)? else {
            panic!("second publication was not durable");
        };
        assert_eq!(fs::read(&first_target)?, b"first document");
        assert_eq!(fs::read(&second_target)?, b"second document");
        assert_eq!(first_claim.identity(), photocraft_io::FileIdentity::of_path(&first_target)?);
        assert_eq!(second_claim.identity(), photocraft_io::FileIdentity::of_path(&second_target)?);
        // The retained observer must still share ordinary writes to the original file.
        let mut ordinary_writer = OpenOptions::new().write(true).open(&first_target)?;
        std::io::Write::write_all(&mut ordinary_writer, b"first document")?;
        assert_ne!(first_claim.path(), second_claim.path());
        Ok(())
    }

    #[test]
    fn a_busy_folder_and_reserved_file_report_different_contention() -> io::Result<()> {
        let folder = tempfile::tempdir()?;
        let file = folder.path().join("fixture.pcraft");
        fs::write(&file, b"synthetic document")?;
        let path = file.to_string_lossy();
        let owner = UpdateFileOwnership::new(folder.path())?;
        let peer = UpdateFileOwnership::new(folder.path())?;
        let (_, directory) = resolve(&path)?;
        let gate = owner.lease(directory, "directory", "")?;
        let busy = peer.claim_document(&path).err().unwrap();
        assert_eq!(busy.kind(), ErrorKind::WouldBlock);
        assert_eq!(busy.to_string(), tl!("Another file operation is active in this folder. Try again when it finishes."));
        drop(gate);

        let claim = owner.claim_document(&path)?;
        let held = peer.claim_document(&path).err().unwrap();
        assert_eq!(held.kind(), ErrorKind::WouldBlock);
        assert_eq!(held.to_string(), tl!("The file is reserved by another editor."));
        drop(claim);
        assert!(peer.claim_document(&path).is_ok());
        Ok(())
    }

    #[test]
    fn recovery_requires_its_own_grant_and_the_exact_saved_contents() -> Result<(), Box<dyn std::error::Error>> {
        use photocraft_format::autosave::UpdateRecoveryFile;
        let directory = tempfile::tempdir()?;
        let original = directory.path().join("original.pcraft");
        let path = original.to_str().unwrap();
        let bytes = b"original document";
        fs::write(&original, bytes)?;
        let receiver = UpdateFileOwnership::new(directory.path())?;
        let claim = receiver.claim_document(path)?;
        let reservation = claim.handoff_reservation().clone();
        let identity = claim.identity();
        let revision = claim.handoff_revision();
        let grant_digest = "12".repeat(32);
        let proof = blake3::hash(bytes).to_hex().to_string();
        let current = UpdateRecoveryFile::Claimed { grant_digest: grant_digest.clone(), file_revision: revision.clone(), content_digest: Some(proof.clone()) };
        let legacy = UpdateRecoveryFile::Claimed { grant_digest: grant_digest.clone(), file_revision: revision.clone(), content_digest: None };
        let wrong_grant = UpdateRecoveryFile::Claimed { grant_digest: "34".repeat(32), file_revision: revision.clone(), content_digest: Some(proof) };
        drop(claim);
        drop(receiver);

        let reopened = UpdateFileOwnership::new(directory.path())?;
        reopened.restore_receiver(reservation, grant_digest)?;
        assert!(reopened.claim_recovery_document(path, None).is_err());
        assert!(reopened.claim_recovery_document(path, Some(&legacy)).is_err());
        assert!(reopened.claim_recovery_document(path, Some(&wrong_grant)).is_err());
        assert!(reopened.claim_recovery_document(path, Some(&current)).is_ok());

        fs::write(&original, vec![b'x'; bytes.len()])?;
        OpenOptions::new().write(true).open(&original)?.set_times(std::fs::FileTimes::new().set_modified(identity.modified))?;
        assert_eq!(photocraft_io::FileIdentity::of_path(&original)?, identity);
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
        receiver.restore_receiver(claim.handoff_reservation().clone(), "12".repeat(32))?;
        drop(claim);

        assert!(receiver.reserve_save(&path(&original), None, UpdateSaveMode::RecoveredCopy).is_err());
        assert!(receiver.reserve_save(&path(&existing), None, UpdateSaveMode::RecoveredCopy).is_err());
        let document =
            photocraft_doc::Document::new("recovered draft", photocraft_geom::Size::new(4, 4), photocraft_doc::ColorMode::Rgb, photocraft_doc::SampleType::U8);
        let bytes = photocraft_format::save_to_bytes(&document, &Default::default()).map_err(io::Error::other)?;
        let destination = receiver.reserve_save(&path(&arrived), None, UpdateSaveMode::RecoveredCopy)?;
        fs::write(&arrived, b"separate file arrived")?;
        assert!(destination.write_bytes(&bytes, &|_| {}).is_err());
        assert_eq!(fs::read(arrived)?, b"separate file arrived");
        drop(destination);

        let destination = receiver.reserve_save(&path(&copy), None, UpdateSaveMode::RecoveredCopy)?;
        let wrong_format = photocraft_io::Encoded::Bytes(b"not a PhotoCraft document".to_vec());
        assert_eq!(destination.write_encoded(&wrong_format, &|_| {}).unwrap_err().kind(), ErrorKind::InvalidInput);
        assert!(!copy.exists());
        let mut publication = destination.write_bytes(&bytes, &|_| {})?;
        publication.durability = Err(io::Error::other("injected directory flush failure"));
        let VerifiedUpdateSave::Unconfirmed { file, .. } = destination.published(publication).map_err(io::Error::other)? else {
            panic!("the save should require durability confirmation");
        };
        let claim = file.confirm_file()?;
        assert_eq!(destination.write_bytes(&bytes, &|_| {}).unwrap_err().kind(), ErrorKind::InvalidInput);
        assert!(receiver.reserve_destination(&path(&existing), Some(&claim)).is_err());
        let peer = UpdateFileOwnership::new(directory.path())?;
        assert!(peer.claim_document(&path(&copy)).is_err());

        let error = receiver.reserve_destination(&path(&copy), Some(&claim)).err().expect("the occupied name must be refused at reservation");
        assert_eq!(error.kind(), ErrorKind::AlreadyExists);
        assert_eq!(fs::read(copy)?, bytes);
        assert_eq!(fs::read(original)?, b"current original");
        assert_eq!(fs::read(existing)?, b"other file");
        Ok(())
    }

    #[test]
    fn a_path_change_after_publication_cannot_supply_the_writer_claim() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let target = directory.path().join("target.pcraft");
        let previous = directory.path().join("published.pcraft");
        let owner = UpdateFileOwnership::new(directory.path())?;
        let destination = owner.reserve_destination(target.to_str().unwrap(), None)?;
        let original = b"the editor's document";
        let other = vec![b'x'; original.len()];
        let publication = destination.write_bytes(original, &|_| {})?;
        assert!(publication.durability.is_ok());
        fs::rename(&target, &previous)?;
        fs::write(&target, &other)?;

        assert!(destination.published(publication).is_err());
        assert_eq!(fs::read(target)?, other);
        assert_eq!(fs::read(previous)?, original);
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
        assert!(retained.reserve_destination(&path(&directory.path().join("unused.pcraft")), None).is_ok());
        let recovery_writer = UpdateFileOwnership::new(directory.path())?;
        assert!(recovery_writer.claim_document(&path(&original)).is_ok());
        Ok(())
    }
}

//! Autosave and crash recovery (architecture §9): the same incremental writer
//! saves a document *snapshot* into a recovery directory on a background
//! thread, so the UI never blocks.
//!
//! Layout: `<recovery_dir>/<key>.pcraft/` (directory bundles, so repeated
//! autosaves write only changed tiles) plus `<key>.json` with
//! [`RecoveryInfo`]. A bounded set of locks serializes snapshot replacement and
//! cleanup across app processes. The committed manifest identifies the snapshot. Native targets only (threads and a filesystem).
//!
//! [`RecoveryStore`] is the app-facing lifecycle: an entry is only deleted once
//! the document is saved or closed, never just because it was recovered.

use std::collections::BTreeSet;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use photocraft_doc::Document;
use serde::{Deserialize, Serialize};

use crate::{ByteSource, FormatError, PcraftWriter, Result, SaveOptions, SaveStats, manifest::Hash};

/// Sidecar describing an autosave.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecoveryInfo {
    pub key: String,
    pub document_name: String,
    /// Where the user last saved the document, if anywhere.
    pub original_path: Option<String>,
    /// A path decision recorded by the admitted update editor for this snapshot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_file: Option<UpdateRecoveryFile>,
    /// Seconds since the Unix epoch.
    pub saved_at: u64,
    pub revision: u64,
}

/// Whether this snapshot can keep the original editor's protected save path on restart.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum UpdateRecoveryFile {
    Detached,
    Claimed {
        grant_digest: String,
        file_revision: String,
        /// Legacy records lack a content proof and must reopen as unsaved copies.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        content_digest: Option<String>,
    },
}

/// One recoverable document found by [`list_recovery`].
#[derive(Debug, Clone)]
pub struct RecoveryEntry {
    pub info: RecoveryInfo,
    pub bundle: PathBuf,
    committed_manifest: Hash,
}

impl PartialEq for RecoveryEntry {
    fn eq(&self, other: &Self) -> bool {
        self.info == other.info && self.bundle == other.bundle && self.committed_manifest == other.committed_manifest
    }
}

pub(crate) struct RecoveryWrite<'a> {
    pub info: &'a RecoveryInfo,
    pub write_id: &'a str,
    pub attempted_manifest: &'a mut Option<Hash>,
}

struct Job {
    snapshot: Arc<Document>,
    info: RecoveryInfo,
    opts: SaveOptions,
}

/// One completed revision's disk-write outcome (distinct from enqueue success).
type SaveOutcome = (u64, std::result::Result<(), String>);
type CompletedWrites = Arc<Mutex<Vec<SaveOutcome>>>;

/// The exact snapshot a worker or recovered document may replace or remove.
#[derive(Clone)]
struct RecoveryLease {
    target: Arc<Mutex<RecoveryTarget>>,
    fallback: Option<String>,
    #[cfg(test)]
    test_write_pause: Option<TestPause>,
}

struct RecoveryTarget {
    key: String,
    manifest: Option<Hash>,
    attempted_manifest: Option<Hash>,
    unreadable_at_open: Option<String>,
}

impl RecoveryTarget {
    fn new(key: String, manifest: Option<Hash>) -> Self {
        Self { key, manifest, attempted_manifest: None, unreadable_at_open: None }
    }

    /// Called while holding the key lock. An unsuccessful read leaves the attempted identity
    /// available for retry. A successful read can acknowledge only this worker's exact write.
    fn observe_snapshot(&mut self, bundle: &Path) -> Result<Option<Hash>> {
        let current = snapshot_digest(bundle)?;
        if let Some(attempted) = self.attempted_manifest.take()
            && current.as_ref() == Some(&attempted)
        {
            self.manifest = Some(attempted);
        }
        if current.is_none() {
            self.unreadable_at_open = None;
        }
        Ok(current)
    }
}

impl RecoveryLease {
    fn new(target: RecoveryTarget, fallback: Option<String>) -> Self {
        Self {
            target: Arc::new(Mutex::new(target)),
            fallback,
            #[cfg(test)]
            test_write_pause: None,
        }
    }
}

/// Per-instance test gate for a specific autosave/cleanup boundary; absent from production builds.
#[cfg(test)]
#[derive(Clone, Default)]
struct TestPause(Arc<(Mutex<(bool, bool)>, std::sync::Condvar)>);

#[cfg(test)]
impl TestPause {
    fn pause(&self) {
        let (state, changed) = &*self.0;
        let mut state = state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        state.0 = true;
        changed.notify_all();
        while !state.1 {
            state = changed.wait(state).unwrap_or_else(std::sync::PoisonError::into_inner);
        }
    }

    fn wait_until_entered(&self) {
        let (state, changed) = &*self.0;
        let mut state = state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        while !state.0 {
            state = changed.wait(state).unwrap_or_else(std::sync::PoisonError::into_inner);
        }
    }

    fn release(&self) {
        let (state, changed) = &*self.0;
        let mut state = state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        state.1 = true;
        changed.notify_all();
    }
}

fn recovery_key_hash(key: &str) -> Hash {
    // Use the same lock bucket for names which can alias on a case-insensitive volume.
    crate::store::hash_bytes(key.to_ascii_lowercase().as_bytes())
}

fn recovery_identity_hash(key: &str) -> Hash {
    // Persistent records must distinguish legacy keys that alias only in the lock bucket.
    crate::store::hash_bytes(key.as_bytes())
}

fn open_recovery_lock(dir: &Path, key_hash: &str) -> Result<std::fs::File> {
    create_owner_only(dir, true)?;
    // Permanent bounded buckets are never unlinked while another process can hold one.
    let path = dir.join(format!(".recovery-lock-{}", &key_hash[..2]));
    #[cfg(unix)]
    let lock = {
        use rustix::fs::{Mode, OFlags, open};
        let flags = OFlags::RDWR | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        std::fs::File::from(open(&path, flags, Mode::RUSR | Mode::WUSR).map_err(std::io::Error::from)?)
    };
    #[cfg(not(unix))]
    let lock = {
        let mut options = std::fs::OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
            options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        }
        options.open(&path)?
    };
    let metadata = lock.metadata()?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(FormatError::corrupt("recovery lock is a reparse point"));
        }
    }
    if !metadata.is_file() {
        return Err(FormatError::corrupt("recovery lock is not a regular file"));
    }
    Ok(lock)
}

fn recovery_busy() -> FormatError {
    std::io::Error::new(std::io::ErrorKind::WouldBlock, "recovery is busy; operation can be retried").into()
}

fn lock_recovery_write(dir: &Path, key: &str) -> Result<std::fs::File> {
    let lock = open_recovery_lock(dir, &recovery_key_hash(key))?;
    let deadline = Instant::now() + Duration::from_millis(250);
    loop {
        match lock.try_lock() {
            Ok(()) => return Ok(lock),
            Err(std::fs::TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(std::fs::TryLockError::WouldBlock) => return Err(recovery_busy()),
            Err(std::fs::TryLockError::Error(error)) => return Err(error.into()),
        }
    }
}

fn new_recovery_token() -> String {
    static TOKENS: AtomicU64 = AtomicU64::new(0);
    let time = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    format!("{:x}-{:x}-{:x}", std::process::id(), time, TOKENS.fetch_add(1, Ordering::Relaxed))
}

fn recovery_bundle(dir: &Path, key: &str) -> PathBuf {
    dir.join(format!("{key}.pcraft"))
}

fn snapshot_digest(bundle: &Path) -> Result<Option<Hash>> {
    Ok(recovery_manifest_bytes(bundle, &crate::LoadOptions::default())?.map(|bytes| crate::store::hash_bytes(&bytes)))
}

fn recovery_manifest_bytes(bundle: &Path, opts: &crate::LoadOptions) -> Result<Option<Vec<u8>>> {
    let Some(bundle_meta) = metadata_if_present(bundle)? else { return Ok(None) };
    if !bundle_meta.is_dir() {
        return Err(FormatError::corrupt("recovery bundle is not a directory"));
    }
    let Some(manifest_meta) = metadata_if_present(&bundle.join(crate::store::MANIFEST))? else { return Ok(None) };
    if !manifest_meta.is_file() {
        return Err(FormatError::corrupt("recovery manifest is not a regular file"));
    }
    let source = crate::store::DirSource::new(bundle, opts)?;
    source.get(crate::store::MANIFEST, opts.max_manifest_bytes).map(Some)
}

fn metadata_if_present(path: &Path) -> std::io::Result<Option<std::fs::Metadata>> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn remove_entry_if_current(dir: &Path, lease: &RecoveryLease) -> Result<()> {
    let mut target = match lease.target.try_lock() {
        Ok(target) => target,
        Err(std::sync::TryLockError::Poisoned(error)) => error.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => return Err(recovery_busy()),
    };
    let result = remove_entry_for_target(dir, &mut target);
    if let Err(error) = result {
        if let Err(intent_error) = record_discard_intent(dir, &target) {
            return Err(std::io::Error::other(format!("{error}; could not remember the recovery discard: {intent_error}")).into());
        }
        return Err(error);
    }
    Ok(())
}

const DISCARDED_SUFFIX: &str = ".recovery-discarded";
const DISCARD_INTENT_SUFFIX: &str = ".recovery-discard-intent";

fn record_discard_intent(dir: &Path, target: &RecoveryTarget) -> Result<()> {
    if target.unreadable_at_open.is_some() || sanitize(&target.key) != target.key {
        return Ok(());
    }
    let key_hash = recovery_identity_hash(&target.key);
    for digest in target.manifest.iter().chain(&target.attempted_manifest) {
        let intent = dir.join(format!(".{key_hash}-{digest}{DISCARD_INTENT_SUFFIX}"));
        crate::atomic::atomic_write_no_follow(&intent, target.key.as_bytes())?;
    }
    Ok(())
}

/// Retry saved intents before listing recoverable snapshots. A still-busy intent
/// filters only its own committed digest, never a replacement with the same key.
fn replay_discard_intents(dir: &Path) -> BTreeSet<(String, Hash)> {
    let mut pending = BTreeSet::new();
    let Ok(entries) = std::fs::read_dir(dir) else { return pending };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some((key, digest)) = read_discard_intent(&path, &entry.file_name().to_string_lossy()) else { continue };
        if remove_entry_if_snapshot(dir, &key, &digest).is_ok() {
            let _ = std::fs::remove_file(path);
        } else {
            pending.insert((key, digest));
        }
    }
    pending
}

fn discard_intent_hash_matches(key: &str, hash: &str) -> bool {
    recovery_identity_hash(key) == hash || recovery_key_hash(key) == hash
}

fn is_hash(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn parse_discard_intent_name(name: &str) -> Option<(&str, &str)> {
    let identity = name.strip_prefix('.')?.strip_suffix(DISCARD_INTENT_SUFFIX)?;
    let (key_hash, digest) = identity.split_once('-')?;
    (is_hash(key_hash) && is_hash(digest)).then_some((key_hash, digest))
}

fn read_discard_intent(path: &Path, name: &str) -> Option<(String, Hash)> {
    let (key_hash, digest) = parse_discard_intent_name(name)?;
    let key = read_sidecar_bounded(path, 1024).and_then(|bytes| String::from_utf8(bytes).ok())?;
    (sanitize(&key) == key && discard_intent_hash_matches(&key, key_hash)).then(|| (key, digest.to_owned()))
}

/// Read pending exact snapshot identities without replaying their destructive cleanup.
fn pending_discard_intents(dir: &Path) -> BTreeSet<(String, Hash)> {
    let mut pending = BTreeSet::new();
    let Ok(entries) = std::fs::read_dir(dir) else { return pending };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if let Some(identity) = read_discard_intent(&entry.path(), &name.to_string_lossy()) {
            pending.insert(identity);
        }
    }
    pending
}

fn remove_entry_if_snapshot(dir: &Path, key: &str, expected: &Hash) -> Result<()> {
    remove_entry_for_target(dir, &mut RecoveryTarget::new(key.into(), Some(expected.clone())))
}

fn remove_entry_for_target(dir: &Path, target: &mut RecoveryTarget) -> Result<()> {
    if target.manifest.is_none() && target.attempted_manifest.is_none() && target.unreadable_at_open.is_none() {
        return Ok(());
    }
    if sanitize(&target.key) != target.key {
        return Err(FormatError::corrupt("recovery entry key contains path components"));
    }
    let bundle = recovery_bundle(dir, &target.key);
    let lock_hash = recovery_key_hash(&target.key);
    let identity_hash = recovery_identity_hash(&target.key);
    let lock = open_recovery_lock(dir, &lock_hash)?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => return Err(recovery_busy()),
        Err(std::fs::TryLockError::Error(error)) => return Err(error.into()),
    }
    let current = target.observe_snapshot(&bundle)?;
    if let Some(cause) = &target.unreadable_at_open {
        return Err(std::io::Error::other(format!("cannot discard a recovery snapshot whose initial identity could not be read: {cause}")).into());
    }
    let Some(expected) = target.manifest.as_ref() else { return Ok(()) };
    let retired = dir.join(format!(".{lock_hash}-{identity_hash}-{expected}{DISCARDED_SUFFIX}"));
    let sidecar = dir.join(format!("{}.json", target.key));
    if let Some(meta) = metadata_if_present(&retired)? {
        if !meta.is_dir() {
            return Err(FormatError::corrupt("retired recovery bundle is not a directory"));
        }
        // A prior retirement may have moved the bundle before sidecar cleanup failed.
        if current.is_none() {
            remove_recovery_sidecar(&sidecar)?;
        }
        remove_discarded_bundle(&retired)?;
    }
    if current.as_ref() != Some(expected) {
        return Ok(());
    }
    if let Some(meta) = metadata_if_present(&sidecar)?
        && !meta.is_file()
        && !meta.file_type().is_symlink()
    {
        return Err(FormatError::corrupt("recovery sidecar is not a file"));
    }
    // Claim a fresh directory exclusively, then move the directory bundle into it
    // with an ordinary rename. Keep legacy metadata intact until that move succeeds.
    create_owner_only(&retired, false)?;
    std::fs::rename(&bundle, retired.join("snapshot"))?;
    remove_recovery_sidecar(&sidecar)?;
    remove_discarded_bundle(&retired)
}

fn remove_recovery_sidecar(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn remove_discarded_bundle(path: &Path) -> Result<()> {
    if let Some(meta) = metadata_if_present(path)? {
        if !meta.is_dir() {
            return Err(FormatError::corrupt("retired recovery bundle is not a directory"));
        }
        std::fs::remove_dir_all(path)?;
    }
    Ok(())
}

/// Background autosaver for one document. Requests are coalesced: if saves
/// arrive faster than they complete, only the newest snapshot is written.
pub struct Autosaver {
    dir: PathBuf,
    key: String,
    lease: RecoveryLease,
    tx: Option<Sender<Job>>,
    handle: Option<JoinHandle<()>>,
    last: Arc<Mutex<Option<Result<SaveStats>>>>,
    /// Per-request write outcomes, delivered to the desktop without blocking its frame.
    completed: CompletedWrites,
}

fn sanitize(key: &str) -> String {
    let s: String = key.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    if s.is_empty() { "untitled".into() } else { s }
}

impl Autosaver {
    /// `key` identifies the document across autosaves (e.g. its DocId).
    pub fn new(recovery_dir: impl Into<PathBuf>, key: &str) -> Self {
        let dir = recovery_dir.into();
        let key = sanitize(key);
        let target = match snapshot_digest(&recovery_bundle(&dir, &key)) {
            Ok(manifest) => RecoveryTarget::new(key, manifest),
            Err(error) => RecoveryTarget { unreadable_at_open: Some(error.to_string()), ..RecoveryTarget::new(key, None) },
        };
        Self::new_with_lease(dir, RecoveryLease::new(target, None))
    }

    fn new_with_lease(dir: PathBuf, lease: RecoveryLease) -> Self {
        let key = lease.target.lock().unwrap_or_else(std::sync::PoisonError::into_inner).key.clone();
        let (tx, rx) = mpsc::channel::<Job>();
        let last = Arc::new(Mutex::new(None));
        let completed = Arc::new(Mutex::new(Vec::new()));
        let worker_dir = dir.clone();
        let last2 = last.clone();
        let completed2 = completed.clone();
        let lease2 = lease.clone();
        // A thread that never started must not look like a working autosave: record the
        // failure where `last_result`/`flush` report it, so recovery health checks see it.
        let spawned = std::thread::Builder::new().name(format!("autosave-{key}")).spawn(move || worker(rx, &worker_dir, last2, completed2, lease2));
        let handle = match spawned {
            Ok(h) => Some(h),
            Err(e) => {
                note(&last, Err(FormatError::Io(std::io::Error::other(format!("the autosave thread could not start: {e}")))));
                None
            }
        };
        Autosaver { dir, key, lease, tx: Some(tx), handle, last, completed }
    }

    pub fn bundle_path(&self) -> PathBuf {
        self.dir.join(format!("{}.pcraft", self.key))
    }

    /// Queue a snapshot for saving (returns immediately). Existing callers that only
    /// need best-effort autosaving can use this; the app uses `request_checked`.
    pub fn request(&self, snapshot: Arc<Document>, revision: u64, original_path: Option<String>, opts: SaveOptions) {
        let _ = self.request_checked(snapshot, revision, original_path, opts);
    }

    /// Queue a snapshot, reporting a worker that could not start or has stopped.
    /// Success here means queued, not written: use `take_completed` for write outcomes.
    pub fn request_checked(&self, snapshot: Arc<Document>, revision: u64, original_path: Option<String>, opts: SaveOptions) -> std::result::Result<(), String> {
        self.request_with_update_file(snapshot, revision, original_path, opts, None)
    }

    fn request_with_update_file(
        &self,
        snapshot: Arc<Document>,
        revision: u64,
        original_path: Option<String>,
        opts: SaveOptions,
        update_file: Option<UpdateRecoveryFile>,
    ) -> std::result::Result<(), String> {
        let info = RecoveryInfo {
            key: self.key.clone(),
            document_name: snapshot.name.clone(),
            original_path,
            update_file,
            saved_at: SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0),
            revision,
        };
        self.tx
            .as_ref()
            .ok_or_else(|| "autosave worker is stopped".to_string())?
            .send(Job { snapshot, info, opts })
            .map_err(|_| self.last_result().and_then(std::result::Result::err).unwrap_or_else(|| "autosave worker is unavailable".to_string()))
    }

    /// Drain completed write results without waiting for the worker.
    pub fn take_completed(&self) -> Vec<(u64, std::result::Result<(), String>)> {
        self.completed.lock().map(|mut results| std::mem::take(&mut *results)).unwrap_or_default()
    }

    /// Result of the most recent completed save.
    pub fn last_result(&self) -> Option<std::result::Result<SaveStats, String>> {
        let g = self.last.lock().ok()?;
        g.as_ref().map(|r| r.as_ref().map(|s| *s).map_err(|e| e.to_string()))
    }

    /// Finish pending saves and stop the thread.
    pub fn flush(mut self) -> Option<std::result::Result<SaveStats, String>> {
        self.shutdown();
        self.last_result()
    }

    /// The document was saved normally or closed: drop its recovery data.
    pub fn discard(mut self) -> Result<()> {
        self.shutdown();
        remove_entry_if_current(&self.dir, &self.lease)
    }

    fn shutdown(&mut self) {
        self.tx.take();
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for Autosaver {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Create bundle folder `dir`, and the recovery folder when it is missing. On Unix every folder
/// made here is owner-only (`0o700`): autosaves are unsaved documents, and with the default mode
/// other accounts on the machine could read them. A recovery folder that already exists keeps its
/// mode.
fn create_owner_only(dir: &Path, recursive: bool) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(recursive);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

fn worker(rx: Receiver<Job>, recovery_dir: &Path, last: Arc<Mutex<Option<Result<SaveStats>>>>, completed: CompletedWrites, lease: RecoveryLease) {
    let mut writer = PcraftWriter::new();
    while let Ok(mut job) = rx.recv() {
        // Coalesce: skip to the newest queued snapshot.
        while let Ok(newer) = rx.try_recv() {
            job = newer;
        }
        let r = save_job(&mut writer, recovery_dir, &mut job, &lease);
        if let Ok(mut results) = completed.lock() {
            results.push((job.info.revision, r.as_ref().map(|_| ()).map_err(ToString::to_string)));
        }
        if let Ok(mut g) = last.lock() {
            *g = Some(r);
        }
    }
}

fn save_job(writer: &mut PcraftWriter, dir: &Path, job: &mut Job, lease: &RecoveryLease) -> Result<SaveStats> {
    let mut target = lease.target.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(stats) = save_snapshot(writer, dir, job, &mut target, lease)? {
        return Ok(stats);
    }
    // If someone saved the recovered key since we loaded it, keep this editor's
    // subsequent changes recoverable under its own key instead of taking over.
    if let Some(fallback) = &lease.fallback {
        *target = RecoveryTarget::new(format!("{fallback}-{}", new_recovery_token()), None);
        if let Some(stats) = save_snapshot(writer, dir, job, &mut target, lease)? {
            return Ok(stats);
        }
    }
    Err(FormatError::Io(std::io::Error::other("autosave was superseded by a newer recovery snapshot")))
}

fn save_snapshot(writer: &mut PcraftWriter, dir: &Path, job: &mut Job, target: &mut RecoveryTarget, _lease: &RecoveryLease) -> Result<Option<SaveStats>> {
    let _lock = lock_recovery_write(dir, &target.key)?;
    let bundle = recovery_bundle(dir, &target.key);
    if target.observe_snapshot(&bundle)? != target.manifest {
        if let Some(cause) = &target.unreadable_at_open {
            return Err(std::io::Error::other(format!("autosave could not establish the existing snapshot identity at open: {cause}")).into());
        }
        return Ok(None);
    }
    #[cfg(test)]
    if let Some(pause) = &_lease.test_write_pause {
        pause.pause();
    }
    let key = target.key.as_str();
    job.info.key.clear();
    job.info.key.push_str(key);
    let sidecar = serde_json::to_vec_pretty(&job.info)?;
    create_owner_only(&bundle, true)?;
    let write = new_recovery_token();
    let stats = writer.save_recovery_dir(
        &job.snapshot,
        &bundle,
        &job.opts,
        Some(RecoveryWrite { info: &job.info, write_id: &write, attempted_manifest: &mut target.attempted_manifest }),
    )?;
    // Keep the committed identity even if refreshing the legacy sidecar fails.
    target.manifest = target.attempted_manifest.take();
    write_sidecar(&dir.join(format!("{key}.json")), &sidecar)?;
    Ok(Some(stats))
}

/// Publish a recovery sidecar atomically: a flushed temporary file renamed over the old one.
///
/// The replacing step is a plain rename on every platform, never `ReplaceFileW` (what
/// [`crate::atomic::RealFs`] uses on Windows to keep a user file's ACL and named streams). That
/// call first moves the old file to a backup name and only then moves the new one in, so for a
/// moment `<key>.json` does not exist: a listing in between took the entry for a sidecar-less
/// bundle and listed it twice, or not at all (#9034). A rename swaps the name in one step, and
/// recovery data is private to the app, so there is no metadata to keep.
fn write_sidecar(path: &Path, bytes: &[u8]) -> Result<()> {
    // The atomic writer follows a symlink at its destination; a link planted at the sidecar's
    // name in the recovery folder must not redirect the write, so it is replaced, not followed.
    if let Ok(meta) = std::fs::symlink_metadata(path)
        && meta.file_type().is_symlink()
    {
        // Windows removes a directory symlink with `remove_dir`, not `remove_file`.
        #[cfg(windows)]
        let dir_link = std::os::windows::fs::FileTypeExt::is_symlink_dir(&meta.file_type());
        #[cfg(not(windows))]
        let dir_link = false;
        if dir_link { std::fs::remove_dir(path)? } else { std::fs::remove_file(path)? }
    }
    struct SidecarFs;
    impl crate::atomic::AtomicFs for SidecarFs {
        // As before: Windows refuses a read-only sidecar up front, Unix replaces it.
        #[cfg(not(unix))]
        fn is_readonly(&self, path: &Path) -> bool {
            crate::atomic::RealFs.is_readonly(path)
        }
        fn write_new(&self, tmp: &Path, bytes: &[u8]) -> std::io::Result<()> {
            #[cfg(unix)]
            {
                use std::io::Write;
                use std::os::unix::fs::OpenOptionsExt;
                let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(tmp)?;
                f.write_all(bytes)?;
                crate::atomic::sync_file(&f)
            }
            #[cfg(not(unix))]
            {
                crate::atomic::RealFs.write_new(tmp, bytes)
            }
        }
        fn rename(&self, from: &Path, to: &Path) -> std::io::Result<()> {
            crate::atomic::RealFs.rename(from, to)
        }
        // `replace_existing` keeps the trait's default: this same one-step rename.
        fn remove(&self, path: &Path) -> std::io::Result<()> {
            crate::atomic::RealFs.remove(path)
        }
        fn sync_dir(&self, dir: &Path) -> std::io::Result<()> {
            crate::atomic::RealFs.sync_dir(dir)
        }
        fn copy_metadata(&self, from: &Path, to: &Path) -> std::io::Result<()> {
            crate::atomic::RealFs.copy_metadata(from, to)
        }
    }
    crate::atomic::atomic_write_with(&SidecarFs, crate::atomic::RenameRetry::platform(), path, bytes)?;
    Ok(())
}

fn read_sidecar_bounded(path: &Path, max: usize) -> Option<Vec<u8>> {
    use std::io::Read;
    #[cfg(unix)]
    let mut file = {
        use rustix::fs::{Mode, OFlags, open};
        let fd = open(path, OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC, Mode::empty()).ok()?;
        let file = std::fs::File::from(fd);
        if !file.metadata().ok()?.is_file() {
            return None;
        }
        let _ = rustix::fs::fcntl_setfl(&file, OFlags::empty());
        file
    };
    #[cfg(not(unix))]
    let mut file = {
        if !std::fs::symlink_metadata(path).ok()?.file_type().is_file() {
            return None;
        }
        let file = std::fs::File::open(path).ok()?;
        if !file.metadata().ok()?.is_file() {
            return None;
        }
        file
    };
    let mut bytes = Vec::new();
    (&mut file).take((max as u64).saturating_add(1)).read_to_end(&mut bytes).ok()?;
    if bytes.len() > max {
        return None;
    }
    Some(bytes)
}

/// Recoverable documents in `recovery_dir`, newest first. A sidecar must be named after its own
/// (sanitized) key, so a stray or hand-edited one can never point outside the directory.
///
/// Each key is looked at once, after the directory has been read: an autosave may publish a
/// document's first sidecar while the listing runs, and judging the bundle and the sidecar as
/// each name came up listed that bundle twice, or not at all.
pub fn list_recovery(recovery_dir: &Path) -> Vec<RecoveryEntry> {
    list_recovery_entries(recovery_dir, false).entries
}

/// A recovery listing can contain unreadable snapshots alongside valid ones.
#[derive(Default)]
pub struct RecoveryDiscovery {
    pub entries: Vec<RecoveryEntry>,
    pub unreadable: Vec<(String, FormatError)>,
}

/// Discover startup snapshots without assigning ownership to unreadable entries.
pub fn discover_recovery(recovery_dir: &Path) -> RecoveryDiscovery {
    let pending = replay_discard_intents(recovery_dir);
    let mut listing = list_recovery_entries(recovery_dir, false);
    if !pending.is_empty() {
        listing.entries.retain(|entry| !pending.contains(&(entry.info.key.clone(), entry.committed_manifest.clone())));
    }
    listing
}

/// Reopen the updated editor's private profile. Its committed snapshot and metadata
/// can be newer than the sidecar if the app stopped between those publications.
pub fn list_updated_recovery(recovery_dir: &Path) -> Vec<RecoveryEntry> {
    list_recovery_entries(recovery_dir, true).entries
}

fn list_recovery_entries(recovery_dir: &Path, updated_profile: bool) -> RecoveryDiscovery {
    let Ok(rd) = std::fs::read_dir(recovery_dir) else {
        return RecoveryDiscovery::default();
    };
    let keys: BTreeSet<String> = rd
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            name.strip_suffix(".json").or_else(|| name.strip_suffix(".pcraft")).map(str::to_string)
        })
        .collect();
    let mut out = RecoveryDiscovery::default();
    for key in keys {
        match read_recovery_entry(recovery_dir, &key, updated_profile) {
            Ok(Some(entry)) => out.entries.push(entry),
            Ok(None) => {}
            Err(error) => out.unreadable.push((key, error)),
        }
    }
    out.entries.sort_by(|a, b| b.info.saved_at.cmp(&a.info.saved_at).then(a.info.key.cmp(&b.info.key)));
    out
}

fn recovery_entry(recovery_dir: &Path, key: &str) -> Option<RecoveryEntry> {
    read_recovery_entry(recovery_dir, key, false).ok().flatten()
}

fn read_recovery_entry(recovery_dir: &Path, key: &str, updated_profile: bool) -> Result<Option<RecoveryEntry>> {
    let bundle = recovery_bundle(recovery_dir, key);
    let Some((manifest, saved_at, committed_manifest)) = committed_manifest(&bundle, key)? else { return Ok(None) };
    let crate::manifest::DocM { name, committed_recovery, .. } = manifest.document;
    let sidecar = recovery_dir.join(format!("{key}.json"));
    let fallback = || RecoveryInfo {
        key: key.to_owned(),
        document_name: name.clone(),
        original_path: None,
        update_file: updated_profile.then_some(UpdateRecoveryFile::Detached),
        saved_at,
        revision: 0,
    };
    // The protected update profile has its own authority to use the metadata
    // it committed. Normal recovery still reads those private entries as legacy.
    let info = if let Some(metadata) = committed_recovery.filter(|info| updated_profile || info.get("update_file").is_none()) {
        let info = serde_json::from_value::<RecoveryInfo>(metadata).ok().filter(|info| info.key == key).unwrap_or_else(fallback);
        if updated_profile && info.update_file.is_none() { detached_recovery_info(info) } else { info }
    } else if let Some(bytes) = read_sidecar_bounded(&sidecar, 1 << 20) {
        let Some(info) = serde_json::from_slice::<RecoveryInfo>(&bytes).ok().filter(|info| info.key == key) else { return Ok(None) };
        if updated_profile {
            // Only metadata committed with this snapshot can authorize its protected file path.
            detached_recovery_info(info)
        } else {
            info
        }
    } else if metadata_if_present(&sidecar)?.is_none() {
        fallback()
    } else {
        return Ok(None);
    };
    Ok(Some(RecoveryEntry { info, bundle, committed_manifest }))
}

fn detached_recovery_info(mut info: RecoveryInfo) -> RecoveryInfo {
    info.original_path = None;
    info.update_file = Some(UpdateRecoveryFile::Detached);
    info
}

fn committed_manifest(bundle: &Path, key: &str) -> Result<Option<(crate::Manifest, u64, Hash)>> {
    if key.is_empty() || sanitize(key) != key || !metadata_if_present(bundle)?.is_some_and(|m| m.is_dir()) {
        return Ok(None);
    }
    let Some(meta) = metadata_if_present(&bundle.join(crate::store::MANIFEST))? else { return Ok(None) };
    let opts = crate::LoadOptions::default();
    let Some(raw) = recovery_manifest_bytes(bundle, &opts)? else { return Ok(None) };
    let manifest = crate::store::read_manifest_bytes(&raw, &opts)?;
    let saved_at = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
    Ok(Some((manifest, saved_at, crate::store::hash_bytes(&raw))))
}

fn recover_if_current(entry: &RecoveryEntry) -> Result<Option<Document>> {
    let opts = crate::LoadOptions::default();
    let source = crate::store::DirSource::new(&entry.bundle, &opts)?;
    let raw = source.get(crate::store::MANIFEST, opts.max_manifest_bytes)?;
    if crate::store::hash_bytes(&raw) != entry.committed_manifest {
        return Ok(None);
    }
    let manifest = crate::store::read_manifest_bytes(&raw, &opts)?;
    crate::store::load_manifest(&source, &opts, &manifest).map(|(doc, _)| Some(doc))
}

/// Load the exact listed snapshot.
pub fn recover(entry: &RecoveryEntry) -> Result<Document> {
    let pending = pending_discard_intents(entry.bundle.parent().unwrap_or(&entry.bundle));
    recover_with_pending(entry, &pending)
}

fn recover_with_pending(entry: &RecoveryEntry, pending: &BTreeSet<(String, Hash)>) -> Result<Document> {
    if pending.contains(&(entry.info.key.clone(), entry.committed_manifest.clone())) {
        return Err(FormatError::corrupt("the recovery snapshot has a pending discard"));
    }
    recover_if_current(entry)?.ok_or_else(|| FormatError::corrupt("the recovery snapshot changed after it was listed"))
}

/// Load a snapshot for ordinary startup, refreshing its contents and metadata together
/// if another editor committed to the same key after discovery.
pub fn recover_latest(recovery_dir: &Path, entry: RecoveryEntry) -> Result<(RecoveryEntry, Document)> {
    if sanitize(&entry.info.key) != entry.info.key || entry.bundle != recovery_bundle(recovery_dir, &entry.info.key) {
        return Err(FormatError::corrupt("recovery entry belongs to a different folder"));
    }
    let pending = pending_discard_intents(recovery_dir);
    let failure = if pending.contains(&(entry.info.key.clone(), entry.committed_manifest.clone())) {
        Some(FormatError::corrupt("the recovery snapshot has a pending discard"))
    } else {
        match recover_if_current(&entry) {
            Ok(Some(doc)) => return Ok((entry, doc)),
            Ok(None) => None,
            Err(error) => Some(error),
        }
    };
    // A writer may retire an old tile while this reader is decoding it. Retry only
    // a newer committed snapshot, with the metadata that belongs to that snapshot.
    let current = recovery_entry(recovery_dir, &entry.info.key)
        .filter(|current| failure.is_none() || current.committed_manifest != entry.committed_manifest)
        .ok_or_else(|| failure.unwrap_or_else(|| FormatError::corrupt("the recovery snapshot changed and could not be rediscovered")))?;
    // Read the intents again after looking up the replacement: a peer can
    // record a discard for that revision while this reader is refreshing.
    let doc = recover(&current)?;
    Ok((current, doc))
}

/// Delete a recovery entry.
pub fn discard_recovery(recovery_dir: &Path, entry: &RecoveryEntry) -> Result<()> {
    if entry.bundle != recovery_bundle(recovery_dir, &entry.info.key) {
        return Err(FormatError::corrupt("recovery entry belongs to a different folder"));
    }
    remove_entry_if_snapshot(recovery_dir, &entry.info.key, &entry.committed_manifest)
}

/// The crash-recovery autosaves of one app session, keyed by document id (the `DocId` value).
///
/// New documents save under `doc-<session>-<id>`, with a `<session>` unique to this store: ids
/// restart every launch, so a new document must never overwrite an entry an earlier launch left.
/// A recovered document [adopts](Self::adopt) the entry it was loaded from. Its autosaves replace
/// that entry in place (each save is atomic, so the old copy stays loadable until the new one is
/// complete), and saving or closing it removes the entry. Nothing is deleted just because it was
/// recovered, so a second crash before the next autosave loses nothing.
#[cfg(not(target_arch = "wasm32"))]
pub struct RecoveryStore {
    dir: PathBuf,
    session: String,
    savers: HashMap<u64, Autosaver>,
    completed: Vec<(u64, u64, std::result::Result<(), String>)>,
    adopted: HashMap<u64, RecoveryLease>,
    cleanup: HashMap<u64, Vec<RecoveryLease>>,
    pending_discards: HashMap<u64, Vec<RecoveryLease>>,
    discard_retry: Option<JoinHandle<Vec<RecoveryLease>>>,
    next_discard_retry: Option<Instant>,
    committed_metadata: bool,
    #[cfg(test)]
    test_write_pause: Option<TestPause>,
    #[cfg(test)]
    test_cleanup_pause: Option<TestPause>,
    #[cfg(test)]
    test_discard_started: Option<Sender<()>>,
}

#[cfg(not(target_arch = "wasm32"))]
impl RecoveryStore {
    pub fn new(recovery_dir: impl Into<PathBuf>) -> Self {
        Self::in_profile(recovery_dir.into(), false)
    }

    /// Save recovery metadata with the manifest in the updated editor's private profile.
    pub fn for_updated_profile(recovery_dir: PathBuf) -> Self {
        Self::in_profile(recovery_dir, true)
    }

    fn in_profile(dir: PathBuf, committed_metadata: bool) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static STORES: AtomicU64 = AtomicU64::new(0);
        let t = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let session = format!("{t:x}_{:x}_{:x}", std::process::id(), STORES.fetch_add(1, Ordering::Relaxed));
        sweep_orphans(&dir, ORPHAN_AGE);
        RecoveryStore {
            dir,
            session,
            savers: HashMap::new(),
            completed: Vec::new(),
            adopted: HashMap::new(),
            cleanup: HashMap::new(),
            pending_discards: HashMap::new(),
            discard_retry: None,
            next_discard_retry: None,
            committed_metadata,
            #[cfg(test)]
            test_write_pause: None,
            #[cfg(test)]
            test_cleanup_pause: None,
            #[cfg(test)]
            test_discard_started: None,
        }
    }

    /// Load every recoverable document, newest first, with the entry it came from. Nothing is
    /// deleted: [`adopt`](Self::adopt) each document the app opens. Entries that fail to load stay
    /// on disk untouched.
    pub fn recover(&self) -> Vec<(RecoveryEntry, Document)> {
        let entries = list_recovery_entries(&self.dir, self.committed_metadata).entries;
        let pending = pending_discard_intents(&self.dir);
        entries.into_iter().filter_map(|e| recover_with_pending(&e, &pending).ok().map(|doc| (e, doc))).collect()
    }

    /// Remember the exact snapshot loaded for this document. Merely adopting an
    /// entry does not change any on-disk state or interrupt another autosaver.
    pub fn adopt(&mut self, doc_id: u64, entry: &RecoveryEntry) -> Result<()> {
        if entry.bundle != recovery_bundle(&self.dir, &entry.info.key) {
            return Err(FormatError::corrupt("recovery entry belongs to a different folder"));
        }
        if let Some(mut saver) = self.savers.remove(&doc_id) {
            saver.shutdown();
            self.completed.extend(saver.take_completed().into_iter().map(|(revision, result)| (doc_id, revision, result)));
            self.cleanup.entry(doc_id).or_default().push(saver.lease.clone());
        }
        let fallback = format!("doc-{}-{doc_id}", self.session);
        let target = RecoveryTarget::new(entry.info.key.clone(), Some(entry.committed_manifest.clone()));
        let lease = RecoveryLease::new(target, Some(fallback));
        if let Some(previous) = self.adopted.insert(doc_id, lease) {
            self.cleanup.entry(doc_id).or_default().push(previous);
        }
        Ok(())
    }

    /// Queue an autosave of `doc` (returns immediately; see [`Autosaver::request`]).
    pub fn autosave(&mut self, doc: &Arc<Document>, revision: u64, original_path: Option<String>) {
        let _ = self.autosave_checked(doc, revision, original_path);
    }

    /// Queue a snapshot, reporting enqueue failures to the application.
    pub fn autosave_checked(&mut self, doc: &Arc<Document>, revision: u64, original_path: Option<String>) -> std::result::Result<(), String> {
        self.autosave_with_update_file(doc, revision, original_path, None)
    }

    /// Queue a snapshot and the admitted receiver's observation of its saved file.
    pub fn autosave_with_update_file(
        &mut self,
        doc: &Arc<Document>,
        revision: u64,
        original_path: Option<String>,
        update_file: Option<UpdateRecoveryFile>,
    ) -> std::result::Result<(), String> {
        let id = doc.id.0;
        let adopted = self.adopted.get(&id).cloned();
        let key = format!("doc-{}-{id}", self.session);
        let dir = self.dir.clone();
        #[cfg(test)]
        let test_write_pause = self.test_write_pause.clone();
        let saver = self.savers.entry(id).or_insert_with(|| {
            let lease = adopted.unwrap_or_else(|| {
                let target = RecoveryTarget::new(key.clone(), None);
                RecoveryLease::new(target, Some(key))
            });
            #[cfg(test)]
            let lease = {
                let mut lease = lease;
                if lease.test_write_pause.is_none() {
                    lease.test_write_pause = test_write_pause;
                }
                lease
            };
            Autosaver::new_with_lease(dir, lease)
        });
        let update_file = self.committed_metadata.then(|| update_file.unwrap_or(UpdateRecoveryFile::Detached));
        saver.request_with_update_file(doc.clone(), revision, original_path, SaveOptions::default(), update_file)
    }

    /// Return completed write outcomes as (document id, revision, outcome), without blocking.
    pub fn take_completed(&mut self) -> Vec<(u64, u64, std::result::Result<(), String>)> {
        self.poll_discard_retries();
        let mut completed = std::mem::take(&mut self.completed);
        completed.extend(self.savers.iter().flat_map(|(&id, saver)| saver.take_completed().into_iter().map(move |(revision, result)| (id, revision, result))));
        completed
    }

    /// Finish every queued autosave and wait for it, then return the outcomes as
    /// [`take_completed`](Self::take_completed) does. For a session that ends without asking,
    /// e.g. because the window's graphics device was lost (#3438). The workers stop; a later
    /// autosave of the same document starts a new one on the same entry, so a failed write can be
    /// tried again.
    pub fn flush(&mut self) -> Vec<(u64, u64, std::result::Result<(), String>)> {
        for saver in self.savers.values_mut() {
            saver.shutdown();
        }
        let done = self.take_completed();
        // Keep each entry's key, so a later autosave writes the same entry and a discard (the
        // document was saved or closed meanwhile) still removes it.
        for (id, saver) in self.savers.drain() {
            self.adopted.entry(id).or_insert(saver.lease.clone());
        }
        done
    }

    /// Document `doc_id` was saved or closed: remove its recovery data, both its own autosaves
    /// and the entry it adopted.
    pub fn discard(&mut self, doc_id: u64) -> Result<()> {
        #[cfg(test)]
        if let Some(started) = self.test_discard_started.take() {
            let _ = started.send(());
        }
        let own = self.savers.remove(&doc_id).map(|mut saver| {
            saver.shutdown();
            saver.lease.clone()
        });
        let adopted = self.adopted.remove(&doc_id);
        #[cfg(test)]
        if let Some(pause) = self.test_cleanup_pause.take() {
            pause.pause();
        }
        let pending = self.pending_discards.entry(doc_id).or_default();
        pending.extend(self.cleanup.remove(&doc_id).into_iter().flatten());
        pending.extend(own);
        pending.extend(adopted);
        let mut failure = None;
        pending.retain(|lease| match remove_entry_if_current(&self.dir, lease) {
            Ok(()) => false,
            Err(error) => {
                failure.get_or_insert(error);
                true
            }
        });
        if pending.is_empty() {
            self.pending_discards.remove(&doc_id);
        }
        failure.map_or(Ok(()), Err)
    }

    /// Retry only leases explicitly discarded before. A newly opened or edited
    /// document keeps its own saver while these older leases are cleaned up.
    fn poll_discard_retries(&mut self) {
        if self.discard_retry.as_ref().is_some_and(JoinHandle::is_finished)
            && let Some(done) = self.discard_retry.take().and_then(|worker| worker.join().ok())
        {
            self.pending_discards.retain(|_, pending| {
                pending.retain(|lease| !done.iter().any(|completed| Arc::ptr_eq(&lease.target, &completed.target)));
                !pending.is_empty()
            });
        }
        let now = Instant::now();
        if self.pending_discards.is_empty() {
            self.next_discard_retry = None;
        } else if self.discard_retry.is_none() && self.next_discard_retry.is_none_or(|deadline| now >= deadline) {
            self.next_discard_retry = Some(now + Duration::from_secs(2));
            let dir = self.dir.clone();
            let leases: Vec<_> = self.pending_discards.values().flatten().cloned().collect();
            self.discard_retry = std::thread::Builder::new()
                .name("recovery-discard".into())
                .spawn(move || leases.into_iter().filter(|lease| remove_entry_if_current(&dir, lease).is_ok()).collect())
                .ok();
        }
    }
}

/// How long recovery data must have been left untouched before [`sweep_orphans`] may remove
/// it. Far longer than any save takes, so another running instance's in-progress first
/// autosave (bundle written, sidecar not yet) is never mistaken for an orphan.
#[cfg(not(target_arch = "wasm32"))]
const ORPHAN_AGE: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

/// Best-effort removal of recovery data nothing can ever load or clean up:
/// - `<key>.pcraft` bundle folders with no `<key>.json` sidecar and no readable manifest (a
///   crash in the middle of a document's first autosave). A sidecar-less bundle whose manifest
///   was committed is complete and listed by `list_recovery`, so it is kept;
/// - `*.pcsave.tmp` files left by an interrupted atomic write (see [`crate::atomic::temp_name`])
///   that another process created.
///
/// Only entries untouched for at least `min_age` are removed. Bundles with a sidecar, symlinks,
/// and anything outside `recovery_dir` are never touched; errors are ignored.
#[cfg(not(target_arch = "wasm32"))]
fn sweep_orphans(recovery_dir: &Path, min_age: std::time::Duration) {
    let Ok(rd) = std::fs::read_dir(recovery_dir) else { return };
    let mut bundles = Vec::new();
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        let path = e.path();
        if ft.is_file() {
            sweep_temp_file(&path, min_age);
            continue;
        }
        if !ft.is_dir() {
            continue;
        }
        let name = e.file_name();
        if let Some(identity) = name.to_str().and_then(|name| name.strip_prefix('.')).and_then(|name| name.strip_suffix(DISCARDED_SUFFIX)) {
            let parts: Vec<_> = identity.split('-').collect();
            let parsed = match parts.as_slice() {
                [lock, digest] if is_hash(lock) && is_hash(digest) => Some((*lock, None, *digest)),
                [lock, key, digest] if is_hash(lock) && is_hash(key) && is_hash(digest) => Some((*lock, Some(*key), *digest)),
                _ => None,
            };
            if let Some((lock_hash, key_hash, snapshot)) = parsed {
                if untouched_for(&path, min_age, false)
                    && let Ok(lock) = open_recovery_lock(recovery_dir, lock_hash)
                    && lock.try_lock().is_ok()
                {
                    let _ = sweep_retired_bundle(recovery_dir, &path, lock_hash, key_hash, snapshot);
                }
                continue;
            }
        }
        let Some(key) = name.to_str().and_then(|n| n.strip_suffix(".pcraft")) else { continue };
        if sanitize(key) != key {
            continue;
        }
        // Anything at the sidecar's path (even a broken one) keeps the bundle.
        let has_sidecar = std::fs::symlink_metadata(recovery_dir.join(format!("{key}.json"))).is_ok();
        // A linked `tiles/` or `blobs/` is left alone: sweeping it would delete files elsewhere.
        let real_dir = |p: PathBuf| std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_dir()).then_some(p);
        let parts: Vec<PathBuf> =
            [Some(path.clone()), real_dir(path.join(craft_pcraft_format::TILES_DIR)), real_dir(path.join(craft_pcraft_format::BLOBS_DIR))]
                .into_iter()
                .flatten()
                .collect();
        // A committed bundle is recoverable work: keep exactly what `list_recovery` lists.
        if !has_sidecar
            && parts.iter().all(|p| untouched_for(p, min_age, true))
            && let Ok(lock) = open_recovery_lock(recovery_dir, &recovery_key_hash(key))
            && lock.try_lock().is_ok()
            && matches!(metadata_if_present(&recovery_dir.join(format!("{key}.json"))), Ok(None))
            && incomplete_recovery_bundle(&path)
            && parts.iter().all(|p| untouched_for(p, min_age, true))
        {
            let _ = std::fs::remove_dir_all(&path);
        } else {
            bundles.extend(parts);
        }
    }
    for dir in bundles {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            if e.file_type().is_ok_and(|ft| ft.is_file()) {
                sweep_temp_file(&e.path(), min_age);
            }
        }
    }
}

/// The retirement directory is the retry record. Do not drop it while its sidecar still needs cleanup.
/// The caller holds the same key lock used by writers and explicit discards.
#[cfg(not(target_arch = "wasm32"))]
fn sweep_retired_bundle(recovery_dir: &Path, retired: &Path, lock_hash: &str, identity_hash: Option<&str>, retired_digest: &str) -> Result<()> {
    let mut matching_keys = Vec::new();
    for entry in std::fs::read_dir(recovery_dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(key) = name.to_str().and_then(|name| name.strip_suffix(".json")) else { continue };
        if key.is_empty()
            || sanitize(key) != key
            || recovery_key_hash(key) != lock_hash
            || identity_hash.is_some_and(|hash| recovery_identity_hash(key) != hash)
        {
            continue;
        }
        matching_keys.push((entry.path(), key.to_owned()));
    }
    // Historical retirement markers used the case-folded lock hash. If several
    // legacy keys share that bucket, the marker cannot identify which sidecar it owns.
    if matching_keys.len() > 1 {
        return Ok(());
    }
    if let Some((sidecar, key)) = matching_keys.pop() {
        match snapshot_digest(&recovery_bundle(recovery_dir, &key))? {
            None => remove_recovery_sidecar(&sidecar)?,
            Some(current) if current == retired_digest => return Ok(()),
            Some(_) => {}
        }
    }
    remove_discarded_bundle(retired)
}

#[cfg(not(target_arch = "wasm32"))]
fn incomplete_recovery_bundle(path: &Path) -> bool {
    let opts = crate::LoadOptions::default();
    match recovery_manifest_bytes(path, &opts) {
        Ok(None) => true,
        Ok(Some(bytes)) => matches!(crate::store::read_manifest_bytes(&bytes, &opts), Err(FormatError::Corrupt(_) | FormatError::Json(_))),
        Err(_) => false,
    }
}

/// Remove `path` if it is an atomic-write temp file of another process, untouched for `min_age`.
#[cfg(not(target_arch = "wasm32"))]
fn sweep_temp_file(path: &Path, min_age: std::time::Duration) {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else { return };
    // `{stem}.{pid}-{n}.pcsave.tmp`, or `.{stem}…` from versions before #11624.
    let Some(pid) = crate::atomic::temp_owner(name) else { return };
    if pid != std::process::id() && untouched_for(path, min_age, false) {
        let _ = std::fs::remove_file(path);
    }
}

/// Whether `path` was last modified at least `min_age` ago. Unreadable times count as recent;
/// a missing path counts as untouched only when `missing_ok`.
#[cfg(not(target_arch = "wasm32"))]
fn untouched_for(path: &Path, min_age: std::time::Duration, missing_ok: bool) -> bool {
    match std::fs::symlink_metadata(path) {
        Ok(m) => m.modified().ok().and_then(|t| SystemTime::now().duration_since(t).ok()).is_some_and(|age| age >= min_age),
        Err(e) => missing_ok && e.kind() == std::io::ErrorKind::NotFound,
    }
}

/// Record the outcome of the last save attempt where `last_result`/`flush` report it. A
/// poisoned lock keeps the previous result rather than panicking in a crash-recovery path.
fn note(last: &Arc<Mutex<Option<Result<SaveStats>>>>, r: Result<SaveStats>) {
    if let Ok(mut g) = last.lock() {
        *g = Some(r);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recovery_test_doc(id: u64, x: i32, mode: photocraft_color::ColorMode) -> Arc<Document> {
        let mut doc = Document::new("Recovery generation", photocraft_doc::Size { width: 8, height: 8 }, mode, photocraft_color::SampleType::U8);
        doc.id = photocraft_doc::DocId(id);
        let mut layer = photocraft_doc::Layer::raster("Pixels", doc.pixel_format());
        layer.surface_mut().unwrap().write_pixel(x, 0, &[1.0, 0.0, 0.0, 1.0]);
        doc.layers.push(layer);
        Arc::new(doc)
    }

    #[test]
    fn discovery_reports_a_damaged_manifest_and_still_lists_the_valid_snapshot() {
        let dir = std::env::temp_dir().join(format!("pcraft-recovery-discovery-{}", new_recovery_token()));
        let saver = Autosaver::new(&dir, "valid");
        saver.request(recovery_test_doc(1, 1, photocraft_color::ColorMode::Rgb), 1, None, SaveOptions::default());
        assert!(saver.flush().is_some_and(|result| result.is_ok()));
        let damaged = recovery_bundle(&dir, "damaged");
        std::fs::create_dir(&damaged).unwrap();
        std::fs::write(damaged.join(crate::store::MANIFEST), b"{").unwrap();

        let listing = discover_recovery(&dir);
        assert_eq!(listing.entries.len(), 1);
        assert_eq!(listing.entries[0].info.key, "valid");
        assert_eq!(listing.unreadable.len(), 1);
        assert_eq!(listing.unreadable[0].0, "damaged");
        assert!(damaged.is_dir());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn busy_discard_survives_quit_and_does_not_hide_a_newer_snapshot() {
        let dir = std::env::temp_dir().join(format!("pcraft-recovery-discard-intent-{}", new_recovery_token()));
        let saver = Autosaver::new(&dir, "shared");
        saver.request(recovery_test_doc(1, 1, photocraft_color::ColorMode::Rgb), 1, None, SaveOptions::default());
        assert!(saver.flush().is_some_and(|result| result.is_ok()));
        let entry = list_recovery(&dir).pop().unwrap();
        let mut store = RecoveryStore::new(&dir);
        store.adopt(1, &entry).unwrap();

        let held = open_recovery_lock(&dir, &recovery_key_hash("shared")).unwrap();
        held.try_lock().unwrap();
        assert!(store.discard(1).is_err());
        drop(store);
        assert!(discover_recovery(&dir).entries.is_empty());
        assert_eq!(list_recovery(&dir).len(), 1);
        drop(held);

        let saver = Autosaver::new(&dir, "shared");
        saver.request(recovery_test_doc(2, 2, photocraft_color::ColorMode::Rgb), 2, None, SaveOptions::default());
        assert!(saver.flush().is_some_and(|result| result.is_ok()));
        let replacement = discover_recovery(&dir).entries.pop().unwrap();
        assert_ne!(replacement.committed_manifest, entry.committed_manifest);
        assert_eq!(replacement.info.revision, 2);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn discard_intents_bind_exact_case_sensitive_key_and_snapshot() {
        let dir = std::env::temp_dir().join(format!("pcraft-recovery-intent-identity-{}", new_recovery_token()));
        let saver = Autosaver::new(&dir, "Work");
        saver.request(recovery_test_doc(1, 1, photocraft_color::ColorMode::Rgb), 1, None, SaveOptions::default());
        assert!(saver.flush().is_some_and(|result| result.is_ok()));
        let entry = recovery_entry(&dir, "Work").unwrap();
        assert_eq!(recovery_key_hash("Work"), recovery_key_hash("work"));
        assert_ne!(recovery_identity_hash("Work"), recovery_identity_hash("work"));
        for key in ["Work", "work"] {
            let target = RecoveryTarget::new(key.into(), Some(entry.committed_manifest.clone()));
            record_discard_intent(&dir, &target).unwrap();
        }
        let pending = pending_discard_intents(&dir);
        assert!(pending.contains(&("Work".into(), entry.committed_manifest.clone())));
        assert!(pending.contains(&("work".into(), entry.committed_manifest.clone())));
        assert!(recover(&entry).is_err());
        assert!(entry.bundle.is_dir(), "read-only filtering leaves the snapshot intact");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn recovery_profiles_filter_pending_discard_without_mutating_snapshot() {
        let dir = std::env::temp_dir().join(format!("pcraft-recovery-profiles-discard-{}", new_recovery_token()));
        let saver = Autosaver::new(&dir, "profile");
        saver.request(recovery_test_doc(1, 1, photocraft_color::ColorMode::Rgb), 1, None, SaveOptions::default());
        assert!(saver.flush().is_some_and(|result| result.is_ok()));
        let entry = recovery_entry(&dir, "profile").unwrap();
        let target = RecoveryTarget::new(entry.info.key.clone(), Some(entry.committed_manifest.clone()));
        record_discard_intent(&dir, &target).unwrap();
        assert_eq!(list_recovery(&dir).len(), 1);
        assert_eq!(list_updated_recovery(&dir).len(), 1);
        for committed_metadata in [false, true] {
            let store = RecoveryStore::in_profile(dir.clone(), committed_metadata);
            assert!(store.recover().is_empty());
            assert!(entry.bundle.is_dir());
            assert_eq!(snapshot_digest(&entry.bundle).unwrap(), Some(entry.committed_manifest.clone()));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn initialization_read_error_stays_unknown_after_manifest_returns() {
        let dir = std::env::temp_dir().join(format!("pcraft-recovery-initial-identity-{}", new_recovery_token()));
        let seed = Autosaver::new(&dir, "unreadable");
        seed.request(recovery_test_doc(1, 1, photocraft_color::ColorMode::Rgb), 1, None, SaveOptions::default());
        assert!(seed.flush().is_some_and(|result| result.is_ok()));
        let bundle = recovery_bundle(&dir, "unreadable");
        let manifest = bundle.join(crate::store::MANIFEST);
        let sidecar = dir.join("unreadable.json");
        let expected_digest = snapshot_digest(&bundle).unwrap().unwrap();
        let expected_sidecar = std::fs::read(&sidecar).unwrap();
        let held_manifest = dir.join(format!("{}.held", crate::store::MANIFEST));
        std::fs::rename(&manifest, &held_manifest).unwrap();
        std::fs::create_dir(&manifest).unwrap();

        // A directory at the manifest path deterministically makes initialization unreadable.
        let uncertain = Autosaver::new(&dir, "unreadable");
        assert!(uncertain.lease.target.lock().unwrap().unreadable_at_open.is_some());
        std::fs::remove_dir(&manifest).unwrap();
        std::fs::rename(&held_manifest, &manifest).unwrap();

        let error = uncertain.discard().unwrap_err().to_string();
        assert!(error.contains("initial identity could not be read"));
        assert!(error.contains("recovery manifest is not a regular file"));
        assert_eq!(snapshot_digest(&bundle).unwrap().as_ref(), Some(&expected_digest));
        assert_eq!(std::fs::read(&sidecar).unwrap(), expected_sidecar);

        std::fs::rename(&manifest, &held_manifest).unwrap();
        std::fs::create_dir(&manifest).unwrap();
        let writer = Autosaver::new(&dir, "unreadable");
        std::fs::remove_dir(&manifest).unwrap();
        std::fs::rename(&held_manifest, &manifest).unwrap();
        writer.request(recovery_test_doc(1, 2, photocraft_color::ColorMode::Rgb), 2, None, SaveOptions::default());
        let write_error = writer.flush().unwrap().unwrap_err().to_string();
        assert!(write_error.contains("existing snapshot identity at open"));
        assert!(write_error.contains("recovery manifest is not a regular file"));
        assert_eq!(snapshot_digest(&bundle).unwrap().as_ref(), Some(&expected_digest));
        assert_eq!(std::fs::read(&sidecar).unwrap(), expected_sidecar);

        Autosaver::new(&dir, "confirmed-missing").discard().unwrap();
        assert!(!recovery_bundle(&dir, "confirmed-missing").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn recover_latest_rejects_only_the_pending_current_digest() {
        let dir = std::env::temp_dir().join(format!("pcraft-recovery-refresh-discard-{}", new_recovery_token()));
        let mut store = RecoveryStore::new(&dir);
        store.autosave_checked(&recovery_test_doc(1, 1, photocraft_color::ColorMode::Rgb), 1, None).unwrap();
        assert_eq!(store.flush(), [(1, 1, Ok(()))]);
        let old = list_recovery(&dir).pop().unwrap();
        store.autosave_checked(&recovery_test_doc(1, 2, photocraft_color::ColorMode::Rgb), 2, None).unwrap();
        assert_eq!(store.flush(), [(1, 2, Ok(()))]);
        let current = recovery_entry(&dir, &old.info.key).unwrap();
        assert_ne!(old.committed_manifest, current.committed_manifest);
        let old_intent = RecoveryTarget::new(old.info.key.clone(), Some(old.committed_manifest.clone()));
        record_discard_intent(&dir, &old_intent).unwrap();
        let (refreshed, _) = recover_latest(&dir, old.clone()).unwrap();
        assert_eq!(refreshed.committed_manifest, current.committed_manifest);

        let current_intent = RecoveryTarget::new(current.info.key.clone(), Some(current.committed_manifest.clone()));
        record_discard_intent(&dir, &current_intent).unwrap();
        assert!(recover_latest(&dir, old).is_err());
        assert!(recover_latest(&dir, current.clone()).is_err());
        assert!(current.bundle.is_dir());
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn adoption_keeps_the_previous_savers_undrained_outcome() {
        let dir = std::env::temp_dir().join(format!("pcraft-recovery-adopt-completion-{}", new_recovery_token()));
        let doc = recovery_test_doc(1, 1, photocraft_color::ColorMode::Rgb);
        let donor = Autosaver::new(&dir, "adopted");
        donor.request(doc.clone(), 1, None, SaveOptions::default());
        assert!(donor.flush().is_some_and(|result| result.is_ok()));
        let entry = recovery_entry(&dir, "adopted").unwrap();

        let mut store = RecoveryStore::new(&dir);
        store.autosave_checked(&doc, 7, None).unwrap();
        store.adopt(doc.id.0, &entry).unwrap();
        assert_eq!(store.take_completed(), [(doc.id.0, 7, Ok(()))]);
        assert!(store.take_completed().is_empty());
        assert!(entry.bundle.is_dir());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn orphan_sweep_keeps_retirement_until_sidecar_cleanup_succeeds() {
        let dir = std::env::temp_dir().join(format!("pcraft-recovery-retired-sidecar-{}", new_recovery_token()));
        let sidecar = dir.join("shared.json");
        std::fs::create_dir_all(&sidecar).unwrap();
        let retired = dir.join(format!(".{}-{}{DISCARDED_SUFFIX}", recovery_key_hash("shared"), "0".repeat(64)));
        std::fs::create_dir(&retired).unwrap();

        sweep_orphans(&dir, Duration::ZERO);
        assert!(retired.is_dir());
        std::fs::remove_dir(&sidecar).unwrap();
        std::fs::write(&sidecar, b"old sidecar").unwrap();
        sweep_orphans(&dir, Duration::ZERO);
        assert!(!sidecar.exists());
        assert!(!retired.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_unconfirmed_recovery_write_can_be_retired_only_while_its_manifest_is_current() {
        let dir = std::env::temp_dir().join(format!("pcraft-recovery-attempt-{}", new_recovery_token()));
        let bundle = recovery_bundle(&dir, "shared");
        let doc = recovery_test_doc(1, 1, photocraft_color::ColorMode::Rgb);
        let info = RecoveryInfo { key: "shared".into(), document_name: doc.name.clone(), original_path: None, update_file: None, saved_at: 1, revision: 1 };
        let mut writer = PcraftWriter::new();
        let mut target = RecoveryTarget::new("shared".into(), None);
        create_owner_only(&bundle, true).unwrap();
        writer
            .save_recovery_dir(
                &doc,
                &bundle,
                &SaveOptions::default(),
                Some(RecoveryWrite { info: &info, write_id: "first", attempted_manifest: &mut target.attempted_manifest }),
            )
            .unwrap();
        // The caller could not confirm the commit. An unsuccessful observation
        // leaves its identity available for the next cleanup attempt.
        assert!(target.observe_snapshot(&bundle.join(crate::store::MANIFEST)).is_err());
        assert!(target.attempted_manifest.is_some());
        remove_entry_for_target(&dir, &mut target).unwrap();
        assert!(!bundle.exists(), "the exact attempted snapshot was retired");

        let mut writer = PcraftWriter::new();
        let mut target = RecoveryTarget::new("shared".into(), None);
        let mut replacement = None;
        create_owner_only(&bundle, true).unwrap();
        writer
            .save_recovery_dir(
                &doc,
                &bundle,
                &SaveOptions::default(),
                Some(RecoveryWrite { info: &info, write_id: "second", attempted_manifest: &mut target.attempted_manifest }),
            )
            .unwrap();
        writer
            .save_recovery_dir(
                &doc,
                &bundle,
                &SaveOptions::default(),
                Some(RecoveryWrite { info: &info, write_id: "third", attempted_manifest: &mut replacement }),
            )
            .unwrap();
        remove_entry_for_target(&dir, &mut target).unwrap();
        assert_eq!(snapshot_digest(&bundle).unwrap(), replacement, "a later writer's manifest remains");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn retrying_failed_discard_leaves_a_resumed_edit_recoverable() {
        let dir = std::env::temp_dir().join(format!("pcraft-recovery-retry-{}", new_recovery_token()));
        let doc = recovery_test_doc(1, 1, photocraft_color::ColorMode::Rgb);
        let mut store = RecoveryStore::new(&dir);
        store.autosave_checked(&doc, 1, None).unwrap();
        assert_eq!(store.flush(), vec![(1, 1, Ok(()))]);
        let original = list_recovery(&dir).pop().unwrap();
        let sidecar = dir.join(format!("{}.json", original.info.key));
        std::fs::remove_file(&sidecar).unwrap();
        std::fs::create_dir(&sidecar).unwrap();
        assert!(store.discard(1).is_err());

        let edited = recovery_test_doc(1, 2, photocraft_color::ColorMode::Rgb);
        store.autosave_checked(&edited, 2, None).unwrap();
        assert_eq!(store.flush(), vec![(1, 2, Ok(()))]);
        assert_eq!(list_recovery(&dir).len(), 2);

        std::fs::remove_dir(sidecar).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !store.pending_discards.is_empty() {
            store.take_completed();
            assert!(Instant::now() < deadline, "the explicitly discarded snapshot was not retried");
            std::thread::sleep(Duration::from_millis(10));
        }
        let entries = list_recovery(&dir);
        let [entry] = entries.as_slice() else { panic!("expected just the resumed edit") };
        assert_eq!(entry.info.revision, 2);
        assert_eq!(recover(entry).unwrap(), *edited);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn discard_waits_for_its_write_then_preserves_a_newer_adopted_generation() {
        let dir = std::env::temp_dir().join(format!(
            "pcraft-recovery-generation-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
        ));
        let initial = recovery_test_doc(1, 1, photocraft_color::ColorMode::Rgb);
        let seed = Autosaver::new(&dir, "shared");
        seed.request_checked(initial, 1, None, SaveOptions::default()).unwrap();
        assert!(seed.flush().unwrap().is_ok());

        let write_pause = TestPause::default();
        let cleanup_pause = TestPause::default();
        let a_doc = recovery_test_doc(10, 3, photocraft_color::ColorMode::Rgb);
        let mut a = RecoveryStore::new(&dir);
        a.adopt(10, &list_recovery(&dir)[0]).unwrap();
        a.test_write_pause = Some(write_pause.clone());
        a.test_cleanup_pause = Some(cleanup_pause.clone());
        let (discard_started_tx, discard_started_rx) = mpsc::channel();
        a.test_discard_started = Some(discard_started_tx);
        a.autosave_checked(&a_doc, 2, None).unwrap();
        write_pause.wait_until_entered();

        let (listed_tx, listed_rx) = mpsc::channel();
        let reader_dir = dir.clone();
        let reader = std::thread::spawn(move || listed_tx.send(list_recovery(&reader_dir)).unwrap());
        let listed = listed_rx.recv_timeout(std::time::Duration::from_secs(10));
        if listed.is_err() {
            write_pause.release();
        }
        let listed = listed.expect("discovery must not wait for the autosave lock");
        reader.join().unwrap();

        let discard = std::thread::spawn(move || a.discard(10));
        discard_started_rx.recv().expect("A entered discard while its writer is paused");
        write_pause.release();
        cleanup_pause.wait_until_entered();
        let b_doc = recovery_test_doc(20, 5, photocraft_color::ColorMode::Grayscale);
        let mut b = RecoveryStore::new(&dir);
        b.adopt(20, &list_recovery(&dir)[0]).unwrap();
        b.autosave_checked(&b_doc, 3, None).unwrap();
        assert_eq!(b.flush(), vec![(20, 3, Ok(()))]);

        cleanup_pause.release();
        assert!(discard.join().unwrap().is_ok(), "A's stale cleanup completes without deleting B's snapshot");
        assert_eq!(listed.iter().map(|entry| entry.info.revision).collect::<Vec<_>>(), [1]);
        let entries = list_recovery(&dir);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].info.revision, 3);
        assert_eq!(recover(&entries[0]).unwrap(), *b_doc);
        b.discard(20).unwrap();
        assert!(list_recovery(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_spawn_failure_is_reported_not_silent() {
        // What the spawn-failure arm of `Autosaver::new` records: recovery health checks
        // read this through `last_result`/`flush` instead of seeing a working autosave.
        let last = Arc::new(Mutex::new(None));
        note(&last, Err(FormatError::Io(std::io::Error::other("the autosave thread could not start: resources"))));
        let g = last.lock().expect("lock");
        let err = g.as_ref().and_then(|r| r.as_ref().err()).expect("the failure is recorded");
        let msg = err.to_string();
        assert!(msg.contains("could not start"), "{msg}");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn sweep_removes_orphaned_bundles_and_foreign_temp_files_only() {
        let dir = std::env::temp_dir().join(format!(
            "pcraft-sweep-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
        ));
        let doc =
            Arc::new(Document::new("Kept", photocraft_doc::Size { width: 4, height: 4 }, photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8));
        let saver = Autosaver::new(&dir, "kept");
        saver.request(doc.clone(), 1, None, SaveOptions::default());
        assert!(saver.flush().is_some_and(|r| r.is_ok()));
        // A first autosave that crashed before its sidecar was written.
        let orphan = dir.join("doc-crashed-1.pcraft");
        std::fs::create_dir_all(orphan.join("tiles")).unwrap();
        std::fs::write(orphan.join("tiles/abc.zst"), b"partial").unwrap();
        // Stale temp files: another process's (swept) and this process's (kept, may be in flight).
        let foreign = [dir.join(".kept.json.4294967294-3.pcsave.tmp"), dir.join("kept.pcraft/.manifest.json.4294967294-0.pcsave.tmp")];
        let own = dir.join(format!(".kept.json.{}-9.pcsave.tmp", std::process::id()));
        for p in foreign.iter().chain([&own]) {
            std::fs::write(p, b"tmp").unwrap();
        }
        // Not ours to judge: unparsable temp names, unrelated files.
        let other = dir.join("notes.txt");
        std::fs::write(&other, b"user file").unwrap();

        // Fresh data is never swept.
        sweep_orphans(&dir, std::time::Duration::from_secs(3600));
        assert!(orphan.is_dir() && foreign.iter().all(|p| p.is_file()));

        sweep_orphans(&dir, std::time::Duration::ZERO);
        assert!(!orphan.exists(), "a bundle without a sidecar is swept");
        assert!(foreign.iter().all(|p| !p.exists()), "another process's temp files are swept");
        assert!(own.is_file(), "this process's temp files are kept");
        assert!(other.is_file());
        let entries = list_recovery(&dir);
        assert_eq!(entries.len(), 1, "the complete entry survives");
        assert_eq!(recover(&entries[0]).unwrap(), *doc);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #11624: temp files are no longer dot files; the sweep removes another process's in both
    /// forms, so what older versions left is still cleaned up.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn sweep_removes_temp_files_of_both_name_forms() {
        let dir = std::env::temp_dir().join(format!(
            "pcraft-sweep-forms-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let foreign = [dir.join("kept.json.4294967294-3.pcsave.tmp"), dir.join(".kept.json.4294967294-4.pcsave.tmp")];
        let own = [dir.join(crate::atomic::temp_name("kept.json")), dir.join(format!(".kept.json.{}-9.pcsave.tmp", std::process::id()))];
        let others = [dir.join("kept.json"), dir.join("kept.json.4294967294-3.tmp"), dir.join("kept.json.pcsave.tmp")];
        for p in foreign.iter().chain(&own).chain(&others) {
            std::fs::write(p, b"tmp").unwrap();
        }
        sweep_orphans(&dir, std::time::Duration::ZERO);
        assert!(foreign.iter().all(|p| !p.exists()), "another process's temp files are swept, either form");
        assert!(own.iter().all(|p| p.is_file()), "this process's temp files are kept");
        assert!(others.iter().all(|p| p.is_file()), "anything else is left alone");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn legacy_updated_recovery_keeps_content_without_a_save_destination() {
        let dir = std::env::temp_dir().join(format!(
            "pcraft-legacy-update-recovery-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        let doc =
            Arc::new(Document::new("Work", photocraft_doc::Size { width: 4, height: 4 }, photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8));
        let saver = Autosaver::new(&dir, "work");
        saver.request(doc.clone(), 1, Some("original.pcraft".into()), SaveOptions::default());
        assert!(saver.flush().is_some_and(|result| result.is_ok()));
        let ordinary = list_recovery(&dir);
        assert_eq!(ordinary[0].info.original_path.as_deref(), Some("original.pcraft"));
        let updated = list_updated_recovery(&dir);
        assert_eq!(updated[0].info.original_path, None);
        assert_eq!(updated[0].info.update_file, Some(UpdateRecoveryFile::Detached));
        assert_eq!(recover(&updated[0]).unwrap(), *doc);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn the_updated_profile_uses_metadata_from_the_committed_snapshot() {
        let dir = std::env::temp_dir().join(format!(
            "pcraft-update-recovery-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        let doc =
            Arc::new(Document::new("Work", photocraft_doc::Size { width: 4, height: 4 }, photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8));
        let old = UpdateRecoveryFile::Claimed { grant_digest: "12".repeat(32), file_revision: "34".repeat(32), content_digest: None };
        let current = UpdateRecoveryFile::Claimed { grant_digest: "12".repeat(32), file_revision: "56".repeat(32), content_digest: Some("78".repeat(32)) };
        let write = |revision, path: &str, update_file| {
            let saver = Autosaver::new(&dir, "work");
            saver.request_with_update_file(doc.clone(), revision, Some(path.into()), SaveOptions::default(), Some(update_file)).unwrap();
            assert!(saver.flush().is_some_and(|result| result.is_ok()));
        };
        write(1, "previous.pcraft", old);
        let sidecar = dir.join("work.json");
        let stale = std::fs::read(&sidecar).unwrap();
        write(2, "saved.pcraft", current.clone());
        // Both bundle generations have the same document content. Interrupt the metadata
        // publication after the new manifest commits by restoring the older sidecar.
        std::fs::write(&sidecar, stale).unwrap();
        let entries = list_updated_recovery(&dir);
        let [entry] = entries.as_slice() else { panic!("expected one committed snapshot") };
        assert_eq!(entry.info.original_path.as_deref(), Some("saved.pcraft"));
        assert_eq!(entry.info.update_file, Some(current));
        assert_eq!(entry.info.revision, 2);
        assert_eq!(recover(entry).unwrap(), *doc);
        assert_eq!(list_recovery(&dir)[0].info.original_path.as_deref(), Some("previous.pcraft"));
        write(3, "later.pcraft", UpdateRecoveryFile::Detached);
        assert!(recover(entry).is_err(), "recovery cannot load new contents under the listed snapshot's file claim");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_committed_bundle_without_a_sidecar_is_listed_and_survives_the_sweep() {
        let dir = std::env::temp_dir().join(format!(
            "pcraft-nosidecar-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
        ));
        let doc =
            Arc::new(Document::new("Lost", photocraft_doc::Size { width: 4, height: 4 }, photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8));
        let saver = Autosaver::new(&dir, "first");
        saver.request(doc.clone(), 1, None, SaveOptions::default());
        assert!(saver.flush().is_some_and(|r| r.is_ok()));
        // The crash: the bundle was committed, the sidecar never published.
        std::fs::remove_file(dir.join("first.json")).unwrap();

        let entries = list_recovery(&dir);
        assert_eq!(entries.len(), 1, "the committed bundle is discoverable");
        assert_eq!((entries[0].info.key.as_str(), entries[0].info.document_name.as_str()), ("first", "Lost"));
        assert_eq!(recover(&entries[0]).unwrap(), *doc);

        sweep_orphans(&dir, std::time::Duration::ZERO);
        assert!(dir.join("first.pcraft").is_dir(), "aged cleanup keeps a committed bundle");

        // Incomplete bundles (no manifest, or one that does not read) are neither listed nor kept.
        let partial = dir.join("partial.pcraft");
        std::fs::create_dir_all(partial.join("tiles")).unwrap();
        let broken = dir.join("broken.pcraft");
        std::fs::create_dir_all(&broken).unwrap();
        std::fs::write(broken.join("manifest.json"), b"{").unwrap();
        assert_eq!(list_recovery(&dir).len(), 1);
        sweep_orphans(&dir, std::time::Duration::ZERO);
        assert!(!partial.exists() && !broken.exists());
        assert!(dir.join("first.pcraft").is_dir());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_in_the_recovery_folder_are_replaced_or_skipped_never_followed() {
        let dir = std::env::temp_dir().join(format!(
            "pcraft-links-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
        ));
        let outside = dir.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        // A sidecar name that links to a file elsewhere: the write replaces the link.
        let victim = outside.join("victim.txt");
        std::fs::write(&victim, b"keep").unwrap();
        let sidecar = dir.join("k.json");
        std::os::unix::fs::symlink(&victim, &sidecar).unwrap();
        write_sidecar(&sidecar, b"{}").unwrap();
        assert_eq!(std::fs::read(&victim).unwrap(), b"keep");
        assert_eq!(std::fs::read(&sidecar).unwrap(), b"{}");
        // A bundle whose `tiles` links elsewhere: the sweep leaves the linked folder's files.
        let stale = outside.join(".x.4294967294-0.pcsave.tmp");
        std::fs::write(&stale, b"tmp").unwrap();
        let bundle = dir.join("doc-1.pcraft");
        std::fs::create_dir_all(&bundle).unwrap();
        std::os::unix::fs::symlink(&outside, bundle.join(craft_pcraft_format::TILES_DIR)).unwrap();
        std::fs::write(dir.join("doc-1.json"), b"{}").unwrap();
        sweep_orphans(&dir, std::time::Duration::ZERO);
        assert!(stale.is_file(), "files behind a linked tiles folder are not swept");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

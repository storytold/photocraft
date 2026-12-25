//! Autosave and crash recovery (architecture §9): the same incremental writer
//! saves a document *snapshot* into a recovery directory on a background
//! thread, so the UI never blocks.
//!
//! Layout: `<recovery_dir>/<key>.pcraft/` (directory bundles, so repeated
//! autosaves write only changed tiles) plus `<key>.json` with
//! [`RecoveryInfo`]. Native targets only (threads and a filesystem).
//!
//! [`RecoveryStore`] is the app-facing lifecycle: an entry is only deleted once
//! the document is saved or closed, never just because it was recovered.

use std::collections::BTreeSet;
#[cfg(not(target_arch = "wasm32"))]
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{SystemTime, UNIX_EPOCH};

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
#[derive(Debug, Clone, PartialEq)]
pub struct RecoveryEntry {
    pub info: RecoveryInfo,
    pub bundle: PathBuf,
    committed_manifest: Option<Hash>,
}

struct Job {
    snapshot: Arc<Document>,
    info: RecoveryInfo,
    opts: SaveOptions,
}

/// One completed revision's disk-write outcome (distinct from enqueue success).
type SaveOutcome = (u64, std::result::Result<(), String>);
type CompletedWrites = Arc<Mutex<Vec<SaveOutcome>>>;

/// The digests of the manifests that an entry can have on disk if nobody but this process wrote to
/// it: the last one read or written, and after it those whose save is under way or failed, since a
/// save can fail once its manifest is published.
type Manifests = Arc<Mutex<Vec<Hash>>>;

fn lock(manifests: &Manifests) -> std::sync::MutexGuard<'_, Vec<Hash>> {
    manifests.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Background autosaver for one document. Requests are coalesced: if saves
/// arrive faster than they complete, only the newest snapshot is written.
pub struct Autosaver {
    dir: PathBuf,
    key: String,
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
        Self::new_with(recovery_dir.into(), key, false, Manifests::default())
    }

    fn new_with(dir: PathBuf, key: &str, committed_metadata: bool, manifests: Manifests) -> Self {
        let key = sanitize(key);
        let (tx, rx) = mpsc::channel::<Job>();
        let last = Arc::new(Mutex::new(None));
        let completed = Arc::new(Mutex::new(Vec::new()));
        let bundle = dir.join(format!("{key}.pcraft"));
        let sidecar = dir.join(format!("{key}.json"));
        let last2 = last.clone();
        let completed2 = completed.clone();
        // A thread that never started must not look like a working autosave: record the
        // failure where `last_result`/`flush` report it, so recovery health checks see it.
        let spawned = std::thread::Builder::new()
            .name(format!("autosave-{key}"))
            .spawn(move || worker(rx, bundle, sidecar, last2, completed2, manifests, committed_metadata));
        let handle = match spawned {
            Ok(h) => Some(h),
            Err(e) => {
                note(&last, Err(FormatError::Io(std::io::Error::other(format!("the autosave thread could not start: {e}")))));
                None
            }
        };
        Autosaver { dir, key, tx: Some(tx), handle, last, completed }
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
        remove_entry(&self.dir, &self.key)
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
fn create_owner_only(dir: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

fn worker(
    rx: Receiver<Job>,
    bundle: PathBuf,
    sidecar: PathBuf,
    last: Arc<Mutex<Option<Result<SaveStats>>>>,
    completed: CompletedWrites,
    manifests: Manifests,
    committed_metadata: bool,
) {
    let mut writer = PcraftWriter::new();
    while let Ok(mut job) = rx.recv() {
        // Coalesce: skip to the newest queued snapshot.
        while let Ok(newer) = rx.try_recv() {
            job = newer;
        }
        let r = (|| {
            create_owner_only(&bundle)?;
            let stats =
                writer.save_recovery_dir(&job.snapshot, &bundle, &job.opts, committed_metadata.then_some(&job.info), |digest| lock(&manifests).push(digest))?;
            // Published for certain: the one before is gone.
            let mut ours = lock(&manifests);
            let before = ours.len().saturating_sub(1);
            ours.drain(..before);
            drop(ours);
            write_sidecar(&sidecar, &serde_json::to_vec_pretty(&job.info)?)?;
            Ok(stats)
        })();
        if let Ok(mut results) = completed.lock() {
            results.push((job.info.revision, r.as_ref().map(|_| ()).map_err(ToString::to_string)));
        }
        if let Ok(mut g) = last.lock() {
            *g = Some(r);
        }
    }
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

const MAX_SIDECAR_BYTES: usize = 1 << 20;

fn read_sidecar(path: &Path) -> Option<Vec<u8>> {
    read_sidecar_bounded(path, MAX_SIDECAR_BYTES)
}

/// Reads sidecars for one listing, or for all the claims of one [`RecoveryStore`]. A file that is there but can't be read (a virus scanner has it
/// open, say) is tried again after a short pause: its document would lose its original path for good
/// with the next autosave. The pauses are limited, since a launch lists on the UI thread.
struct Sidecars<'a> {
    read: Box<ReadFile<'a>>,
    pause: Box<dyn FnMut(std::time::Duration) + 'a>,
    /// Pauses spent on each sidecar, however often it is read.
    paused: std::collections::BTreeMap<PathBuf, u32>,
}

type ReadFile<'a> = dyn FnMut(&Path) -> Option<Vec<u8>> + 'a;

impl Sidecars<'_> {
    const PAUSE: std::time::Duration = std::time::Duration::from_millis(20);
    /// The most pauses for one sidecar and for all of them.
    const ENTRY_PAUSES: u32 = 5;
    const PAUSES: u32 = 15;

    fn new() -> Sidecars<'static> {
        Sidecars::with(read_sidecar, std::thread::sleep)
    }

    fn with<'a>(read: impl FnMut(&Path) -> Option<Vec<u8>> + 'a, pause: impl FnMut(std::time::Duration) + 'a) -> Sidecars<'a> {
        Sidecars { read: Box::new(read), pause: Box::new(pause), paused: std::collections::BTreeMap::new() }
    }

    fn read(&mut self, path: &Path) -> Option<Vec<u8>> {
        loop {
            if let Some(bytes) = (self.read)(path) {
                return Some(bytes);
            }
            // Missing, not a file or too large: waiting doesn't change that.
            let worth_waiting = std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.len() <= MAX_SIDECAR_BYTES as u64);
            let total: u32 = self.paused.values().sum();
            let paused = self.paused.entry(path.to_path_buf()).or_default();
            if !worth_waiting || *paused >= Self::ENTRY_PAUSES || total >= Self::PAUSES {
                return None;
            }
            *paused += 1;
            (self.pause)(Self::PAUSE);
        }
    }
}

/// How an entry is read: [`recovery_entry`] or [`updated_recovery_entry`].
type ReadEntry = fn(&Path, &str, &mut Sidecars<'_>) -> Option<RecoveryEntry>;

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
    list_recovery_entries(recovery_dir, recovery_entry, &mut Sidecars::new())
}

/// Reopen the updated editor's private profile. Its committed snapshot and metadata
/// can be newer than the sidecar if the app stopped between those publications.
pub fn list_updated_recovery(recovery_dir: &Path) -> Vec<RecoveryEntry> {
    list_recovery_entries(recovery_dir, updated_recovery_entry, &mut Sidecars::new())
}

fn list_recovery_entries(recovery_dir: &Path, entry: ReadEntry, sidecars: &mut Sidecars<'_>) -> Vec<RecoveryEntry> {
    let Ok(rd) = std::fs::read_dir(recovery_dir) else {
        return Vec::new();
    };
    let keys: BTreeSet<String> = rd
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            name.strip_suffix(".json").or_else(|| name.strip_suffix(".pcraft")).map(str::to_string)
        })
        .collect();
    let mut out: Vec<RecoveryEntry> = keys.iter().filter_map(|key| entry(recovery_dir, key, sidecars)).collect();
    out.sort_by(|a, b| b.info.saved_at.cmp(&a.info.saved_at).then(a.info.key.cmp(&b.info.key)));
    out
}

/// `key`'s entry. The sidecar is tried again last: it can appear after the first look, once the
/// bundle it describes is committed, and is never removed by a save.
fn recovery_entry(recovery_dir: &Path, key: &str, sidecars: &mut Sidecars<'_>) -> Option<RecoveryEntry> {
    let bundle = recovery_dir.join(format!("{key}.pcraft"));
    sidecar_entry(recovery_dir, key, &bundle, sidecars)
        .or_else(|| sidecarless_entry(recovery_dir, &bundle, sidecars))
        .or_else(|| sidecar_entry(recovery_dir, key, &bundle, sidecars))
}

fn updated_recovery_entry(recovery_dir: &Path, key: &str, sidecars: &mut Sidecars<'_>) -> Option<RecoveryEntry> {
    let bundle = recovery_dir.join(format!("{key}.pcraft"));
    let Some((manifest, saved_at, manifest_digest)) = committed_manifest(&bundle, key) else {
        return recovery_entry(recovery_dir, key, sidecars).map(|mut entry| {
            entry.info.original_path = None;
            entry.info.update_file = Some(UpdateRecoveryFile::Detached);
            entry
        });
    };
    let Some(metadata) = manifest.document.committed_recovery else {
        return recovery_entry(recovery_dir, key, sidecars).map(|mut entry| {
            // A legacy sidecar cannot attest which file revision the snapshot belongs to.
            // Keep the content recoverable without associating it with a save destination.
            entry.info.original_path = None;
            entry.info.update_file = Some(UpdateRecoveryFile::Detached);
            entry.committed_manifest = Some(manifest_digest);
            entry
        });
    };
    // A malformed or mismatched stamp cannot associate a readable snapshot with a file.
    let info = serde_json::from_value::<RecoveryInfo>(metadata).ok().filter(|info| info.key == key).unwrap_or_else(|| RecoveryInfo {
        key: key.to_owned(),
        document_name: manifest.document.name,
        original_path: None,
        update_file: Some(UpdateRecoveryFile::Detached),
        saved_at,
        revision: 0,
    });
    Some(RecoveryEntry { info, bundle, committed_manifest: Some(manifest_digest) })
}

fn sidecar_entry(recovery_dir: &Path, key: &str, bundle: &Path, sidecars: &mut Sidecars<'_>) -> Option<RecoveryEntry> {
    let bytes = sidecars.read(&recovery_dir.join(format!("{key}.json")))?;
    let info = serde_json::from_slice::<RecoveryInfo>(&bytes).ok()?;
    (sanitize(&info.key) == info.key && info.key == key && bundle.join(crate::store::MANIFEST).is_file()).then(|| RecoveryEntry {
        info,
        bundle: bundle.to_path_buf(),
        committed_manifest: None,
    })
}

/// A committed `<key>.pcraft` bundle (its manifest is written last) whose sidecar was never
/// published, e.g. a crash during a document's first autosave. The metadata is rebuilt from the
/// manifest (read like a load reads it) and its modification time. A damaged sidecar counts as
/// never published, so it can't hide the document: its original path is lost with it, and Save
/// asks for one. Incomplete bundles (no readable manifest) and bundles whose sidecar is readable
/// but not theirs, or isn't a file, are not entries.
///
/// One that still can't be read after the pauses of [`Sidecars`] counts as damaged too, so the
/// document is recovered without its original path even if the file itself was good.
fn sidecarless_entry(recovery_dir: &Path, bundle: &Path, sidecars: &mut Sidecars<'_>) -> Option<RecoveryEntry> {
    let key = bundle.file_name()?.to_str()?.strip_suffix(".pcraft")?;
    let sidecar = recovery_dir.join(format!("{key}.json"));
    if let Ok(meta) = std::fs::symlink_metadata(&sidecar)
        && (!meta.is_file() || sidecars.read(&sidecar).is_some_and(|b| serde_json::from_slice::<RecoveryInfo>(&b).is_ok()))
    {
        return None;
    }
    let (manifest, saved_at, _) = committed_manifest(bundle, key)?;
    let info = RecoveryInfo { key: key.to_string(), document_name: manifest.document.name, original_path: None, update_file: None, saved_at, revision: 0 };
    Some(RecoveryEntry { info, bundle: bundle.to_path_buf(), committed_manifest: None })
}

fn committed_manifest(bundle: &Path, key: &str) -> Option<(crate::Manifest, u64, Hash)> {
    if key.is_empty() || sanitize(key) != key || !std::fs::symlink_metadata(bundle).is_ok_and(|m| m.is_dir()) {
        return None;
    }
    let meta = std::fs::symlink_metadata(bundle.join(crate::store::MANIFEST)).ok().filter(|m| m.is_file())?;
    let opts = crate::LoadOptions::default();
    let source = crate::store::DirSource::new(bundle, &opts).ok()?;
    let raw = source.get(crate::store::MANIFEST, opts.max_manifest_bytes).ok()?;
    let manifest = crate::store::read_manifest_bytes(&raw, &opts).ok()?;
    let saved_at = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
    Some((manifest, saved_at, crate::store::hash_bytes(&raw)))
}

/// Load a recovered document.
pub fn recover(entry: &RecoveryEntry) -> Result<Document> {
    let Some(expected) = entry.committed_manifest.as_ref() else {
        return crate::load_path(&entry.bundle);
    };
    let opts = crate::LoadOptions::default();
    let source = crate::store::DirSource::new(&entry.bundle, &opts)?;
    let raw = source.get(crate::store::MANIFEST, opts.max_manifest_bytes)?;
    if &crate::store::hash_bytes(&raw) != expected {
        return Err(FormatError::corrupt("the recovery snapshot changed after it was listed"));
    }
    let manifest = crate::store::read_manifest_bytes(&raw, &opts)?;
    crate::store::load_manifest(&source, &opts, &manifest).map(|(doc, _)| doc)
}

/// Delete a recovery entry.
pub fn discard_recovery(recovery_dir: &Path, entry: &RecoveryEntry) -> Result<()> {
    remove_entry(recovery_dir, &entry.info.key)
}

/// The crash-recovery autosaves of one app session, keyed by document id (the `DocId` value).
///
/// New documents save under `doc-<session>-<id>`, with a `<session>` unique to this store: ids
/// restart every launch, so a new document must never overwrite an entry an earlier launch left.
/// A recovered document [adopts](Self::adopt) the entry it was loaded from. Its autosaves replace
/// that entry in place (each save is atomic, so the old copy stays loadable until the new one is
/// complete), and saving or closing it removes the entry. Nothing is deleted just because it was
/// recovered, so a second crash before the next autosave loses nothing.
///
/// Several PhotoCraft processes can share the folder (two windows of a portable copy, or
/// `--new-instance`). Each entry a store writes or takes over is owned through an OS lock on
/// `<key>.lock`, which ends with the process however it ends, so a launch takes over only what no
/// running process owns ([`claim`](Self::claim)). The lock file itself means nothing: a missing or
/// left-over one, or a file system without locks, never keeps an entry from being recovered.
///
/// A store keeps every lock until it is dropped, also once the entry is removed: a document that
/// was saved autosaves again under the same key, and must find it still its own. Only the key's
/// owner removes the lock file, and nobody takes a lock file that is no longer the key's
/// ([`try_own`]), so a key never has two owners.
///
/// Where a lock doesn't work, another PhotoCraft can take the entry over and write newer work to it.
/// So an entry this store has used without its lock counts as its own later only if its manifest is
/// still the one last read or written here. Any other is left alone, to be recovered, and the
/// document autosaves under a new key.
#[cfg(not(target_arch = "wasm32"))]
pub struct RecoveryStore {
    dir: PathBuf,
    session: String,
    savers: HashMap<u64, Autosaver>,
    adopted: HashMap<u64, String>,
    /// The locked `<key>.lock` of each entry this store owns.
    held: HashMap<String, std::fs::File>,
    /// Entries of saved or closed documents that could not be removed yet (a virus scanner has a
    /// file open, say). They are tried again, or the next launch would offer them.
    unremoved: BTreeSet<String>,
    /// The manifests of each entry autosaved here or used without its lock.
    known: HashMap<String, Manifests>,
    /// [`Sidecars::paused`], kept from one claim to the next: a launch claims again and again while
    /// another PhotoCraft still owns an entry.
    paused: std::collections::BTreeMap<PathBuf, u32>,
    /// Every key this store has offered or written, so none is offered again. Unlike `held` it is
    /// complete where locks don't work.
    seen: BTreeSet<String>,
    committed_metadata: bool,
}

/// Who owns a recovery entry, as its `<key>.lock` tells.
#[cfg(not(target_arch = "wasm32"))]
enum Ownership {
    /// Nobody did; the lock is in this handle now.
    Taken(std::fs::File),
    /// Another store, normally in another running PhotoCraft.
    Elsewhere,
    /// Locks don't work here (a read-only folder, some network shares).
    Unknown,
}

#[cfg(not(target_arch = "wasm32"))]
fn lock_path(dir: &Path, key: &str) -> PathBuf {
    dir.join(format!("{key}.lock"))
}

/// Try to own `key`. `create`: make the lock file when it is missing; without it, a missing file
/// is `Unknown`, since nothing holds it.
#[cfg(not(target_arch = "wasm32"))]
fn try_own(dir: &Path, key: &str, create: bool) -> Ownership {
    try_own_with(dir, key, create, &mut || {})
}

/// [`try_own`], calling `opened` between opening the lock file and locking it.
///
/// The key's last owner can remove the file in between. On Unix a lock on the removed file would
/// succeed beside another process's lock on a new one, so the file must still be the one at the
/// path once it is locked. On Windows an open lock file can't be removed (see [`open_lock`]).
#[cfg(not(target_arch = "wasm32"))]
fn try_own_with(dir: &Path, key: &str, create: bool, opened: &mut dyn FnMut()) -> Ownership {
    let path = lock_path(dir, key);
    for _ in 0..16 {
        // A link planted at the lock's name must not make PhotoCraft create or lock another file.
        if std::fs::symlink_metadata(&path).is_ok_and(|m| !m.is_file()) {
            return Ownership::Unknown;
        }
        let Ok(file) = open_lock(&path, create) else { return Ownership::Unknown };
        opened();
        match file.try_lock() {
            Ok(()) if is_at(&file, &path) => return Ownership::Taken(file),
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => return Ownership::Elsewhere,
            Err(std::fs::TryLockError::Error(_)) => return Ownership::Unknown,
        }
    }
    // Removed every time: others are busy with this key.
    Ownership::Elsewhere
}

/// Open a lock file. On Windows without sharing deletion, so that nobody can remove the file while
/// anyone has it open, whether or not they have locked it yet.
#[cfg(not(target_arch = "wasm32"))]
fn open_lock(path: &Path, create: bool) -> std::io::Result<std::fs::File> {
    let mut write = std::fs::OpenOptions::new();
    write.write(true).create(create).truncate(false);
    let mut read = std::fs::OpenOptions::new();
    read.read(true);
    #[cfg(windows)]
    for options in [&mut write, &mut read] {
        // FILE_SHARE_READ | FILE_SHARE_WRITE
        std::os::windows::fs::OpenOptionsExt::share_mode(options, 0x1 | 0x2);
    }
    // A folder that became read-only still tells who owns what.
    write.open(path).or_else(|_| read.open(path))
}

/// Whether `file` is still the file at `path`.
#[cfg(unix)]
fn is_at(file: &std::fs::File, path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let id = |m: &std::fs::Metadata| (m.dev(), m.ino());
    matches!((file.metadata(), std::fs::symlink_metadata(path)), (Ok(a), Ok(b)) if id(&a) == id(&b))
}

/// Always: [`open_lock`] keeps the file from being removed.
#[cfg(not(any(unix, target_arch = "wasm32")))]
fn is_at(_: &std::fs::File, _: &Path) -> bool {
    true
}

/// Remove the lock file of `key`, owned through `lock`, if its entry is gone, and stop owning it.
#[cfg(not(target_arch = "wasm32"))]
fn remove_lock(dir: &Path, key: &str, lock: std::fs::File) {
    if entry_gone(dir, key) {
        let remove = || {
            let _ = std::fs::remove_file(lock_path(dir, key));
        };
        if cfg!(windows) {
            // Our own handle keeps the file too. If another process opens it first, the removal
            // fails and the file stays.
            drop(lock);
            remove();
        } else {
            // It goes while it is still locked: whoever takes the lock next then sees that the file
            // is no longer the key's.
            remove();
            drop(lock);
        }
    }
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
            adopted: HashMap::new(),
            held: HashMap::new(),
            unremoved: BTreeSet::new(),
            known: HashMap::new(),
            paused: std::collections::BTreeMap::new(),
            seen: BTreeSet::new(),
            committed_metadata,
        }
    }

    /// Load every recoverable document, newest first, with the entry it came from. Nothing is
    /// deleted: [`adopt`](Self::adopt) each document the app opens. Entries that fail to load stay
    /// on disk untouched. This only reads: an app that opens what it finds uses
    /// [`claim`](Self::claim), which leaves out the documents open in another running PhotoCraft.
    pub fn recover(&self) -> Vec<(RecoveryEntry, Document)> {
        self.list(&mut Sidecars::new()).into_iter().filter_map(|e| recover(&e).ok().map(|doc| (e, doc))).collect()
    }

    fn read_entry(&self) -> ReadEntry {
        if self.committed_metadata { updated_recovery_entry } else { recovery_entry }
    }

    fn list(&self, sidecars: &mut Sidecars<'_>) -> Vec<RecoveryEntry> {
        list_recovery_entries(&self.dir, self.read_entry(), sidecars)
    }

    /// Take over the entries no running PhotoCraft owns and this store doesn't own yet, newest
    /// first, for the app to load and [`adopt`](Self::adopt). They stay this store's until it is
    /// dropped or the document is discarded, so two launches at once never both take one. The
    /// second value says whether others were left to the running process that owns them.
    pub fn claim(&mut self) -> (Vec<RecoveryEntry>, bool) {
        self.claim_with(Sidecars::new())
    }

    /// [`Self::claim`] with how sidecars are read.
    fn claim_with(&mut self, mut sidecars: Sidecars<'_>) -> (Vec<RecoveryEntry>, bool) {
        let mut claimed = Vec::new();
        let mut elsewhere = false;
        sidecars.paused = std::mem::take(&mut self.paused);
        for entry in self.list(&mut sidecars) {
            let key = &entry.info.key;
            if self.seen.contains(key) {
                continue;
            }
            let lock = match try_own(&self.dir, key, true) {
                Ownership::Taken(lock) => Some(lock),
                Ownership::Elsewhere => {
                    elsewhere = true;
                    continue;
                }
                // As before locks: offered, never hidden.
                Ownership::Unknown => None,
            };
            // Its owner may have saved or closed it, or written it again, since the listing. What is
            // left then isn't an entry and isn't worth owning.
            if lock.is_none() {
                self.know(key);
            }
            if let Some(now) = self.read_entry()(&self.dir, key, &mut sidecars) {
                self.held.extend(lock.map(|lock| (key.clone(), lock)));
                self.seen.insert(key.clone());
                claimed.push(now);
            }
        }
        self.paused = sidecars.paused;
        (claimed, elsewhere)
    }

    /// Remember the entry `key` as it is on disk now.
    fn know(&mut self, key: &str) {
        let digest = manifest_digest(&self.dir, key).ok().flatten();
        self.known.insert(key.to_string(), Arc::new(Mutex::new(digest.into_iter().collect())));
    }

    /// Whether the entry `key` is still as last read or written here, or has nothing to recover.
    /// An error when it can't be read, which tells neither.
    fn unchanged(&self, key: &str) -> Result<bool> {
        // Locked before the manifest is read, so an autosave under way can't publish another one
        // than those listed.
        let ours = self.known.get(key).map(lock);
        Ok(manifest_digest(&self.dir, key)?.is_none_or(|now| ours.is_some_and(|ours| ours.contains(&now))))
    }

    /// Own `key` from now on. False when another store does, or when one may have written to the
    /// entry while the lock didn't work here (it may still not); an error when the entry can't be
    /// read to tell. An autosave never fails for it.
    fn hold(&mut self, key: &str) -> Result<bool> {
        if self.held.contains_key(key) {
            return Ok(true);
        }
        let _ = create_owner_only(&self.dir);
        match try_own(&self.dir, key, true) {
            Ownership::Taken(_) | Ownership::Unknown if self.seen.contains(key) && !self.unchanged(key)? => return Ok(false),
            Ownership::Taken(lock) => {
                self.held.insert(key.to_string(), lock);
            }
            Ownership::Elsewhere => return Ok(false),
            Ownership::Unknown if self.seen.contains(key) => {}
            Ownership::Unknown => self.know(key),
        }
        self.seen.insert(key.to_string());
        Ok(true)
    }

    /// Give back an entry from [`claim`](Self::claim) that was not opened (recovery was cancelled,
    /// or it failed to load), so another PhotoCraft can recover it. It stays on disk and is not
    /// offered here again. An entry a document autosaves to stays this store's.
    pub fn unclaim(&mut self, key: &str) {
        if !self.adopted.values().any(|k| k == key) && !self.savers.values().any(|s| s.key == key) {
            self.held.remove(key);
        }
    }

    /// Remove `key`'s entry, unless another PhotoCraft owns it or has written to it. Both are
    /// possible for an entry this store used while its lock didn't work.
    fn remove(&mut self, key: &str) -> Result<()> {
        if self.hold(key)? { remove_entry(&self.dir, key) } else { Ok(()) }
    }

    fn retry_removals(&mut self) {
        for key in std::mem::take(&mut self.unremoved) {
            if self.remove(&key).is_err() {
                self.unremoved.insert(key);
            }
        }
    }

    /// Document `doc_id` was opened from the recovery entry `key`: its autosaves now replace that
    /// entry, and [`discard`](Self::discard) removes it. An entry another running PhotoCraft owns
    /// stays that one's: the document then autosaves under a key of its own, and this is false,
    /// since nothing here holds a copy of it yet.
    pub fn adopt(&mut self, doc_id: u64, key: &str) -> bool {
        let key = sanitize(key);
        let held = self.hold(&key).unwrap_or(false);
        if held {
            self.adopted.insert(doc_id, key);
        }
        held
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
        let own = format!("doc-{}-{id}", self.session);
        let mut key = self.savers.get(&id).map(|s| &s.key).or_else(|| self.adopted.get(&id)).cloned().unwrap_or_else(|| own.clone());
        // Owned before the first write, so no other launch ever sees the entry without its owner.
        // The last key is used even so: where every lock counts as taken, no key would do better.
        for other in [own.clone(), format!("{own}-1"), format!("{own}-2")] {
            if self.hold(&key).unwrap_or(false) {
                break;
            }
            // Its lock didn't work before, and another PhotoCraft owns it or has written to it since.
            self.savers.remove(&id);
            self.adopted.retain(|_, k| *k != key);
            key = other;
        }
        self.unremoved.remove(&key);
        let manifests = self.known.entry(key.clone()).or_default().clone();
        let saver = self.savers.entry(id).or_insert_with(|| Autosaver::new_with(self.dir.clone(), &key, self.committed_metadata, manifests));
        let update_file = self.committed_metadata.then(|| update_file.unwrap_or(UpdateRecoveryFile::Detached));
        saver.request_with_update_file(doc.clone(), revision, original_path, SaveOptions::default(), update_file)
    }

    /// Return completed write outcomes as (document id, revision, outcome), without blocking.
    pub fn take_completed(&mut self) -> Vec<(u64, u64, std::result::Result<(), String>)> {
        self.savers.iter().flat_map(|(&id, saver)| saver.take_completed().into_iter().map(move |(revision, result)| (id, revision, result))).collect()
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
            self.adopted.entry(id).or_insert(saver.key.clone());
        }
        done
    }

    /// Document `doc_id` was saved or closed: remove its recovery data, both its own autosaves
    /// and the entry it adopted. What can't be removed now stays the document's, for its next
    /// autosave or discard, and is tried again when another document is discarded and at the end.
    pub fn discard(&mut self, doc_id: u64) -> Result<()> {
        self.retry_removals();
        // Dropping the saver waits for a write in progress.
        let own = self.savers.remove(&doc_id).map(|saver| saver.key.clone());
        let adopted = self.adopted.remove(&doc_id).filter(|key| own.as_ref() != Some(key));
        let mut result = Ok(());
        for key in [own, adopted].into_iter().flatten() {
            if let Err(e) = self.remove(&key) {
                self.unremoved.insert(key.clone());
                self.adopted.insert(doc_id, key);
                result = result.and(Err(e));
            }
        }
        result
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for RecoveryStore {
    fn drop(&mut self) {
        // Every writer finishes before the locks on what it writes are gone.
        self.savers.clear();
        self.retry_removals();
        for (key, lock) in self.held.drain() {
            remove_lock(&self.dir, &key, lock);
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
///   that another process created;
/// - `<key>.lock` files of an owner that is gone, once `<key>` has no entry left.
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
            sweep_lock_file(recovery_dir, &path, min_age);
            continue;
        }
        if !ft.is_dir() {
            continue;
        }
        let name = e.file_name();
        let Some(key) = name.to_str().and_then(|n| n.strip_suffix(".pcraft")) else { continue };
        if key.is_empty() || sanitize(key) != key {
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
        if !has_sidecar && sidecarless_entry(recovery_dir, &path, &mut Sidecars::new()).is_none() && parts.iter().all(|p| untouched_for(p, min_age, true)) {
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

/// Remove a `<key>.lock` that nobody holds and whose entry is gone, as a crash after the document
/// was saved leaves it.
#[cfg(not(target_arch = "wasm32"))]
fn sweep_lock_file(recovery_dir: &Path, path: &Path, min_age: std::time::Duration) {
    let Some(key) = path.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".lock")) else { return };
    if !key.is_empty()
        && sanitize(key) == key
        && entry_gone(recovery_dir, key)
        && untouched_for(path, min_age, false)
        && let Ownership::Taken(lock) = try_own(recovery_dir, key, false)
    {
        remove_lock(recovery_dir, key, lock);
    }
}

/// The digest of the manifest in `key`'s bundle, which names every object by its content: the same
/// digest is the same document. `None` without a manifest, an error when it can't be read.
#[cfg(not(target_arch = "wasm32"))]
fn manifest_digest(dir: &Path, key: &str) -> Result<Option<Hash>> {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    let bundle = dir.join(format!("{key}.pcraft"));
    match std::fs::symlink_metadata(bundle.join(crate::store::MANIFEST)) {
        Err(e) if matches!(e.kind(), NotFound | NotADirectory) => return Ok(None),
        found => found?,
    };
    let opts = crate::LoadOptions::default();
    let raw = crate::store::DirSource::new(&bundle, &opts)?.get(crate::store::MANIFEST, opts.max_manifest_bytes)?;
    Ok(Some(crate::store::hash_bytes(&raw)))
}

/// Whether nothing is left of `key`'s entry, neither its bundle nor its sidecar.
#[cfg(not(target_arch = "wasm32"))]
fn entry_gone(dir: &Path, key: &str) -> bool {
    ["pcraft", "json"].iter().all(|ext| std::fs::symlink_metadata(dir.join(format!("{key}.{ext}"))).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound))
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

fn remove_entry(dir: &Path, key: &str) -> Result<()> {
    if sanitize(key) != key {
        return Err(FormatError::corrupt("recovery entry key contains path components"));
    }
    let bundle = dir.join(format!("{key}.pcraft"));
    if bundle.exists() {
        std::fs::remove_dir_all(bundle)?;
    }
    let sidecar = dir.join(format!("{key}.json"));
    if sidecar.exists() {
        std::fs::remove_file(sidecar)?;
    }
    Ok(())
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

    #[cfg(not(target_arch = "wasm32"))]
    fn lock_test_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("pcraft-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A key's last owner removes the lock file while another process has it open but not locked, and
    /// a third makes a new one. Two of them must not both own the key: on Unix the removed file is
    /// not taken for the key's, on Windows it can't be removed.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_lock_file_removed_before_it_is_locked_gives_no_second_owner() {
        let dir = lock_test_dir("lock-removed");
        std::fs::write(dir.join("k.lock"), b"").unwrap();
        let mut third = None;
        let mine = try_own_with(&dir, "k", true, &mut || {
            if third.is_none() {
                let removed = std::fs::remove_file(dir.join("k.lock")).is_ok();
                assert_eq!(removed, cfg!(unix));
                third = Some(if removed { try_own(&dir, "k", true) } else { Ownership::Elsewhere });
            }
        });
        let owners = [&mine, third.as_ref().unwrap()].iter().filter(|o| matches!(o, Ownership::Taken(_))).count();
        assert_eq!(owners, 1);
        drop((mine, third));
        // Removed with nobody making a new one: the key is free, so it is taken with a new file.
        let mut first = true;
        let mine = try_own_with(&dir, "k", true, &mut || {
            if std::mem::take(&mut first) {
                let _ = std::fs::remove_file(dir.join("k.lock"));
            }
        });
        assert!(matches!(mine, Ownership::Taken(_)) && dir.join("k.lock").is_file());
        assert!(matches!(try_own(&dir, "k", true), Ownership::Elsewhere));
        drop(mine);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A saved document autosaves again under the same key, so its store keeps the lock meanwhile: a
    /// launch that still has the removed entry in its list must not get it.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_saved_document_keeps_its_lock_for_the_next_autosave() {
        let dir = lock_test_dir("lock-kept");
        let mut doc = Document::new("Work", photocraft_geom::Size::new(4, 3), photocraft_doc::ColorMode::Rgb, photocraft_doc::SampleType::U8);
        doc.id = photocraft_doc::DocId(7);
        let (id, doc) = (doc.id.0, Arc::new(doc));
        let mut store = RecoveryStore::new(&dir);
        store.autosave(&doc, 1, None);
        assert!(store.flush().iter().all(|(.., r)| r.is_ok()));
        let key = list_recovery(&dir)[0].info.key.clone();
        store.discard(id).unwrap();
        assert!(list_recovery(&dir).is_empty());
        let other = try_own(&dir, &key, true);
        assert!(matches!(other, Ownership::Elsewhere));
        store.autosave(&doc, 2, None);
        assert!(store.flush().iter().all(|(.., r)| r.is_ok()));
        assert_eq!(list_recovery(&dir)[0].info.key, key);
        store.discard(id).unwrap();
        drop(store);
        assert!(!lock_path(&dir, &key).exists(), "the lock file goes with its store");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A save tells its manifest's digest before the manifest is on disk, so an entry never holds one
    /// of this process that isn't known yet.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_save_tells_its_manifest_before_it_publishes_it() {
        let dir = lock_test_dir("announced");
        let mut writer = PcraftWriter::new();
        let mut before = None;
        for width in [4, 5] {
            let doc = Document::new("Work", photocraft_geom::Size::new(width, 3), photocraft_doc::ColorMode::Rgb, photocraft_doc::SampleType::U8);
            let mut told = None;
            let publishing = |digest| {
                assert_eq!(manifest_digest(&dir, "k").unwrap(), before, "not published yet");
                told = Some(digest);
            };
            writer.save_recovery_dir(&doc, &dir.join("k.pcraft"), &SaveOptions::default(), None, publishing).unwrap();
            assert_ne!(told, before);
            before = told;
            assert_eq!(manifest_digest(&dir, "k").unwrap(), before);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A save reported as failed may have published its manifest or not: the entry is this store's
    /// either way, and not once another manifest is there.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn an_entry_whose_save_failed_is_still_known() {
        let dir = lock_test_dir("save-failed");
        let doc = |width| Document::new("Work", photocraft_geom::Size::new(width, 3), photocraft_doc::ColorMode::Rgb, photocraft_doc::SampleType::U8);
        let mut store = RecoveryStore::new(&dir);
        // What the worker does up to the failure: `publishing` is told, and no success follows.
        let save = |width, manifests: &Manifests| {
            let bundle = dir.join("k.pcraft");
            PcraftWriter::new().save_recovery_dir(&doc(width), &bundle, &SaveOptions::default(), None, |digest| lock(manifests).push(digest)).unwrap();
        };
        let ours = Manifests::default();
        save(4, &ours);
        store.known.insert("k".into(), ours.clone());
        lock(&ours).push(crate::store::hash_bytes(b"never published"));
        assert!(store.unchanged("k").unwrap(), "the earlier one is still there");
        save(5, &ours);
        assert!(store.unchanged("k").unwrap(), "the failed one is there");
        save(6, &Manifests::default());
        assert!(!store.unchanged("k").unwrap(), "another process wrote it");
        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Where every lock counts as taken, an autosave neither looks for a free key for ever nor
    /// starts another entry each time.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn an_autosave_goes_on_when_every_lock_is_taken() {
        let dir = lock_test_dir("locks-taken");
        let mut store = RecoveryStore::new(&dir);
        let mut doc = Document::new("Work", photocraft_geom::Size::new(4, 3), photocraft_doc::ColorMode::Rgb, photocraft_doc::SampleType::U8);
        doc.id = photocraft_doc::DocId(7);
        let doc = Arc::new(doc);
        let own = format!("doc-{}-7", store.session);
        let taken: Vec<_> = std::iter::once(own.clone()).chain((0..20).map(|n| format!("{own}-{n}"))).collect();
        let locks: Vec<_> = taken.iter().map(|key| try_own(&dir, key, true)).collect();
        assert!(locks.iter().all(|lock| matches!(lock, Ownership::Taken(_))));
        for revision in 1..=2 {
            store.autosave(&doc, revision, None);
            assert!(store.flush().iter().all(|(.., r)| r.is_ok()));
            let entries = list_recovery(&dir);
            assert_eq!(entries.iter().map(|e| e.info.revision).collect::<Vec<_>>(), [revision]);
            assert!(taken.contains(&entries[0].info.key), "it stopped looking");
        }
        drop((store, locks));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A sidecar that can't be read for a while keeps the document's original path; one that never
    /// can be read doesn't hide the document. Nothing waits for a sidecar that was read, damaged or
    /// not, and many unreadable ones together don't wait longer than the listing's limit.
    #[test]
    fn an_unreadable_sidecar_is_read_again_before_it_counts_as_damaged() {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("pcraft-unreadable-{}-{nanos}", std::process::id()));
        let doc = Arc::new(Document::new("Work", photocraft_geom::Size::new(4, 3), photocraft_doc::ColorMode::Rgb, photocraft_doc::SampleType::U8));
        for key in ["a", "b", "c", "d", "k"] {
            let saver = Autosaver::new(&dir, key);
            saver.request(doc.clone(), 5, Some("/work/k.psd".into()), SaveOptions::default());
            saver.flush().unwrap().unwrap();
        }
        for (failures, kept, waits) in [(0, true, 0), (1, true, 1), (5, true, 5), (u32::MAX, false, 5)] {
            let (mut looks, mut pauses) = (0, Vec::new());
            let read = |sidecar: &Path| {
                looks += 1;
                if looks <= failures { None } else { read_sidecar(sidecar) }
            };
            let mut sidecars = Sidecars::with(read, |pause| pauses.push(pause));
            let entry = recovery_entry(&dir, "k", &mut sidecars).unwrap();
            recovery_entry(&dir, "k", &mut sidecars).unwrap();
            drop(sidecars);
            assert_eq!((entry.info.document_name.as_str(), entry.info.original_path.is_some()), ("Work", kept), "{failures} failures");
            assert_eq!(pauses, vec![Sidecars::PAUSE; waits], "{failures} failures");
        }
        let mut pauses = 0;
        assert_eq!(list_recovery_entries(&dir, recovery_entry, &mut Sidecars::with(|_| None, |_| pauses += 1)).len(), 5);
        assert_eq!(pauses, Sidecars::PAUSES);
        let mut owner = RecoveryStore::new(&dir);
        assert_eq!(owner.claim().0.len(), 5);
        let (mut store, mut pauses) = (RecoveryStore::new(&dir), 0);
        for _ in 0..3 {
            store.claim_with(Sidecars::with(|_| None, |_| pauses += 1));
        }
        assert_eq!(pauses, Sidecars::PAUSES, "claiming again doesn't wait again");
        drop((store, owner));
        std::fs::write(dir.join("k.json"), b"{").unwrap();
        std::fs::remove_file(dir.join("a.json")).unwrap();
        let mut pauses = 0;
        assert_eq!(list_recovery_entries(&dir, recovery_entry, &mut Sidecars::with(read_sidecar, |_| pauses += 1)).len(), 5);
        assert_eq!(pauses, 0, "a damaged or missing sidecar needs no pause");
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
            let saver = Autosaver::new_with(dir.clone(), "work", true, Manifests::default());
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

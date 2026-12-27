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
use std::sync::atomic::{AtomicBool, Ordering};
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

/// Background autosaver for one document. Requests are coalesced: if saves
/// arrive faster than they complete, only the newest snapshot is written.
pub struct Autosaver {
    dir: PathBuf,
    key: String,
    tx: Option<Sender<Job>>,
    handle: Option<JoinHandle<()>>,
    /// Earlier cleanups of this entry kept when the worker thread could not start, so `discard`
    /// and `discard_deferred` still wait for them before removing the entry.
    earlier: Vec<Arc<Completion>>,
    last: Arc<Mutex<Option<Result<SaveStats>>>>,
    /// Per-request write outcomes, delivered to the desktop without blocking its frame.
    completed: CompletedWrites,
    /// Set once the document's recovery data is being discarded: queued snapshots are dropped
    /// instead of written.
    stop: Arc<AtomicBool>,
}

/// Writes one snapshot into the bundle directory (created already). The real one is the
/// incremental [`PcraftWriter`]; tests put a slow one in its place.
type WriteFn = Box<dyn FnMut(&Job, &Path) -> Result<SaveStats> + Send>;

struct Completion {
    done: Mutex<bool>,
    changed: std::sync::Condvar,
}

impl Completion {
    fn pending() -> Arc<Self> {
        Arc::new(Self { done: Mutex::new(false), changed: std::sync::Condvar::new() })
    }

    fn mark_done(&self) {
        let mut done = self.done.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        *done = true;
        self.changed.notify_all();
    }

    fn wait(&self) {
        let mut done = self.done.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        while !*done {
            done = self.changed.wait(done).unwrap_or_else(std::sync::PoisonError::into_inner);
        }
    }
}

struct SignalOnDrop(Arc<Completion>);

impl Drop for SignalOnDrop {
    fn drop(&mut self) {
        self.0.mark_done();
    }
}

/// A discard that finishes off the calling thread: the writer is joined, then the entry removed.
#[must_use = "dropping it detaches the cleanup; `join` waits for it"]
pub struct Cleanup {
    state: CleanupState,
    /// Read by [`RecoveryStore`] only, which the web build does not have.
    #[cfg(not(target_arch = "wasm32"))]
    completion: Arc<Completion>,
}

enum CleanupState {
    Running(JoinHandle<Result<()>>),
    Done(Result<()>),
}

impl Cleanup {
    /// Whether the cleanup's thread has ended: `join` will not wait. The completion signal is set a moment before
    /// the thread exits, which is enough for a replacement worker (it waits for the disk operation) but not for a
    /// caller that is about to join on the window thread.
    pub fn is_finished(&self) -> bool {
        match &self.state {
            CleanupState::Running(h) => h.is_finished(),
            CleanupState::Done(_) => true,
        }
    }

    /// Wait for the cleanup, reporting a failed removal.
    pub fn join(self) -> Result<()> {
        match self.state {
            CleanupState::Running(h) => h.join().unwrap_or_else(|_| Err(FormatError::Io(std::io::Error::other("the recovery cleanup thread panicked")))),
            CleanupState::Done(r) => r,
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn completion(&self) -> Arc<Completion> {
        self.completion.clone()
    }
}

fn default_spawn(name: String, f: Box<dyn FnOnce() + Send>) -> std::io::Result<JoinHandle<()>> {
    std::thread::Builder::new().name(name).spawn(f)
}

fn sanitize(key: &str) -> String {
    let s: String = key.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    if s.is_empty() { "untitled".into() } else { s }
}

impl Autosaver {
    /// `key` identifies the document across autosaves (e.g. its DocId).
    pub fn new(recovery_dir: impl Into<PathBuf>, key: &str) -> Self {
        Self::new_with_committed_metadata(recovery_dir.into(), key, false)
    }

    fn new_with_committed_metadata(dir: PathBuf, key: &str, committed_metadata: bool) -> Self {
        Self::after_with(dir, key, Vec::new(), committed_metadata, default_spawn)
    }

    /// [`new`](Self::new) whose worker first waits for `earlier` discards of the same entry that
    /// are still running: the wait is on the worker thread, so the caller never blocks on it.
    fn after_with(
        recovery_dir: impl Into<PathBuf>,
        key: &str,
        earlier: Vec<Arc<Completion>>,
        committed_metadata: bool,
        spawn: impl FnOnce(String, Box<dyn FnOnce() + Send>) -> std::io::Result<JoinHandle<()>>,
    ) -> Self {
        let mut writer = PcraftWriter::new();
        let write: WriteFn = Box::new(move |job, bundle| writer.save_recovery_dir(&job.snapshot, bundle, &job.opts, committed_metadata.then_some(&job.info)));
        Self::with_writer_and_spawner(recovery_dir, key, earlier, write, spawn)
    }

    #[cfg(test)]
    fn with_writer(recovery_dir: impl Into<PathBuf>, key: &str, earlier: Vec<Arc<Completion>>, write: WriteFn) -> Self {
        Self::with_writer_and_spawner(recovery_dir, key, earlier, write, default_spawn)
    }

    fn with_writer_and_spawner(
        recovery_dir: impl Into<PathBuf>,
        key: &str,
        earlier: Vec<Arc<Completion>>,
        write: WriteFn,
        spawn: impl FnOnce(String, Box<dyn FnOnce() + Send>) -> std::io::Result<JoinHandle<()>>,
    ) -> Self {
        let dir = recovery_dir.into();
        let key = sanitize(key);
        let (tx, rx) = mpsc::channel::<Job>();
        let last = Arc::new(Mutex::new(None));
        let completed = Arc::new(Mutex::new(Vec::new()));
        let bundle = dir.join(format!("{key}.pcraft"));
        let sidecar = dir.join(format!("{key}.json"));
        let last2 = last.clone();
        let completed2 = completed.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stop2 = stop.clone();
        let worker_earlier = earlier.clone();
        // A thread that never started must not look like a working autosave: record the
        // failure where `last_result`/`flush` report it, so recovery health checks see it.
        let spawned = spawn(format!("autosave-{key}"), Box::new(move || worker(rx, (bundle, sidecar), last2, completed2, stop2, worker_earlier, write)));
        let (handle, earlier) = match spawned {
            Ok(h) => (Some(h), Vec::new()),
            Err(e) => {
                note(&last, Err(FormatError::Io(std::io::Error::other(format!("the autosave thread could not start: {e}")))));
                (None, earlier)
            }
        };
        Autosaver { dir, key, tx: Some(tx), handle, earlier, last, completed, stop }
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
        for c in self.earlier.drain(..) {
            c.wait();
        }
        remove_entry(&self.dir, &self.key)
    }

    /// [`discard`](Self::discard) without waiting for the writer: queued snapshots are dropped,
    /// a write already under way finishes, and only then is the entry removed, on a thread of
    /// its own. The removal therefore comes after the last write this saver makes, so it never
    /// deletes a newer autosave of this saver; a *different* saver for the same key must wait for
    /// the [`Cleanup`] first (see [`RecoveryStore`]).
    pub fn discard_deferred(mut self) -> Cleanup {
        self.stop.store(true, Ordering::SeqCst);
        self.tx.take();
        let earlier = std::mem::take(&mut self.earlier);
        let worker = Arc::new(Mutex::new(self.handle.take()));
        let (dir, key) = (self.dir.clone(), self.key.clone());
        let (earlier2, worker2, dir2, key2) = (earlier.clone(), worker.clone(), dir.clone(), key.clone());
        let completion = Completion::pending();
        let completion2 = completion.clone();
        match std::thread::Builder::new().name(format!("autosave-cleanup-{key}")).spawn(move || {
            let _signal = SignalOnDrop(completion2);
            finish_discard(&earlier2, &worker2, &dir2, &key2)
        }) {
            Ok(h) => Cleanup {
                state: CleanupState::Running(h),
                #[cfg(not(target_arch = "wasm32"))]
                completion,
            },
            // No thread to do it on: wait here, as `discard` does.
            Err(_) => {
                let r = finish_discard(&earlier, &worker, &dir, &key);
                completion.mark_done();
                Cleanup {
                    state: CleanupState::Done(r),
                    #[cfg(not(target_arch = "wasm32"))]
                    completion,
                }
            }
        }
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

/// Joins any earlier cleanups and the writer, then removes the entry: the order that keeps the removal last.
fn finish_discard(earlier: &[Arc<Completion>], worker: &Mutex<Option<JoinHandle<()>>>, dir: &Path, key: &str) -> Result<()> {
    for c in earlier {
        c.wait();
    }
    let handle = worker.lock().ok().and_then(|mut g| g.take());
    if let Some(h) = handle {
        let _ = h.join();
    }
    remove_entry(dir, key)
}

fn worker(
    rx: Receiver<Job>,
    (bundle, sidecar): (PathBuf, PathBuf),
    last: Arc<Mutex<Option<Result<SaveStats>>>>,
    completed: CompletedWrites,
    stop: Arc<AtomicBool>,
    earlier: Vec<Arc<Completion>>,
    mut write: WriteFn,
) {
    // Earlier discards of this entry remove it after their last write; wait, so those removals
    // cannot delete what this worker writes. Their failures are reported through `cleaning`.
    for c in earlier {
        c.wait();
    }
    while let Ok(mut job) = rx.recv() {
        // Coalesce: skip to the newest queued snapshot.
        while let Ok(newer) = rx.try_recv() {
            job = newer;
        }
        // The entry is being discarded: this snapshot would only be removed again.
        if stop.load(Ordering::SeqCst) {
            continue;
        }
        let r = (|| {
            create_owner_only(&bundle)?;
            let stats = write(&job, &bundle)?;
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
    list_recovery_entries(recovery_dir, recovery_entry)
}

/// Reopen the updated editor's private profile. Its committed snapshot and metadata
/// can be newer than the sidecar if the app stopped between those publications.
pub fn list_updated_recovery(recovery_dir: &Path) -> Vec<RecoveryEntry> {
    list_recovery_entries(recovery_dir, updated_recovery_entry)
}

fn list_recovery_entries(recovery_dir: &Path, entry: fn(&Path, &str) -> Option<RecoveryEntry>) -> Vec<RecoveryEntry> {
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
    let mut out: Vec<RecoveryEntry> = keys.iter().filter_map(|key| entry(recovery_dir, key)).collect();
    out.sort_by(|a, b| b.info.saved_at.cmp(&a.info.saved_at).then(a.info.key.cmp(&b.info.key)));
    out
}

/// `key`'s entry. The sidecar is tried again last: it can appear after the first look, once the
/// bundle it describes is committed, and is never removed by a save.
fn recovery_entry(recovery_dir: &Path, key: &str) -> Option<RecoveryEntry> {
    let bundle = recovery_dir.join(format!("{key}.pcraft"));
    sidecar_entry(recovery_dir, key, &bundle).or_else(|| sidecarless_entry(recovery_dir, &bundle)).or_else(|| sidecar_entry(recovery_dir, key, &bundle))
}

fn updated_recovery_entry(recovery_dir: &Path, key: &str) -> Option<RecoveryEntry> {
    let bundle = recovery_dir.join(format!("{key}.pcraft"));
    let Some((manifest, saved_at, manifest_digest)) = committed_manifest(&bundle, key) else {
        return recovery_entry(recovery_dir, key).map(|mut entry| {
            entry.info.original_path = None;
            entry.info.update_file = Some(UpdateRecoveryFile::Detached);
            entry
        });
    };
    let Some(metadata) = manifest.document.committed_recovery else {
        return recovery_entry(recovery_dir, key).map(|mut entry| {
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

fn sidecar_entry(recovery_dir: &Path, key: &str, bundle: &Path) -> Option<RecoveryEntry> {
    let bytes = read_sidecar_bounded(&recovery_dir.join(format!("{key}.json")), 1 << 20)?;
    let info = serde_json::from_slice::<RecoveryInfo>(&bytes).ok()?;
    (sanitize(&info.key) == info.key && info.key == key && bundle.join(crate::store::MANIFEST).is_file()).then(|| RecoveryEntry {
        info,
        bundle: bundle.to_path_buf(),
        committed_manifest: None,
    })
}

/// A committed `<key>.pcraft` bundle (its manifest is written last) whose sidecar was never
/// published, e.g. a crash during a document's first autosave. The metadata is rebuilt from the
/// manifest (read like a load reads it) and its modification time. Incomplete bundles (no
/// readable manifest) and bundles with anything at the sidecar's path are not entries.
fn sidecarless_entry(recovery_dir: &Path, bundle: &Path) -> Option<RecoveryEntry> {
    let key = bundle.file_name()?.to_str()?.strip_suffix(".pcraft")?;
    if std::fs::symlink_metadata(recovery_dir.join(format!("{key}.json"))).is_ok() {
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
#[cfg(not(target_arch = "wasm32"))]
pub struct RecoveryStore {
    dir: PathBuf,
    session: String,
    savers: HashMap<u64, Autosaver>,
    adopted: HashMap<u64, String>,
    /// Entries being removed in the background (see [`discard_deferred`](Self::discard_deferred)),
    /// by key. Kept here even after a newer saver subscribes to their completion so
    /// [`wait_for_cleanups`](Self::wait_for_cleanups), [`flush`](Self::flush), store drop, and a
    /// retry after worker-spawn failure all remain ordered after them.
    cleaning: HashMap<String, Vec<Cleanup>>,
    /// The documents whose entries `cleaning` holds, with the entry's key: a [`discard`](Self::discard)
    /// of one of them waits for the removal under way.
    closed: Vec<(u64, String)>,
    /// A failed background removal that [`flush`](Self::flush) waited for, kept until the next
    /// `discard_deferred` or `wait_for_cleanups` reports it.
    kept_failure: Option<FormatError>,
    committed_metadata: bool,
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
            cleaning: HashMap::new(),
            closed: Vec::new(),
            kept_failure: None,
            committed_metadata,
        }
    }

    /// Load every recoverable document, newest first, with the entry it came from. Nothing is
    /// deleted: [`adopt`](Self::adopt) each document the app opens. Entries that fail to load stay
    /// on disk untouched.
    pub fn recover(&self) -> Vec<(RecoveryEntry, Document)> {
        let entries = if self.committed_metadata { list_updated_recovery(&self.dir) } else { list_recovery(&self.dir) };
        entries.into_iter().filter_map(|e| recover(&e).ok().map(|doc| (e, doc))).collect()
    }

    /// Document `doc_id` was opened from the recovery entry `key`: its autosaves now replace that
    /// entry, and [`discard`](Self::discard) removes it.
    pub fn adopt(&mut self, doc_id: u64, key: &str) {
        self.adopted.insert(doc_id, sanitize(key));
    }

    /// Queue an autosave of `doc` (returns immediately; see [`Autosaver::request`]).
    pub fn autosave(&mut self, doc: &Arc<Document>, revision: u64, original_path: Option<String>) {
        let _ = self.autosave_checked(doc, revision, original_path);
    }

    /// Queue a snapshot, reporting enqueue failures to the application.
    pub fn autosave_checked(&mut self, doc: &Arc<Document>, revision: u64, original_path: Option<String>) -> std::result::Result<(), String> {
        self.autosave_checked_with(doc, revision, original_path, default_spawn)
    }

    fn autosave_checked_with(
        &mut self,
        doc: &Arc<Document>,
        revision: u64,
        original_path: Option<String>,
        spawn: impl FnOnce(String, Box<dyn FnOnce() + Send>) -> std::io::Result<JoinHandle<()>>,
    ) -> std::result::Result<(), String> {
        self.autosave_update_with(doc, revision, original_path, None, spawn)
    }

    /// Queue a snapshot and the admitted receiver's observation of its saved file.
    pub fn autosave_with_update_file(
        &mut self,
        doc: &Arc<Document>,
        revision: u64,
        original_path: Option<String>,
        update_file: Option<UpdateRecoveryFile>,
    ) -> std::result::Result<(), String> {
        self.autosave_update_with(doc, revision, original_path, update_file, default_spawn)
    }

    fn autosave_update_with(
        &mut self,
        doc: &Arc<Document>,
        revision: u64,
        original_path: Option<String>,
        update_file: Option<UpdateRecoveryFile>,
        spawn: impl FnOnce(String, Box<dyn FnOnce() + Send>) -> std::io::Result<JoinHandle<()>>,
    ) -> std::result::Result<(), String> {
        let id = doc.id.0;
        if !self.savers.contains_key(&id) {
            let key = self.adopted.get(&id).cloned().unwrap_or_else(|| format!("doc-{}-{id}", self.session));
            // An earlier document's removal of this very entry may still be running: the new
            // saver's worker waits for its completion (not this thread), while the `Cleanup` stays
            // in `cleaning` for `wait_for_cleanups`, `flush`, store drop, and spawn-failure retries.
            let earlier = self.cleaning.get(&key).map(|cs| cs.iter().map(Cleanup::completion).collect()).unwrap_or_default();
            self.savers.insert(id, Autosaver::after_with(&self.dir, &key, earlier, self.committed_metadata, spawn));
        }
        let saver = self.savers.get(&id).ok_or_else(|| "autosave worker is unavailable".to_string())?;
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
        if let Err(failure) = self.wait_for_cleanups() {
            self.kept_failure = Some(failure);
        }
        // Keep each entry's key, so a later autosave writes the same entry and a discard (the
        // document was saved or closed meanwhile) still removes it.
        for (id, saver) in self.savers.drain() {
            self.adopted.entry(id).or_insert(saver.key.clone());
        }
        done
    }

    /// Document `doc_id` was saved or closed: remove its recovery data, both its own autosaves
    /// and the entry it adopted.
    pub fn discard(&mut self, doc_id: u64) -> Result<()> {
        let saver = self.savers.remove(&doc_id);
        let adopted_key = self.adopted.remove(&doc_id);
        let mut keys: Vec<String> = saver.as_ref().map(|s| s.key.clone()).into_iter().chain(adopted_key.clone()).collect();
        self.closed.retain(|(id, key)| {
            if *id == doc_id {
                keys.push(key.clone());
            }
            *id != doc_id
        });
        let mut clean = Ok(());
        for key in keys {
            if let Some(cs) = self.cleaning.remove(&key) {
                clean = clean.and(cs.into_iter().map(Cleanup::join).fold(Ok(()), Result::and));
            }
        }
        let own = saver.map_or(Ok(()), Autosaver::discard);
        let adopted = adopted_key.map_or(Ok(()), |key| remove_entry(&self.dir, &key));
        clean.and(own).and(adopted)
    }

    /// [`discard`](Self::discard) that does not wait for the document's autosave writer: the
    /// window thread calls it when a document closes, and a write that is slow (a large document,
    /// a busy disk) must not freeze the app (#20188). Queued snapshots are dropped, a write under
    /// way finishes, and the entry is then removed on a thread of its own. A new autosave of the
    /// same entry waits for that removal first, and [`flush`](Self::flush),
    /// [`wait_for_cleanups`](Self::wait_for_cleanups) and dropping the store wait for it too, so
    /// a removal never deletes newer data and is not lost when the app quits.
    ///
    /// The result carries the failure of an earlier background removal that has finished, and of
    /// removing an adopted entry that has no writer; the removal started here reports through the
    /// next call or `wait_for_cleanups`.
    pub fn discard_deferred(&mut self, doc_id: u64) -> Result<()> {
        let earlier = self.reap_cleanups();
        let own_key = self.savers.remove(&doc_id).map(|saver| {
            let key = saver.key.clone();
            (key, saver.discard_deferred())
        });
        let adopted_key = self.adopted.remove(&doc_id);
        let adopted = match (&adopted_key, &own_key) {
            // The writer's own cleanup removes it, after its last write.
            (Some(key), Some((own, _))) if key == own => Ok(()),
            // A removal of this entry is already running and ends with removing it, after the
            // last write of its writer; removing here could race that writer's recreation of it.
            (Some(key), _) if self.cleaning.get(key).is_some_and(|cs| !cs.is_empty()) => {
                self.closed.push((doc_id, key.clone()));
                Ok(())
            }
            (Some(key), _) => remove_entry(&self.dir, key),
            (None, _) => Ok(()),
        };
        if let Some((key, cleanup)) = own_key {
            self.closed.push((doc_id, key.clone()));
            self.cleaning.entry(key).or_default().push(cleanup);
        }
        // The removal asked for here comes first; an earlier failure is kept for the next call.
        match (earlier, adopted) {
            (Err(earlier), Err(adopted)) => {
                self.kept_failure.get_or_insert(earlier);
                Err(adopted)
            }
            (earlier, adopted) => earlier.and(adopted),
        }
    }

    /// Wait for every background removal started by [`discard_deferred`](Self::discard_deferred);
    /// the first failure is returned.
    pub fn wait_for_cleanups(&mut self) -> Result<()> {
        let kept = self.kept_failure.take().map_or(Ok(()), Err);
        self.closed.clear();
        let joined = self.cleaning.drain().flat_map(|(_, cs)| cs).map(Cleanup::join).fold(Ok(()), Result::and);
        kept.and(joined)
    }

    /// Forget the background removals that are done, returning the first failure among them.
    fn reap_cleanups(&mut self) -> Result<()> {
        let kept = self.kept_failure.take().map_or(Ok(()), Err);
        let mut done = Vec::new();
        self.cleaning.retain(|_, cs| {
            let mut pending = Vec::new();
            for c in std::mem::take(cs) {
                if c.is_finished() {
                    done.push(c);
                } else {
                    pending.push(c);
                }
            }
            *cs = pending;
            !cs.is_empty()
        });
        self.closed.retain(|(_, key)| self.cleaning.contains_key(key));
        kept.and(done.into_iter().map(Cleanup::join).fold(Ok(()), Result::and))
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for RecoveryStore {
    fn drop(&mut self) {
        let _ = self.wait_for_cleanups();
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
        if !has_sidecar && sidecarless_entry(recovery_dir, &path).is_none() && parts.iter().all(|p| untouched_for(p, min_age, true)) {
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
            let saver = Autosaver::new_with_committed_metadata(dir.clone(), "work", true);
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

    /// A writer that stops mid-write until the test lets it go, like a disk that is slow.
    #[cfg(not(target_arch = "wasm32"))]
    struct Gate {
        open: Mutex<bool>,
        changed: std::sync::Condvar,
        started: Mutex<u32>,
        started_changed: std::sync::Condvar,
        finished: Mutex<u32>,
    }

    #[cfg(not(target_arch = "wasm32"))]
    impl Gate {
        fn new() -> Arc<Self> {
            Arc::new(Gate {
                open: Mutex::new(false),
                changed: std::sync::Condvar::new(),
                started: Mutex::new(0),
                started_changed: std::sync::Condvar::new(),
                finished: Mutex::new(0),
            })
        }

        fn release(&self) {
            *self.open.lock().unwrap() = true;
            self.changed.notify_all();
        }

        /// Wait until `n` writes have begun.
        fn wait_started(&self, n: u32) {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            let mut started = self.started.lock().unwrap();
            while *started < n {
                let left = deadline.checked_duration_since(std::time::Instant::now()).expect("the writer never started");
                started = self.started_changed.wait_timeout(started, left).unwrap().0;
            }
        }

        /// A writer that begins, waits for [`Gate::release`], then writes a committed bundle.
        fn writer(self: &Arc<Self>) -> WriteFn {
            let gate = self.clone();
            Box::new(move |_job, bundle| {
                *gate.started.lock().unwrap() += 1;
                gate.started_changed.notify_all();
                let mut open = gate.open.lock().unwrap();
                while !*open {
                    open = gate.changed.wait(open).unwrap();
                }
                std::fs::write(bundle.join(crate::store::MANIFEST), b"{}")?;
                *gate.finished.lock().unwrap() += 1;
                Ok(SaveStats::default())
            })
        }
    }

    /// Runs `f` on a thread of its own and returns what it sent, or `None` if it was still going
    /// after the wait: a call that regresses to blocking on a gate fails its test instead of
    /// hanging it. The caller releases the gate afterwards so the thread can end.
    #[cfg(not(target_arch = "wasm32"))]
    fn off_thread<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> impl FnOnce() -> Option<T> {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(f());
        });
        move || rx.recv_timeout(std::time::Duration::from_secs(20)).ok()
    }

    /// Closes document `id` on a thread of its own, so a close that regresses to waiting on the gate fails its test
    /// instead of hanging it; the gate is released first so the thread can end.
    #[cfg(not(target_arch = "wasm32"))]
    fn discard_off_thread(gate: &Arc<Gate>, mut store: RecoveryStore, id: u64) -> RecoveryStore {
        let closed = off_thread(move || {
            store.discard_deferred(id).unwrap();
            store
        });
        closed().unwrap_or_else(|| {
            gate.release();
            panic!("closing waited for the writer");
        })
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn scratch_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "pcraft-discard-{name}-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos())
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn snapshot() -> Arc<Document> {
        Arc::new(Document::new("Doc", photocraft_doc::Size { width: 4, height: 4 }, photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8))
    }

    /// #20188: closing a document must not wait for its autosave writer. The writer here is stuck
    /// until released; `discard_deferred` has to return while it is, and the entry goes only
    /// after the write is done.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn discarding_does_not_wait_for_a_slow_writer_and_the_entry_still_goes() {
        let dir = scratch_dir("slow");
        let gate = Gate::new();
        let mut store = RecoveryStore::new(&dir);
        let saver = Autosaver::with_writer(&dir, "doc-slow", Vec::new(), gate.writer());
        saver.request(snapshot(), 1, None, SaveOptions::default());
        store.savers.insert(7, saver);
        gate.wait_started(1);

        // On a thread, so a regression that blocks fails the test instead of hanging it.
        let (tx, rx) = mpsc::channel();
        let closer = std::thread::spawn(move || {
            let r = store.discard_deferred(7);
            let _ = tx.send(r.is_ok());
            store
        });
        let returned = rx.recv_timeout(std::time::Duration::from_secs(20));
        gate.release();
        assert_eq!(returned, Ok(true), "closing waited for the writer");
        let mut store = closer.join().unwrap();

        store.wait_for_cleanups().unwrap();
        assert!(list_recovery(&dir).is_empty(), "the obsolete entry is removed once the write is done");
        assert!(!dir.join("doc-slow.pcraft").exists() && !dir.join("doc-slow.json").exists());
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A `discard` of a document whose removal runs in the background already waits for that removal: when it returns,
    /// the entry is gone.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn discarding_a_document_again_waits_for_its_background_removal() {
        let dir = scratch_dir("again");
        let gate = Gate::new();
        let mut store = RecoveryStore::new(&dir);
        let saver = Autosaver::with_writer(&dir, "doc-again", Vec::new(), gate.writer());
        saver.request(snapshot(), 1, None, SaveOptions::default());
        store.savers.insert(1, saver);
        gate.wait_started(1);
        let mut store = discard_off_thread(&gate, store, 1);

        let (tx, rx) = mpsc::channel();
        let closer = std::thread::spawn(move || {
            let r = store.discard(1);
            let _ = tx.send(r.is_ok());
            store
        });
        let early = rx.recv_timeout(std::time::Duration::from_millis(50));
        gate.release();
        assert_eq!(early, Err(mpsc::RecvTimeoutError::Timeout), "discard returned while the removal was still running");
        assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(20)), Ok(true));
        assert!(list_recovery(&dir).is_empty() && !dir.join("doc-again.pcraft").exists());
        drop(closer.join().unwrap());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The write that was under way when the document closed must not leave its entry behind, and
    /// snapshots queued behind it are not written at all.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn snapshots_queued_behind_a_discarded_write_are_dropped() {
        let dir = scratch_dir("queued");
        let gate = Gate::new();
        let saver = Autosaver::with_writer(&dir, "doc-queued", Vec::new(), gate.writer());
        saver.request(snapshot(), 1, None, SaveOptions::default());
        gate.wait_started(1);
        saver.request(snapshot(), 2, None, SaveOptions::default());
        let discarded = off_thread(move || saver.discard_deferred());
        let cleanup = discarded();
        gate.release();
        cleanup.expect("discarding waited for the writer").join().unwrap();
        assert_eq!(*gate.started.lock().unwrap(), 1, "the queued snapshot was not written");
        assert!(list_recovery(&dir).is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A newer autosave of the same entry (a recovered document adopting it again) is not removed
    /// by the closing document's cleanup, and queueing it does not wait for the stuck write.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_newer_autosave_of_the_same_entry_survives_the_cleanup() {
        let dir = scratch_dir("newer");
        let gate = Gate::new();
        let mut store = RecoveryStore::new(&dir);
        let saver = Autosaver::with_writer(&dir, "doc-same", Vec::new(), gate.writer());
        saver.request(snapshot(), 1, None, SaveOptions::default());
        store.savers.insert(1, saver);
        gate.wait_started(1);
        let closed = off_thread(move || {
            store.discard_deferred(1).unwrap();
            store
        });
        let Some(mut store) = closed() else {
            gate.release();
            panic!("closing waited for the writer");
        };

        // Another document now owns the entry and autosaves it while the old write is stuck.
        store.adopt(2, "doc-same");
        let queued = off_thread(move || {
            let r = store.autosave_checked(&snapshot_with_id(2), 5, None);
            (store, r)
        });
        let queued = queued();
        gate.release();
        let (mut store, queued) = queued.expect("autosaving waited for the previous document's writer");
        queued.unwrap();
        store.flush();
        let entries = list_recovery(&dir);
        assert_eq!(entries.len(), 1, "the newer autosave is still there");
        assert_eq!(entries[0].info.revision, 5);
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Discarding an adopted entry whose writer is still being cleaned up must leave the removal to
    /// that cleanup: removing it now would pull the bundle out from under the write.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn discarding_an_entry_that_is_being_cleaned_up_does_not_race_its_writer() {
        let dir = scratch_dir("adopted");
        let gate = Gate::new();
        let mut store = RecoveryStore::new(&dir);
        let saver = Autosaver::with_writer(&dir, "doc-adopted", Vec::new(), gate.writer());
        saver.request(snapshot(), 1, None, SaveOptions::default());
        store.savers.insert(1, saver);
        gate.wait_started(1);
        let mut store = discard_off_thread(&gate, store, 1);

        store.adopt(2, "doc-adopted");
        let discarded = off_thread(move || {
            store.discard_deferred(2).unwrap();
            store
        });
        let discarded = discarded();
        gate.release();
        let mut store = discarded.expect("discarding waited for the writer");
        store.wait_for_cleanups().unwrap();
        assert_eq!(*gate.finished.lock().unwrap(), 1, "the write under way lost its bundle");
        assert!(list_recovery(&dir).is_empty());
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// `wait_for_cleanups` must still wait for an in-flight cleanup even after a new saver for the
    /// same key has subscribed to its completion.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn wait_for_cleanups_covers_a_cleanup_after_a_new_saver_adopts_its_key() {
        let dir = scratch_dir("wait-transferred");
        let gate = Gate::new();
        let mut store = RecoveryStore::new(&dir);
        let saver = Autosaver::with_writer(&dir, "doc-transfer", Vec::new(), gate.writer());
        saver.request(snapshot(), 1, None, SaveOptions::default());
        store.savers.insert(1, saver);
        gate.wait_started(1);
        let mut store = discard_off_thread(&gate, store, 1);

        store.adopt(2, "doc-transfer");
        let queued = off_thread(move || {
            let r = store.autosave_checked(&snapshot_with_id(2), 6, None);
            (store, r)
        });
        let Some((mut store, queued)) = queued() else {
            gate.release();
            panic!("autosaving waited for the previous document's writer");
        };
        queued.unwrap();

        let (entered_tx, entered_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        let waiter = std::thread::spawn(move || {
            let _ = entered_tx.send(());
            let r = store.wait_for_cleanups();
            let _ = done_tx.send(r.is_ok());
            store
        });
        entered_rx.recv_timeout(std::time::Duration::from_secs(20)).unwrap();
        assert_eq!(
            done_rx.recv_timeout(std::time::Duration::from_millis(50)),
            Err(mpsc::RecvTimeoutError::Timeout),
            "wait_for_cleanups returned before the transferred cleanup finished"
        );
        gate.release();
        assert_eq!(done_rx.recv_timeout(std::time::Duration::from_secs(20)), Ok(true));
        let mut store = waiter.join().unwrap();
        assert_eq!(*gate.finished.lock().unwrap(), 1);

        store.flush();
        let entries = list_recovery(&dir);
        assert_eq!(entries.len(), 1, "the newer autosave survives");
        assert_eq!(entries[0].info.revision, 6);
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// If a replacement saver fails to spawn its worker thread, the earlier pending cleanup must
    /// remain tracked in `cleaning` so `flush` and subsequent retries still wait for it and never
    /// lose a newer autosave to a detached late removal.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_failed_replacement_worker_keeps_the_earlier_cleanup_tracked() {
        let dir = scratch_dir("spawn-fail");
        let gate = Gate::new();
        let mut store = RecoveryStore::new(&dir);
        let saver = Autosaver::with_writer(&dir, "doc-spawn-fail", Vec::new(), gate.writer());
        saver.request(snapshot(), 1, None, SaveOptions::default());
        store.savers.insert(1, saver);
        gate.wait_started(1);
        let mut store = discard_off_thread(&gate, store, 1);

        store.adopt(2, "doc-spawn-fail");
        // On a thread, so a replacement that regresses to waiting for the earlier cleanup fails the test instead of hanging it.
        let attempted = off_thread(move || {
            let r = store.autosave_checked_with(&snapshot_with_id(2), 2, None, |_name, _f| Err(std::io::Error::other("simulated thread exhaustion")));
            (store, r)
        });
        let Some((mut store, attempted)) = attempted() else {
            gate.release();
            panic!("autosaving waited for the previous document's writer");
        };
        let err = attempted.expect_err("spawn failure must be reported");
        assert!(err.contains("could not start"), "{err}");

        // `flush` must wait for the still-blocked earlier cleanup rather than returning while A is detached.
        let (entered_tx, entered_rx) = mpsc::channel();
        let (flushed_tx, flushed_rx) = mpsc::channel();
        let flusher = std::thread::spawn(move || {
            let _ = entered_tx.send(());
            let _ = store.flush();
            let _ = flushed_tx.send(());
            store
        });
        entered_rx.recv_timeout(std::time::Duration::from_secs(20)).unwrap();
        assert_eq!(
            flushed_rx.recv_timeout(std::time::Duration::from_millis(50)),
            Err(mpsc::RecvTimeoutError::Timeout),
            "flush returned while the earlier cleanup was still running"
        );
        gate.release();
        flushed_rx.recv_timeout(std::time::Duration::from_secs(20)).unwrap();
        let mut store = flusher.join().unwrap();

        // A retry after `flush` writes the newer revision without a detached cleanup deleting it.
        store.autosave_checked(&snapshot_with_id(2), 3, None).unwrap();
        store.flush();
        let entries = list_recovery(&dir);
        assert_eq!(entries.len(), 1, "the retried autosave survives");
        assert_eq!(entries[0].info.revision, 3);
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A background removal that fails is not lost when `flush` is what waited for it: the next call that reports
    /// removal failures returns it.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_failed_removal_that_flush_waited_for_is_reported_by_the_next_call() {
        let dir = scratch_dir("kept-failure");
        let gate = Gate::new();
        let mut store = RecoveryStore::new(&dir);
        let saver = Autosaver::with_writer(&dir, "doc-kept", Vec::new(), gate.writer());
        saver.request(snapshot(), 1, None, SaveOptions::default());
        store.savers.insert(1, saver);
        gate.wait_started(1);
        // A directory where the sidecar goes: the entry's removal cannot unlink it.
        std::fs::create_dir(dir.join("doc-kept.json")).unwrap();
        let mut store = discard_off_thread(&gate, store, 1);
        gate.release();
        store.flush();
        assert!(store.wait_for_cleanups().is_err(), "the removal's failure survived the flush");
        assert!(store.wait_for_cleanups().is_ok(), "and is reported once");
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// When an earlier background removal has failed and removing the entry adopted by the
    /// document being closed fails too, the call reports the removal it was asked for, and the
    /// earlier failure is still reported by the next call.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_failed_adopted_removal_is_reported_and_an_earlier_failure_is_kept() {
        let dir = scratch_dir("both-fail");
        let gate = Gate::new();
        let mut store = RecoveryStore::new(&dir);
        let saver = Autosaver::with_writer(&dir, "doc-first", Vec::new(), gate.writer());
        saver.request(snapshot(), 1, None, SaveOptions::default());
        store.savers.insert(1, saver);
        gate.wait_started(1);
        // Directories where the sidecars go: neither entry's removal can unlink them.
        std::fs::create_dir(dir.join("doc-first.json")).unwrap();
        std::fs::create_dir(dir.join("doc-second.json")).unwrap();
        let mut store = discard_off_thread(&gate, store, 1);
        gate.release();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !store.cleaning.values().flatten().all(Cleanup::is_finished) {
            assert!(std::time::Instant::now() < deadline, "the first removal never finished");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }

        store.adopt(2, "doc-second");
        assert!(store.discard_deferred(2).is_err(), "the failed removal is reported");
        assert!(store.wait_for_cleanups().is_err(), "the earlier failure is not lost");
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn snapshot_with_id(id: u64) -> Arc<Document> {
        let mut doc = Document::clone(&snapshot());
        doc.id = photocraft_doc::DocId(id);
        Arc::new(doc)
    }
}

//! Persistent brush preset store: user and imported (`.abr`) brush presets survive a restart.
//!
//! Sampled tips would bloat the preferences document, so brush presets live in their own store,
//! a directory next to the preferences (desktop: `<config dir>/Presets`):
//!
//! - `<group>-<hash>.pcbrushes`: one JSON file per preset group (folder) holding the presets'
//!   settings with every bitmap (sampled tip, Dual Brush tip, texture tile) replaced by a
//!   reference to a tip file, plus each tip's size and the tip file of its small preview. A
//!   preset in a nested folder of its group records the folder path (`folder`, #1851);
//! - `tips/<hash>.pctip`: content-addressed bitmaps, deflated, stored at 8 bits per sample when
//!   the tip came from 8-bit data and 16 bits otherwise. Renaming or re-grouping a preset only
//!   rewrites a small JSON file; a tip no group references any more is deleted;
//! - `index.json`: group order, the order of every preset (built-ins included, so drag and drop
//!   in the Brushes panel persists) and the built-in presets the user deleted.
//!
//! Full tips load on demand (#1843): a stored preset's bitmaps are [`StoredTile`]s holding only a
//! preview ([`GrayTile::preview`], at most [`PREVIEW_SIDE`] px), which the Brushes panel and the
//! picker draw. Opening the store reads previews, never a full tip, and once a group is written
//! its presets drop their bitmaps the same way. A tip is decoded when its brush is used
//! ([`PresetStoreExt::load_brush_tips`](crate::preset_store::PresetStoreExt::load_brush_tips): picking a preset, a stroke naming one, exporting), and kept in a
//! byte-capped least-recently-used cache ([`TIP_CACHE_BYTES`]), so memory grows with the brushes
//! in use, not with the size of the library. Stores written before #1843 have no previews: their
//! tips are decoded once at the next start, a few at a time, and the groups rewritten.
//!
//! Built-in presets are never written (they are regenerated on start). The store syncs after
//! every command that changes the brush presets ([`PresetStoreExt::brush_presets_changed`](crate::preset_store::PresetStoreExt::brush_presets_changed)); only groups
//! whose content changed are rewritten. Every write is atomic (temp file + rename) and bounded
//! ([`MAX_GROUP_BYTES`], [`MAX_TIP_BYTES`], [`MAX_STORE_BYTES`]); corrupt or oversized files are
//! skipped with a warning and left on disk, never a panic.
//!
//! A group file is read into typed structs and written back from them, so a build that does not know a
//! field of a preset's captures (the Pattern Stamp pattern, the Eraser's Brush or Pencil mode) reads the
//! group, since the format version is unchanged, and drops that field the next time it rewrites the
//! group, for every preset in it, not only the one edited. The brushes stay; the stored pattern and mode
//! do not come back when a newer build opens the group again, and the preset has to be saved again.
//!
//! A [`Session`] has no store by default, so headless CLI/MCP sessions and tests never write.
//! The desktop app opens the store on a background thread ([`open`]) and attaches it with
//! [`PresetStoreExt::attach_preset_store`](crate::preset_store::PresetStoreExt::attach_preset_store) once loaded, so the first frame never waits for it. The web
//! app hydrates a bounded memory backend from IndexedDB before accepting edits and commits
//! changes asynchronously. Gradient presets, including imported `.grd` groups, are small and persist with
//! the preferences document (`presets.gradients`).
//!
//! The pattern library (imported `.pat` and defined patterns, not the built-ins) lives there too:
//! `patterns.json` plus one `.pat` file per pattern, see [`patterns`].
//!
//! The Actions list (`actions.json`, see [`crate::actions_cmds`]) lives in the same directory.
//! A missing file is an empty list. A corrupt or oversized file is skipped with a warning.
//! Headless sessions have no store, so their actions stay in memory.
//!
//! The saved default type styles are a file there as well ([`TYPE_STYLES_FILE`]).
//!
//! Patterns use `patterns.json` and lazily loaded per-pattern assets. On first startup a
//! valid legacy `patterns.pat` is migrated by writing assets before the atomic index commit.
//! Legacy and corrupt data are preserved; an existing index is authoritative even when corrupt.
//! A failed migration leaves the legacy library usable and retries at the next startup.

use crate::actions_cmds::ActionsExt;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io::Read;
use std::sync::{Arc, Mutex, PoisonError};

use photocraft_paint::tile::PREVIEW_SIDE;
use photocraft_paint::{BrushPreset, BrushSettings, GrayTile, Pattern, PresetCaptures, StoredTile, TipShape};
use serde::{Deserialize, Serialize};

use crate::Session;
use crate::actions_cmds::{ActionList, ActionsFile, name_id_shortcuts, relocate_action_indices};
use craft::automation::actions::ActionsFileError;

mod merge;
pub use merge::{group_referenced_tips, merge_record_bytes};
mod patterns;
pub use patterns::{Loaded as LoadedPattern, MAX_PATTERN_BYTES, PATTERNS_FILE, PREVIEW_SIDE as PATTERN_PREVIEW_SIDE};
mod type_styles;
pub use type_styles::{MAX_TYPE_STYLES, MAX_TYPE_STYLES_BYTES, TYPE_STYLES_FILE};

/// Group file extension.
pub const GROUP_EXT: &str = "pcbrushes";
/// Tip file extension (inside [`TIPS_DIR`]).
pub const TIP_EXT: &str = "pctip";
/// Subdirectory holding the tip bitmaps.
pub const TIPS_DIR: &str = "tips";
/// Group order and deleted built-ins.
pub const INDEX_FILE: &str = "index.json";
/// Largest group file read or written.
pub const MAX_GROUP_BYTES: u64 = 16 << 20;
/// Largest tip file read or written.
pub const MAX_TIP_BYTES: u64 = 64 << 20;
/// Largest index file read.
pub const MAX_INDEX_BYTES: u64 = 4 << 20;
/// The Actions list (`actions.json`).
pub const ACTIONS_FILE: &str = "actions.json";
/// Largest Actions file read or written.
pub const MAX_ACTIONS_BYTES: u64 = 16 << 20;
/// The user's pattern library (`.pat`).
pub const LEGACY_PATTERNS_FILE: &str = "patterns.pat";
/// Largest pattern library read or written.
pub const MAX_PATTERNS_BYTES: u64 = 256 << 20;
/// The whole store never grows beyond this; further groups are skipped with a warning.
pub const MAX_STORE_BYTES: u64 = 2 << 30;
/// Start of the error of a group write that would take the store past [`MAX_STORE_BYTES`].
const STORE_FULL: &str = "the preset store is full";

/// Why a group write failed. `retry` is whether trying again with the same presets may succeed: a
/// disk error or a full store can clear up, a group over its limits or a bad tip cannot.
struct WriteError {
    message: String,
    retry: bool,
}

impl WriteError {
    /// A failure the same presets will always hit again.
    fn permanent(message: String) -> Self {
        Self { message, retry: false }
    }
}

impl From<String> for WriteError {
    fn from(message: String) -> Self {
        Self { message, retry: true }
    }
}
/// Largest tip side accepted from disk.
pub const MAX_TIP_SIDE: u32 = craft_pcraft_tip::tip::MAX_SIDE;
/// Largest tip sample count accepted from disk (64 Mi samples).
pub const MAX_TIP_SAMPLES: u64 = craft_pcraft_tip::tip::MAX_SAMPLES;
/// Most group files loaded.
pub const MAX_GROUPS: usize = 4096;
/// Longest group name a group file may carry: every name the commands accept (255 characters of
/// up to 4 bytes each).
pub const MAX_GROUP_NAME_BYTES: usize = 4 * 255;
/// Most presets loaded from one group file.
pub const MAX_PRESETS_PER_GROUP: usize = 50_000;

const GROUP_FORMAT: &str = "photocraft-brush-group";

/// Content hash of a stored record (blake3).
pub type RecordHash = [u8; 32];

/// Compute the content hash of a stored preset record.
pub fn record_hash(bytes: &[u8]) -> RecordHash {
    *blake3::hash(bytes).as_bytes()
}

/// Outcome of a compare-and-swap write or remove on a [`PresetBackend`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CasError {
    /// The stored record changed since the caller last read or wrote it.
    /// Carries the current bytes in the backend (`None` if absent).
    Stale(Option<Vec<u8>>),
    /// Any other backend I/O, size, or validation error.
    Failed(String),
}

/// One conditional write inside [`PresetBackend::compare_and_swap_batch`].
pub struct CasWrite<'a> {
    pub name: &'a str,
    pub expected: Option<RecordHash>,
    pub max_read: u64,
    pub bytes: &'a [u8],
}

/// Bounded retry budget for compare-and-swap merges under concurrent contention.
pub(super) const MAX_CAS_ATTEMPTS: usize = 4;

/// Where the store's files live. File names are relative (`name.pcbrushes`, `tips/x.pctip`).
pub trait PresetBackend: Send {
    /// Every file in the store with its size in bytes (the top level plus [`TIPS_DIR`]).
    /// A missing store is empty, not an error.
    fn list(&self) -> Result<Vec<(String, u64)>, String>;
    /// Read a file, failing when it is larger than `max` bytes.
    fn read(&self, name: &str, max: u64) -> Result<Vec<u8>, String>;
    /// Replace a file atomically (a crash leaves the old or the new file, never half of one).
    fn write(&self, name: &str, bytes: &[u8]) -> Result<(), String>;
    /// Delete a file; deleting a missing file succeeds.
    fn remove(&self, name: &str) -> Result<(), String>;
    /// Compute the content hash of `name` (failing when larger than `max` bytes) without
    /// returning its raw bytes.
    fn hash(&self, name: &str, max: u64) -> Result<RecordHash, String> {
        self.read(name, max).map(|b| record_hash(&b))
    }
    /// Read `primary` and optionally hash `companion` together under the backend's lock so a
    /// concurrent paired replacement cannot be straddled between the two reads.
    fn read_with_companion_hash(
        &self,
        primary: &str,
        max_primary: u64,
        companion: &str,
        max_companion: u64,
    ) -> Result<(Vec<u8>, RecordHash, Option<RecordHash>), String> {
        let bytes = self.read(primary, max_primary)?;
        let primary_hash = record_hash(&bytes);
        let companion_hash = self.hash(companion, max_companion).ok();
        Ok((bytes, primary_hash, companion_hash))
    }
    /// Replace `name` with `bytes` only if its current stored content has `expected` hash
    /// (`None` means the record must not exist). Returns [`CasError::Stale`] with the current
    /// bytes when another session modified or deleted the record.
    fn compare_and_swap(&self, name: &str, expected: Option<RecordHash>, max_read: u64, bytes: &[u8]) -> Result<(), CasError> {
        let current = match self.read(name, max_read) {
            Ok(b) => Some(b),
            Err(e) if missing_file(&e) => None,
            Err(e) => return Err(CasError::Failed(e)),
        };
        if current.as_deref().map(record_hash) != expected {
            return Err(CasError::Stale(current));
        }
        self.write(name, bytes).map_err(CasError::Failed)
    }
    /// Atomically validate every entry in `writes` before committing any of them.
    /// Each file is accepted when its current hash matches either its `expected` hash or its
    /// target `bytes` hash (allowing safe retry after a partial failure); files already at their
    /// target hash are skipped. Returns [`CasError::Stale`] and leaves all files untouched if any
    /// file matches neither its `expected` hash nor its target hash.
    fn compare_and_swap_batch(&self, writes: &[CasWrite<'_>]) -> Result<(), CasError> {
        let mut needs_write = Vec::with_capacity(writes.len());
        let mut stale = false;
        for w in writes {
            let current_hash = match self.hash(w.name, w.max_read) {
                Ok(h) => Some(h),
                Err(e) if missing_file(&e) => None,
                Err(e) => return Err(CasError::Failed(e)),
            };
            let already_target = current_hash == Some(record_hash(w.bytes));
            if !already_target && current_hash != w.expected {
                stale = true;
            }
            needs_write.push(!already_target);
        }
        if stale {
            return Err(CasError::Stale(None));
        }
        for (w, should_write) in writes.iter().zip(needs_write) {
            if should_write {
                self.write(w.name, w.bytes).map_err(CasError::Failed)?;
            }
        }
        Ok(())
    }
    /// Delete `name` only if its current stored content still has `expected` hash.
    /// Succeeds if the file is already absent; returns [`CasError::Stale`] if modified.
    fn compare_and_remove(&self, name: &str, expected: Option<RecordHash>, max_read: u64) -> Result<(), CasError> {
        let current = match self.read(name, max_read) {
            Ok(b) => b,
            Err(e) if missing_file(&e) => return Ok(()),
            Err(e) => return Err(CasError::Failed(e)),
        };
        if Some(record_hash(&current)) != expected {
            return Err(CasError::Stale(Some(current)));
        }
        self.remove(name).map_err(CasError::Failed)
    }
    /// Atomically verify that every top-level `.pcbrushes` group file currently in the backend is
    /// present in `expected_groups` with a matching content hash, and if so remove each file in
    /// `tip_files` while holding the same lock that guards group commits.
    ///
    /// Returns `Ok(Some(results))` with one result per entry in `tip_files` (in order) when
    /// verification succeeded and deletion was attempted, `Ok(None)` when cleanup is deferred
    /// (because a group changed remotely, an unknown or unreadable group exists, or the backend
    /// cannot coordinate group commits and tip removals under one lock), or `Err(e)` if acquiring
    /// the lock or listing the store failed.
    fn remove_tips_if_groups_unchanged(
        &self,
        expected_groups: &HashMap<String, RecordHash>,
        tip_files: &[String],
    ) -> Result<Option<Vec<Result<(), String>>>, String> {
        let _ = (expected_groups, tip_files);
        Ok(None)
    }
}

/// Store file names are generated (`[A-Za-z0-9 _.-]`, optionally under `tips/`); anything else
/// (path separators, `..`) is refused so a backend never leaves its directory.
fn valid_name(name: &str) -> bool {
    let leaf = name.strip_prefix("tips/").unwrap_or(name);
    !leaf.is_empty() && leaf.len() <= 128 && !leaf.starts_with('.') && leaf.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '_' | '-' | '.'))
}

/// An in-memory store (tests, and frontends without a file system). Clones share the files.
#[derive(Clone, Default)]
pub struct MemBackend {
    pub files: std::sync::Arc<std::sync::Mutex<std::collections::BTreeMap<String, Vec<u8>>>>,
}

impl MemBackend {
    fn lock(&self) -> Result<std::sync::MutexGuard<'_, std::collections::BTreeMap<String, Vec<u8>>>, String> {
        self.files.lock().map_err(|_| "preset store lock poisoned".to_string())
    }
}

impl PresetBackend for MemBackend {
    fn list(&self) -> Result<Vec<(String, u64)>, String> {
        Ok(self.lock()?.iter().map(|(k, v)| (k.clone(), v.len() as u64)).collect())
    }
    fn read(&self, name: &str, max: u64) -> Result<Vec<u8>, String> {
        let files = self.lock()?;
        let b = files.get(name).ok_or_else(|| format!("{name}: not found"))?;
        if b.len() as u64 > max {
            return Err(format!("{name}: too large ({} bytes)", b.len()));
        }
        Ok(b.clone())
    }
    fn write(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        if !valid_name(name) {
            return Err(format!("invalid store file name `{name}`"));
        }
        self.lock()?.insert(name.to_string(), bytes.to_vec());
        Ok(())
    }
    fn remove(&self, name: &str) -> Result<(), String> {
        self.lock()?.remove(name);
        Ok(())
    }
    fn hash(&self, name: &str, max: u64) -> Result<RecordHash, String> {
        let files = self.lock()?;
        let b = files.get(name).ok_or_else(|| format!("{name}: not found"))?;
        if b.len() as u64 > max {
            return Err(format!("{name}: too large ({} bytes)", b.len()));
        }
        Ok(record_hash(b))
    }
    fn read_with_companion_hash(
        &self,
        primary: &str,
        max_primary: u64,
        companion: &str,
        max_companion: u64,
    ) -> Result<(Vec<u8>, RecordHash, Option<RecordHash>), String> {
        let files = self.lock()?;
        let b = files.get(primary).ok_or_else(|| format!("{primary}: not found"))?;
        if b.len() as u64 > max_primary {
            return Err(format!("{primary}: too large ({} bytes)", b.len()));
        }
        let primary_hash = record_hash(b);
        let companion_hash = files.get(companion).filter(|c| c.len() as u64 <= max_companion).map(|c| record_hash(c));
        Ok((b.clone(), primary_hash, companion_hash))
    }
    fn compare_and_swap(&self, name: &str, expected: Option<RecordHash>, max_read: u64, bytes: &[u8]) -> Result<(), CasError> {
        if !valid_name(name) {
            return Err(CasError::Failed(format!("invalid store file name `{name}`")));
        }
        let mut files = self.lock().map_err(CasError::Failed)?;
        let current = files.get(name);
        if let Some(b) = current
            && b.len() as u64 > max_read
        {
            return Err(CasError::Failed(format!("{name}: too large ({} bytes)", b.len())));
        }
        if current.map(|b| record_hash(b)) != expected {
            return Err(CasError::Stale(current.cloned()));
        }
        files.insert(name.to_string(), bytes.to_vec());
        Ok(())
    }
    fn compare_and_swap_batch(&self, writes: &[CasWrite<'_>]) -> Result<(), CasError> {
        for w in writes {
            if !valid_name(w.name) {
                return Err(CasError::Failed(format!("invalid store file name `{}`", w.name)));
            }
        }
        let mut files = self.lock().map_err(CasError::Failed)?;
        let mut needs_write = Vec::with_capacity(writes.len());
        let mut stale = false;
        for w in writes {
            let current = files.get(w.name);
            if let Some(b) = current
                && b.len() as u64 > w.max_read
            {
                return Err(CasError::Failed(format!("{}: too large ({} bytes)", w.name, b.len())));
            }
            let current_hash = current.map(|b| record_hash(b));
            let already_target = current_hash == Some(record_hash(w.bytes));
            if !already_target && current_hash != w.expected {
                stale = true;
            }
            needs_write.push(!already_target);
        }
        if stale {
            return Err(CasError::Stale(None));
        }
        for (w, should_write) in writes.iter().zip(needs_write) {
            if should_write {
                files.insert(w.name.to_string(), w.bytes.to_vec());
            }
        }
        Ok(())
    }
    fn compare_and_remove(&self, name: &str, expected: Option<RecordHash>, max_read: u64) -> Result<(), CasError> {
        let mut files = self.lock().map_err(CasError::Failed)?;
        let Some(current) = files.get(name) else {
            return Ok(());
        };
        if current.len() as u64 > max_read {
            return Err(CasError::Failed(format!("{name}: too large ({} bytes)", current.len())));
        }
        if Some(record_hash(current)) != expected {
            return Err(CasError::Stale(Some(current.clone())));
        }
        files.remove(name);
        Ok(())
    }
    fn remove_tips_if_groups_unchanged(
        &self,
        expected_groups: &HashMap<String, RecordHash>,
        tip_files: &[String],
    ) -> Result<Option<Vec<Result<(), String>>>, String> {
        for name in tip_files {
            if !valid_name(name) {
                return Err(format!("invalid store file name `{name}`"));
            }
        }
        let mut files = self.lock()?;
        let suffix = format!(".{GROUP_EXT}");
        for (name, bytes) in files.iter() {
            if name.contains('/') || !name.ends_with(&suffix) {
                continue;
            }
            if bytes.len() as u64 > MAX_GROUP_BYTES {
                return Ok(None);
            }
            let Some(&expected_hash) = expected_groups.get(name) else {
                return Ok(None);
            };
            if record_hash(bytes) != expected_hash {
                return Ok(None);
            }
        }
        let results = tip_files
            .iter()
            .map(|name| {
                files.remove(name);
                Ok(())
            })
            .collect();
        Ok(Some(results))
    }
}

/// A store directory on disk (desktop).
#[cfg(not(target_arch = "wasm32"))]
pub struct DirBackend {
    root: std::path::PathBuf,
}

#[cfg(not(target_arch = "wasm32"))]
const STORE_LOCK_FILE: &str = ".preset-store.lock";

#[cfg(not(target_arch = "wasm32"))]
struct StoreLock(std::fs::File);

#[cfg(not(target_arch = "wasm32"))]
impl Drop for StoreLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl DirBackend {
    pub fn new(root: impl Into<std::path::PathBuf>) -> Self {
        DirBackend { root: root.into() }
    }
    pub fn root(&self) -> &std::path::Path {
        &self.root
    }
    fn path(&self, name: &str) -> Result<std::path::PathBuf, String> {
        if !valid_name(name) {
            return Err(format!("invalid store file name `{name}`"));
        }
        Ok(self.root.join(name))
    }
    fn lock_store(&self) -> Result<StoreLock, String> {
        std::fs::create_dir_all(&self.root).map_err(|e| format!("{}: {e}", self.root.display()))?;
        let lock_path = self.root.join(STORE_LOCK_FILE);
        if std::fs::symlink_metadata(&lock_path).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(format!("{STORE_LOCK_FILE}: a symbolic link is not a lock file"));
        }
        let file =
            std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&lock_path).map_err(|e| format!("{STORE_LOCK_FILE}: {e}"))?;
        file.lock().map_err(|e| format!("{STORE_LOCK_FILE}: {e}"))?;
        Ok(StoreLock(file))
    }
    fn write_unlocked(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let path = self.path(name)?;
        let dir = path.parent().ok_or_else(|| format!("{name}: no parent directory"))?;
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        // The document writer follows a symlink to the file it points at on purpose; a preset
        // entry is managed by this store, and a link someone put there would carry the write
        // outside the directory the store confines itself to.
        if std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(format!("{name}: a symbolic link is not a preset file"));
        }
        // No-follow: a link swapped in after the check above is replaced, never written through.
        photocraft_format::atomic_write_no_follow(&path, bytes).map_err(|e| format!("{name}: {e}"))
    }
    fn remove_unlocked(&self, name: &str) -> Result<(), String> {
        match std::fs::remove_file(self.path(name)?) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("{name}: {e}")),
        }
    }
    fn list_dir(&self, sub: &str, out: &mut Vec<(String, u64)>) -> Result<(), String> {
        let dir = if sub.is_empty() { self.root.clone() } else { self.root.join(sub) };
        let rd = match std::fs::read_dir(&dir) {
            Ok(rd) => rd,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(format!("{}: {e}", dir.display())),
        };
        for entry in rd.flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            if !meta.is_file() {
                continue;
            }
            let Some(leaf) = entry.file_name().to_str().map(str::to_string) else { continue };
            let name = if sub.is_empty() { leaf } else { format!("{sub}/{leaf}") };
            if valid_name(&name) {
                out.push((name, meta.len()));
            }
        }
        Ok(())
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl PresetBackend for DirBackend {
    fn list(&self) -> Result<Vec<(String, u64)>, String> {
        let mut out = Vec::new();
        self.list_dir("", &mut out)?;
        self.list_dir(TIPS_DIR, &mut out)?;
        Ok(out)
    }
    fn read(&self, name: &str, max: u64) -> Result<Vec<u8>, String> {
        let path = self.path(name)?;
        // A missing file, or a store directory that doesn't exist yet (Windows reports that as
        // "path not found", os error 3), reads as "not found", the wording `missing_file` and the
        // in-memory backend share, so it is an empty file rather than a warning.
        let f = std::fs::File::open(&path)
            .map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { format!("{name}: not found") } else { format!("{name}: {e}") })?;
        let mut out = Vec::new();
        f.take(max.saturating_add(1)).read_to_end(&mut out).map_err(|e| format!("{name}: {e}"))?;
        if out.len() as u64 > max {
            return Err(format!("{name}: larger than {max} bytes"));
        }
        Ok(out)
    }
    fn write(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let _ = self.path(name)?;
        let _lock = self.lock_store()?;
        self.write_unlocked(name, bytes)
    }
    fn remove(&self, name: &str) -> Result<(), String> {
        let _ = self.path(name)?;
        if !self.root.exists() {
            return Ok(());
        }
        let _lock = self.lock_store()?;
        self.remove_unlocked(name)
    }
    fn hash(&self, name: &str, max: u64) -> Result<RecordHash, String> {
        let path = self.path(name)?;
        let mut f = std::fs::File::open(&path)
            .map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { format!("{name}: not found") } else { format!("{name}: {e}") })?;
        let mut hasher = blake3::Hasher::new();
        let mut buf = [0u8; 64 * 1024];
        let mut total = 0u64;
        loop {
            let n = f.read(&mut buf).map_err(|e| format!("{name}: {e}"))?;
            if n == 0 {
                break;
            }
            total = total.saturating_add(n as u64);
            if total > max {
                return Err(format!("{name}: larger than {max} bytes"));
            }
            hasher.update(&buf[..n]);
        }
        Ok(*hasher.finalize().as_bytes())
    }
    fn read_with_companion_hash(
        &self,
        primary: &str,
        max_primary: u64,
        companion: &str,
        max_companion: u64,
    ) -> Result<(Vec<u8>, RecordHash, Option<RecordHash>), String> {
        let _ = self.path(primary)?;
        let _ = self.path(companion)?;
        if !self.root.exists() {
            return Err(format!("{primary}: not found"));
        }
        let _lock = self.lock_store()?;
        let bytes = self.read(primary, max_primary)?;
        let primary_hash = record_hash(&bytes);
        let companion_hash = self.hash(companion, max_companion).ok();
        Ok((bytes, primary_hash, companion_hash))
    }
    fn compare_and_swap(&self, name: &str, expected: Option<RecordHash>, max_read: u64, bytes: &[u8]) -> Result<(), CasError> {
        let _ = self.path(name).map_err(CasError::Failed)?;
        let _lock = self.lock_store().map_err(CasError::Failed)?;
        let current = match self.read(name, max_read) {
            Ok(b) => Some(b),
            Err(e) if missing_file(&e) => None,
            Err(e) => return Err(CasError::Failed(e)),
        };
        if current.as_deref().map(record_hash) != expected {
            return Err(CasError::Stale(current));
        }
        self.write_unlocked(name, bytes).map_err(CasError::Failed)
    }
    fn compare_and_swap_batch(&self, writes: &[CasWrite<'_>]) -> Result<(), CasError> {
        for w in writes {
            let path = self.path(w.name).map_err(CasError::Failed)?;
            if std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
                return Err(CasError::Failed(format!("{}: a symbolic link is not a preset file", w.name)));
            }
        }
        let _lock = self.lock_store().map_err(CasError::Failed)?;
        let mut needs_write = Vec::with_capacity(writes.len());
        let mut stale = false;
        for w in writes {
            let current_hash = match self.hash(w.name, w.max_read) {
                Ok(h) => Some(h),
                Err(e) if missing_file(&e) => None,
                Err(e) => return Err(CasError::Failed(e)),
            };
            let already_target = current_hash == Some(record_hash(w.bytes));
            if !already_target && current_hash != w.expected {
                stale = true;
            }
            needs_write.push(!already_target);
        }
        if stale {
            return Err(CasError::Stale(None));
        }
        for (w, should_write) in writes.iter().zip(needs_write) {
            if should_write {
                self.write_unlocked(w.name, w.bytes).map_err(CasError::Failed)?;
            }
        }
        Ok(())
    }
    fn compare_and_remove(&self, name: &str, expected: Option<RecordHash>, max_read: u64) -> Result<(), CasError> {
        let _ = self.path(name).map_err(CasError::Failed)?;
        if !self.root.exists() {
            return Ok(());
        }
        let _lock = self.lock_store().map_err(CasError::Failed)?;
        let current = match self.read(name, max_read) {
            Ok(b) => b,
            Err(e) if missing_file(&e) => return Ok(()),
            Err(e) => return Err(CasError::Failed(e)),
        };
        if Some(record_hash(&current)) != expected {
            return Err(CasError::Stale(Some(current)));
        }
        self.remove_unlocked(name).map_err(CasError::Failed)
    }
    fn remove_tips_if_groups_unchanged(
        &self,
        expected_groups: &HashMap<String, RecordHash>,
        tip_files: &[String],
    ) -> Result<Option<Vec<Result<(), String>>>, String> {
        for name in tip_files {
            let _ = self.path(name)?;
        }
        if !self.root.exists() {
            return Ok(Some(tip_files.iter().map(|_| Ok(())).collect()));
        }
        let _lock = self.lock_store()?;
        let mut listed = Vec::new();
        self.list_dir("", &mut listed)?;
        let suffix = format!(".{GROUP_EXT}");
        for (name, _) in listed {
            if name.contains('/') || !name.ends_with(&suffix) {
                continue;
            }
            let Some(&expected_hash) = expected_groups.get(&name) else {
                return Ok(None);
            };
            let Ok(actual_hash) = self.hash(&name, MAX_GROUP_BYTES) else {
                return Ok(None);
            };
            if actual_hash != expected_hash {
                return Ok(None);
            }
        }
        let results = tip_files.iter().map(|name| self.remove_unlocked(name)).collect();
        Ok(Some(results))
    }
}

// ------------------------------------------------------------------ tips

/// Content hash of a tip (32 hex digits); the tip file's name and the [`StoredTile::key`] of a stored tip.
pub fn tip_hash(t: &GrayTile) -> String {
    let mut h = blake3::Hasher::new();
    h.update(&t.width.to_le_bytes());
    h.update(&t.height.to_le_bytes());
    let mut buf = Vec::with_capacity(8192);
    for chunk in t.data.chunks(4096) {
        buf.clear();
        for v in chunk {
            buf.extend_from_slice(&v.to_le_bytes());
        }
        h.update(&buf);
    }
    h.finalize().to_hex()[..32].to_string()
}

/// Encode the shared PCTIP1 envelope, preserving lossless 8/16-bit samples.
pub fn encode_tip(t: &GrayTile) -> Vec<u8> {
    craft_pcraft_tip::tip::encode(t.width, t.height, &t.data)
}

/// Inverse of [`encode_tip`]; any malformed, truncated or oversized input is an error.
pub fn decode_tip(bytes: &[u8]) -> Result<GrayTile, String> {
    decode_tip_max(bytes, MAX_TIP_SIDE)
}

/// [`decode_tip`] refusing (before inflating anything) a bitmap with a side over `max_side`.
fn decode_tip_max(bytes: &[u8], max_side: u32) -> Result<GrayTile, String> {
    let tip = craft_pcraft_tip::tip::decode_with_max_side(bytes, max_side)?;
    Ok(GrayTile { width: tip.width, height: tip.height, data: tip.data.into() })
}

// ------------------------------------------------------------------ group files

/// References from a stored preset to its tip files.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct TipRefs {
    #[serde(skip_serializing_if = "Option::is_none")]
    tip: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dual_tip: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    texture: Option<String>,
}

impl TipRefs {
    fn hashes(&self) -> impl Iterator<Item = &String> {
        [&self.tip, &self.dual_tip, &self.texture].into_iter().flatten()
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredPreset {
    name: String,
    #[serde(deserialize_with = "photocraft_paint::brush::deserialize_preset_brush")]
    brush: BrushSettings,
    #[serde(default)]
    tips: TipRefs,
    /// Nested folders inside the group ([`BrushPreset::folder`]); missing in stores written
    /// before #1851, which load with every preset directly in its group.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    folder: Vec<String>,
    /// [`BrushPreset::captures`]; missing for presets saved without the New Brush Preset dialog.
    #[serde(default, skip_serializing_if = "PresetCaptures::is_default")]
    captures: PresetCaptures,
}

/// What a group file records about each tip it references, so loading needs only the preview.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TipInfo {
    width: u32,
    height: u32,
    /// Hash of the preview's tip file ([`GrayTile::preview`], at most [`PREVIEW_SIDE`] px).
    preview: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GroupFile {
    format: String,
    version: u32,
    group: String,
    presets: Vec<StoredPreset>,
    /// Tip hash → size and preview. Missing in stores written before #1843: those tips are
    /// decoded once at the next start to make their previews, then the group is rewritten.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    tips: BTreeMap<String, TipInfo>,
    /// Written after the built-in groups were renamed (#17654): `group` is the user's own name and
    /// is kept as it is. Missing in older files, whose built-in group names load renamed.
    #[serde(default)]
    current_names: bool,
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct IndexFile {
    version: u32,
    /// Group files in display order.
    groups: Vec<String>,
    /// Built-in presets the user deleted (by name).
    hidden_builtins: Vec<String>,
    /// Every preset's name in library (panel) order; empty when it is the default order.
    order: Vec<String>,
    /// Disambiguates repeated names by their group and occurrence within its file.
    /// A missing group identifies a factory preset.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    entry_order: Vec<(String, Option<String>)>,
}

impl IndexFile {
    fn for_library(presets: &[BrushPreset], groups: Vec<String>) -> Self {
        let hidden: Vec<String> = builtin_names().iter().filter(|n| !presets.iter().any(|p| p.name.eq_ignore_ascii_case(n))).map(|n| n.to_string()).collect();
        // The full order is only saved once it differs from the default (built-ins, then the rest).
        let order: Vec<String> = presets.iter().map(|p| p.name.clone()).collect();
        let default_order: Vec<String> = presets.iter().filter(|p| p.builtin).chain(presets.iter().filter(|p| !p.builtin)).map(|p| p.name.clone()).collect();
        let builtins_in_order = {
            let names = builtin_names();
            let mut it = presets.iter().filter(|p| p.builtin).map(|p| names.iter().position(|n| *n == p.name));
            let first = it.next().flatten();
            it.try_fold(first, |prev, cur| match (prev, cur) {
                (Some(a), Some(b)) if b > a => Some(Some(b)),
                _ => None,
            })
            .is_some()
        };
        let mut names = HashSet::new();
        let duplicates: HashSet<_> = presets.iter().map(|p| p.name.to_ascii_lowercase()).filter(|name| !names.insert(name.clone())).collect();
        let entry_order: Vec<_> = presets.iter().filter(|p| duplicates.contains(&p.name.to_ascii_lowercase())).map(entry_key).collect();
        let order = if entry_order.is_empty() && builtins_in_order && order == default_order { Vec::new() } else { order };
        Self { version: 1, groups, hidden_builtins: hidden, order, entry_order }
    }

    fn encode(&self) -> Result<Vec<u8>, String> {
        let bytes = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > MAX_INDEX_BYTES {
            return Err(format!("the index exceeds its {} MiB limit", MAX_INDEX_BYTES >> 20));
        }
        Ok(bytes)
    }
}

fn entry_key(p: &BrushPreset) -> (String, Option<String>) {
    (p.name.to_ascii_lowercase(), (!p.builtin).then(|| p.group.clone()))
}

impl crate::ToolState {
    /// The index in `presets` of the current preset, told from others of its name. `None` while the
    /// library that holds it is still loading: a namesake may be listed already.
    pub fn current_preset_index(&self) -> Option<usize> {
        if self.pending_preset_entry.is_some() {
            return None;
        }
        let name = self.current_preset.as_deref()?;
        self.presets.iter().enumerate().filter(|(_, p)| p.name.eq_ignore_ascii_case(name)).nth(self.current_preset_occurrence).map(|(i, _)| i)
    }

    pub fn remembered_preset_entry(&self) -> Option<(Option<String>, usize)> {
        let name = self.current_preset.as_deref()?;
        if let Some(entry) = &self.pending_preset_entry {
            return Some(entry.clone());
        }
        let i = self.current_preset_index()?;
        let picked = &self.presets[i];
        let earlier = self.presets[..i].iter().filter(|p| p.name.eq_ignore_ascii_case(name) && p.builtin == picked.builtin && p.group == picked.group).count();
        Some(((!picked.builtin).then(|| picked.group.clone()), earlier))
    }

    pub fn resolve_pending_preset(&mut self) {
        let Some((group, nth)) = self.pending_preset_entry.take() else { return };
        let Some(name) = self.current_preset.as_deref() else { return };
        let named = self.presets.iter().filter(|p| p.name.eq_ignore_ascii_case(name)).enumerate();
        let picked = named.filter(|(_, p)| (!p.builtin).then_some(&p.group) == group.as_ref()).nth(nth);
        match picked {
            Some((occurrence, _)) => self.current_preset_occurrence = occurrence,
            None => {
                self.current_preset = None;
                self.current_preset_occurrence = 0;
            }
        }
        self.brush_changed();
    }
}

fn restore_entry_order(presets: &mut Arc<Vec<BrushPreset>>, order: &[String], entries: &[(String, Option<String>)]) {
    // An index written before the built-in groups were renamed (#17654) names a preset's group as it was
    // then, while the preset loaded into the renamed group: compare groups by their current names.
    let renamed = |(name, group): (String, Option<String>)| (name, group.map(|g| photocraft_paint::presets::current_group(&g).to_string()));
    let mut by_name = HashMap::<String, VecDeque<usize>>::new();
    for (i, name) in order.iter().enumerate() {
        by_name.entry(name.to_ascii_lowercase()).or_default().push_back(i);
    }
    let mut positions = HashMap::<_, VecDeque<usize>>::new();
    for (i, key) in entries.iter().enumerate() {
        // Older indexes recorded every entry here and could omit the names list.
        let rank = by_name.get_mut(&key.0).and_then(VecDeque::pop_front).unwrap_or(i);
        positions.entry(renamed(key.clone())).or_default().push_back(rank);
    }
    let mut ranked: Vec<_> = Arc::unwrap_or_clone(std::mem::take(presets))
        .into_iter()
        .map(|p| {
            let key = renamed(entry_key(&p));
            let rank =
                positions.get_mut(&key).and_then(VecDeque::pop_front).or_else(|| by_name.get_mut(&key.0).and_then(VecDeque::pop_front)).unwrap_or(usize::MAX);
            (rank, p)
        })
        .collect();
    ranked.sort_by_key(|(rank, _)| *rank);
    *presets = Arc::new(ranked.into_iter().map(|(_, p)| p).collect());
}

/// The group's file name: a readable, sanitised prefix plus a hash of the exact name, so
/// different names never share a file.
pub fn group_file_name(group: &str) -> String {
    let mut stem: String = group.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, ' ' | '_' | '-') { c } else { '_' }).take(48).collect();
    stem = stem.trim().to_string();
    if stem.is_empty() {
        stem = "Ungrouped".into();
    }
    let h = blake3::hash(group.as_bytes()).to_hex();
    format!("{stem}-{}.{GROUP_EXT}", &h[..8])
}

/// A preset bitmap as the settings hold it: embedded, or already a store reference.
enum Bitmap<'a> {
    Full(&'a GrayTile),
    Stored(&'a StoredTile),
}

/// The bitmaps of a preset's settings: sampled tip, Dual Brush tip, texture tile.
fn bitmaps(b: &BrushSettings) -> [Option<Bitmap<'_>>; 3] {
    fn tip(t: &TipShape) -> Option<Bitmap<'_>> {
        match t {
            TipShape::Round => None,
            TipShape::Sampled(g) => Some(Bitmap::Full(g)),
            TipShape::Stored(r) => Some(Bitmap::Stored(r)),
        }
    }
    let texture = match &b.texture.pattern {
        Pattern::Procedural { .. } => None,
        Pattern::Tile(g) => Some(Bitmap::Full(g)),
        Pattern::Stored(r) => Some(Bitmap::Stored(r)),
    };
    [tip(&b.tip), tip(&b.dual_brush.tip), texture]
}

/// A copy of `b` without its bitmaps (stored as tip files): no bitmap is cloned.
fn settings_only(b: &mut BrushSettings) -> BrushSettings {
    let tip = std::mem::take(&mut b.tip);
    let dual = std::mem::take(&mut b.dual_brush.tip);
    let texture = match b.texture.pattern {
        Pattern::Procedural { .. } => None,
        _ => Some(std::mem::take(&mut b.texture.pattern)),
    };
    let out = b.clone();
    b.tip = tip;
    b.dual_brush.tip = dual;
    if let Some(t) = texture {
        b.texture.pattern = t;
    }
    out
}

/// Point `b`'s bitmaps at stored tiles (`refs` in [`bitmaps`] order); a `None` leaves a slot.
fn set_stored(b: &mut BrushSettings, refs: [Option<StoredTile>; 3]) {
    let [tip, dual, texture] = refs;
    if let Some(r) = tip {
        b.tip = TipShape::Stored(r).into();
    }
    if let Some(r) = dual {
        b.dual_brush.tip = TipShape::Stored(r);
    }
    if let Some(r) = texture {
        b.texture.pattern = Pattern::Stored(r);
    }
}

/// Settings read from a group file with their tip references resolved: `None` when a referenced
/// tip is missing.
fn join_tips(mut b: BrushSettings, refs: &TipRefs, tiles: &HashMap<String, StoredTile>) -> Option<BrushSettings> {
    let get = |h: &Option<String>| -> Option<Option<StoredTile>> {
        match h {
            None => Some(None),
            Some(h) => tiles.get(h).cloned().map(Some),
        }
    };
    let r = [get(&refs.tip)?, get(&refs.dual_tip)?, get(&refs.texture)?];
    set_stored(&mut b, r);
    Some(b)
}

/// A folder path read from disk, bounded like the commands' (at most
/// [`crate::brush_preset_cmds::MAX_FOLDER_DEPTH`] non-empty names): a hand-edited file can't
/// build an absurd tree.
fn sanitize_folder(folder: Vec<String>) -> Vec<String> {
    folder.into_iter().map(|f| f.trim().to_string()).filter(|f| !f.is_empty()).take(crate::brush_preset_cmds::MAX_FOLDER_DEPTH).collect()
}

fn tip_file(hash: &str) -> String {
    format!("{TIPS_DIR}/{hash}.{TIP_EXT}")
}

/// What a group looked like when it was last written (or loaded).
struct Synced {
    presets: Vec<BrushPreset>,
    /// Tip files the group uses (full tips and previews).
    tips: Vec<String>,
    bytes: u64,
    /// Loaded from a file that lacks tip previews: rewrite it at the next sync.
    stale: bool,
    /// Content hash of the group file as last loaded or written.
    hash: Option<RecordHash>,
    /// Last loaded or written serialized representation, used as the base for three-way merges.
    base_file: GroupFile,
}

/// The user presets that their group's file doesn't hold as they are now.
struct Unwritten {
    /// Per preset index.
    saved: Vec<bool>,
    /// Lowercased name → how many such presets have it. A file that holds a preset of one of
    /// these names may hold its only saved copy.
    names: HashMap<String, usize>,
}

impl Unwritten {
    fn new(groups: &HashMap<String, Synced>, presets: &[BrushPreset], order: &[(String, Vec<usize>)], files: &[String]) -> Self {
        let mut out = Unwritten { saved: vec![false; presets.len()], names: HashMap::new() };
        for ((_, idx), file) in order.iter().zip(files) {
            let held: HashMap<&str, &BrushPreset> = groups.get(file).into_iter().flat_map(|g| g.presets.iter()).map(|p| (p.name.as_str(), p)).collect();
            for &i in idx {
                let Some(p) = presets.get(i) else { continue };
                if held.get(p.name.as_str()) == Some(&p) {
                    out.saved[i] = true;
                } else {
                    *out.names.entry(p.name.to_ascii_lowercase()).or_default() += 1;
                }
            }
        }
        out
    }

    /// The presets at `idx` were written.
    fn written(&mut self, idx: &[usize], presets: &[BrushPreset]) {
        for &i in idx {
            let (Some(saved), Some(p)) = (self.saved.get_mut(i), presets.get(i)) else { continue };
            if std::mem::replace(saved, true) {
                continue;
            }
            let name = p.name.to_ascii_lowercase();
            if let Some(n) = self.names.get_mut(&name) {
                *n -= 1;
                if *n == 0 {
                    self.names.remove(&name);
                }
            }
        }
    }

    fn holds_name(&self, name: &str) -> bool {
        !self.names.is_empty() && self.names.contains_key(&name.to_ascii_lowercase())
    }
}

/// `items` with each of `retained` put back at its position in the group's old file (ascending).
fn with_retained<T>(items: Vec<T>, retained: impl IntoIterator<Item = (usize, T)>) -> Vec<T> {
    let mut out = Vec::with_capacity(items.len());
    let mut items = items.into_iter();
    for (at, p) in retained {
        while out.len() < at {
            let Some(item) = items.next() else { break };
            out.push(item);
        }
        out.push(p);
    }
    out.extend(items);
    out
}

/// The default byte budget of decoded full-size tips kept for reuse ([`PresetStore::load_tile`]).
pub const TIP_CACHE_BYTES: u64 = 256 << 20;

/// Full-size tips decoded on demand, least recently used evicted first once over budget.
#[derive(Default)]
struct TipCache {
    limit: u64,
    tick: u64,
    bytes: u64,
    decodes: u64,
    entries: HashMap<String, (Arc<GrayTile>, u64)>,
}

impl TipCache {
    fn get(&mut self, key: &str) -> Option<Arc<GrayTile>> {
        self.tick += 1;
        let tick = self.tick;
        self.entries.get_mut(key).map(|(t, used)| {
            *used = tick;
            t.clone()
        })
    }
    fn insert(&mut self, key: &str, t: Arc<GrayTile>) {
        self.tick += 1;
        self.bytes += tile_bytes(&t);
        if let Some((old, _)) = self.entries.insert(key.to_string(), (t, self.tick)) {
            self.bytes = self.bytes.saturating_sub(tile_bytes(&old));
        }
        self.evict(key);
    }
    /// Drop least recently used tips until within the limit (never `keep`, the one just used).
    fn evict(&mut self, keep: &str) {
        while self.bytes > self.limit {
            let Some(oldest) = self.entries.iter().filter(|(k, _)| k.as_str() != keep).min_by_key(|(_, (_, used))| *used).map(|(k, _)| k.clone()) else {
                break;
            };
            if let Some((t, _)) = self.entries.remove(&oldest) {
                self.bytes = self.bytes.saturating_sub(tile_bytes(&t));
            }
        }
    }
}

fn tile_bytes(t: &GrayTile) -> u64 {
    t.data.len() as u64 * 2
}

/// The decoded-tip cache's state ([`PresetStore::tip_cache`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TipCacheStats {
    /// Tips held.
    pub tips: usize,
    /// Bytes of the tips held.
    pub bytes: u64,
    /// Full tips decoded since the store opened (cache misses).
    pub decodes: u64,
    /// The byte budget.
    pub limit: u64,
}

/// After a brush preset was deleted (Delete Brush Preset, or Edit › Presets › Preset Manager): the
/// current brush and the other tools' brushes picked from it no longer come from a preset, and the
/// library is saved. A current preset still waiting for the library to load (`pending_preset_entry`)
/// names a disk entry, not one of the loaded rows, so it stays.
pub fn forget_deleted_preset(s: &mut Session) {
    if s.tools.pending_preset_entry.is_some() {
        let waiting = s.tools.current_preset.take();
        s.tools.forget_missing_presets();
        s.tools.current_preset = waiting;
    } else {
        s.tools.forget_missing_presets();
    }
    s.brush_presets_changed();
}

/// The session's preset store (a session slot of this crate): `None` keeps presets session-only, as
/// in headless and test sessions. The same store holds the Actions list.
pub trait PresetStoreExt {
    /// The attached preset store, if any.
    fn preset_store(&self) -> Option<&PresetStore>;
    /// The attached preset store, to change it.
    fn preset_store_mut(&mut self) -> Option<&mut PresetStore>;
    /// Record a brush preset change (create, delete, rename, import…): the attached store, if
    /// any, syncs after the running command.
    fn brush_presets_changed(&mut self);
    /// Attach a loaded store: merge its presets into the library (a stored preset replaces the
    /// built-in of the same name; presets created before the store finished loading win), hide
    /// deleted built-ins, then sync. Returns the load warnings.
    fn attach_preset_store(&mut self, opened: Opened) -> Vec<String>;
    /// Write pending brush preset, Actions and pattern changes to the attached store (no-op without one).
    fn sync_preset_store(&mut self);
    /// Load the stored tips of `b` (a preset's settings picked as the tool's brush, or exported) so
    /// it paints with its full bitmaps. Tips already loaded or embedded are left alone. Fails when
    /// a tip can't be loaded: its file is missing or corrupt, or there is no preset store. A texture
    /// remembered by the id of a library pattern ([`Pattern::placeholder`] with `pattern_id`) gets its
    /// tile from the library; one the library does not hold yet is left for the next call.
    fn load_brush_tips(&self, b: &mut BrushSettings) -> Result<(), String>;
    /// Replace the session's live brush presets and pattern library from a freshly opened store
    /// (for example after reconciling a web IndexedDB conflict), preserving the Actions list.
    fn reload_presets_from_backend(&mut self, opened: Opened) -> Vec<String>;
}

/// The persistent brush preset store attached to a session (see the module docs).
pub struct PresetStore {
    backend: Box<dyn PresetBackend>,
    /// `tools.presets_rev` at the last sync.
    synced_rev: Option<u64>,
    /// The `tools.presets_rev` whose sync left writes pending that a retry cannot make: the same
    /// presets fail the same way (a group over its limits, an invalid tip), so no command before
    /// the next preset change tries again.
    stuck_rev: Option<u64>,
    /// The last [`Self::sync`] had a failure that a retry may get past (a disk error, or a full
    /// store that the sync freed space in).
    retry_wanted: bool,
    /// Group file name → its last written content.
    groups: HashMap<String, Synced>,
    /// Whole-group removals refused by `compare_and_remove` (`Stale` or `Failed`):
    /// group file name → (group name, accepted presets before deletion).
    pending_group_removals: HashMap<String, (String, Vec<BrushPreset>)>,
    /// Group files that failed to load: left on disk untouched, so a sync never writes them.
    skipped: HashSet<String>,
    /// Tip hash → file size, for every tip file the store owns.
    tips: HashMap<String, u64>,
    index: Option<IndexFile>,
    /// Content hash of `index.json` as last loaded or written (`None` when absent).
    index_hash: Option<RecordHash>,
    /// [`ActionList::revision`] last written (or loaded).
    actions_rev: u64,
    /// Content hash of `actions.json` as last loaded or written (`None` when absent).
    actions_hash: Option<RecordHash>,
    /// Last loaded or written `actions.json`, used as the base for three-way merges.
    actions_base: ActionsFile,
    /// `actions.json` exists but failed to load: left on disk untouched, so it is never written.
    actions_skipped: bool,
    /// The pattern files and index (`patterns.json`).
    patterns: patterns::PatternFiles,
    warnings: Vec<String>,
    /// Group-write failures already warned about since the last complete sync: every later command
    /// retries the write, and one failure is reported once, not once per retry.
    sync_warned: HashSet<String>,
    /// Tip files written by a group write that has not been saved yet. The presets still hold the
    /// full bitmaps, so nothing stored references these; they stay on disk for the retry instead of
    /// being deleted and encoded again after every command.
    fresh_tips: HashSet<String>,
    /// Full tips loaded for brushes in use (behind a lock so `&Session` paths can load).
    cache: Mutex<TipCache>,
    /// The stored pattern last read in full, so painting with it again doesn't re-read its file
    /// (a texture can be tens of megabytes). One: the pattern in use.
    pattern_cache: Mutex<Option<photocraft_doc::Pattern>>,
}

/// A loaded store: the presets on disk plus what the session should hide.
pub struct Opened {
    pub store: PresetStore,
    /// User and imported presets, in group order.
    pub presets: Vec<BrushPreset>,
    /// Built-in presets the user deleted.
    pub hidden_builtins: Vec<String>,
    /// The saved library order (preset names), empty when none was saved.
    pub order: Vec<String>,
    /// Files that were skipped (corrupt, oversized, missing tips).
    pub warnings: Vec<String>,
    /// Recorded actions (`actions.json`). Empty when the file is missing or unreadable.
    pub actions: ActionList,
    /// The stored action ids of a PhotoCraft file and the names loading gave them, for the
    /// shortcut keys attaching moves to names ([`MergedFile::ids`](craft::automation::actions::MergedFile::ids)).
    action_ids: Vec<(String, String)>,
    /// Imported and defined patterns (`patterns.json`), in library order; large ones as previews.
    pub patterns: Vec<patterns::Loaded>,
}

/// Load a store (any thread; the desktop app does this in the background at start).
pub fn open(backend: Box<dyn PresetBackend>) -> Opened {
    let mut warnings = Vec::new();
    let files = backend.list().unwrap_or_else(|e| {
        warnings.push(format!("brush presets: {e}"));
        Vec::new()
    });
    let (index, index_hash): (Option<IndexFile>, Option<RecordHash>) = if files.iter().any(|(n, _)| n == INDEX_FILE) {
        match backend.read(INDEX_FILE, MAX_INDEX_BYTES).and_then(|b| {
            let h = record_hash(&b);
            serde_json::from_slice(&b).map(|i| (i, h)).map_err(|e| e.to_string())
        }) {
            Ok((i, h)) => (Some(i), Some(h)),
            Err(e) => {
                warnings.push(format!("brush presets: {INDEX_FILE} skipped: {e}"));
                (None, None)
            }
        }
    } else {
        (None, None)
    };
    // Group files in index order, then the rest by name.
    let mut group_files: Vec<(String, u64)> = files.iter().filter(|(n, _)| !n.contains('/') && n.ends_with(&format!(".{GROUP_EXT}"))).cloned().collect();
    group_files.sort_by(|a, b| a.0.cmp(&b.0));
    if let Some(ix) = &index {
        // First occurrence wins; a map, not a scan of the index per file.
        let mut order: HashMap<&str, usize> = HashMap::new();
        for (i, g) in ix.groups.iter().enumerate() {
            order.entry(g.as_str()).or_insert(i);
        }
        group_files.sort_by_key(|(n, _)| order.get(n.as_str()).copied().unwrap_or(usize::MAX));
    }
    if group_files.len() > MAX_GROUPS {
        warnings.push(format!("brush presets: only the first {MAX_GROUPS} of {} groups were loaded", group_files.len()));
        group_files.truncate(MAX_GROUPS);
    }
    let tip_sizes: HashMap<String, u64> =
        files.iter().filter_map(|(n, sz)| Some((n.strip_prefix(&format!("{TIPS_DIR}/"))?.strip_suffix(&format!(".{TIP_EXT}"))?.to_string(), *sz))).collect();

    // Parse the group files.
    let mut parsed: Vec<(String, u64, RecordHash, GroupFile)> = Vec::new();
    let mut skipped = HashSet::new();
    let mut failed = false;
    for (name, size) in group_files {
        let r = backend.read(&name, MAX_GROUP_BYTES).and_then(|b| {
            let hash = record_hash(&b);
            merge::parse_group_file(&b).map(|g| (hash, g))
        });
        match r {
            Ok((hash, g)) => parsed.push((name, size, hash, g)),
            Err(e) => {
                failed = true;
                warnings.push(format!("brush presets: {name} skipped: {e}"));
                skipped.insert(name);
            }
        }
    }
    // Every referenced tip as a stored tile: its size and preview come from the group files, so
    // no full tip is decoded here (they load when a brush is used, `PresetStore::load_tile`).
    let wanted: Vec<String> = {
        let mut seen = HashSet::new();
        parsed.iter().flat_map(|(_, _, _, g)| g.presets.iter().flat_map(|p| p.tips.hashes())).filter(|h| seen.insert(h.as_str())).cloned().collect()
    };
    let mut info: HashMap<String, TipInfo> = HashMap::new();
    for (_, _, _, g) in &parsed {
        for (h, i) in &g.tips {
            info.entry(h.clone()).or_insert_with(|| i.clone());
        }
    }
    let (tiles, regenerated) = load_tiles(backend.as_ref(), &wanted, &tip_sizes, &info, &mut warnings);

    let loaded_actions = load_actions(backend.as_ref(), &mut warnings);
    let actions_skipped = loaded_actions.is_none();
    let LoadedActions { list: actions, ids: action_ids, hash: actions_hash, base: actions_base } = loaded_actions.unwrap_or_default();
    let (patterns, pattern_files) = patterns::load(backend.as_ref(), &mut warnings);
    let mut store = PresetStore {
        backend,
        synced_rev: None,
        stuck_rev: None,
        retry_wanted: false,
        groups: HashMap::new(),
        pending_group_removals: HashMap::new(),
        skipped: HashSet::new(),
        tips: HashMap::new(),
        index: None,
        index_hash,
        actions_rev: 0,
        actions_hash,
        actions_base,
        actions_skipped,
        patterns: pattern_files,
        warnings: Vec::new(),
        sync_warned: HashSet::new(),
        fresh_tips: HashSet::new(),
        cache: Mutex::new(TipCache { limit: TIP_CACHE_BYTES, ..Default::default() }),
        pattern_cache: Mutex::new(None),
    };
    let mut presets = Vec::new();
    for (file, size, hash, g) in parsed {
        let base_file = g.clone();
        // A built-in group's old name in an older file loads into the renamed group (#17654); the
        // next sync writes it under the new name and removes the old file once that is saved.
        let group = if g.current_names { g.group.clone() } else { photocraft_paint::presets::current_group(&g.group).to_string() };
        let mut items = Vec::with_capacity(g.presets.len());
        let mut hashes = Vec::new();
        let mut missing = 0;
        let mut stale = false;
        for sp in g.presets {
            match join_tips(sp.brush, &sp.tips, &tiles) {
                Some(brush) => {
                    for h in sp.tips.hashes() {
                        stale |= regenerated.contains(h) || !g.tips.contains_key(h);
                        hashes.push(h.clone());
                        if let Some(i) = info.get(h).filter(|i| tip_sizes.contains_key(&i.preview)) {
                            hashes.push(i.preview.clone());
                        }
                    }
                    items.push(BrushPreset {
                        name: sp.name,
                        brush,
                        builtin: false,
                        group: group.clone(),
                        folder: sanitize_folder(sp.folder),
                        captures: sp.captures,
                    });
                }
                None => missing += 1,
            }
        }
        if missing > 0 {
            // Left on disk untouched (a sync never deletes a file it did not load).
            failed = true;
            warnings.push(format!("brush presets: {file} skipped: {missing} preset(s) have missing or unreadable tips"));
            skipped.insert(file);
            continue;
        }
        for h in &hashes {
            if let Some(sz) = tip_sizes.get(h) {
                store.tips.insert(h.clone(), *sz);
            }
        }
        presets.extend(items.iter().cloned());
        store.groups.insert(file, Synced { presets: items, tips: hashes, bytes: size, stale, hash: Some(hash), base_file });
    }
    store.skipped = skipped;
    // Tip files nothing references are garbage (e.g. left by a crash), unless a group failed to
    // load: its tips must survive so a fixed file still works.
    if !failed {
        for (h, sz) in &tip_sizes {
            store.tips.entry(h.clone()).or_insert(*sz);
        }
    }
    let hidden_builtins = index.as_ref().map(|i| i.hidden_builtins.clone()).unwrap_or_default();
    let order = index.as_ref().map(|i| i.order.clone()).unwrap_or_default();
    store.index = index;
    Opened { store, presets, hidden_builtins, order, warnings, actions, action_ids, patterns }
}

struct LoadedActions {
    list: ActionList,
    ids: Vec<(String, String)>,
    hash: Option<RecordHash>,
    base: ActionsFile,
}

impl Default for LoadedActions {
    fn default() -> Self {
        Self { list: ActionList::new(), ids: Vec::new(), hash: None, base: ActionsFile::new(Vec::new(), Vec::new()) }
    }
}

/// `actions.json`: a missing file is an empty list. Anything else unreadable is a warning.
/// The saved actions, with the stored action ids their calls were moved off
/// ([`name_id_calls`](crate::actions_cmds::name_id_calls)); `None` when `actions.json` exists but
/// could not be loaded.
fn load_actions(backend: &dyn PresetBackend, warnings: &mut Vec<String>) -> Option<LoadedActions> {
    let bytes = match backend.read(ACTIONS_FILE, MAX_ACTIONS_BYTES) {
        Ok(b) => b,
        Err(e) if missing_file(&e) => return Some(LoadedActions::default()),
        Err(e) => {
            warnings.push(format!("actions: {ACTIONS_FILE} skipped: {e}"));
            return None;
        }
    };
    let hash = record_hash(&bytes);
    let text = match std::str::from_utf8(&bytes) {
        Ok(text) => text,
        Err(e) => {
            warnings.push(format!("actions: {ACTIONS_FILE} skipped: {e}"));
            return None;
        }
    };
    match ActionsFile::from_json(text) {
        Ok(file) => {
            let (mut list, merged) = ActionList::load(file);
            crate::actions_cmds::name_id_calls(&mut list, &merged.id_rows);
            let ids = merged.id_rows.iter().filter_map(|(id, row)| Some((id.clone(), crate::actions_cmds::play_shortcut_id(list.actions(), *row)?))).collect();
            let base = list.to_file();
            Some(LoadedActions { list, ids, hash: Some(hash), base })
        }
        Err(ActionsFileError::Version(version)) => {
            warnings.push(format!("actions: {ACTIONS_FILE} skipped: unsupported version {version}"));
            None
        }
        Err(e) => {
            warnings.push(format!("actions: {ACTIONS_FILE} skipped: {e}"));
            None
        }
    }
}

fn missing_file(err: &str) -> bool {
    let lower = err.to_ascii_lowercase();
    lower.contains("not found") || lower.contains("no such file") || lower.contains("os error 2")
}

/// Largest preview tip file read.
const MAX_PREVIEW_BYTES: u64 = 1 << 20;
/// Tips decoded at a time when making missing previews (bounds the memory of that one-off pass).
const PREVIEW_BATCH: usize = 8;

/// The stored tiles for `hashes` (tip files that are missing or unreadable become warnings), and
/// the hashes whose preview had to be made from the full tip: stores written before #1843 have
/// none, so their tips are decoded once, a few at a time, and the groups rewritten at the next sync.
fn load_tiles(
    backend: &dyn PresetBackend,
    hashes: &[String],
    sizes: &HashMap<String, u64>,
    info: &HashMap<String, TipInfo>,
    warnings: &mut Vec<String>,
) -> (HashMap<String, StoredTile>, HashSet<String>) {
    let mut tiles = HashMap::with_capacity(hashes.len());
    let mut todo = Vec::new();
    let sane = |w: u32, h: u32| w > 0 && h > 0 && w <= MAX_TIP_SIDE && h <= MAX_TIP_SIDE && u64::from(w) * u64::from(h) <= MAX_TIP_SAMPLES;
    for h in hashes {
        if !sizes.contains_key(h) {
            warnings.push(format!("brush presets: tip {h} skipped: file missing"));
            continue;
        }
        let preview = info.get(h).filter(|i| sane(i.width, i.height) && sizes.contains_key(&i.preview)).and_then(|i| {
            let bytes = backend.read(&tip_file(&i.preview), MAX_PREVIEW_BYTES).ok()?;
            Some((i, decode_tip_max(&bytes, PREVIEW_SIDE).ok()?))
        });
        match preview {
            Some((i, p)) => {
                tiles.insert(h.clone(), StoredTile { key: h.clone(), width: i.width, height: i.height, preview: Arc::new(p), full: None });
            }
            None => todo.push(h.clone()),
        }
    }
    let mut regenerated = HashSet::new();
    for batch in todo.chunks(PREVIEW_BATCH) {
        // Reads stay sequential (the backend need not be Sync); decoding is the expensive part.
        let raw: Vec<Result<Vec<u8>, String>> = batch.iter().map(|h| backend.read(&tip_file(h), MAX_TIP_BYTES)).collect();
        let make = |r: &Result<Vec<u8>, String>| -> Result<(u32, u32, GrayTile), String> {
            let t = decode_tip(r.as_ref().map_err(Clone::clone)?)?;
            Ok((t.width, t.height, t.preview(PREVIEW_SIDE)))
        };
        #[cfg(not(target_arch = "wasm32"))]
        let made: Vec<_> = {
            use rayon::prelude::*;
            raw.par_iter().map(make).collect()
        };
        #[cfg(target_arch = "wasm32")]
        let made: Vec<_> = raw.iter().map(make).collect();
        for (h, r) in batch.iter().zip(made) {
            match r {
                Ok((w, ht, p)) => {
                    tiles.insert(h.clone(), StoredTile { key: h.clone(), width: w, height: ht, preview: Arc::new(p), full: None });
                    regenerated.insert(h.clone());
                }
                Err(e) => warnings.push(format!("brush presets: tip {h} skipped: {e}")),
            }
        }
    }
    (tiles, regenerated)
}

/// Open a store directory (desktop). Never fails: problems become warnings.
#[cfg(not(target_arch = "wasm32"))]
pub fn open_dir(root: impl Into<std::path::PathBuf>) -> Opened {
    open(Box::new(DirBackend::new(root)))
}

/// Open a store directory on a background thread; the receiver yields it once loaded.
#[cfg(not(target_arch = "wasm32"))]
pub fn open_dir_async(root: std::path::PathBuf) -> std::sync::mpsc::Receiver<Opened> {
    let (tx, rx) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new().name("brush-presets".into()).spawn(move || {
        let _ = tx.send(open_dir(root));
    });
    if let Err(e) = spawned {
        // No thread: the caller simply never gets a store (presets stay session-only).
        eprintln!("brush presets: {e}");
    }
    rx
}

impl PresetStore {
    /// `actions.json` exists but could not be read: it is left as it is and never written.
    pub fn actions_load_failed(&self) -> bool {
        self.actions_skipped
    }

    /// Warnings from writes since the last call (the shell shows them in the status bar).
    pub fn take_warnings(&mut self) -> Vec<String> {
        std::mem::take(&mut self.warnings)
    }

    /// Total bytes of the files the store owns.
    pub fn bytes(&self) -> u64 {
        self.groups.values().map(|g| g.bytes).sum::<u64>() + self.tips.values().sum::<u64>()
    }

    /// The decoded-tip cache: tips held, their bytes, decodes so far and the budget.
    pub fn tip_cache(&self) -> TipCacheStats {
        let c = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        TipCacheStats { tips: c.entries.len(), bytes: c.bytes, decodes: c.decodes, limit: c.limit }
    }

    /// Change the decoded-tip cache's byte budget (evicting down to it at once).
    pub fn set_tip_cache_limit(&self, bytes: u64) {
        let mut c = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        c.limit = bytes;
        c.evict("");
    }

    /// The full bitmap of a stored tile: the tile's own when loaded, else from the cache, else
    /// read and decoded from its tip file (then cached; least recently used tips are dropped once
    /// the cache is over budget). A missing, corrupt or mismatched tip file is an error.
    pub fn load_tile(&self, t: &StoredTile) -> Result<Arc<GrayTile>, String> {
        if let Some(f) = &t.full {
            return Ok(f.clone());
        }
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(f) = cache.get(&t.key) {
            return Ok(f);
        }
        if !self.tips.contains_key(&t.key) {
            return Err(format!("brush tip {} is not in the preset store", t.key));
        }
        let bytes = self.backend.read(&tip_file(&t.key), MAX_TIP_BYTES)?;
        let full = decode_tip(&bytes).map_err(|e| format!("brush tip {}: {e}", t.key))?;
        if (full.width, full.height) != (t.width, t.height) {
            return Err(format!("brush tip {} is {}×{} px, expected {}×{}", t.key, full.width, full.height, t.width, t.height));
        }
        let full = Arc::new(full);
        cache.decodes += 1;
        cache.insert(&t.key, full.clone());
        Ok(full)
    }

    /// Bring the files in line with `presets` (built-ins skipped): write changed groups, delete
    /// removed ones and their unreferenced tips, update the index. The bitmaps of every group
    /// written become stored tiles (#1843): the files hold them, so the presets keep previews only.
    ///
    /// `false` when a group write failed: what was not written is still pending, for the caller to try again.
    pub fn sync(&mut self, presets: &mut std::sync::Arc<Vec<BrushPreset>>) -> bool {
        // User presets by group, in first-appearance order.
        let mut order: Vec<(String, Vec<usize>)> = Vec::new();
        for (i, p) in presets.iter().enumerate().filter(|(_, p)| !p.builtin) {
            match order.iter_mut().find(|(g, _)| *g == p.group) {
                Some((_, v)) => v.push(i),
                None => order.push((p.group.clone(), vec![i])),
            }
        }
        // The index keeps the groups in first-appearance order; they are written with the ones that
        // take presets they don't hold yet first. A group that loses a preset whose new group isn't
        // written (yet, or at all: a failed write, an unreadable file) keeps that preset in its file,
        // so the last saved copy is never dropped; every other change is still saved.
        let files: Vec<String> = order.iter().map(|(group, _)| group_file_name(group)).collect();
        self.retry_wanted = false;
        let mut want = IndexFile::for_library(presets, files.clone());
        // Check before changing any group files, so the last readable library stays intact.
        if let Err(error) = want.encode() {
            self.warnings.push(format!("Couldn't save the brush preset index: {error}"));
            // Retrying would only fail the same way.
            return true;
        }
        let mut writes: Vec<usize> = (0..order.len()).collect();
        writes.sort_by_cached_key(|&k| {
            let idx = &order[k].1;
            let held: Option<std::collections::HashSet<&str>> = self.groups.get(&files[k]).map(|s| s.presets.iter().map(|q| q.name.as_str()).collect());
            let gains = idx.iter().filter_map(|&i| presets.get(i)).any(|p| !held.as_ref().is_some_and(|h| h.contains(p.name.as_str())));
            !gains
        });
        let mut unwritten = Unwritten::new(&self.groups, presets, &order, &files);
        let mut full = false;
        let mut pending = false;
        // Groups whose file could not be written this time: a file they were loaded from stays.
        let mut unsaved: HashSet<String> = HashSet::new();
        let mut merged_groups: Vec<(String, Vec<BrushPreset>)> = Vec::new();
        let mut any_merged = false;
        // The second pass drops the presets the first one had to keep, where their new group has
        // been written since (two groups that swapped presets, for one).
        for last_pass in [false, true] {
            let mut again = Vec::new();
            for k in std::mem::take(&mut writes) {
                let (group, idx) = &order[k];
                let file = &files[k];
                let unchanged = self
                    .groups
                    .get(file)
                    .is_some_and(|s| !s.stale && s.presets.len() == idx.len() && s.presets.iter().zip(idx).all(|(a, &i)| presets.get(i) == Some(a)));
                if unchanged {
                    continue;
                }
                if self.skipped.contains(file) {
                    let message = format!(
                        "Couldn't save brush presets `{}`: {file} could not be read, so it was left unchanged",
                        if group.is_empty() { "(ungrouped)" } else { group }
                    );
                    if self.sync_warned.insert(message.clone()) {
                        self.warnings.push(message);
                    }
                    unsaved.insert(group.clone());
                    continue;
                }
                let retained = self.retained_presets(file, idx, presets, &unwritten);
                pending |= last_pass && !retained.is_empty();
                match self.write_group_retaining(file, group, idx, presets, retained) {
                    Ok((kept_any, merged)) => {
                        unwritten.written(idx, presets);
                        if let Some(rebuilt) = merged {
                            merged_groups.push((group.clone(), rebuilt));
                        }
                        if kept_any {
                            again.push(k);
                        }
                    }
                    Err(e) => {
                        // A full store clears up only when `recover_full_store` frees space (below);
                        // otherwise it stays full until the presets change.
                        let is_full = e.message.starts_with(STORE_FULL);
                        full |= is_full;
                        self.retry_wanted |= e.retry && !is_full;
                        pending = true;
                        unsaved.insert(group.clone());
                        let message = format!("Couldn't save brush presets `{}`: {}", if group.is_empty() { "(ungrouped)" } else { group }, e.message);
                        if self.sync_warned.insert(message.clone()) {
                            self.warnings.push(message);
                        }
                    }
                }
            }
            flush_merged_groups(&self.groups, presets, &mut order, &files, &mut unwritten, &mut merged_groups, &mut any_merged);
            writes = again;
        }
        // Any group that reappeared in the live library is no longer pending removal.
        for file in &files {
            self.pending_group_removals.remove(file);
        }
        // Groups that are gone, unless one of their presets moved to a group that isn't written. A
        // failed write elsewhere doesn't keep them: deleting a group only drops presets nothing
        // pending needs. When the store is full, the removal is what frees the space the pending
        // write needs, and a group stays while a preset not written yet still points to one of its
        // tips. A file whose presets moved to a group that failed to save (a renamed built-in group,
        // #17654) is kept with its tips, and the next sync tries again.
        let (kept, pending_tips) = if full {
            self.recover_full_store(presets, &order, &files, &mut merged_groups)
        } else {
            (HashSet::new(), self.unwritten_tips(presets, &order, &files))
        };
        flush_merged_groups(&self.groups, presets, &mut order, &files, &mut unwritten, &mut merged_groups, &mut any_merged);
        let mut gone: Vec<String> = Vec::new();
        for (f, g) in self.groups.iter().filter(|(f, _)| !files.contains(f)) {
            if g.presets.iter().any(|p| unwritten.holds_name(&p.name)) {
                pending = true;
            }
            let removable = if full {
                !g.presets.iter().any(|p| kept.contains(&p.name.to_ascii_lowercase())) && !g.tips.iter().any(|t| pending_tips.contains(t))
            } else {
                !g.presets.iter().any(|p| unwritten.holds_name(&p.name))
            };
            if removable && !g.presets.iter().any(|p| unsaved.contains(p.group.as_str())) {
                gone.push(f.clone());
            }
        }
        let saw_group_conflict = self.remove_gone_groups(gone, full, &mut pending);
        // Tips nothing references any more. The tips of a group write that failed stay for the
        // retry, also when the store is full: the retry needs the same tips, so deleting them frees
        // nothing it can use. They are dropped once everything is saved.
        if !pending {
            self.fresh_tips.clear();
        }
        let used: HashSet<&String> = self.groups.values().flat_map(|g| g.tips.iter()).collect();
        let unused: Vec<String> =
            self.tips.keys().filter(|h| !used.contains(h) && !pending_tips.contains(*h) && !self.fresh_tips.contains(*h)).cloned().collect();
        if !unused.is_empty() && !saw_group_conflict {
            let expected_groups: HashMap<String, RecordHash> = self.groups.iter().filter_map(|(name, synced)| synced.hash.map(|h| (name.clone(), h))).collect();
            let tip_files: Vec<String> = unused.iter().map(|h| tip_file(h)).collect();
            match self.backend.remove_tips_if_groups_unchanged(&expected_groups, &tip_files) {
                Ok(Some(results)) => {
                    for (h, res) in unused.into_iter().zip(results) {
                        match res {
                            Ok(()) => {
                                self.tips.remove(&h);
                                self.retry_wanted |= full;
                            }
                            Err(e) => self.warnings.push(format!("Couldn't delete brush tip: {e}")),
                        }
                    }
                }
                Ok(None) => {}
                Err(e) => self.warnings.push(format!("Couldn't delete brush tip: {e}")),
            }
        }
        if any_merged {
            want = IndexFile::for_library(presets, files);
        }
        want.groups.retain(|file| self.groups.contains_key(file));
        if !self.sync_index(want, presets) {
            pending = true;
        }
        if !pending {
            self.sync_warned.clear();
        }
        !pending
    }

    fn remove_gone_groups(&mut self, gone: Vec<String>, full: bool, pending: &mut bool) -> bool {
        let mut saw_group_conflict = false;
        for f in gone {
            let expected_hash = self.groups.get(&f).and_then(|g| g.hash);
            match self.backend.compare_and_remove(&f, expected_hash, MAX_GROUP_BYTES) {
                Ok(()) => {
                    drop(self.groups.remove(&f));
                    self.pending_group_removals.remove(&f);
                    // The space it held may let the pending write fit.
                    self.retry_wanted |= full;
                }
                Err(CasError::Stale(_)) => {
                    // Another session updated this group file; preserve it and its tips, keep the
                    // removal pending so a reload reconciles the local deletion, and warn once.
                    saw_group_conflict = true;
                    *pending = true;
                    if let Some(synced) = self.groups.get(&f) {
                        self.pending_group_removals.insert(f.clone(), (synced.base_file.group.clone(), synced.presets.clone()));
                    }
                    let message = format!("Couldn't delete brush presets file `{f}`: changed concurrently in another session");
                    if self.sync_warned.insert(message.clone()) {
                        self.warnings.push(message);
                    }
                }
                Err(CasError::Failed(e)) => {
                    *pending = true;
                    self.retry_wanted = true;
                    if let Some(synced) = self.groups.get(&f) {
                        self.pending_group_removals.insert(f.clone(), (synced.base_file.group.clone(), synced.presets.clone()));
                    }
                    self.warnings.push(format!("Couldn't delete brush presets file: {e}"));
                }
            }
        }
        saw_group_conflict
    }

    /// Compare-and-swap `index.json`, three-way merging with another session's index when stale.
    /// Returns `false` when the index could not be committed and should be retried.
    fn sync_index(&mut self, want: IndexFile, presets: &mut std::sync::Arc<Vec<BrushPreset>>) -> bool {
        let same = self.index.as_ref().is_some_and(|i| {
            i.groups == want.groups && i.hidden_builtins == want.hidden_builtins && i.order == want.order && i.entry_order == want.entry_order
        });
        if same {
            return true;
        }
        let empty = want.groups.is_empty() && want.hidden_builtins.is_empty() && want.order.is_empty();
        if empty && self.index.is_none() && self.index_hash.is_none() {
            self.index = Some(want);
            return true;
        }
        let base_index = self.index.clone().unwrap_or_default();
        let local_index = want;
        let mut candidate = local_index.clone();
        let mut expected_hash = self.index_hash;
        let mut merged_from_remote = false;
        let mut committed = None;
        for _ in 0..MAX_CAS_ATTEMPTS {
            let bytes = match candidate.encode() {
                Ok(b) => b,
                Err(e) => {
                    self.warnings.push(format!("Couldn't save the brush preset index: {e}"));
                    return false;
                }
            };
            match self.backend.compare_and_swap(INDEX_FILE, expected_hash, MAX_INDEX_BYTES, &bytes) {
                Ok(()) => {
                    committed = Some((candidate, record_hash(&bytes)));
                    break;
                }
                Err(CasError::Failed(e)) => {
                    self.warnings.push(format!("Couldn't save the brush preset index: {e}"));
                    self.retry_wanted = true;
                    return false;
                }
                Err(CasError::Stale(remote_bytes)) => {
                    let remote_ix = match &remote_bytes {
                        Some(rb) => match serde_json::from_slice::<IndexFile>(rb) {
                            Ok(ix) => ix,
                            Err(e) => {
                                self.warnings.push(format!("Couldn't save the brush preset index: {INDEX_FILE} changed and could not be read: {e}"));
                                return false;
                            }
                        },
                        None => IndexFile::default(),
                    };
                    candidate = merge::merge_index(&base_index, &local_index, &remote_ix);
                    expected_hash = remote_bytes.as_deref().map(record_hash);
                    merged_from_remote = true;
                }
            }
        }
        let Some((saved_ix, new_hash)) = committed else {
            self.warnings.push(format!("Couldn't save the brush preset index: {INDEX_FILE} changed concurrently in another session"));
            self.retry_wanted = true;
            return false;
        };
        if merged_from_remote {
            self.reconcile_index_merge(&saved_ix, presets);
        }
        self.index = Some(saved_ix);
        self.index_hash = Some(new_hash);
        true
    }

    /// Reconcile the live brush library with a remotely merged [`IndexFile`]: hide newly hidden
    /// built-ins, restore unhidden built-ins, load any newly listed remote groups, and apply the
    /// merged group/entry order so subsequent local edits do not overwrite remote index changes.
    fn reconcile_index_merge(&mut self, saved_ix: &IndexFile, presets: &mut Arc<Vec<BrushPreset>>) {
        let hidden: HashSet<String> = saved_ix.hidden_builtins.iter().map(|h| h.to_ascii_lowercase()).collect();
        if presets.iter().any(|p| p.builtin && hidden.contains(&p.name.to_ascii_lowercase())) {
            Arc::make_mut(presets).retain(|p| !(p.builtin && hidden.contains(&p.name.to_ascii_lowercase())));
        }
        let missing_builtins: Vec<BrushPreset> = photocraft_paint::presets::builtin_shared()
            .iter()
            .filter(|b| !hidden.contains(&b.name.to_ascii_lowercase()) && !presets.iter().any(|p| p.name.eq_ignore_ascii_case(&b.name)))
            .cloned()
            .collect();
        if !missing_builtins.is_empty() {
            Arc::make_mut(presets).extend(missing_builtins);
        }
        for file in &saved_ix.groups {
            if self.groups.contains_key(file) || self.skipped.contains(file) {
                continue;
            }
            let bytes = match self.backend.read(file, MAX_GROUP_BYTES) {
                Ok(b) => b,
                Err(e) => {
                    self.warnings.push(format!("brush presets: {file} skipped: {e}"));
                    self.skipped.insert(file.clone());
                    continue;
                }
            };
            let gf = match merge::parse_group_file(&bytes) {
                Ok(gf) => gf,
                Err(e) => {
                    self.warnings.push(format!("brush presets: {file} skipped: {e}"));
                    self.skipped.insert(file.clone());
                    continue;
                }
            };
            let group = if gf.current_names { gf.group.clone() } else { photocraft_paint::presets::current_group(&gf.group).to_string() };
            match self.try_decode_merged_group(&gf, &group) {
                Ok(decoded) => {
                    for (h, sz) in decoded.discovered_tips {
                        self.tips.insert(h, sz);
                    }
                    let loaded_presets = decoded.presets.clone();
                    self.groups.insert(
                        file.clone(),
                        Synced {
                            presets: decoded.presets,
                            tips: decoded.hashes,
                            bytes: bytes.len() as u64,
                            stale: false,
                            hash: Some(record_hash(&bytes)),
                            base_file: gf,
                        },
                    );
                    if !presets.iter().any(|p| !p.builtin && group_file_name(&p.group) == *file) {
                        Arc::make_mut(presets).extend(loaded_presets);
                    }
                }
                Err(e) => {
                    self.warnings.push(format!("brush presets: {file} skipped: {}", e.message));
                    self.skipped.insert(file.clone());
                }
            }
        }
        let builtin_pos: HashMap<&str, usize> = builtin_names().iter().enumerate().map(|(i, n)| (n.as_str(), i)).collect();
        let group_pos: HashMap<&str, usize> = saved_ix.groups.iter().enumerate().map(|(i, f)| (f.as_str(), i)).collect();
        let group_key = |p: &BrushPreset| -> (usize, usize) {
            if p.builtin {
                (0, builtin_pos.get(p.name.as_str()).copied().unwrap_or(usize::MAX))
            } else {
                (1, group_pos.get(group_file_name(&p.group).as_str()).copied().unwrap_or(usize::MAX))
            }
        };
        if !presets.iter().map(group_key).is_sorted() {
            Arc::make_mut(presets).sort_by_key(group_key);
        }
        if !saved_ix.entry_order.is_empty() {
            restore_entry_order(presets, &saved_ix.order, &saved_ix.entry_order);
        } else if !saved_ix.order.is_empty() {
            let pos: HashMap<String, usize> = saved_ix.order.iter().enumerate().map(|(i, n)| (n.to_lowercase(), i)).collect();
            let key = |p: &BrushPreset| pos.get(&p.name.to_lowercase()).copied().unwrap_or(usize::MAX);
            if !presets.iter().map(key).is_sorted() {
                Arc::make_mut(presets).sort_by_key(key);
            }
        }
    }

    /// Write one tip file (`others` bytes are already used by the rest of the store).
    fn put_tip(&mut self, h: &str, t: &GrayTile, others: u64, new_bytes: &mut u64, name: &str) -> Result<(), WriteError> {
        let bytes = encode_tip(t);
        if bytes.is_empty() || bytes.len() as u64 > MAX_TIP_BYTES {
            return Err(WriteError::permanent(format!("the tip of `{name}` is too large to save")));
        }
        *new_bytes += bytes.len() as u64;
        if others + *new_bytes > MAX_STORE_BYTES {
            return Err(format!("{STORE_FULL} ({} MB limit)", MAX_STORE_BYTES >> 20).into());
        }
        self.backend.write(&tip_file(h), &bytes)?;
        self.tips.insert(h.to_string(), bytes.len() as u64);
        self.fresh_tips.insert(h.to_string());
        Ok(())
    }

    /// The presets `file` must keep although its group no longer has them: a preset of that name is
    /// in a group that isn't written, so this may be its only saved copy. With their positions.
    fn retained_presets(&self, file: &str, idx: &[usize], presets: &[BrushPreset], unwritten: &Unwritten) -> Vec<(usize, BrushPreset)> {
        let Some(old) = self.groups.get(file).filter(|_| !unwritten.names.is_empty()) else { return Vec::new() };
        let names: HashSet<String> = idx.iter().filter_map(|&i| presets.get(i)).map(|p| p.name.to_ascii_lowercase()).collect();
        old.presets
            .iter()
            .enumerate()
            .filter(|(_, p)| unwritten.holds_name(&p.name) && !names.contains(&p.name.to_ascii_lowercase()))
            .map(|(at, p)| (at, p.clone()))
            .collect()
    }

    /// [`Self::write_group`] for a group's presets (`idx`) plus the `retained` ones. Writes nothing
    /// when the file already holds exactly that. Returns `(kept_any, merged_presets)`.
    fn write_group_retaining(
        &mut self,
        file: &str,
        group: &str,
        idx: &[usize],
        presets: &mut Arc<Vec<BrushPreset>>,
        mut retained: Vec<(usize, BrushPreset)>,
    ) -> Result<(bool, Option<Vec<BrushPreset>>), WriteError> {
        let kept_any = !retained.is_empty();
        if kept_any {
            let current: Vec<&BrushPreset> = idx.iter().filter_map(|&i| presets.get(i)).collect();
            let want = with_retained(current, retained.iter().map(|(at, p)| (*at, p)));
            if want.len() > MAX_PRESETS_PER_GROUP {
                return Err(WriteError::permanent(format!("{} presets (limit {MAX_PRESETS_PER_GROUP})", want.len())));
            }
            if self.groups.get(file).is_some_and(|s| !s.stale && s.presets.iter().eq(want.iter().copied())) {
                return Ok((true, None));
            }
        }
        let retained_names: HashSet<String> = retained.iter().map(|(_, p)| p.name.to_ascii_lowercase()).collect();
        let current: Vec<&mut BrushPreset> = Arc::make_mut(presets).iter_mut().filter(|p| !p.builtin && p.group == *group).collect();
        let mut items = with_retained(current, retained.iter_mut().map(|(at, p)| (*at, p)));
        let merged = self.write_group(file, group, &mut items)?.map(|mut rebuilt| {
            if kept_any {
                rebuilt.retain(|p| !retained_names.contains(&p.name.to_ascii_lowercase()));
            }
            rebuilt
        });
        Ok((kept_any, merged))
    }

    /// The stored tips of the presets in groups whose file isn't up to date: they stay on disk
    /// even when no group file references them any more.
    fn unwritten_tips(&self, presets: &[BrushPreset], order: &[(String, Vec<usize>)], files: &[String]) -> HashSet<String> {
        let mut pending_tips = HashSet::new();
        for (k, (_, idx)) in order.iter().enumerate() {
            let written = self
                .groups
                .get(&files[k])
                .is_some_and(|s| !s.stale && s.presets.len() == idx.len() && s.presets.iter().zip(idx).all(|(a, &i)| presets.get(i) == Some(a)));
            if written {
                continue;
            }
            for p in idx.iter().filter_map(|&i| presets.get(i)) {
                for bm in bitmaps(&p.brush).into_iter().flatten() {
                    if let Bitmap::Stored(r) = bm {
                        pending_tips.insert(r.key.clone());
                    }
                }
            }
        }
        pending_tips
    }

    /// Reclaim space only from deletion-only groups. Returns the lowercased names of all user presets
    /// (written or not, so callers stay conservative) and the tips still needed by unwritten groups.
    fn recover_full_store(
        &mut self,
        presets: &mut Arc<Vec<BrushPreset>>,
        order: &[(String, Vec<usize>)],
        files: &[String],
        merged_groups: &mut Vec<(String, Vec<BrushPreset>)>,
    ) -> (HashSet<String>, HashSet<String>) {
        let kept = presets.iter().filter(|p| !p.builtin).map(|p| p.name.to_ascii_lowercase()).collect::<HashSet<_>>();
        let pending_tips = self.unwritten_tips(presets, order, files);
        for (k, (group, idx)) in order.iter().enumerate() {
            let file = &files[k];
            let safe = self.groups.get(file).is_some_and(|old| {
                if old.stale || idx.len() >= old.presets.len() {
                    return false;
                }
                let mut retained = idx.iter().peekable();
                for preset in &old.presets {
                    if retained.peek().is_some_and(|&&i| &presets[i] == preset) {
                        retained.next();
                    } else if kept.contains(&preset.name.to_ascii_lowercase()) {
                        // A preset with this name still exists. It may have been moved or
                        // changed, so keep the old group until the new copy is saved.
                        return false;
                    }
                }
                if retained.peek().is_some() {
                    return false;
                }
                // A pending tip still referenced by this replacement stays on disk.
                let retained_tips: HashSet<&str> = idx
                    .iter()
                    .filter_map(|&i| presets.get(i))
                    .flat_map(|p| bitmaps(&p.brush).into_iter().flatten())
                    .filter_map(|bitmap| match bitmap {
                        Bitmap::Stored(tip) => Some(tip.key.as_str()),
                        _ => None,
                    })
                    .collect();
                !old.tips.iter().any(|tip| pending_tips.contains(tip) && !retained_tips.contains(tip.as_str()))
            });
            if !safe {
                continue;
            }
            let mut items: Vec<_> = std::sync::Arc::make_mut(presets).iter_mut().filter(|p| !p.builtin && p.group == *group).collect();
            match self.write_group(file, group, &mut items) {
                // The rewrite dropped presets, so the pending write may fit now: try again.
                Ok(merged) => {
                    if let Some(rebuilt) = merged {
                        merged_groups.push((group.clone(), rebuilt));
                    }
                    self.retry_wanted = true;
                }
                Err(e) => {
                    let message = format!("Couldn't save brush presets `{group}`: {}", e.message);
                    if self.sync_warned.insert(message.clone()) {
                        self.warnings.push(message);
                    }
                }
            }
        }
        (kept, pending_tips)
    }

    /// Write a group file (and any tip or preview file it needs that isn't on disk yet). Once it
    /// is written, the presets' bitmaps become stored tiles without their full bitmaps; on an
    /// error the presets are left unchanged. Returns `Some(merged_presets)` when a stale conflict
    /// was merged from another session so the caller can reconcile its live library.
    fn write_group(&mut self, file: &str, group: &str, items: &mut [&mut BrushPreset]) -> Result<Option<Vec<BrushPreset>>, WriteError> {
        // `open` skips a group file whose name is longer, so the presets would vanish on restart.
        if group.len() > MAX_GROUP_NAME_BYTES {
            return Err(WriteError::permanent(format!("group name of {} bytes (limit {MAX_GROUP_NAME_BYTES})", group.len())));
        }
        let others: u64 = self.groups.iter().filter(|(f, _)| f.as_str() != file).map(|(_, g)| g.bytes).sum::<u64>() + self.tips.values().sum::<u64>();
        let mut stored = Vec::with_capacity(items.len());
        let mut tiles = Vec::with_capacity(items.len());
        let mut hashes = Vec::new();
        let mut infos = BTreeMap::new();
        let mut new_bytes = 0u64;
        for p in items.iter_mut() {
            let mut refs: [Option<StoredTile>; 3] = [None, None, None];
            for (slot, bm) in refs.iter_mut().zip(bitmaps(&p.brush)) {
                let tile = match bm {
                    None => continue,
                    Some(Bitmap::Full(t)) => {
                        if !t.is_valid() {
                            return Err(WriteError::permanent(format!("preset `{}` has an invalid tip", p.name)));
                        }
                        let h = tip_hash(t);
                        if !self.tips.contains_key(&h) {
                            self.put_tip(&h, t, others, &mut new_bytes, &p.name)?;
                        }
                        StoredTile { key: h, width: t.width, height: t.height, preview: Arc::new(t.preview(PREVIEW_SIDE)), full: None }
                    }
                    Some(Bitmap::Stored(r)) => {
                        if !self.tips.contains_key(&r.key) {
                            return Err(WriteError::permanent(format!("the tip of `{}` is missing from the preset store", p.name)));
                        }
                        StoredTile { full: None, ..r.clone() }
                    }
                };
                let ph = tip_hash(&tile.preview);
                if !self.tips.contains_key(&ph) {
                    self.put_tip(&ph, &tile.preview, others, &mut new_bytes, &p.name)?;
                }
                hashes.push(tile.key.clone());
                hashes.push(ph.clone());
                infos.insert(tile.key.clone(), TipInfo { width: tile.width, height: tile.height, preview: ph });
                *slot = Some(tile);
            }
            let key = |r: &Option<StoredTile>| r.as_ref().map(|t| t.key.clone());
            let tips = TipRefs { tip: key(&refs[0]), dual_tip: key(&refs[1]), texture: key(&refs[2]) };
            stored.push(StoredPreset {
                name: p.name.clone(),
                brush: settings_only(&mut p.brush),
                tips,
                folder: p.folder.clone(),
                captures: p.captures.clone(),
            });
            tiles.push(refs);
        }
        let local_file = GroupFile { format: GROUP_FORMAT.into(), version: 1, group: group.to_string(), presets: stored, tips: infos, current_names: true };
        let base_file = self.groups.get(file).map(|s| s.base_file.clone()).unwrap_or_else(|| GroupFile {
            format: GROUP_FORMAT.into(),
            version: 1,
            group: group.to_string(),
            presets: Vec::new(),
            tips: BTreeMap::new(),
            current_names: true,
        });
        let mut candidate = local_file.clone();
        let mut expected_hash = self.groups.get(file).and_then(|s| s.hash);
        let mut merged_from_remote = false;
        let mut committed = None;
        for _ in 0..MAX_CAS_ATTEMPTS {
            if candidate.presets.len() > MAX_PRESETS_PER_GROUP {
                return Err(WriteError::permanent(format!("{} presets (limit {MAX_PRESETS_PER_GROUP})", candidate.presets.len())));
            }
            let bytes = serde_json::to_vec(&candidate).map_err(|e| WriteError::permanent(e.to_string()))?;
            if bytes.len() as u64 > MAX_GROUP_BYTES {
                return Err(WriteError::permanent(format!("the group is too large to save ({} MB limit)", MAX_GROUP_BYTES >> 20)));
            }
            if others + new_bytes + bytes.len() as u64 > MAX_STORE_BYTES {
                return Err(format!("{STORE_FULL} ({} MB limit)", MAX_STORE_BYTES >> 20).into());
            }
            // Validate that every merged preset and its referenced tips can be reconstructed
            // BEFORE committing via CAS, so an unreadable remote tip never installs a shortened
            // live list or overwrites the remote record.
            let pre_decoded = if merged_from_remote { Some(self.try_decode_merged_group(&candidate, group)?) } else { None };
            match self.backend.compare_and_swap(file, expected_hash, MAX_GROUP_BYTES, &bytes) {
                Ok(()) => {
                    committed = Some((bytes.len() as u64, record_hash(&bytes), candidate, pre_decoded));
                    break;
                }
                Err(CasError::Failed(e)) => return Err(e.into()),
                Err(CasError::Stale(remote_bytes)) => {
                    let remote_gf = match &remote_bytes {
                        Some(rb) => merge::parse_group_file(rb).map_err(WriteError::permanent)?,
                        None => GroupFile {
                            format: GROUP_FORMAT.into(),
                            version: 1,
                            group: group.to_string(),
                            presets: Vec::new(),
                            tips: BTreeMap::new(),
                            current_names: true,
                        },
                    };
                    candidate = merge::merge_group(&base_file, &local_file, &remote_gf);
                    expected_hash = remote_bytes.as_deref().map(record_hash);
                    merged_from_remote = true;
                }
            }
        }
        let Some((written_len, written_hash, saved_gf, pre_decoded)) = committed else {
            return Err(format!("{file} changed concurrently in another session").into());
        };
        for (p, refs) in items.iter_mut().zip(tiles) {
            set_stored(&mut p.brush, refs);
        }
        for h in &hashes {
            self.fresh_tips.remove(h);
        }
        let (presets, merged_return) = if let Some(decoded) = pre_decoded {
            for (h, sz) in decoded.discovered_tips {
                self.tips.insert(h, sz);
            }
            hashes = decoded.hashes;
            (decoded.presets.clone(), Some(decoded.presets))
        } else {
            (items.iter().map(|p| (**p).clone()).collect(), None)
        };
        self.groups.insert(file.to_string(), Synced { presets, tips: hashes, bytes: written_len, stale: false, hash: Some(written_hash), base_file: saved_gf });
        Ok(merged_return)
    }

    /// Reconstruct every preset in a merged [`GroupFile`] without mutating `self`. Fails if any
    /// preset's referenced tip or preview cannot be read or decoded, so callers never commit a
    /// merged group they cannot represent in the live library.
    fn try_decode_merged_group(&self, gf: &GroupFile, group: &str) -> Result<DecodedMergedGroup, WriteError> {
        let mut tip_sizes = self.tips.clone();
        if let Ok(listed) = self.backend.list() {
            let prefix = format!("{TIPS_DIR}/");
            let suffix = format!(".{TIP_EXT}");
            for (n, sz) in listed {
                if let Some(h) = n.strip_prefix(&prefix).and_then(|s| s.strip_suffix(&suffix)) {
                    tip_sizes.insert(h.to_string(), sz);
                }
            }
        }
        let wanted: Vec<String> = {
            let mut seen = HashSet::new();
            gf.presets.iter().flat_map(|p| p.tips.hashes()).filter(|h| seen.insert(h.as_str())).cloned().collect()
        };
        let info: HashMap<String, TipInfo> = gf.tips.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        let mut decode_warnings = Vec::new();
        let (tiles, _) = load_tiles(self.backend.as_ref(), &wanted, &tip_sizes, &info, &mut decode_warnings);
        let mut items = Vec::with_capacity(gf.presets.len());
        let mut hashes = Vec::new();
        let mut discovered_tips = Vec::new();
        for sp in &gf.presets {
            let Some(brush) = join_tips(sp.brush.clone(), &sp.tips, &tiles) else {
                let detail = decode_warnings.into_iter().next().unwrap_or_else(|| "missing or unreadable tip".into());
                return Err(format!("merged preset `{}` could not be loaded ({detail})", sp.name).into());
            };
            for h in sp.tips.hashes() {
                hashes.push(h.clone());
                if let Some(sz) = tip_sizes.get(h) {
                    discovered_tips.push((h.clone(), *sz));
                }
                if let Some(i) = info.get(h).filter(|i| tip_sizes.contains_key(&i.preview)) {
                    hashes.push(i.preview.clone());
                    if let Some(sz) = tip_sizes.get(&i.preview) {
                        discovered_tips.push((i.preview.clone(), *sz));
                    }
                }
            }
            items.push(BrushPreset {
                name: sp.name.clone(),
                brush,
                builtin: false,
                group: group.to_string(),
                folder: sanitize_folder(sp.folder.clone()),
                captures: sp.captures.clone(),
            });
        }
        Ok(DecodedMergedGroup { presets: items, hashes, discovered_tips })
    }

    /// Write the pattern library's changes (see [`patterns`]).
    pub fn sync_patterns(&mut self, library: &mut crate::pattern_cmds::PatternLibrary) {
        let changed = self.patterns.pixels_rev != library.pixels_rev;
        let merged = patterns::sync(self.backend.as_ref(), &mut self.patterns, library, &mut self.warnings);
        let cache = self.pattern_cache.get_mut().unwrap_or_else(PoisonError::into_inner);
        if changed || merged || cache.as_ref().is_some_and(|p| !self.patterns.index.iter().any(|e| e.id == p.id)) {
            *cache = None;
        }
    }

    /// The full pixels of a stored pattern the library holds as a preview: the last one read is
    /// kept, so only switching patterns reads a file.
    pub fn load_pattern(&self, id: &str) -> Result<photocraft_doc::Pattern, String> {
        let mut cache = self.pattern_cache.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(p) = cache.as_ref().filter(|p| p.id == id) {
            return Ok(p.clone());
        }
        let entry = self.patterns.index.iter().find(|e| e.id == id).ok_or_else(|| format!("pattern {id} is not in the preset store"))?;
        let p = patterns::load_full(self.backend.as_ref(), entry)?;
        *cache = Some(p.clone());
        Ok(p)
    }

    /// Write the Actions list when `rev` differs from the last load or write.
    /// An oversized list is warned once and not retried. An I/O error is warned and retried
    /// on the next command.
    pub fn sync_actions(&mut self, list: &mut ActionList) {
        let rev = list.revision();
        if self.actions_rev == rev {
            return;
        }
        if self.actions_skipped {
            self.warnings.push(format!("Couldn't save actions: {ACTIONS_FILE} could not be read, so it was left unchanged"));
            self.actions_rev = rev;
            return;
        }
        let local_file = list.to_file();
        let mut candidate = local_file.clone();
        let mut expected_hash = self.actions_hash;
        let mut merged_from_remote = false;
        let mut committed = None;
        for _ in 0..MAX_CAS_ATTEMPTS {
            let bytes = match candidate.to_json() {
                Ok(text) => text.into_bytes(),
                Err(e) => {
                    self.warnings.push(format!("Couldn't save actions: {e}"));
                    self.actions_rev = rev;
                    return;
                }
            };
            if bytes.len() as u64 > MAX_ACTIONS_BYTES {
                self.warnings.push(format!("actions: the action list is too large to save ({} MB limit)", MAX_ACTIONS_BYTES >> 20));
                self.actions_rev = rev;
                return;
            }
            match self.backend.compare_and_swap(ACTIONS_FILE, expected_hash, MAX_ACTIONS_BYTES, &bytes) {
                Ok(()) => {
                    committed = Some((candidate, record_hash(&bytes)));
                    break;
                }
                Err(CasError::Failed(e)) => {
                    self.warnings.push(format!("Couldn't save actions: {e}"));
                    return;
                }
                Err(CasError::Stale(remote_bytes)) => {
                    let remote_file = match &remote_bytes {
                        Some(rb) => {
                            let text = match std::str::from_utf8(rb) {
                                Ok(t) => t,
                                Err(e) => {
                                    self.warnings.push(format!("Couldn't save actions: {ACTIONS_FILE} changed and could not be read: {e}"));
                                    return;
                                }
                            };
                            match ActionsFile::from_json(text) {
                                Ok(file) => file,
                                Err(e) => {
                                    self.warnings.push(format!("Couldn't save actions: {ACTIONS_FILE} changed and could not be read: {e}"));
                                    return;
                                }
                            }
                        }
                        None => ActionsFile::new(Vec::new(), Vec::new()),
                    };
                    candidate = merge::merge_actions(&self.actions_base, &local_file, &remote_file);
                    expected_hash = remote_bytes.as_deref().map(record_hash);
                    merged_from_remote = true;
                }
            }
        }
        let Some((saved_file, new_hash)) = committed else {
            self.warnings.push(format!("Couldn't save actions: {ACTIONS_FILE} changed concurrently in another session"));
            return;
        };
        if merged_from_remote {
            let (mut merged_list, merged_meta) = ActionList::load(saved_file.clone());
            crate::actions_cmds::name_id_calls(&mut merged_list, &merged_meta.id_rows);
            list.replace(merged_list);
        }
        self.actions_hash = Some(new_hash);
        self.actions_base = saved_file;
        self.actions_rev = list.revision();
    }
}

/// Drops the remembered folder state (`collapsedActionSets`) of sets the Actions list no longer has, once both the
/// preferences and the stored list are loaded: at attach, and again by frontends that load the preferences after
/// attaching the store. A list that failed to load is not the library, so nothing is dropped then.
pub fn prune_missing_action_set_preferences(s: &mut Session) {
    if s.preset_store().is_none_or(PresetStore::actions_load_failed) {
        return;
    }
    let names = crate::actions_edit_cmds::set_names(s);
    if s.prefs().collapsed_action_sets.keys().any(|name| !names.contains(name)) {
        s.prefs.edit(|prefs| prefs.collapsed_action_sets.retain(|name, _| names.contains(name)));
    }
}

fn builtin_names() -> &'static [String] {
    static NAMES: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    NAMES.get_or_init(|| photocraft_paint::presets::builtin_shared().iter().map(|p| p.name.clone()).collect())
}

impl PresetStoreExt for Session {
    fn preset_store(&self) -> Option<&PresetStore> {
        self.slot::<Option<PresetStore>>().ok()?.as_ref()
    }
    fn preset_store_mut(&mut self) -> Option<&mut PresetStore> {
        self.slot_mut::<Option<PresetStore>>().ok()?.as_mut()
    }
    fn brush_presets_changed(&mut self) {
        self.tools.presets_rev += 1;
    }

    fn attach_preset_store(&mut self, opened: Opened) -> Vec<String> {
        // A session made before the store's crate was installed has nowhere to keep it.
        if let Err(error) = self.slot::<Option<PresetStore>>() {
            return vec![format!("the preset store was not attached: {error}")];
        }
        let Opened { store, presets, hidden_builtins, order, mut warnings, actions: disk, action_ids, patterns } = opened;
        let builtins = crate::pattern_cmds::builtin();
        let mut by_id: HashMap<String, usize> = HashMap::new();
        for (i, q) in self.patterns.items.iter().enumerate() {
            by_id.entry(q.id.clone()).or_insert(i);
        }
        for l in patterns {
            let id = l.pattern.id.clone();
            match by_id.get(&id).map(|&i| &mut self.patterns.items[i]) {
                Some(q) if crate::pattern_cmds::is_pristine_builtin(q, &builtins) => {
                    *q = l.pattern;
                    if let Some(size) = l.full {
                        self.patterns.stored.insert(id, size);
                    }
                }
                Some(q) => {
                    if q.surface != l.pattern.surface {
                        self.patterns.pixels_rev += 1;
                    }
                }
                None => {
                    by_id.insert(id.clone(), self.patterns.items.len());
                    if let Some(size) = l.full {
                        self.patterns.stored.insert(id, size);
                    }
                    self.patterns.items.push(l.pattern);
                }
            }
        }
        // The list stays shared (`make_mut` is taken at the first write) when the store changes nothing.
        // A user may have selected a brush while the store was loading. Capture the live tip
        // after copy-on-write so its source follows the entry through the merge and sort.
        let mut live_source = self.tools.current_preset.as_ref().filter(|_| self.tools.pending_preset_entry.is_none()).and_then(|name| {
            Arc::make_mut(&mut *self.tools.presets)
                .iter()
                .filter(|p| p.name.eq_ignore_ascii_case(name))
                .nth(self.tools.current_preset_occurrence)
                .map(|p| p.brush.tip.source())
        });
        // The presets set aside for the other tools and the ones the shell follows go through the merge the same way. The
        // shell follows the presets whose names the store adds or hides too, so a selection it holds by name and occurrence
        // stays on its preset.
        let hidden: HashSet<String> = hidden_builtins.iter().map(|h| h.to_ascii_lowercase()).collect();
        let changed: HashSet<String> = presets.iter().map(|p| p.name.to_ascii_lowercase()).chain(hidden.iter().cloned()).collect();
        crate::brush_preset_cmds::follow_named(self, &changed);
        let mut noted_sources = crate::brush_preset_cmds::noted_sources(self);
        let hide = |p: &BrushPreset| p.builtin && hidden.contains(&p.name.to_ascii_lowercase());
        if self.tools.presets.iter().any(hide) {
            std::sync::Arc::make_mut(&mut *self.tools.presets).retain(|p| !hide(p));
        }
        // Only disk entries and regenerated factory entries have a saved panel rank.
        let entry_order = store.index.as_ref().map(|index| index.entry_order.as_slice()).unwrap_or_default();
        let live_entries: Vec<_> = if !entry_order.is_empty() && self.tools.presets.iter().any(|p| !p.builtin) {
            Arc::make_mut(&mut *self.tools.presets).extract_if(.., |p| !p.builtin).collect()
        } else {
            Vec::new()
        };
        let kept_factory: HashSet<_> = entry_order.iter().filter(|(_, group)| group.is_none()).map(|(name, _)| name.as_str()).collect();
        // Name -> first index, kept current as presets are added (a scan per preset is quadratic).
        let mut by_name: HashMap<String, usize> = HashMap::new();
        for (i, x) in self.tools.presets.iter().enumerate() {
            by_name.entry(x.name.to_ascii_lowercase()).or_insert(i);
        }
        for p in presets {
            match by_name.get(&p.name.to_ascii_lowercase()) {
                Some(&i) if self.tools.presets[i].builtin && !kept_factory.contains(p.name.to_ascii_lowercase().as_str()) && self.tools.presets[i] != p => {
                    // The saved version of a default brush takes its place, also for what was picked from it.
                    let lib = std::sync::Arc::make_mut(&mut *self.tools.presets);
                    let (old, new) = (lib[i].brush.tip.source(), p.brush.tip.source());
                    noted_sources.iter_mut().chain([&mut live_source]).filter(|s| **s == Some(old)).for_each(|s| *s = Some(new));
                    lib[i] = p
                }
                Some(_) if !p.builtin => {
                    // User presets may intentionally share a name. Preserve each saved entry;
                    // only a builtin is reconciled with its factory entry above.
                    std::sync::Arc::make_mut(&mut *self.tools.presets).push(p)
                }
                Some(_) => {}
                None => {
                    by_name.insert(p.name.to_ascii_lowercase(), self.tools.presets.len());
                    std::sync::Arc::make_mut(&mut *self.tools.presets).push(p);
                }
            }
        }
        // The saved panel order (stable: presets it doesn't name keep their order, at the end).
        if !entry_order.is_empty() {
            restore_entry_order(&mut self.tools.presets, &order, entry_order);
        } else if !order.is_empty() {
            let pos: HashMap<String, usize> = order.iter().enumerate().map(|(i, n)| (n.to_lowercase(), i)).collect();
            let key = |p: &BrushPreset| pos.get(&p.name.to_lowercase()).copied().unwrap_or(usize::MAX);
            if !self.tools.presets.iter().map(key).is_sorted() {
                std::sync::Arc::make_mut(&mut *self.tools.presets).sort_by_key(key);
            }
        }
        self.tools.resolve_pending_preset();
        if !live_entries.is_empty() {
            Arc::make_mut(&mut *self.tools.presets).extend(live_entries);
        }
        crate::brush_preset_cmds::follow_noted(self, noted_sources);
        if let Some(source) = live_source {
            let occurrence = self
                .tools
                .current_preset
                .as_ref()
                .and_then(|name| self.tools.presets.iter().filter(|p| p.name.eq_ignore_ascii_case(name)).position(|p| p.brush.tip.source() == source));
            if let Some(occurrence) = occurrence {
                self.tools.current_preset_occurrence = occurrence;
            } else {
                self.tools.current_preset = None;
                self.tools.current_preset_occurrence = 0;
            }
            self.tools.brush_changed();
        }
        if let Ok(slot) = self.slot_mut::<Option<PresetStore>>() {
            *slot = Some(store);
        }
        // Clear All, Reset or Replace before the store loaded made the session's list the whole
        // library: it keeps its undo and the ordinary sync writes it over the stored one.
        // Otherwise in-memory actions (created before the store finished loading) win on name and
        // disk-only names are appended. An empty session takes the disk list and does not rewrite
        // it, unless loading moved stored ids to names: that is written once.
        if std::mem::take(&mut self.actions_mut().replaced_before_attachment) {
            // The command replaced the action shortcuts too: the stored ids' keys have no action.
            name_id_shortcuts(self, &[]);
        } else if self.actions().list.actions().is_empty() && self.actions().list.sets().is_empty() {
            self.actions_mut().list.replace(disk);
            name_id_shortcuts(self, &action_ids);
            let rev = self.actions().list.revision();
            if let Some(st) = self.preset_store_mut() {
                st.actions_rev = rev;
            }
            if !action_ids.is_empty() {
                self.actions_mut().list.touch();
            }
        } else {
            name_id_shortcuts(self, &action_ids);
            let ActionsFile { actions, sets, .. } = disk.to_file();
            let list = &mut self.actions_mut().list;
            let live_count = list.actions().len();
            // An action the session already has (as many of one name and set as it holds) is left
            // out: the session's wins. Names may repeat (#26172), so they are counted per set.
            let mut held: HashMap<(String, Option<String>), usize> = HashMap::new();
            for a in list.actions() {
                *held.entry((a.name.clone(), a.set.clone())).or_default() += 1;
            }
            let keep: Vec<bool> = actions
                .iter()
                .map(|a| {
                    if a.name.trim().is_empty() {
                        return false;
                    }
                    match held.get_mut(&(a.name.clone(), a.set.clone())) {
                        Some(count) if *count > 0 => {
                            *count -= 1;
                            false
                        }
                        _ => true,
                    }
                })
                .collect();
            let kept = actions.into_iter().zip(&keep).filter(|(_, keep)| **keep).map(|(a, _)| a).collect();
            let sets = sets.iter().map(|set| set.trim()).filter(|set| !set.is_empty()).map(str::to_owned).collect();
            // Also marks the list changed: it differs from the file even when nothing was added.
            let merged = list.merge_file(ActionsFile::new(kept, sets), false, |_, _| {});
            if list.actions().len() > live_count {
                // Each disk action's row in the merged list; a left-out one has none.
                let mut added = merged.added.iter().copied();
                let disk_rows: Vec<_> = keep.iter().map(|&keep| if keep { added.next() } else { None }).collect();
                let live_rows: Vec<_> = (0..live_count).map(Some).collect();
                relocate_action_indices(list, &live_rows);
                relocate_action_indices(list, &disk_rows);
            }
        }
        warnings.extend(type_styles::write_kept_in_memory(self));
        prune_missing_action_set_preferences(self);
        self.brush_presets_changed();
        self.sync_preset_store();
        // A brush remembered from the previous run (or picked before the store loaded) may be
        // painting with previews; load the full tips now (a missing one keeps its preview).
        let mut brush = std::mem::take(&mut *self.tools.brush);
        let _ = self.load_brush_tips(&mut brush);
        *self.tools.brush = brush;
        if let Some(st) = self.preset_store_mut() {
            warnings.extend(st.take_warnings());
        }
        warnings
    }

    fn sync_preset_store(&mut self) {
        let rev = self.tools.presets_rev;
        // Out of its slot while it reads the session's presets, actions and patterns.
        let Some(mut st) = self.slot_mut::<Option<PresetStore>>().ok().and_then(Option::take) else { return };
        if st.synced_rev != Some(rev) && st.stuck_rev != Some(rev) {
            // A failed group write leaves the revision pending: the next command tries again, unless
            // the write cannot succeed for these presets; that waits for the next preset change.
            if st.sync(&mut self.tools.presets) {
                st.synced_rev = Some(rev);
            } else if !st.retry_wanted {
                st.stuck_rev = Some(rev);
            }
            if link_stored_tips(&st, &mut self.tools.brush) {
                // An embedded tip became a store reference: what the last-brush
                // persistence would write changed without a command touching the brush.
                self.tools.brush_changed();
            }
        }
        st.sync_actions(&mut self.actions_mut().list);
        st.sync_patterns(&mut self.patterns);
        if let Ok(slot) = self.slot_mut::<Option<PresetStore>>() {
            *slot = Some(st);
        }
    }

    fn load_brush_tips(&self, b: &mut BrushSettings) -> Result<(), String> {
        let load = |r: &mut StoredTile| -> Result<(), String> {
            if r.full.is_none() {
                let st = self.preset_store().ok_or_else(|| format!("brush tip {} is not available: no preset store is attached", r.key))?;
                r.full = Some(st.load_tile(r)?);
            }
            Ok(())
        };
        if let TipShape::Stored(r) = &mut *b.tip {
            load(r)?;
        }
        if let TipShape::Stored(r) = &mut b.dual_brush.tip {
            load(r)?;
        }
        if let Pattern::Stored(r) = &mut b.texture.pattern {
            load(r)?;
        }
        // A texture remembered by the id of its library pattern (see `remembered_settings`) is a placeholder
        // until the tile is made from the library. While the saved patterns are not loaded yet, the placeholder
        // stays, so the next call tries again. It also stays for a pattern whose file the library could not read
        // at the start, and comes back with it at a start that can. With the pattern deleted meanwhile, the
        // texture goes off: it would paint the placeholder, another pattern.
        if b.texture.pattern.is_placeholder()
            && let Some(id) = &b.texture.pattern_id
        {
            match self.patterns.items.iter().find(|p| p.id == *id) {
                Some(p) => {
                    if let Ok(p) = crate::pattern_cmds::full(self, p) {
                        b.texture.pattern = Pattern::Tile(crate::pattern_cmds::brush_tile(&p));
                    }
                }
                None if self.preset_store().is_some_and(|st| !st.patterns.unread(id)) => b.texture.enabled = false,
                None => {}
            }
        } else if matches!(b.texture.pattern, Pattern::Procedural { .. }) {
            // The brush's own generated pattern: an id next to it is one that an earlier build left behind.
            b.texture.pattern_id = None;
        }
        Ok(())
    }

    fn reload_presets_from_backend(&mut self, opened: Opened) -> Vec<String> {
        if let Err(error) = self.slot::<Option<PresetStore>>() {
            return vec![format!("the preset store was not reloaded: {error}")];
        }
        let Opened { mut store, presets, hidden_builtins, order, warnings, patterns, .. } = opened;
        let builtins = crate::pattern_cmds::builtin();
        let pending = self.preset_store().map(|prev| collect_pending_reload(self, prev, &builtins, &mut store)).unwrap_or_default();

        self.patterns = rebuild_reloaded_patterns(
            patterns,
            pending.unaccepted_patterns,
            &builtins,
            &mut store,
            self.patterns.pixels_rev,
            pending.prev_patterns_pixels_unsynced,
        );

        let mut hidden: HashSet<String> = hidden_builtins.iter().map(|h| h.to_ascii_lowercase()).collect();
        let has_pending_builtin_delta = !pending.locally_hidden_builtins.is_empty() || !pending.locally_restored_builtins.is_empty();
        hidden.extend(pending.locally_hidden_builtins);
        for name in &pending.locally_restored_builtins {
            hidden.remove(name);
        }
        let mut rebuilt: Vec<BrushPreset> =
            photocraft_paint::presets::builtin_shared().iter().filter(|p| !hidden.contains(&p.name.to_ascii_lowercase())).cloned().collect();
        let entry_order = store.index.as_ref().map(|index| index.entry_order.as_slice()).unwrap_or_default();
        let kept_factory: HashSet<_> = entry_order.iter().filter(|(_, group)| group.is_none()).map(|(name, _)| name.as_str()).collect();
        let mut by_name: HashMap<String, usize> = rebuilt.iter().enumerate().map(|(i, p)| (p.name.to_ascii_lowercase(), i)).collect();
        for p in presets {
            let lower = p.name.to_ascii_lowercase();
            match by_name.get(&lower).copied() {
                Some(i) if rebuilt[i].builtin && !kept_factory.contains(lower.as_str()) && rebuilt[i] != p => {
                    rebuilt[i] = p;
                }
                Some(_) if !p.builtin => rebuilt.push(p),
                Some(_) => {}
                None => {
                    by_name.insert(lower, rebuilt.len());
                    rebuilt.push(p);
                }
            }
        }
        let mut rebuilt_arc = Arc::new(rebuilt);
        apply_preset_order(&mut rebuilt_arc, &order, entry_order);
        let has_unaccepted_brushes = !pending.unaccepted_groups.is_empty();
        if has_unaccepted_brushes {
            let merged_unaccepted: Vec<(String, Vec<BrushPreset>, Option<String>)> = pending
                .unaccepted_groups
                .into_iter()
                .map(|pg| {
                    let remote_items: Vec<BrushPreset> = rebuilt_arc.iter().filter(|p| !p.builtin && p.group == pg.group).cloned().collect();
                    let merged = merge::merge_named_items(&pg.base_items, &pg.live_items, &remote_items, |p| p.name.to_ascii_lowercase());
                    (pg.group, merged, pg.insert_before)
                })
                .collect();
            apply_merged_groups_with_anchors(&mut rebuilt_arc, merged_unaccepted);
        }
        let has_unaccepted_order = pending.unaccepted_order.is_some();
        if let Some(pending_order) = pending.unaccepted_order {
            apply_preset_order(&mut rebuilt_arc, &pending_order.order, &pending_order.entry_order);
        }
        *self.tools.presets = rebuilt_arc;
        self.tools.presets_rev = self.tools.presets_rev.wrapping_add(1);
        self.tools.forget_missing_presets();
        if has_unaccepted_brushes || has_unaccepted_order || has_pending_builtin_delta || pending.prev_brushes_unsynced {
            store.synced_rev = None;
            if pending.prev_brushes_stuck && !pending.has_pending_group_removals {
                store.stuck_rev = Some(self.tools.presets_rev);
            }
        } else {
            store.synced_rev = Some(self.tools.presets_rev);
        }
        if let Ok(slot) = self.slot_mut::<Option<PresetStore>>() {
            *slot = Some(store);
        }
        warnings
    }
}

fn apply_preset_order(presets: &mut Arc<Vec<BrushPreset>>, order: &[String], entry_order: &[(String, Option<String>)]) {
    if !entry_order.is_empty() {
        restore_entry_order(presets, order, entry_order);
    } else if !order.is_empty() {
        let pos: HashMap<String, usize> = order.iter().enumerate().map(|(i, n)| (n.to_lowercase(), i)).collect();
        let key = |p: &BrushPreset| pos.get(&p.name.to_lowercase()).copied().unwrap_or(usize::MAX);
        if !presets.iter().map(key).is_sorted() {
            Arc::make_mut(presets).sort_by_key(key);
        }
    }
}

struct PendingOrder {
    order: Vec<String>,
    entry_order: Vec<(String, Option<String>)>,
}

struct PendingPattern {
    pattern: photocraft_doc::Pattern,
    stored_size: Option<(u32, u32)>,
    full_hash: Option<RecordHash>,
    preview_hash: Option<RecordHash>,
    failed: bool,
}

struct PendingGroup {
    group: String,
    base_items: Vec<BrushPreset>,
    live_items: Vec<BrushPreset>,
    insert_before: Option<String>,
}

#[derive(Default)]
struct PendingReload {
    unaccepted_groups: Vec<PendingGroup>,
    /// Live library order when it differs from the last accepted index.
    unaccepted_order: Option<PendingOrder>,
    unaccepted_patterns: Vec<PendingPattern>,
    locally_hidden_builtins: HashSet<String>,
    locally_restored_builtins: HashSet<String>,
    prev_brushes_unsynced: bool,
    prev_brushes_stuck: bool,
    has_pending_group_removals: bool,
    prev_patterns_pixels_unsynced: bool,
}

fn is_default_preset_order(presets: &[BrushPreset]) -> bool {
    let names = builtin_names();
    let mut seen_non_builtin = false;
    let mut last_builtin: Option<usize> = None;
    for p in presets {
        if p.builtin {
            if seen_non_builtin {
                return false;
            }
            let Some(pos) = names.iter().position(|n| *n == p.name) else {
                return false;
            };
            if last_builtin.is_some_and(|prev| pos <= prev) {
                return false;
            }
            last_builtin = Some(pos);
        } else {
            seen_non_builtin = true;
        }
    }
    true
}

/// Returns `true` when elements present in both `base` and `live` appear in a different relative
/// order, ignoring pure additions or removals (including extra occurrences of an existing key).
fn shared_order_changed<T: Eq + std::hash::Hash>(base: &[T], live: &[T]) -> bool {
    let mut base_counts: HashMap<&T, usize> = HashMap::new();
    for x in base {
        *base_counts.entry(x).or_insert(0) += 1;
    }
    let mut live_counts: HashMap<&T, usize> = HashMap::new();
    for x in live {
        *live_counts.entry(x).or_insert(0) += 1;
    }
    let mut shared_base: HashMap<&T, usize> = base_counts.into_iter().filter_map(|(k, c)| live_counts.get(k).map(|&lc| (k, c.min(lc)))).collect();
    let mut shared_live = shared_base.clone();
    let base_shared = base.iter().filter(|x| {
        if let Some(rem) = shared_base.get_mut(x)
            && *rem > 0
        {
            *rem -= 1;
            return true;
        }
        false
    });
    let live_shared = live.iter().filter(|x| {
        if let Some(rem) = shared_live.get_mut(x)
            && *rem > 0
        {
            *rem -= 1;
            return true;
        }
        false
    });
    base_shared.ne(live_shared)
}

/// Capture Actions tracking and any unaccepted/pending local brush, built-in visibility, or
/// pattern edits from `prev` before installing a freshly opened `store`.
fn collect_pending_reload(session: &Session, prev: &PresetStore, builtins: &[photocraft_doc::Pattern], store: &mut PresetStore) -> PendingReload {
    store.actions_rev = prev.actions_rev;
    store.actions_hash = prev.actions_hash;
    store.actions_base = prev.actions_base.clone();
    store.actions_skipped = prev.actions_skipped;

    let mut out = PendingReload {
        prev_brushes_unsynced: prev.synced_rev != Some(session.tools.presets_rev),
        prev_brushes_stuck: prev.stuck_rev == Some(session.tools.presets_rev),
        has_pending_group_removals: !prev.pending_group_removals.is_empty(),
        prev_patterns_pixels_unsynced: prev.patterns.pixels_rev != session.patterns.pixels_rev,
        ..Default::default()
    };

    let prev_accepted_hidden: HashSet<String> =
        prev.index.as_ref().map(|idx| idx.hidden_builtins.iter().map(|h| h.to_ascii_lowercase()).collect()).unwrap_or_default();
    let live_hidden: HashSet<String> =
        builtin_names().iter().filter(|n| !session.tools.presets.iter().any(|p| p.name.eq_ignore_ascii_case(n))).map(|n| n.to_ascii_lowercase()).collect();
    for name in &live_hidden {
        if !prev_accepted_hidden.contains(name) {
            out.locally_hidden_builtins.insert(name.clone());
        }
    }
    for name in &prev_accepted_hidden {
        if !live_hidden.contains(name) {
            out.locally_restored_builtins.insert(name.clone());
        }
    }

    let mut live_by_group: Vec<(String, Vec<BrushPreset>)> = Vec::new();
    for p in session.tools.presets.iter().filter(|p| !p.builtin) {
        match live_by_group.iter_mut().find(|(g, _)| *g == p.group) {
            Some((_, items)) => items.push(p.clone()),
            None => live_by_group.push((p.group.clone(), vec![p.clone()])),
        }
    }
    let live_files: Vec<String> = live_by_group.iter().map(|(g, _)| group_file_name(g)).collect();
    let live_index = IndexFile::for_library(&session.tools.presets, live_files);
    let live_names_lower: Vec<String> = session.tools.presets.iter().map(|p| p.name.to_ascii_lowercase()).collect();
    let order_differs = match prev.index.as_ref() {
        Some(accepted) => {
            let groups_reordered = shared_order_changed(&accepted.groups, &live_index.groups);
            let presets_reordered = if accepted.order.is_empty() {
                !is_default_preset_order(&session.tools.presets)
            } else {
                let accepted_lower: Vec<String> = accepted.order.iter().map(|n| n.to_ascii_lowercase()).collect();
                shared_order_changed(&accepted_lower, &live_names_lower)
            };
            let entries_reordered = shared_order_changed(&accepted.entry_order, &live_index.entry_order);
            groups_reordered || presets_reordered || entries_reordered
        }
        None => !is_default_preset_order(&session.tools.presets),
    };
    if order_differs {
        let order = session.tools.presets.iter().map(|p| p.name.clone()).collect();
        out.unaccepted_order = Some(PendingOrder { order, entry_order: live_index.entry_order });
    }

    let live_groups: HashSet<&str> = live_by_group.iter().map(|(g, _)| g.as_str()).collect();
    for (idx, (group, live_items)) in live_by_group.iter().enumerate() {
        let file = group_file_name(group);
        let accepted = prev.groups.get(&file).is_some_and(|s| !s.stale && s.presets == *live_items);
        if !accepted {
            let base_items = prev.groups.get(&file).map(|s| s.presets.clone()).unwrap_or_default();
            // For a brand-new local group inserted before an existing group, record that following
            // group as an anchor so reload preserves its placement without overriding remote reorders.
            let insert_before = if base_items.is_empty() {
                live_by_group[idx + 1..].iter().find(|(g, _)| prev.groups.contains_key(&group_file_name(g))).map(|(g, _)| g.clone())
            } else {
                None
            };
            out.unaccepted_groups.push(PendingGroup { group: group.clone(), base_items, live_items: live_items.clone(), insert_before });
        }
    }
    let mut recorded_removed_groups: HashSet<String> = HashSet::new();
    for (group, base_items) in prev.pending_group_removals.values() {
        if !live_groups.contains(group.as_str()) && recorded_removed_groups.insert(group.clone()) {
            out.unaccepted_groups.push(PendingGroup { group: group.clone(), base_items: base_items.clone(), live_items: Vec::new(), insert_before: None });
        }
    }
    if out.prev_brushes_unsynced {
        for synced in prev.groups.values() {
            let group = &synced.base_file.group;
            if !live_groups.contains(group.as_str()) && recorded_removed_groups.insert(group.clone()) {
                out.unaccepted_groups.push(PendingGroup {
                    group: group.clone(),
                    base_items: synced.presets.clone(),
                    live_items: Vec::new(),
                    insert_before: None,
                });
            }
        }
    }

    let persisted_patterns: HashMap<&str, &patterns::Entry> = prev.patterns.index.iter().map(|e| (e.id.as_str(), e)).collect();
    for p in &session.patterns.items {
        if crate::pattern_cmds::is_pristine_builtin(p, builtins) {
            continue;
        }
        let is_pending = match persisted_patterns.get(p.id.as_str()) {
            None => true,
            Some(&accepted) => {
                let (cur_w, cur_h) = session.patterns.stored.get(&p.id).copied().unwrap_or((p.width, p.height));
                let metadata_changed = accepted.name != p.name
                    || accepted.width != cur_w
                    || accepted.height != cur_h
                    || accepted.source_mode != p.source_mode
                    || accepted.source_table != p.source_table;
                let pixels_changed = out.prev_patterns_pixels_unsynced
                    && !session.patterns.stored.contains_key(&p.id)
                    && prev.patterns.accepted_generations.get(&p.id).copied() != Some(p.surface.generation());
                prev.patterns.failed.contains(&p.id) || metadata_changed || pixels_changed
            }
        };
        if is_pending {
            let full_key = patterns::file_name(&p.id);
            let preview_key = patterns::preview_name(&p.id);
            out.unaccepted_patterns.push(PendingPattern {
                pattern: p.clone(),
                stored_size: session.patterns.stored.get(&p.id).copied(),
                full_hash: prev.patterns.asset_hashes.get(&full_key).copied(),
                preview_hash: prev.patterns.asset_hashes.get(&preview_key).copied(),
                failed: prev.patterns.failed.contains(&p.id),
            });
        }
    }
    out
}

/// Rebuild the live pattern library from freshly loaded `patterns` while overlaying any
/// unaccepted/pending local pattern replacements and restoring their original CAS expectations.
fn rebuild_reloaded_patterns(
    patterns: Vec<patterns::Loaded>,
    unaccepted: Vec<PendingPattern>,
    builtins: &[photocraft_doc::Pattern],
    store: &mut PresetStore,
    prev_pixels_rev: u64,
    prev_unsynced: bool,
) -> crate::pattern_cmds::PatternLibrary {
    let mut new_patterns = crate::pattern_cmds::PatternLibrary::default();
    let mut by_id: HashMap<String, usize> = new_patterns.items.iter().enumerate().map(|(i, p)| (p.id.clone(), i)).collect();
    for l in patterns {
        let id = l.pattern.id.clone();
        match by_id.get(&id).copied() {
            Some(i) if crate::pattern_cmds::is_pristine_builtin(&new_patterns.items[i], builtins) => {
                new_patterns.items[i] = l.pattern;
                if let Some(size) = l.full {
                    new_patterns.stored.insert(id, size);
                }
            }
            Some(_) => {}
            None => {
                by_id.insert(id.clone(), new_patterns.items.len());
                if let Some(size) = l.full {
                    new_patterns.stored.insert(id, size);
                }
                new_patterns.items.push(l.pattern);
            }
        }
    }
    let preserved_patterns = !unaccepted.is_empty();
    for pending in unaccepted {
        let id = pending.pattern.id.clone();
        let full_key = patterns::file_name(&id);
        let preview_key = patterns::preview_name(&id);
        match pending.full_hash {
            Some(hash) => {
                store.patterns.asset_hashes.insert(full_key, hash);
            }
            None => {
                store.patterns.asset_hashes.remove(&full_key);
            }
        }
        match pending.preview_hash {
            Some(hash) => {
                store.patterns.asset_hashes.insert(preview_key, hash);
            }
            None => {
                store.patterns.asset_hashes.remove(&preview_key);
            }
        }
        if pending.failed {
            store.patterns.failed.insert(id.clone());
        }
        match by_id.get(&id).copied() {
            Some(i) => {
                if let Some(size) = pending.stored_size {
                    new_patterns.stored.insert(id, size);
                } else {
                    new_patterns.stored.remove(&id);
                }
                new_patterns.items[i] = pending.pattern;
            }
            None => {
                by_id.insert(id.clone(), new_patterns.items.len());
                if let Some(size) = pending.stored_size {
                    new_patterns.stored.insert(id, size);
                }
                new_patterns.items.push(pending.pattern);
            }
        }
    }
    new_patterns.pixels_rev = prev_pixels_rev.wrapping_add(1);
    store.patterns.pixels_rev = if preserved_patterns || prev_unsynced { new_patterns.pixels_rev.wrapping_sub(1) } else { new_patterns.pixels_rev };
    new_patterns
}

struct DecodedMergedGroup {
    presets: Vec<BrushPreset>,
    hashes: Vec<String>,
    discovered_tips: Vec<(String, u64)>,
}

/// Replace each merged group's non-builtin presets in the session's live library at the group's
/// first occurrence (or before its optional insertion anchor for newly added groups), keeping all
/// other groups and built-ins in place.
fn apply_merged_groups(presets: &mut Arc<Vec<BrushPreset>>, merged_groups: Vec<(String, Vec<BrushPreset>)>) {
    apply_merged_groups_with_anchors(presets, merged_groups.into_iter().map(|(g, items)| (g, items, None)).collect());
}

fn apply_merged_groups_with_anchors(presets: &mut Arc<Vec<BrushPreset>>, merged_groups: Vec<(String, Vec<BrushPreset>, Option<String>)>) {
    let lib = Arc::make_mut(presets);
    for (group, rebuilt, insert_before) in merged_groups {
        let first_pos = lib.iter().position(|p| !p.builtin && p.group == group);
        lib.retain(|p| p.builtin || p.group != group);
        let at = first_pos
            .or_else(|| insert_before.as_deref().and_then(|anchor| lib.iter().position(|p| !p.builtin && p.group == anchor)))
            .unwrap_or(lib.len())
            .min(lib.len());
        lib.splice(at..at, rebuilt);
    }
}

/// Apply any accumulated merged groups to `presets`, refresh `order`'s indices, and rebuild
/// index-dependent [`Unwritten`] state so a second pass cannot clear another preset's protection.
fn flush_merged_groups(
    groups: &HashMap<String, Synced>,
    presets: &mut Arc<Vec<BrushPreset>>,
    order: &mut [(String, Vec<usize>)],
    files: &[String],
    unwritten: &mut Unwritten,
    merged_groups: &mut Vec<(String, Vec<BrushPreset>)>,
    any_merged: &mut bool,
) {
    if !merged_groups.is_empty() {
        *any_merged = true;
        apply_merged_groups(presets, std::mem::take(merged_groups));
        refresh_group_indices(presets, order);
        *unwritten = Unwritten::new(groups, presets, order, files);
    }
}

/// Rebuild `order`'s preset indices after [`apply_merged_groups`] splices `presets`.
fn refresh_group_indices(presets: &[BrushPreset], order: &mut [(String, Vec<usize>)]) {
    for (_, idx) in order.iter_mut() {
        idx.clear();
    }
    for (i, p) in presets.iter().enumerate().filter(|(_, p)| !p.builtin) {
        if let Some((_, idx)) = order.iter_mut().find(|(g, _)| *g == p.group) {
            idx.push(i);
        }
    }
}

/// After a sync, an embedded bitmap of the tool's brush that the store now holds (the brush was
/// just saved as a preset) becomes the stored tile, keeping its bitmap: the brush then matches its
/// preset (Brushes panel highlight) like a preset picked from the library.
fn link_stored_tips(st: &PresetStore, b: &mut BrushSettings) -> bool {
    let link = |g: &GrayTile| -> Option<StoredTile> {
        if !g.is_valid() {
            return None;
        }
        let h = tip_hash(g);
        st.tips.contains_key(&h).then(|| StoredTile { key: h, width: g.width, height: g.height, preview: Arc::new(g.preview(PREVIEW_SIDE)), full: None })
    };
    let mut linked = false;
    if let TipShape::Sampled(g) = &*b.tip
        && let Some(r) = link(g)
        && let TipShape::Sampled(g) = std::mem::take(&mut *b.tip)
    {
        b.tip = TipShape::Stored(StoredTile { full: Some(Arc::new(g)), ..r }).into();
        linked = true;
    }
    if let TipShape::Sampled(g) = &b.dual_brush.tip
        && let Some(r) = link(g)
        && let TipShape::Sampled(g) = std::mem::take(&mut b.dual_brush.tip)
    {
        b.dual_brush.tip = TipShape::Stored(StoredTile { full: Some(Arc::new(g)), ..r });
        linked = true;
    }
    if let Pattern::Tile(g) = &b.texture.pattern
        && let Some(r) = link(g)
        && let Pattern::Tile(g) = std::mem::take(&mut b.texture.pattern)
    {
        b.texture.pattern = Pattern::Stored(StoredTile { full: Some(Arc::new(g)), ..r });
        linked = true;
    }
    linked
}

#[cfg(test)]
mod tests;

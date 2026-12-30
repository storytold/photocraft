//! The pattern library in the preset store: imported (`.pat`) and defined patterns survive a
//! restart, as Photoshop keeps its Patterns panel.
//!
//! - `pattern-<hash>.pat`: one pattern per file (a one-pattern Photoshop `.pat`), written once
//!   when the pattern enters the library and deleted when it leaves it;
//! - `pattern-<hash>.preview.pat`: the same pattern shrunk to at most [`PREVIEW_SIDE`] px, for
//!   patterns larger than that;
//! - `patterns.json`: the library order, names and full sizes (renaming rewrites only this file).
//!
//! Opening the store reads the index and the previews, never a large pattern's pixels: texture
//! libraries run to gigabytes (Debaser's colour libraries hold twenty 4500 × 4500 px patterns per
//! file). Such a pattern joins the library as its preview, with its full size in
//! [`crate::pattern_cmds::PatternLibrary::stored`], and its pixels are read when it is used
//! ([`super::PresetStore::load_pattern`]).
//!
//! Built-in patterns are never written. A pattern file or index that fails to load is left on
//! disk untouched and never overwritten or deleted; a missing index is an empty library.

use std::collections::{HashMap, HashSet};

use photocraft_color::ColorMode;
use photocraft_doc::{ColorTable, Pattern};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde::{Deserialize, Serialize};

use super::{CasError, CasWrite, MAX_CAS_ATTEMPTS, PresetBackend, RecordHash, missing_file, record_hash};
use crate::pattern_cmds::PatternLibrary;

/// Library order and names.
pub const PATTERNS_FILE: &str = "patterns.json";
/// Largest `patterns.json` read or written: room for [`MAX_PATTERNS`] Indexed patterns, each
/// with a 256-colour source table (about 1.7 KB of the index as hex) and a 64-character name.
pub const MAX_PATTERN_INDEX_BYTES: u64 = 32 << 20;
/// Largest pattern file read or written.
pub const MAX_PATTERN_BYTES: u64 = 256 << 20;
/// Most patterns loaded.
pub const MAX_PATTERNS: usize = 10_000;
/// Patterns larger than this (either side) are loaded as a preview of this size until used.
pub const PREVIEW_SIDE: u32 = 128;

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub(super) struct Entry {
    pub id: String,
    pub name: String,
    pub file: String,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    /// The colour mode a defined pattern came from (`Pattern::source_mode`). A pattern file is a
    /// Photoshop `.pat`, which records no source, so the index names it (older files: none).
    #[serde(default)]
    pub source_mode: Option<ColorMode>,
    /// The colour table of the Indexed document a defined pattern came from
    /// (`Pattern::source_table`); older indexes and every other source: none. Stored as hex
    /// (`"c02040…"`), so a full table costs about 1.5 KB of the index rather than 20 KB.
    #[serde(default, skip_serializing_if = "Option::is_none", with = "hex_table")]
    pub source_table: Option<ColorTable>,
}

/// [`Entry::source_table`] in the index: the colours as one hex string, six digits per entry.
mod hex_table {
    use photocraft_doc::ColorTable;
    use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};

    /// An Indexed document's table holds at most 256 colours.
    const MAX_COLORS: usize = 256;

    #[derive(Serialize, Deserialize)]
    struct Stored {
        colors: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        transparent: Option<u8>,
    }

    pub fn serialize<S: Serializer>(table: &Option<ColorTable>, s: S) -> Result<S::Ok, S::Error> {
        let stored =
            table.as_ref().map(|t| Stored { colors: t.colors.iter().map(|[r, g, b]| format!("{r:02x}{g:02x}{b:02x}")).collect(), transparent: t.transparent });
        stored.serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<ColorTable>, D::Error> {
        let Some(stored) = Option::<Stored>::deserialize(d)? else { return Ok(None) };
        let digits = stored.colors.as_bytes();
        if digits.len() % 6 != 0 || digits.len() / 6 > MAX_COLORS || !digits.iter().all(u8::is_ascii_hexdigit) {
            return Err(D::Error::custom("source_table: expected up to 256 six-digit hex colours"));
        }
        let byte = |i: usize| -> Result<u8, D::Error> {
            let pair = digits.get(i..i + 2).and_then(|p| std::str::from_utf8(p).ok()).ok_or_else(|| D::Error::custom("source_table: bad hex"))?;
            u8::from_str_radix(pair, 16).map_err(|_| D::Error::custom("source_table: bad hex"))
        };
        let colors = (0..digits.len() / 6).map(|c| Ok([byte(c * 6)?, byte(c * 6 + 2)?, byte(c * 6 + 4)?])).collect::<Result<_, D::Error>>()?;
        Ok(Some(ColorTable { colors, transparent: stored.transparent }))
    }
}

#[derive(Serialize, Deserialize)]
struct IndexFile {
    version: u32,
    patterns: Vec<Entry>,
}

pub(super) fn parse_index(bytes: &[u8]) -> Result<Vec<Entry>, String> {
    let f = serde_json::from_slice::<IndexFile>(bytes).map_err(|e| e.to_string())?;
    if f.version != 1 {
        return Err(format!("unsupported version {}", f.version));
    }
    let mut ids = HashSet::new();
    let valid = f.patterns.len() <= MAX_PATTERNS && f.patterns.iter().all(|e| e.file == file_name(&e.id) && ids.insert(e.id.clone()));
    if !valid {
        return Err("invalid/duplicate index entries".into());
    }
    Ok(f.patterns)
}

pub(super) fn encode_index(entries: &[Entry]) -> Result<Vec<u8>, String> {
    if entries.len() > MAX_PATTERNS {
        return Err("patterns: index count limit exceeded".into());
    }
    let bytes = serde_json::to_vec_pretty(&IndexFile { version: 1, patterns: entries.to_vec() }).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_PATTERN_INDEX_BYTES {
        return Err("patterns: index byte limit exceeded".into());
    }
    Ok(bytes)
}

/// The store's view of the pattern files it owns.
#[derive(Default)]
pub(super) struct PatternFiles {
    /// The index as last loaded or written.
    pub index: Vec<Entry>,
    /// Content hash of `patterns.json` as last loaded or written (`None` when absent).
    pub index_hash: Option<RecordHash>,
    /// Content hashes of pattern asset files as last loaded or written, so replacing an existing
    /// pattern's pixels uses CAS instead of silently overwriting another session's replacement.
    pub asset_hashes: HashMap<String, RecordHash>,
    /// `Surface::generation()` of each persisted pattern's accepted in-memory surface, so reload
    /// and sync identify pending pixel replacements per pattern ID rather than library-wide.
    pub accepted_generations: HashMap<String, u64>,
    /// `patterns.json` exists but failed to load: never written.
    pub index_skipped: bool,
    /// Pattern files that failed to load: never written or deleted.
    pub skipped: HashSet<String>,
    /// Patterns that couldn't be written (too large, I/O error): not retried this session, so
    /// one failure is one warning.
    pub failed: HashSet<String>,
    pub pixels_rev: u64,
    pub pending_removals: HashSet<String>,
}

impl PatternFiles {
    /// Whether the pattern `id` can be on disk though the library lacks it: its file, or the index, couldn't be read.
    pub(super) fn unread(&self, id: &str) -> bool {
        self.index_skipped || self.skipped.contains(&file_name(id))
    }
}

/// A stored pattern as loaded: the pattern (a preview when `full` is set) and its full size.
pub struct Loaded {
    pub pattern: Pattern,
    pub full: Option<(u32, u32)>,
}

fn hash(id: &str) -> u64 {
    id.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// The file a pattern is stored in (its id hashed: ids are UUIDs or content hashes, but may hold
/// any character).
pub(super) fn file_name(id: &str) -> String {
    format!("pattern-{:016x}.pat", hash(id))
}

pub(super) fn preview_name(id: &str) -> String {
    format!("pattern-{:016x}.preview.pat", hash(id))
}

#[cfg(test)]
pub(super) fn file_name_for_test(id: &str) -> String {
    file_name(id)
}

fn is_large(width: u32, height: u32) -> bool {
    width.max(height) > PREVIEW_SIDE
}

/// `p` shrunk to at most [`PREVIEW_SIDE`] px (nearest sample: a swatch, not a resample).
fn preview(p: &Pattern) -> Pattern {
    let (w, h) = (p.width.max(1), p.height.max(1));
    let step = f64::from(w.max(h)) / f64::from(PREVIEW_SIDE);
    let pw = ((f64::from(w) / step).round() as u32).clamp(1, PREVIEW_SIDE);
    let ph = ((f64::from(h) / step).round() as u32).clamp(1, PREVIEW_SIDE);
    let fmt = p.surface.format();
    let mut data = Vec::with_capacity(pw as usize * ph as usize * fmt.channels());
    for y in 0..ph {
        for x in 0..pw {
            let sx = ((f64::from(x) * step) as u32).min(w - 1);
            let sy = ((f64::from(y) * step) as u32).min(h - 1);
            data.extend(p.surface.pixel(sx as i32, sy as i32));
        }
    }
    let mut surface = Surface::new(fmt);
    surface.write_region(Rect::new(0, 0, pw as i32, ph as i32), &data);
    Pattern { id: p.id.clone(), name: p.name.clone(), width: pw, height: ph, source_mode: p.source_mode, source_table: p.source_table.clone(), surface }
}

fn decode_one_pat(bytes: &[u8]) -> Result<Pattern, String> {
    let mut v = photocraft_io::pattern_map::read_pat(bytes)?;
    if v.is_empty() { Err("no pattern in the file".to_string()) } else { Ok(v.swap_remove(0)) }
}

fn read_one_with_hash(backend: &dyn PresetBackend, file: &str) -> Result<(Pattern, RecordHash), String> {
    let bytes = backend.read(file, MAX_PATTERN_BYTES)?;
    let hash = record_hash(&bytes);
    Ok((decode_one_pat(&bytes)?, hash))
}

fn read_one_with_companion_hash(backend: &dyn PresetBackend, primary: &str, companion: &str) -> Result<(Pattern, RecordHash, Option<RecordHash>), String> {
    let (bytes, primary_hash, companion_hash) = backend.read_with_companion_hash(primary, MAX_PATTERN_BYTES, companion, MAX_PATTERN_BYTES)?;
    Ok((decode_one_pat(&bytes)?, primary_hash, companion_hash))
}

fn apply_entry_metadata(p: &mut Pattern, entry: &Entry) {
    p.id = entry.id.clone();
    p.name = entry.name.clone();
    p.source_mode = entry.source_mode;
    p.source_table = entry.source_table.clone();
}

/// A stored pattern's full pixels (named and identified as in `entry`).
pub(super) fn load_full(backend: &dyn PresetBackend, entry: &Entry) -> Result<Pattern, String> {
    let (mut p, _) = read_one_with_hash(backend, &entry.file)?;
    apply_entry_metadata(&mut p, entry);
    Ok(p)
}

fn load_entry_with_hashes(backend: &dyn PresetBackend, e: &Entry) -> Result<(Loaded, Vec<(String, RecordHash)>), String> {
    let preview_key = preview_name(&e.id);
    if is_large(e.width, e.height) {
        // The preview; without one (a failed write), the full file once to make it.
        // Read primary and hash companion together under the backend lock so a concurrent paired
        // replacement cannot be straddled between the two reads.
        match read_one_with_companion_hash(backend, &preview_key, &e.file) {
            Ok((mut p, preview_hash, full_hash)) => {
                apply_entry_metadata(&mut p, e);
                let mut hashes = vec![(preview_key, preview_hash)];
                if let Some(full_hash) = full_hash {
                    hashes.push((e.file.clone(), full_hash));
                }
                Ok((Loaded { pattern: p, full: Some((e.width, e.height)) }, hashes))
            }
            Err(_) => {
                let (mut p, full_hash, preview_hash) = read_one_with_companion_hash(backend, &e.file, &preview_key)?;
                apply_entry_metadata(&mut p, e);
                let mut hashes = vec![(e.file.clone(), full_hash)];
                if let Some(preview_hash) = preview_hash {
                    hashes.push((preview_key, preview_hash));
                }
                Ok((Loaded { pattern: preview(&p), full: Some((p.width, p.height)) }, hashes))
            }
        }
    } else {
        let (mut p, full_hash, preview_hash) = read_one_with_companion_hash(backend, &e.file, &preview_key)?;
        apply_entry_metadata(&mut p, e);
        let mut hashes = vec![(e.file.clone(), full_hash)];
        // If an obsolete `.preview.pat` exists alongside a small pattern, record its hash so a
        // subsequent large replacement's CAS expects the current preview instead of failing Stale.
        if let Some(preview_hash) = preview_hash {
            hashes.push((preview_key, preview_hash));
        }
        Ok((Loaded { pattern: p, full: None }, hashes))
    }
}

/// Load the stored patterns, in library order: small ones whole, large ones as previews.
pub(super) fn load(backend: &dyn PresetBackend, warnings: &mut Vec<String>) -> (Vec<Loaded>, PatternFiles) {
    let mut files = PatternFiles::default();
    let bytes = match backend.read(PATTERNS_FILE, MAX_PATTERN_INDEX_BYTES) {
        Ok(b) => b,
        Err(e) if missing_file(&e) => return migrate_legacy(backend, warnings),
        Err(e) => {
            warnings.push(format!("patterns: {PATTERNS_FILE} skipped: {e}"));
            files.index_skipped = true;
            return (Vec::new(), files);
        }
    };
    let index_hash = record_hash(&bytes);
    let index = match serde_json::from_slice::<IndexFile>(&bytes) {
        Ok(f) if f.version == 1 => f.patterns,
        Ok(f) => {
            warnings.push(format!("patterns: {PATTERNS_FILE} skipped: unsupported version {}", f.version));
            files.index_skipped = true;
            return (Vec::new(), files);
        }
        Err(e) => {
            warnings.push(format!("patterns: {PATTERNS_FILE} skipped: {e}"));
            files.index_skipped = true;
            return (Vec::new(), files);
        }
    };
    let mut ids = HashSet::new();
    let valid = index.len() <= MAX_PATTERNS && index.iter().all(|e| e.file == file_name(&e.id) && ids.insert(e.id.clone()));
    if !valid {
        warnings
            .push("patterns: invalid/duplicate index entries; preserve files and recover patterns.json before saving (legacy PAT is not reimported)".into());
        files.index_skipped = true;
        return (Vec::new(), files);
    }
    files.index_hash = Some(index_hash);
    let mut patterns = Vec::new();
    let mut seen = HashSet::new();
    for e in index.into_iter().take(MAX_PATTERNS) {
        // Only generated names: an edited index can't reach other files.
        if e.file != file_name(&e.id) || !seen.insert(e.id.clone()) {
            warnings.push(format!("patterns: entry \"{}\" skipped: bad file name", e.name));
            continue;
        }
        match load_entry_with_hashes(backend, &e) {
            Ok((l, hashes)) => {
                files.accepted_generations.insert(l.pattern.id.clone(), l.pattern.surface.generation());
                patterns.push(l);
                files.asset_hashes.extend(hashes);
                files.index.push(e);
            }
            Err(err) => {
                warnings.push(format!("patterns: {} (\"{}\") skipped: {err}", e.file, e.name));
                files.skipped.insert(e.file.clone());
                // Kept in the index, so a later write doesn't forget the file.
                files.index.push(e);
            }
        }
    }
    (patterns, files)
}

/// Write what changed: new patterns' files (and previews), the index when the order or a name
/// changed, and delete the files of patterns that left the library. Failures are warnings.
/// Returns `true` when a concurrent remote index change was merged and reconciled.
pub(super) fn sync(backend: &dyn PresetBackend, files: &mut PatternFiles, library: &mut PatternLibrary, warnings: &mut Vec<String>) -> bool {
    files.pending_removals.retain(|f| match backend.remove(f) {
        Ok(()) => false,
        Err(e) => {
            warnings.push(format!("Couldn't delete pattern file {f}: {e}"));
            true
        }
    });
    let builtins = crate::pattern_cmds::builtin();
    let pixels_changed = files.pixels_rev != library.pixels_rev;
    let skipped_entries: HashMap<&str, &Entry> = files.index.iter().filter(|e| files.skipped.contains(&e.file)).map(|e| (e.id.as_str(), e)).collect();
    let mut want: Vec<Entry> = library
        .items
        .iter()
        .filter(|p| !crate::pattern_cmds::is_pristine_builtin(p, &builtins))
        .map(|p| {
            // Retain the accepted remote metadata for surviving patterns whose updated file could
            // not be loaded, so an unrelated save does not roll their index entry back.
            if let Some(&accepted) = skipped_entries.get(p.id.as_str()) {
                return accepted.clone();
            }
            let (width, height) = library.stored.get(&p.id).copied().unwrap_or((p.width, p.height));
            Entry {
                id: p.id.clone(),
                name: p.name.clone(),
                file: file_name(&p.id),
                width,
                height,
                source_mode: p.source_mode,
                source_table: p.source_table.clone(),
            }
        })
        .collect();
    // Unreadable files stay listed (at the end) until the library takes their pattern back.
    for e in &files.index {
        if files.skipped.contains(&e.file) && !want.iter().any(|w| w.id == e.id) {
            want.push(e.clone());
        }
    }
    if want == files.index && !pixels_changed {
        return false;
    }
    if files.index_skipped {
        warnings.push(format!("Couldn't save patterns: {PATTERNS_FILE} could not be read, so it was left unchanged"));
        files.index = want;
        return false;
    }
    // The whole index must fit before any pattern file is written: a file the saved index doesn't
    // name is lost on the next start. Entries that fail below only make it smaller.
    if let Err(e) = encode_index(&want) {
        warnings.push(e);
        return false;
    }
    let prev_by_id: HashMap<&str, &Entry> = files.index.iter().map(|e| (e.id.as_str(), e)).collect();
    let mut written = Vec::with_capacity(want.len());
    for e in want {
        if files.skipped.contains(&e.file) {
            written.push(e);
            continue;
        }
        let prev_entry = prev_by_id.get(e.id.as_str()).copied();
        let owned = prev_entry.is_some();
        // Already on disk (a preview in the library included: its pixels never left the disk).
        let skip_write = (owned && !pixels_changed)
            || library.stored.contains_key(&e.id)
            || (owned
                && !files.failed.contains(&e.id)
                && library.items.iter().find(|p| p.id == e.id).is_some_and(|p| files.accepted_generations.get(&e.id).copied() == Some(p.surface.generation())));
        if skip_write {
            // Before committing a metadata-only edit (such as a rename) for an existing pattern,
            // verify the on-disk asset still matches the version this session last accepted so a
            // remote pixel/dimension replacement is never paired with stale dimensions in the index.
            if prev_entry.is_some_and(|prev| prev != &e) {
                match verify_accepted_asset(backend, &e, &files.asset_hashes) {
                    Ok(true) => {}
                    Ok(false) => {
                        warnings.push(format!("Couldn't save pattern \"{}\": changed concurrently in another session", e.name));
                        files.failed.insert(e.id);
                        return false;
                    }
                    Err(err) => {
                        warnings.push(format!("Couldn't save pattern \"{}\": {err}", e.name));
                        files.failed.insert(e.id);
                        return false;
                    }
                }
            }
            written.push(e);
            continue;
        }
        let Some(p) = library.items.iter().find(|p| p.id == e.id) else { continue };
        match write_pattern(backend, p, &e, owned, &mut files.asset_hashes) {
            Ok(()) => {
                files.failed.remove(&e.id);
                written.push(e);
            }
            Err(err) => {
                warnings.push(err);
                files.failed.insert(e.id);
                return false;
            }
        }
    }
    let local_entries = written;
    let mut candidate = local_entries.clone();
    let mut expected_hash = files.index_hash;
    let mut merged_from_remote = false;
    let mut committed_hash = None;
    for _ in 0..MAX_CAS_ATTEMPTS {
        let bytes = match encode_index(&candidate) {
            Ok(b) => b,
            Err(e) => {
                warnings.push(e);
                return false;
            }
        };
        match backend.compare_and_swap(PATTERNS_FILE, expected_hash, MAX_PATTERN_INDEX_BYTES, &bytes) {
            Ok(()) => {
                committed_hash = Some(record_hash(&bytes));
                break;
            }
            Err(CasError::Failed(e)) => {
                warnings.push(format!("Couldn't save patterns: {e}"));
                return false;
            }
            Err(CasError::Stale(remote_bytes)) => {
                let remote_entries = match &remote_bytes {
                    Some(rb) => match parse_index(rb) {
                        Ok(entries) => entries,
                        Err(e) => {
                            warnings.push(format!("Couldn't save patterns: {PATTERNS_FILE} changed and could not be read: {e}"));
                            return false;
                        }
                    },
                    None => Vec::new(),
                };
                candidate = super::merge::merge_pattern_entries(&files.index, &local_entries, &remote_entries);
                expected_hash = remote_bytes.as_deref().map(record_hash);
                merged_from_remote = true;
            }
        }
    }
    let Some(new_hash) = committed_hash else {
        warnings.push(format!("Couldn't save patterns: {PATTERNS_FILE} changed concurrently in another session"));
        return false;
    };
    // Files of patterns that left the library (written by an earlier index) are deleted only
    // once the new index no longer names them.
    let keep: HashSet<&str> = candidate.iter().map(|e| e.file.as_str()).collect();
    for e in &files.index {
        if !keep.contains(e.file.as_str()) && !files.skipped.contains(&e.file) {
            for f in [e.file.clone(), preview_name(&e.id)] {
                files.asset_hashes.remove(&f);
                if let Err(err) = backend.remove(&f) {
                    warnings.push(format!("Couldn't delete pattern file {f}: {err}"));
                    files.pending_removals.insert(f);
                }
            }
        }
    }
    if merged_from_remote {
        reconcile_library_with_index(backend, library, &files.index, &candidate, &mut files.skipped, &mut files.asset_hashes, warnings);
    }
    let committed_ids: HashSet<&str> = candidate.iter().map(|e| e.id.as_str()).collect();
    files.accepted_generations.retain(|id, _| committed_ids.contains(id.as_str()));
    for p in &library.items {
        if committed_ids.contains(p.id.as_str()) && !files.skipped.contains(&file_name(&p.id)) {
            files.accepted_generations.insert(p.id.clone(), p.surface.generation());
        }
    }
    files.index = candidate;
    files.index_hash = Some(new_hash);
    files.pixels_rev = library.pixels_rev;
    merged_from_remote
}

fn reconcile_library_with_index(
    backend: &dyn PresetBackend,
    library: &mut PatternLibrary,
    previous: &[Entry],
    merged: &[Entry],
    skipped: &mut HashSet<String>,
    asset_hashes: &mut HashMap<String, RecordHash>,
    warnings: &mut Vec<String>,
) {
    let prev_ids: HashSet<&str> = previous.iter().map(|e| e.id.as_str()).collect();
    let merged_by_id: HashMap<&str, &Entry> = merged.iter().map(|e| (e.id.as_str(), e)).collect();
    let builtins = crate::pattern_cmds::builtin();
    // Drop patterns that were previously persisted and removed by the other session.
    library.items.retain(|p| {
        if crate::pattern_cmds::is_pristine_builtin(p, &builtins) {
            return true;
        }
        !prev_ids.contains(p.id.as_str()) || merged_by_id.contains_key(p.id.as_str())
    });
    library.stored.retain(|id, _| merged_by_id.contains_key(id.as_str()));
    // Reload surviving patterns whose metadata (name, dimensions, source) changed remotely.
    for p in &mut library.items {
        let Some(&entry) = merged_by_id.get(p.id.as_str()) else { continue };
        let (cur_w, cur_h) = library.stored.get(&p.id).copied().unwrap_or((p.width, p.height));
        let metadata_changed =
            entry.name != p.name || entry.width != cur_w || entry.height != cur_h || entry.source_mode != p.source_mode || entry.source_table != p.source_table;
        if !metadata_changed {
            continue;
        }
        match load_entry_with_hashes(backend, entry) {
            Ok((loaded, hashes)) => {
                skipped.remove(&entry.file);
                asset_hashes.extend(hashes);
                if let Some(size) = loaded.full {
                    library.stored.insert(p.id.clone(), size);
                } else {
                    library.stored.remove(&p.id);
                }
                *p = loaded.pattern;
            }
            Err(err) => {
                warnings.push(format!("patterns: {} (\"{}\") skipped: {err}", entry.file, entry.name));
                skipped.insert(entry.file.clone());
            }
        }
    }
    // Load patterns newly added by the other session.
    let present: HashSet<String> = library.items.iter().map(|p| p.id.clone()).collect();
    for entry in merged {
        if !present.contains(&entry.id) {
            match load_entry_with_hashes(backend, entry) {
                Ok((loaded, hashes)) => {
                    skipped.remove(&entry.file);
                    asset_hashes.extend(hashes);
                    if let Some(size) = loaded.full {
                        library.stored.insert(loaded.pattern.id.clone(), size);
                    }
                    library.items.push(loaded.pattern);
                }
                Err(err) => {
                    warnings.push(format!("patterns: {} (\"{}\") skipped: {err}", entry.file, entry.name));
                    skipped.insert(entry.file.clone());
                }
            }
        }
    }
}

fn verify_accepted_asset(backend: &dyn PresetBackend, e: &Entry, asset_hashes: &HashMap<String, RecordHash>) -> Result<bool, String> {
    let check_file = |name: &str| -> Result<bool, String> {
        let expected = asset_hashes.get(name).copied();
        let current = match backend.hash(name, MAX_PATTERN_BYTES) {
            Ok(h) => Some(h),
            Err(err) if missing_file(&err) => None,
            Err(err) => return Err(err),
        };
        Ok(current == expected)
    };
    if !check_file(&e.file)? {
        return Ok(false);
    }
    let preview_key = preview_name(&e.id);
    if is_large(e.width, e.height) || asset_hashes.contains_key(&preview_key) { check_file(&preview_key) } else { Ok(true) }
}

fn write_pattern(backend: &dyn PresetBackend, p: &Pattern, e: &Entry, owned: bool, asset_hashes: &mut HashMap<String, RecordHash>) -> Result<(), String> {
    let bytes = photocraft_io::pattern_map::write_pat(std::slice::from_ref(p)).map_err(|err| format!("Couldn't save pattern \"{}\": {err}", p.name))?;
    if bytes.len() as u64 > MAX_PATTERN_BYTES {
        return Err(format!("pattern \"{}\" is too large to save ({} MB limit)", p.name, MAX_PATTERN_BYTES >> 20));
    }
    let full_hash = record_hash(&bytes);
    if is_large(p.width, p.height) {
        let small = photocraft_io::pattern_map::write_pat(&[preview(p)]).map_err(|err| format!("Couldn't save pattern \"{}\": {err}", p.name))?;
        let preview_key = preview_name(&e.id);
        let preview_hash = record_hash(&small);
        if owned && asset_hashes.get(&e.file) == Some(&full_hash) && asset_hashes.get(&preview_key) == Some(&preview_hash) {
            return Ok(());
        }
        // Validate both the full asset and preview expectations atomically before committing
        // either file so a conflicting replacement never leaves mixed full/preview assets on disk.
        let expected_full = if owned { asset_hashes.get(&e.file).copied() } else { None };
        let expected_preview = if owned { asset_hashes.get(&preview_key).copied() } else { None };
        let writes = [
            CasWrite { name: &e.file, expected: expected_full, max_read: MAX_PATTERN_BYTES, bytes: &bytes },
            CasWrite { name: &preview_key, expected: expected_preview, max_read: MAX_PATTERN_BYTES, bytes: &small },
        ];
        match backend.compare_and_swap_batch(&writes) {
            Ok(()) => {
                asset_hashes.insert(e.file.clone(), full_hash);
                asset_hashes.insert(preview_key, preview_hash);
                Ok(())
            }
            Err(CasError::Stale(_)) => {
                let msg =
                    if owned { "changed concurrently in another session".to_string() } else { format!("unrecognized existing asset {} preserved", e.file) };
                Err(format!("Couldn't save pattern \"{}\": {msg}", p.name))
            }
            Err(CasError::Failed(err)) => {
                // If the full asset landed before the preview write failed, record its hash and
                // conditionally remove the stale preview so reload rebuilds it from the new full
                // file and a subsequent retry can publish the preview cleanly.
                if backend.hash(&e.file, MAX_PATTERN_BYTES).ok() == Some(full_hash) {
                    asset_hashes.insert(e.file.clone(), full_hash);
                    if let Some(old_preview_hash) = asset_hashes.get(&preview_key).copied()
                        && old_preview_hash != preview_hash
                        && backend.compare_and_remove(&preview_key, Some(old_preview_hash), MAX_PATTERN_BYTES).is_ok()
                    {
                        asset_hashes.remove(&preview_key);
                    }
                }
                Err(format!("Couldn't save pattern \"{}\": {err}", p.name))
            }
        }
    } else {
        if owned && asset_hashes.get(&e.file) == Some(&full_hash) {
            return Ok(());
        }
        write_asset(backend, &e.file, &bytes, owned, asset_hashes).map_err(|err| format!("Couldn't save pattern \"{}\": {err}", p.name))
    }
}

/// The index itself is the atomic migration commit. Never consult stale PAT when it exists,
/// including when corrupt. An interrupted asset write leaves the legacy bytes authoritative.
fn migrate_legacy(backend: &dyn PresetBackend, warnings: &mut Vec<String>) -> (Vec<Loaded>, PatternFiles) {
    let mut files = PatternFiles::default();
    let bytes = match backend.read(super::LEGACY_PATTERNS_FILE, super::MAX_PATTERNS_BYTES) {
        Ok(b) => b,
        Err(e) if missing_file(&e) => return (Vec::new(), files),
        Err(e) => {
            warnings.push(format!("patterns: legacy file preserved: {e}"));
            files.index_skipped = true;
            return (Vec::new(), files);
        }
    };
    let patterns = match photocraft_io::pattern_map::read_pat(&bytes) {
        Ok(p) => p,
        Err(e) => {
            warnings.push(format!("patterns: legacy file preserved: {e}"));
            files.index_skipped = true;
            return (Vec::new(), files);
        }
    };
    let mut ids = HashSet::new();
    let mut names = HashSet::new();
    if patterns.len() > MAX_PATTERNS || patterns.iter().any(|p| !ids.insert(p.id.clone()) || !names.insert(file_name(&p.id))) {
        warnings.push("patterns: legacy migration refused duplicate IDs, file hash collision or count limit; legacy preserved".into());
        files.index_skipped = true;
        return (patterns.into_iter().map(|pattern| Loaded { pattern, full: None }).collect(), files);
    }
    let migration = (|| -> Result<(), String> {
        let entries: Vec<Entry> = patterns
            .iter()
            .map(|p| Entry {
                id: p.id.clone(),
                name: p.name.clone(),
                file: file_name(&p.id),
                width: p.width,
                height: p.height,
                source_mode: p.source_mode,
                source_table: p.source_table.clone(),
            })
            .collect();
        let index = serde_json::to_vec_pretty(&IndexFile { version: 1, patterns: entries.clone() }).map_err(|e| e.to_string())?;
        if index.len() as u64 > MAX_PATTERN_INDEX_BYTES {
            return Err("index exceeds size limit".into());
        }
        for (p, e) in patterns.iter().zip(&entries) {
            // Never overwrite unknown files, even if a name collides. Identical orphan assets
            // from an interrupted migration can be reused; the legacy file stays untouched.
            let full = photocraft_io::pattern_map::write_pat(std::slice::from_ref(p))?;
            if full.len() as u64 > MAX_PATTERN_BYTES {
                return Err("pattern exceeds size limit".into());
            }
            write_migration_asset(backend, &e.file, &full)?;
            if is_large(p.width, p.height) {
                let small = photocraft_io::pattern_map::write_pat(&[preview(p)])?;
                write_migration_asset(backend, &preview_name(&p.id), &small)?;
            }
        }
        // Atomic backend write last: no partial or failed migration can become authoritative.
        // If another session already created `patterns.json`, load its authoritative copy instead.
        match backend.compare_and_swap(PATTERNS_FILE, None, MAX_PATTERN_INDEX_BYTES, &index) {
            Ok(()) | Err(CasError::Stale(_)) => Ok(()),
            Err(CasError::Failed(e)) => Err(e),
        }
    })();
    match migration {
        Ok(()) => load(backend, warnings),
        Err(e) => {
            warnings.push(format!("patterns: migration not committed, legacy remains usable: {e}"));
            files.index_skipped = true;
            (patterns.into_iter().map(|pattern| Loaded { pattern, full: None }).collect(), files)
        }
    }
}
fn write_migration_asset(backend: &dyn PresetBackend, name: &str, bytes: &[u8]) -> Result<(), String> {
    match backend.compare_and_swap(name, None, MAX_PATTERN_BYTES, bytes) {
        Ok(()) => Ok(()),
        Err(CasError::Stale(Some(existing))) if existing == bytes => Ok(()),
        Err(CasError::Stale(_)) => Err(format!("unrecognized existing asset {name} preserved")),
        Err(CasError::Failed(e)) => Err(format!("existing asset {name} preserved: {e}")),
    }
}

fn write_asset(backend: &dyn PresetBackend, name: &str, bytes: &[u8], owned: bool, asset_hashes: &mut HashMap<String, RecordHash>) -> Result<(), String> {
    let new_hash = record_hash(bytes);
    if !owned {
        write_migration_asset(backend, name, bytes)?;
        asset_hashes.insert(name.to_string(), new_hash);
        return Ok(());
    }
    let expected_hash = match asset_hashes.get(name).copied() {
        Some(hash) if hash == new_hash => return Ok(()),
        other => other,
    };
    match backend.compare_and_swap(name, expected_hash, MAX_PATTERN_BYTES, bytes) {
        Ok(()) => {
            asset_hashes.insert(name.to_string(), new_hash);
            Ok(())
        }
        Err(CasError::Stale(Some(existing))) if existing == bytes => {
            asset_hashes.insert(name.to_string(), new_hash);
            Ok(())
        }
        Err(CasError::Stale(_)) => Err("changed concurrently in another session".into()),
        Err(CasError::Failed(e)) => Err(e),
    }
}

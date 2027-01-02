//! The pattern library in the preset store: imported (`.pat`) and defined patterns survive a
//! restart, as Photoshop keeps its Patterns panel.
//!
//! - `pattern-<hash>.pat`: one pattern per file (a one-pattern Photoshop `.pat`), written once
//!   when the pattern enters the library and deleted when it leaves it;
//! - `pattern-<hash>.preview.pat`: the same pattern shrunk to at most [`PREVIEW_SIDE`] px, for
//!   patterns larger than that;
//! - `patterns.json`: the library order, names and full sizes (renaming rewrites only this file),
//!   and the built-in patterns the user deleted, which stay deleted after a restart (#31570).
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

use super::{PresetBackend, missing_file};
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
    /// Built-in patterns the user deleted (by id), as the brush index's `hidden_builtins`. Missing
    /// in older files and left out when empty, so such an index is written as before. A value of
    /// the wrong type counts as missing: damage to this field doesn't hide the stored patterns.
    #[serde(default, skip_serializing_if = "Vec::is_empty", deserialize_with = "lenient_ids")]
    hidden_builtins: Vec<String>,
}

/// The strings of a JSON array; anything else is no ids.
fn lenient_ids<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    Ok(match value {
        serde_json::Value::Array(items) => items.into_iter().filter_map(|v| if let serde_json::Value::String(s) = v { Some(s) } else { None }).collect(),
        _ => Vec::new(),
    })
}

/// The store's view of the pattern files it owns.
#[derive(Default)]
pub(super) struct PatternFiles {
    /// The index as last loaded or written.
    pub index: Vec<Entry>,
    /// The deleted built-ins (ids) as last loaded or written: attaching the store removes them
    /// from the library.
    pub hidden_builtins: Vec<String>,
    /// `patterns.json` exists but failed to load: never written.
    pub index_skipped: bool,
    /// Pattern files that failed to load: never written or deleted.
    pub skipped: HashSet<String>,
    /// Patterns that couldn't be written (too large, I/O error), by id, with their revision
    /// ([`PatternLibrary::revs`]) then: not retried this session until the user brings in new
    /// pixels for them, so one failure is one warning.
    pub failed: HashMap<String, u64>,
    /// By id, the revision ([`PatternLibrary::revs`]) of the pixels last written to the pattern's files this session.
    /// An indexed pattern whose revision differs has new pixels the files don't hold: one deleted while the index
    /// couldn't be saved, then imported again under its id.
    pub saved_revs: HashMap<String, u64>,
    pub pixels_rev: u64,
    pub pending_removals: HashSet<String>,
    /// Files taken back from `pending_removals` because the library names their pattern again,
    /// until the index names them: still the store's own, so new pixels may overwrite them, also
    /// after a failed write or an index that couldn't be saved.
    pub reclaimed: HashSet<String>,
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
fn file_name(id: &str) -> String {
    format!("pattern-{:016x}.pat", hash(id))
}

fn preview_name(id: &str) -> String {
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

fn read_one(backend: &dyn PresetBackend, file: &str) -> Result<Pattern, String> {
    let mut v = photocraft_io::pattern_map::read_pat(&backend.read(file, MAX_PATTERN_BYTES)?)?;
    if v.is_empty() { Err("no pattern in the file".to_string()) } else { Ok(v.swap_remove(0)) }
}

/// A stored pattern's full pixels (named and identified as in `entry`).
pub(super) fn load_full(backend: &dyn PresetBackend, entry: &Entry) -> Result<Pattern, String> {
    let mut p = read_one(backend, &entry.file)?;
    p.id = entry.id.clone();
    p.name = entry.name.clone();
    p.source_mode = entry.source_mode;
    p.source_table = entry.source_table.clone();
    Ok(p)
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
    let (index, hidden) = match serde_json::from_slice::<IndexFile>(&bytes) {
        Ok(f) if f.version == 1 => (f.patterns, f.hidden_builtins),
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
    // Only built-in ids, once each: an edited index can't hide the user's own patterns.
    let builtins = crate::pattern_cmds::builtin();
    for id in hidden {
        if builtins.iter().any(|b| b.id == id) && !files.hidden_builtins.contains(&id) {
            files.hidden_builtins.push(id);
        }
    }
    let mut patterns = Vec::new();
    let mut seen = HashSet::new();
    for e in index.into_iter().take(MAX_PATTERNS) {
        // Only generated names: an edited index can't reach other files.
        if e.file != file_name(&e.id) || !seen.insert(e.id.clone()) {
            warnings.push(format!("patterns: entry \"{}\" skipped: bad file name", e.name));
            continue;
        }
        let loaded = if is_large(e.width, e.height) {
            // The preview; without one (a failed write), the full file once to make it.
            match read_one(backend, &preview_name(&e.id)) {
                Ok(mut p) => {
                    p.id = e.id.clone();
                    p.name = e.name.clone();
                    p.source_mode = e.source_mode;
                    p.source_table = e.source_table.clone();
                    Ok(Loaded { pattern: p, full: Some((e.width, e.height)) })
                }
                Err(_) => load_full(backend, &e).map(|p| Loaded { pattern: preview(&p), full: Some((p.width, p.height)) }),
            }
        } else {
            load_full(backend, &e).map(|p| Loaded { pattern: p, full: None })
        };
        match loaded {
            Ok(l) => {
                patterns.push(l);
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
pub(super) fn sync(backend: &dyn PresetBackend, files: &mut PatternFiles, library: &PatternLibrary, warnings: &mut Vec<String>) {
    let builtins = crate::pattern_cmds::builtin();
    let pixels_changed = files.pixels_rev != library.pixels_rev;
    let mut want: Vec<Entry> = library
        .items
        .iter()
        .filter(|p| !crate::pattern_cmds::is_pristine_builtin(p, &builtins))
        .map(|p| {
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
    // A queued removal of a file the library names again (the pattern came back under the same id)
    // is dropped: retrying it would delete that pattern's file. The file stays the store's own
    // (`reclaimed`) until the index names it, so the pattern's new pixels may overwrite it. A
    // reclaimed file whose pattern left the library again is queued again. The rest are tried again.
    let wanted_files: HashSet<String> = want.iter().flat_map(|e| [e.file.clone(), preview_name(&e.id)]).collect();
    let unwanted: Vec<String> = files.reclaimed.iter().filter(|f| !wanted_files.contains(*f)).cloned().collect();
    for f in unwanted {
        files.reclaimed.remove(&f);
        files.pending_removals.insert(f);
    }
    let reclaimed = &mut files.reclaimed;
    files.pending_removals.retain(|f| {
        if wanted_files.contains(f) {
            reclaimed.insert(f.clone());
            return false;
        }
        match backend.remove(f) {
            Ok(()) => false,
            Err(e) => {
                warnings.push(format!("Couldn't delete pattern file {f}: {e}"));
                true
            }
        }
    });
    // Built-ins that left the library: the user deleted them.
    let mut hidden: Vec<String> = builtins.iter().filter(|b| !library.items.iter().any(|p| p.id == b.id)).map(|b| b.id.clone()).collect();
    // Unreadable files stay listed (at the end) until the library takes their pattern back.
    for e in &files.index {
        if files.skipped.contains(&e.file) && !want.iter().any(|w| w.id == e.id) {
            want.push(e.clone());
        }
    }
    if want == files.index && hidden == files.hidden_builtins && !pixels_changed {
        return;
    }
    if files.index_skipped {
        warnings.push(format!("Couldn't save patterns: {PATTERNS_FILE} could not be read, so it was left unchanged"));
        files.index = want;
        files.hidden_builtins = hidden;
        return;
    }
    // The whole index must fit before any pattern file is written: a file the saved index doesn't
    // name is lost on the next start. Entries that fail below only make it smaller.
    if want.len() > MAX_PATTERNS {
        warnings.push("patterns: index count limit exceeded".into());
        return;
    }
    match serde_json::to_vec_pretty(&IndexFile { version: 1, patterns: want.clone(), hidden_builtins: hidden.clone() }) {
        Ok(b) if b.len() as u64 > MAX_PATTERN_INDEX_BYTES => {
            warnings.push("patterns: index byte limit exceeded".into());
            return;
        }
        Ok(_) => {}
        Err(e) => {
            warnings.push(format!("Couldn't save patterns: {e}"));
            return;
        }
    }
    let have: HashSet<&str> = files.index.iter().map(|e| e.id.as_str()).collect();
    let mut written = Vec::with_capacity(want.len());
    // Deleted built-ins whose id a pattern that couldn't be saved took over: still deleted on disk.
    let mut still_hidden: HashSet<String> = HashSet::new();
    for e in want {
        // A pattern that failed once this session is not encoded and tried again on every sync, and
        // its saved entry stays as it was: the files on disk still hold the old pixels.
        let rev = library.revs.get(&e.id).copied().unwrap_or(0);
        let failed = files.failed.get(&e.id) == Some(&rev);
        let saved = files.saved_revs.get(&e.id).copied().unwrap_or(0) == rev;
        // Already on disk (a preview in the library included: its pixels never left the disk).
        if files.skipped.contains(&e.file) || (!failed && ((have.contains(e.id.as_str()) && !pixels_changed && saved) || library.stored.contains_key(&e.id))) {
            written.push(e);
            continue;
        }
        let Some(p) = library.items.iter().find(|p| p.id == e.id) else { continue };
        // Each file on its own: a removal may have failed for the preview alone.
        let owned = |f: &str| have.contains(e.id.as_str()) || files.reclaimed.contains(f);
        let owned = Owned { file: owned(&e.file), preview: owned(&preview_name(&e.id)) };
        let result = if failed {
            Err(None)
        } else {
            write_pattern(backend, p, &e, owned).map_err(|(err, preview)| {
                // A preview written before the full file failed is the store's own: the next try may overwrite it.
                if let Some(preview) = preview {
                    files.reclaimed.insert(preview);
                }
                Some(err)
            })
        };
        match result {
            Ok(()) => {
                files.saved_revs.insert(e.id.clone(), rev);
                written.push(e);
            }
            Err(err) => {
                // The index still goes out, so the deleted built-ins are kept: a pattern that was
                // indexed keeps its entry (its file is the old one), a new one is left out, and a
                // deleted built-in whose id it took stays deleted.
                // Its name is the library's: the index holds names, the files only pixels.
                if let Some(old) = files.index.iter().find(|old| old.id == e.id) {
                    written.push(Entry { name: e.name.clone(), ..old.clone() });
                } else if files.hidden_builtins.contains(&e.id) {
                    still_hidden.insert(e.id.clone());
                }
                if let Some(err) = err {
                    warnings.push(err);
                    files.failed.insert(e.id, rev);
                }
            }
        }
    }
    if !still_hidden.is_empty() {
        hidden = builtins.iter().filter(|b| hidden.contains(&b.id) || still_hidden.contains(&b.id)).map(|b| b.id.clone()).collect();
    }
    // Nothing in `patterns.json` changed (only patterns that can't be saved differ): not rewritten.
    if written == files.index && hidden == files.hidden_builtins {
        files.pixels_rev = library.pixels_rev;
        return;
    }
    if written.len() > MAX_PATTERNS {
        warnings.push("patterns: index count limit exceeded".into());
        return;
    }
    let index = IndexFile { version: 1, patterns: written, hidden_builtins: hidden };
    let bytes = match serde_json::to_vec_pretty(&index) {
        Ok(b) => b,
        Err(e) => {
            warnings.push(format!("Couldn't save patterns: {e}"));
            return;
        }
    };
    if bytes.len() as u64 > MAX_PATTERN_INDEX_BYTES {
        warnings.push("patterns: index byte limit exceeded".into());
        return;
    }
    if let Err(e) = backend.write(PATTERNS_FILE, &bytes) {
        warnings.push(format!("Couldn't save patterns: {e}"));
        return;
    }
    // Files of patterns that left the library (written by an earlier index) are deleted only
    // once the new index no longer names them.
    let keep: HashSet<&str> = index.patterns.iter().map(|e| e.file.as_str()).collect();
    for e in &files.index {
        if !keep.contains(e.file.as_str()) && !files.skipped.contains(&e.file) {
            for f in [e.file.clone(), preview_name(&e.id)] {
                if let Err(err) = backend.remove(&f) {
                    warnings.push(format!("Couldn't delete pattern file {f}: {err}"));
                    files.pending_removals.insert(f);
                }
            }
        }
    }
    // Reclaimed files the saved index now names are owned through it.
    let named: HashSet<String> = index.patterns.iter().flat_map(|e| [e.file.clone(), preview_name(&e.id)]).collect();
    files.reclaimed.retain(|f| !named.contains(f));
    files.index = index.patterns;
    files.hidden_builtins = index.hidden_builtins;
    files.pixels_rev = library.pixels_rev;
}

/// Remove the built-ins `files` names as deleted from `library` (attaching the store). A stored
/// pattern under such an id is the user's own and stays, and so does one the session imported
/// before the store attached (`upserted`): an import of a deleted built-in brings it back.
pub(super) fn hide_deleted_builtins(library: &mut PatternLibrary, files: &PatternFiles, builtins: &[Pattern]) {
    let hidden = &files.hidden_builtins;
    if !hidden.is_empty() {
        let upserted = &library.upserted;
        library.items.retain(|q| !(hidden.contains(&q.id) && !upserted.contains(&q.id) && crate::pattern_cmds::is_pristine_builtin(q, builtins)));
    }
}

/// Which of a pattern's files the store may overwrite: its own (indexed, or queued for removal).
#[derive(Clone, Copy)]
struct Owned {
    file: bool,
    preview: bool,
}

/// Writes `p`'s files. `Err` carries the message and, when the preview was written before the full file failed, the
/// preview's file name.
fn write_pattern(backend: &dyn PresetBackend, p: &Pattern, e: &Entry, owned: Owned) -> Result<(), (String, Option<String>)> {
    let fail = |err: String| (format!("Couldn't save pattern \"{}\": {err}", p.name), None);
    let bytes = photocraft_io::pattern_map::write_pat(std::slice::from_ref(p)).map_err(|err| fail(err.to_string()))?;
    if bytes.len() as u64 > MAX_PATTERN_BYTES {
        return Err((format!("pattern \"{}\" is too large to save ({} MB limit)", p.name, MAX_PATTERN_BYTES >> 20), None));
    }
    let mut preview_written = None;
    if is_large(p.width, p.height) {
        // The preview first: a full file without one still loads (by making it).
        let small = photocraft_io::pattern_map::write_pat(&[preview(p)]).map_err(|err| fail(err.to_string()))?;
        let name = preview_name(&e.id);
        write_asset(backend, &name, &small, owned.preview).map_err(fail)?;
        preview_written = Some(name);
    }
    write_asset(backend, &e.file, &bytes, owned.file).map_err(|err| (fail(err).0, preview_written))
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
        let index = serde_json::to_vec_pretty(&IndexFile { version: 1, patterns: entries.clone(), hidden_builtins: Vec::new() }).map_err(|e| e.to_string())?;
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
        backend.write(PATTERNS_FILE, &index)?;
        Ok(())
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
    match backend.read(name, MAX_PATTERN_BYTES) {
        Ok(existing) if existing == bytes => Ok(()),
        Ok(_) => Err(format!("unrecognized existing asset {name} preserved")),
        Err(e) if missing_file(&e) => backend.write(name, bytes),
        Err(e) => Err(format!("existing asset {name} preserved: {e}")),
    }
}

fn write_asset(backend: &dyn PresetBackend, name: &str, bytes: &[u8], owned: bool) -> Result<(), String> {
    if owned { backend.write(name, bytes) } else { write_migration_asset(backend, name, bytes) }
}

#[cfg(test)]
#[path = "deleted_builtin_patterns_tests.rs"]
mod deleted_builtin_patterns_tests;

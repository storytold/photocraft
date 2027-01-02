//! Unpacking a `.zip` LUT pack. `craft-zip` bounds what is indexed; the `zip` crate it is built on
//! unpacks (stored and deflated entries). Only LUT files are extracted, into a directory of the
//! caller's choosing, under names rebuilt from a restricted character set (a hostile archive cannot
//! write elsewhere).
//!
//! An archive is taken whole or not at all where its integrity is concerned: a LUT entry whose two
//! headers disagree, whose length is not the declared one or whose checksum is wrong refuses the
//! archive, also when its other entries can be read, so a damaged download never replaces an
//! installed pack. An intact entry this reader cannot use (encrypted, another compression method, too
//! large, an odd path) is left out and reported with the reason, like a file of a folder.

use std::fs;
use std::io::{ErrorKind, Read};
use std::path::Path;

use zip::read::ZipReadOptions;
use zip::result::ZipError;

use super::names::Names;
use super::{MAX_DEPTH, MAX_FILES, MAX_LUT_BYTES, is_lut};

/// Most entries indexed, LUTs or not.
const MAX_ENTRIES: u64 = 65_535;
/// Largest trailing metadata read (tens of thousands of entries with long names).
const MAX_METADATA_BYTES: u64 = 16 << 20;

type Archive = zip::ZipArchive<craft_zip::MetadataReader<fs::File>>;

/// Index the archive `f`, or why it cannot be trusted as a whole.
fn open(mut f: fs::File) -> Result<Archive, String> {
    let damaged = |e: String| format!("not a zip file, or a damaged zip file ({e})");
    craft_zip::check_entry_count_seekable(&mut f, MAX_ENTRIES).map_err(|e| if e.is_limit() { e.to_string() } else { damaged(e.to_string()) })?;
    let (reader, indexing) = craft_zip::MetadataReader::new(f, MAX_METADATA_BYTES).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(reader).map_err(|e| damaged(e.to_string()))?;
    indexing.finish();
    // The index keeps one entry per name, so the others would go missing without a word.
    if archive.has_duplicate_names() {
        return Err("damaged zip file (two entries have the same name)".into());
    }
    // Entries that share their data are how a small archive unpacks to a huge one.
    if archive.has_overlapping_files().map_err(|e| damaged(e.to_string()))? {
        return Err("damaged zip file (its entries overlap)".into());
    }
    Ok(archive)
}

/// The components of the LUT entry `name`, or why its path cannot be used. `None` for what a folder
/// install passes over too: other files, directories, and hidden or `__MACOSX` entries.
fn lut_parts(name: &str) -> Option<Result<Vec<String>, String>> {
    let norm = name.replace('\\', "/");
    let parts: Vec<&str> = norm.split('/').collect();
    let dots = |p: &str| p == "." || p == "..";
    if norm.ends_with('/') || !is_lut(Path::new(&norm)) || parts.iter().any(|p| *p == "__MACOSX" || (p.starts_with('.') && !dots(p))) {
        return None;
    }
    if norm.contains(':') || parts.iter().any(|p| p.is_empty() || dots(p)) {
        return Some(Err("its path in the archive is not a plain relative one".into()));
    }
    if parts.len() > MAX_DEPTH + 1 {
        return Some(Err(format!("more than {MAX_DEPTH} folders deep")));
    }
    Some(Ok(parts.into_iter().map(str::to_string).collect()))
}

/// Why an entry gave no bytes.
enum Refused {
    /// It is intact as far as can be told, but not usable here.
    Unusable(String),
    /// The archive is not what its author packed.
    Damaged(String),
    /// Unpacking it would go over the budget.
    OverBudget,
}

/// The unpacked bytes of the entry at `index`: exactly as many as both of its headers declare, with
/// the checksum they declare. `left` is what may still be unpacked.
fn unpack(archive: &mut Archive, index: usize, left: u64) -> Result<Vec<u8>, Refused> {
    let mut entry = archive.by_index_with_options(index, ZipReadOptions::new().enforce_header_consistency(true)).map_err(|e| match e {
        ZipError::UnsupportedArchive(ZipError::PASSWORD_REQUIRED) => Refused::Unusable("encrypted zip entry".into()),
        ZipError::UnsupportedArchive(_) | ZipError::CompressionMethodNotSupported(_) => Refused::Unusable(e.to_string()),
        e => Refused::Damaged(e.to_string()),
    })?;
    let declared = entry.size();
    if declared > MAX_LUT_BYTES {
        return Err(Refused::Unusable(format!("file too large (over {MAX_LUT_BYTES} bytes)")));
    }
    if declared > left {
        return Err(Refused::OverBudget);
    }
    // One byte past the declared size tells an entry that is longer from one that ends there. The
    // reader compares the checksum at the entry's end, and names a method it lacks at the first read.
    let mut data = Vec::new();
    entry.by_ref().take(declared + 1).read_to_end(&mut data).map_err(|e| match e.kind() {
        ErrorKind::Unsupported => Refused::Unusable(e.to_string()),
        _ => Refused::Damaged(e.to_string()),
    })?;
    if data.len() as u64 != declared {
        return Err(Refused::Damaged(format!("{} bytes long where {declared} are declared", data.len())));
    }
    Ok(data)
}

/// Extract the LUT files of the archive `zip` into `dest` (created) and return the LUT entries left
/// out, as `(path in the archive, reason)`. A damaged archive is refused (see the module header), and
/// `dest` may then hold some of its files: the caller removes it. `budget` bounds the total extracted
/// size; going over it refuses with the library-size message for `cap`. `progress` returns `false` to
/// cancel.
pub(super) fn extract(zip: &Path, dest: &Path, budget: u64, cap: u64, progress: &mut dyn FnMut(f32, &str) -> bool) -> Result<Vec<(String, String)>, String> {
    let shown = zip.display();
    let f = fs::File::open(zip).map_err(|e| format!("{shown}: {e}"))?;
    let mut archive = open(f).map_err(|e| format!("{shown}: {e}"))?;
    let (mut wanted, mut skipped) = (Vec::new(), Vec::new());
    for index in 0..archive.len() {
        let entry = archive.by_index_raw(index).map_err(|e| format!("{shown}: damaged zip file ({e})"))?;
        let name = entry.name().map_err(|e| format!("{shown}: damaged zip file ({e})"))?.into_owned();
        match lut_parts(&name) {
            Some(Ok(parts)) => wanted.push((index, name, parts)),
            Some(Err(why)) => skipped.push((name, why)),
            None => {}
        }
    }
    if wanted.is_empty() && skipped.is_empty() {
        return Err(format!("no .cube, .3dl or .look files found in {shown}"));
    }
    if wanted.len() > MAX_FILES {
        return Err(format!("more than {MAX_FILES} LUT files in {shown}"));
    }
    fs::create_dir_all(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    let (mut used, mut names, mut written) = (0u64, Names::default(), 0usize);
    for (i, (index, name, parts)) in wanted.iter().enumerate() {
        if !progress(i as f32 / wanted.len() as f32 * 0.5, name) {
            return Err("cancelled".into());
        }
        let data = match unpack(&mut archive, *index, budget.saturating_sub(used)) {
            Ok(data) => data,
            Err(Refused::OverBudget) => return Err(super::budget::grow_error(cap)),
            Err(Refused::Damaged(why)) => return Err(format!("{shown}: damaged zip file ({name}: {why})")),
            Err(Refused::Unusable(why)) => {
                skipped.push((name.clone(), why));
                continue;
            }
        };
        used = used.saturating_add(data.len() as u64);
        let path = names.claim(parts).split('/').fold(dest.to_path_buf(), |p, part| p.join(part));
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|er| format!("{}: {er}", parent.display()))?;
        }
        fs::write(&path, &data).map_err(|er| format!("{}: {er}", path.display()))?;
        written += 1;
    }
    match skipped.first() {
        Some((file, why)) if written == 0 => Err(format!("none of the {} LUT files in {shown} can be used (first problem: {file}: {why})", skipped.len())),
        _ => Ok(skipped),
    }
}

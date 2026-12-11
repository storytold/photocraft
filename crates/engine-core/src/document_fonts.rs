//! Fonts that travel with a document: a `Document Fonts` folder beside a file that is opened
//! holds the fonts its type uses, so they work without being installed (#5464). Opening the file
//! registers each face in the folder with the shared text engine, where the type layers and the
//! font lists find them, for the rest of the session.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// The folder name looked for beside an opened file.
pub const FOLDER: &str = "Document Fonts";

/// Font files read from one folder at most; the rest are skipped.
pub const MAX_FILES: usize = 512;
/// The largest font file read (a big CJK collection is under this).
pub const MAX_FILE_BYTES: u64 = 256 * 1024 * 1024;

/// Font files already registered this session, by path, with the families each gave, so opening
/// a second document from the same folder registers nothing twice. A file that gave no family is
/// not kept, so a broken font replaced by a good one loads on the next open.
fn registered() -> &'static Mutex<HashMap<PathBuf, Vec<String>>> {
    static REGISTERED: OnceLock<Mutex<HashMap<PathBuf, Vec<String>>>> = OnceLock::new();
    REGISTERED.get_or_init(Default::default)
}

/// Registers the fonts in the `Document Fonts` folder beside `document` and returns the families
/// the folder provides, sorted. No folder, or nothing readable in it, gives an empty list.
///
/// Only regular font files directly in the folder are read, and only ones that stay inside the
/// document's own folder once links are followed.
pub fn activate(document: &Path) -> Vec<String> {
    if cfg!(target_arch = "wasm32") {
        return Vec::new();
    }
    let Some(dir) = document.parent() else {
        return Vec::new();
    };
    let dir = if dir.as_os_str().is_empty() { Path::new(".") } else { dir };
    let Ok(base) = dir.canonicalize() else {
        return Vec::new();
    };
    let Ok(folder) = base.join(FOLDER).canonicalize() else {
        return Vec::new();
    };
    if !folder.starts_with(&base) || !folder.is_dir() {
        return Vec::new();
    }
    let Ok(entries) = std::fs::read_dir(&folder) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| is_font_file(p))
        .filter_map(|p| p.canonicalize().ok())
        .filter(|p| p.starts_with(&base) && p.is_file())
        .collect();
    files.sort();
    files.dedup();
    files.truncate(MAX_FILES);

    let families = files.into_iter().flat_map(|file| register(file.clone(), || read_font(&file))).collect();
    sorted(families)
}

/// Registers the font file known as `key`, read by `read` unless it is already registered, and
/// returns its families. Callers that hold their own read authority (the automation workspace)
/// read through it and use this for the session's bookkeeping.
pub fn register(key: PathBuf, read: impl FnOnce() -> Option<Vec<u8>>) -> Vec<String> {
    if let Some(names) = registered().lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return names.clone();
    }
    let Some(bytes) = read() else {
        return Vec::new();
    };
    let names = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner()).register_font_data(bytes);
    if !names.is_empty() {
        registered().lock().unwrap_or_else(|e| e.into_inner()).insert(key, names.clone());
    }
    names
}

/// `families` sorted case-insensitively without repeats, as an open reports them.
pub fn sorted(mut families: Vec<String>) -> Vec<String> {
    families.sort_by_key(|n| n.to_lowercase());
    families.dedup();
    families
}

/// Whether `path` has a font file extension the folder is read for.
pub fn is_font_file(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| ["ttf", "otf", "ttc", "otc"].iter().any(|x| e.eq_ignore_ascii_case(x)))
}

fn read_font(path: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    let file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    if len > MAX_FILE_BYTES {
        return None;
    }
    let mut bytes = Vec::with_capacity(usize::try_from(len).ok()?);
    file.take(MAX_FILE_BYTES).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

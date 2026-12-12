//! Fonts that travel with a document: a `Document Fonts` folder beside a file that is opened
//! holds the fonts its type uses, so they work without being installed (#5464). Opening the file
//! registers each face in the folder with the shared text engine, where the type layers and the
//! font lists find them, for the rest of the session.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

/// The folder name looked for beside an opened file.
pub const FOLDER: &str = "Document Fonts";

/// Font files read from one folder at most; the rest are skipped.
pub const MAX_FILES: usize = 512;
/// The largest font file read (a big CJK collection is under this).
pub const MAX_FILE_BYTES: u64 = 256 * 1024 * 1024;

/// What a font file was when it was registered: its length, modification time and, where the
/// platform has one, its file identity. A path whose file no longer matches is read again, so a
/// font replaced under the same name loads on the next open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    len: u64,
    modified: Option<SystemTime>,
    id: Option<(u64, u64)>,
}

impl Stamp {
    /// A stamp from a file's length, modification time and (device, inode) identity.
    pub fn new(len: u64, modified: Option<SystemTime>, id: Option<(u64, u64)>) -> Self {
        Self { len, modified, id }
    }

    fn of(metadata: &std::fs::Metadata) -> Self {
        #[cfg(unix)]
        let id = {
            use std::os::unix::fs::MetadataExt;
            Some((metadata.dev(), metadata.ino()))
        };
        #[cfg(not(unix))]
        let id = None;
        Self::new(metadata.len(), metadata.modified().ok(), id)
    }
}

/// Font files already registered this session, by path, with the file they were and the families
/// they gave, so opening a second document from the same folder registers nothing twice. A file
/// that gave no family is not kept, so a broken font replaced by a good one loads on the next open.
type Registered = HashMap<PathBuf, (Stamp, Vec<String>)>;

fn registered() -> &'static Mutex<Registered> {
    static REGISTERED: OnceLock<Mutex<Registered>> = OnceLock::new();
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
    let mut files: Vec<(PathBuf, Stamp)> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| is_font_file(p))
        .filter_map(|p| p.canonicalize().ok())
        .filter(|p| p.starts_with(&base))
        .filter_map(|p| {
            let metadata = std::fs::metadata(&p).ok().filter(|m| m.is_file())?;
            Some((p, Stamp::of(&metadata)))
        })
        .collect();
    files.sort_by(|a, b| a.0.cmp(&b.0));
    files.dedup_by(|a, b| a.0 == b.0);
    files.truncate(MAX_FILES);

    let families = files.into_iter().flat_map(|(file, stamp)| register(file.clone(), stamp, || read_font(&file, stamp))).collect();
    sorted(families)
}

/// Registers the font file known as `key`, read by `read` unless it is already registered as the
/// file `stamp` describes, and returns its families. Callers that hold their own read authority
/// (the automation workspace) read through it and use this for the session's bookkeeping.
pub fn register(key: PathBuf, stamp: Stamp, read: impl FnOnce() -> Option<Vec<u8>>) -> Vec<String> {
    if let Some((_, names)) = registered().lock().unwrap_or_else(|e| e.into_inner()).get(&key).filter(|(s, _)| *s == stamp) {
        return names.clone();
    }
    let Some(bytes) = read() else {
        return Vec::new();
    };
    let names = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner()).register_font_data(bytes);
    if !names.is_empty() {
        registered().lock().unwrap_or_else(|e| e.into_inner()).insert(key, (stamp, names.clone()));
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

/// The font file at `path`, if the file opened is still the regular file `stamp` describes. The
/// open neither follows a link swapped in after the scan nor waits on a FIFO without a writer.
fn read_font(path: &Path, stamp: Stamp) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags((rustix::fs::OFlags::NONBLOCK | rustix::fs::OFlags::NOFOLLOW).bits() as i32);
    }
    let file = options.open(path).ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || Stamp::of(&metadata) != stamp || metadata.len() > MAX_FILE_BYTES {
        return None;
    }
    let mut bytes = Vec::with_capacity(usize::try_from(metadata.len()).ok()?);
    file.take(MAX_FILE_BYTES).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    // rustix has no `mkfifoat` on Apple platforms.
    #[cfg(target_os = "linux")]
    #[test]
    fn read_font_refuses_a_fifo_without_waiting() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let fifo = dir.path().join("swapped.ttf");
        rustix::fs::mkfifoat(rustix::fs::CWD, &fifo, rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR)?;
        let stamp = Stamp::of(&std::fs::metadata(&fifo)?);
        assert!(read_font(&fifo, stamp).is_none());
        Ok(())
    }

    #[test]
    fn read_font_refuses_a_link_swapped_in_for_the_scanned_file() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let outside = dir.path().join("outside.ttf");
        std::fs::write(&outside, b"font bytes")?;
        let path = dir.path().join("font.ttf");
        std::os::unix::fs::symlink(&outside, &path)?;
        let stamp = Stamp::of(&std::fs::metadata(&outside)?);
        assert!(read_font(&path, stamp).is_none());
        assert!(read_font(&outside, stamp).is_some());
        Ok(())
    }
}

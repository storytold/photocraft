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
/// The bytes of font files read from one folder at most; the rest are skipped.
pub const MAX_FOLDER_BYTES: u64 = 1024 * 1024 * 1024;
/// The bytes of document fonts a session keeps at most. The shared engine never releases a
/// registered font, so this bounds what folders opened over a session can pin.
pub const MAX_SESSION_BYTES: u64 = 2 * 1024 * 1024 * 1024;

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

/// What a font file gave when it was registered, kept so opening a second document from the same
/// folder registers nothing twice. A file that gave no family is kept too (with no names), under
/// its stamp, so a corrupt font is not read and parsed again on every open while a fixed one,
/// whose stamp differs, still loads on the next open.
struct Registry {
    files: HashMap<PathBuf, (Stamp, Vec<String>)>,
    /// Bytes of the fonts handed to the shared engine, which never releases one.
    bytes: u64,
}

impl Registry {
    /// What [`register`] answers without reading the file: it is registered already, as the file `stamp` describes,
    /// or there is no room for it. `None` when it is to be read and registered.
    fn answer(&self, key: &Path, stamp: Stamp) -> Option<Result<Vec<String>, Skip>> {
        let known = match self.files.get(key) {
            Some((s, names)) if *s == stamp => Some(names),
            _ if stamp.id.is_some() => self.files.values().find(|(s, _)| *s == stamp).map(|(_, names)| names),
            _ => None,
        };
        match known {
            Some(names) if names.is_empty() => Some(Err(Skip::Unreadable)),
            Some(names) => Some(Ok(names.clone())),
            None => (self.bytes.saturating_add(stamp.len) > MAX_SESSION_BYTES).then_some(Err(Skip::SessionBudget)),
        }
    }
}

fn registry() -> &'static Mutex<Registry> {
    static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(Registry { files: HashMap::new(), bytes: 0 }))
}

/// Why a font file gave no families.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skip {
    /// The file could not be read as the file it was scanned as, or holds no font.
    Unreadable,
    /// Registering it would pass the bytes a session keeps for document fonts.
    SessionBudget,
}

/// The font files an open left out, counted by reason, so the open can say so.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Skipped {
    /// The `Document Fonts` folder itself could not be read, or is a link out of the document's folder.
    pub folder: bool,
    /// Files past the per-folder file cap.
    pub too_many: usize,
    /// Files above the per-file size cap.
    pub too_large: usize,
    /// Files that would pass the per-folder or per-session byte budget.
    pub over_budget: usize,
    /// Files that could not be opened, resolve outside the document's folder, changed after the
    /// scan or hold no font.
    pub unreadable: usize,
}

impl Skipped {
    /// The result of one [`register`]: its families, counting the file when it gave none.
    pub fn take(&mut self, result: Result<Vec<String>, Skip>) -> Vec<String> {
        match result {
            Ok(names) => names,
            Err(Skip::Unreadable) => {
                self.unreadable += 1;
                Vec::new()
            }
            Err(Skip::SessionBudget) => {
                self.over_budget += 1;
                Vec::new()
            }
        }
    }

    /// Warnings for an open's result, empty when nothing was left out.
    pub fn warnings(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.folder {
            out.push(format!("The {FOLDER} folder could not be read, so its fonts are not loaded."));
        }
        let counted = [
            (self.too_many, format!("more than {MAX_FILES} font files in the {FOLDER} folder")),
            (self.too_large, format!("larger than {} MiB", MAX_FILE_BYTES >> 20)),
            (self.over_budget, "over the size limit for fonts loaded from document folders".to_string()),
            (self.unreadable, "unreadable, outside the document's folder, changed while opening, or not a font".to_string()),
        ];
        for (n, why) in counted {
            if n > 0 {
                out.push(format!("{n} font file{} in the {FOLDER} folder not loaded: {why}.", if n == 1 { "" } else { "s" }));
            }
        }
        out
    }
}

/// What opening a document did with the fonts beside it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Activation {
    /// The families the folder provides, sorted.
    pub families: Vec<String>,
    /// What was left out, for the open's warnings; empty when everything was loaded.
    pub warnings: Vec<String>,
}

/// Registers the fonts in the `Document Fonts` folder beside `document` and returns the families
/// the folder provides, sorted, with warnings for the files left out. No folder, or nothing
/// readable in it, gives no families.
///
/// Only regular font files directly in the folder are read, and only ones that stay inside the
/// document's own folder once links are followed.
pub fn activate(document: &Path) -> Activation {
    activate_with(document, |_, _| true)
}

/// [`activate`], calling `step(done, total)` before each font file is read; it returns `false`
/// to stop (a cancelled job), which leaves the rest unread.
pub fn activate_with(document: &Path, mut step: impl FnMut(usize, usize) -> bool) -> Activation {
    let mut skipped = Skipped::default();
    if cfg!(target_arch = "wasm32") {
        return Activation::default();
    }
    let Some(dir) = document.parent() else {
        return Activation::default();
    };
    let dir = if dir.as_os_str().is_empty() { Path::new(".") } else { dir };
    let Ok(base) = dir.canonicalize() else {
        return Activation::default();
    };
    let folder = match base.join(FOLDER).canonicalize() {
        Ok(folder) => folder,
        Err(e) => {
            skipped.folder = e.kind() != std::io::ErrorKind::NotFound;
            return Activation { families: Vec::new(), warnings: skipped.warnings() };
        }
    };
    if !folder.starts_with(&base) || !folder.is_dir() {
        skipped.folder = !folder.starts_with(&base);
        return Activation { families: Vec::new(), warnings: skipped.warnings() };
    }
    let Ok(entries) = std::fs::read_dir(&folder) else {
        skipped.folder = true;
        return Activation { families: Vec::new(), warnings: skipped.warnings() };
    };
    let mut names: Vec<PathBuf> = entries.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| is_font_file(p)).collect();
    // By entry name, as the automation route orders them, so both keep the same files past the caps.
    names.sort();
    let mut files: Vec<(PathBuf, Stamp)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for name in names {
        let Ok(path) = name.canonicalize() else {
            skipped.unreadable += 1;
            continue;
        };
        if !path.starts_with(&base) {
            skipped.unreadable += 1;
            continue;
        }
        let Some(metadata) = std::fs::metadata(&path).ok().filter(|m| m.is_file()) else {
            continue;
        };
        let stamp = Stamp::of(&metadata);
        // Links, hard or symbolic, to one font are read once and take one place in the caps.
        if seen.insert(stamp.id.ok_or_else(|| path.clone())) {
            files.push((path, stamp));
        }
    }
    let files = select(files, |(_, stamp)| stamp.len, &mut skipped);

    let total = files.len();
    let mut families = Vec::new();
    for (done, (file, stamp)) in files.into_iter().enumerate() {
        if !step(done, total) {
            break;
        }
        families.extend(skipped.take(register(file.clone(), stamp, || read_font(&file, stamp))));
    }
    Activation { families: sorted(families), warnings: skipped.warnings() }
}

/// The candidates, in order, that fit the caps: at most [`MAX_FILES`] files, none above
/// [`MAX_FILE_BYTES`], and [`MAX_FOLDER_BYTES`] together. `len` is a candidate's size in bytes;
/// what is left out is counted in `skipped`.
pub fn select<T>(candidates: Vec<T>, len: impl Fn(&T) -> u64, skipped: &mut Skipped) -> Vec<T> {
    let mut kept = Vec::new();
    let mut bytes = 0u64;
    for candidate in candidates {
        let size = len(&candidate);
        if size > MAX_FILE_BYTES {
            skipped.too_large += 1;
        } else if kept.len() >= MAX_FILES {
            skipped.too_many += 1;
        } else if bytes + size > MAX_FOLDER_BYTES {
            skipped.over_budget += 1;
        } else {
            bytes += size;
            kept.push(candidate);
        }
    }
    kept
}

/// Registers the font file known as `key`, read by `read` unless it is already registered as the
/// file `stamp` describes, and returns its families. Callers that hold their own read authority
/// (the automation workspace) read through it and use this for the session's bookkeeping. `read`
/// must give the bytes of the file the stamp describes and refuse any other.
///
/// The registry is not locked while `read` runs: the file may be on a server that doesn't answer,
/// and the fonts of every other open would wait for it. Two opens at once can so both read a font,
/// but only the first to finish registers it. The same file under another spelling of its path
/// (equal stamp with a file identity) is the same font.
pub fn register(key: PathBuf, stamp: Stamp, read: impl FnOnce() -> Option<Vec<u8>>) -> Result<Vec<String>, Skip> {
    let lock = || registry().lock().unwrap_or_else(|e| e.into_inner());
    let answer = lock().answer(&key, stamp);
    if let Some(answer) = answer {
        return answer;
    }
    let bytes = read().ok_or(Skip::Unreadable)?;
    // Another open may have registered this font, or used up the room, during the read.
    let mut registry = lock();
    if let Some(answer) = registry.answer(&key, stamp) {
        return answer;
    }
    let len = bytes.len() as u64;
    let names = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner()).register_font_data(bytes);
    if !names.is_empty() {
        registry.bytes = registry.bytes.saturating_add(len);
    }
    registry.files.insert(key, (stamp, names.clone()));
    if names.is_empty() { Err(Skip::Unreadable) } else { Ok(names) }
}

/// `families` sorted case-insensitively without repeats, as an open reports them.
pub fn sorted(mut families: Vec<String>) -> Vec<String> {
    // Ties on the lowercase key break on the name itself, so equal names end up adjacent.
    families.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| a.cmp(b)));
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
    // One byte past the length the stamp describes shows a file that grew after the check.
    let mut bytes = Vec::with_capacity(usize::try_from(metadata.len()).ok()?);
    file.take(metadata.len() + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 == metadata.len()).then_some(bytes)
}

#[cfg(test)]
mod register_tests {
    use super::*;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    fn stamp(len: usize) -> Stamp {
        Stamp::new(len as u64, None, None)
    }

    /// The other open's file is on a server that doesn't answer: its read ends only when the test says so.
    #[test]
    fn a_read_that_does_not_end_holds_up_no_other_font() {
        let font: &'static [u8] = &photocraft_text::fonts::INTER_REGULAR;
        let (reading, read_started) = channel();
        let (answer, server) = channel::<()>();
        let stalled = std::thread::spawn(move || {
            register(PathBuf::from("stalled-read/server.ttf"), stamp(1), || {
                reading.send(()).unwrap();
                let _ = server.recv();
                None
            })
        });
        read_started.recv().unwrap();
        let (done, other) = channel();
        std::thread::spawn(move || done.send(register(PathBuf::from("stalled-read/local.ttf"), stamp(font.len()), || Some(font.to_vec()))));
        let families = other.recv_timeout(Duration::from_secs(60)).expect("the local font waits for the server");
        assert!(families.is_ok_and(|f| !f.is_empty()));
        drop(answer);
        assert_eq!(stalled.join().unwrap(), Err(Skip::Unreadable));
    }

    /// Two opens of one folder can read a file at once. What the first one registered is kept: the second one's
    /// bytes, no font here so that using them would show, are dropped.
    #[test]
    fn a_font_registered_during_the_read_is_not_registered_again() {
        let font: &'static [u8] = &photocraft_text::fonts::INTER_REGULAR;
        let register_font = |read: &dyn Fn() -> Vec<u8>| register(PathBuf::from("read-twice/font.ttf"), stamp(font.len()), || Some(read()));
        let (send, first) = channel();
        let second = register_font(&|| {
            // On a thread, so that a lock held here fails the test instead of hanging it.
            let send = send.clone();
            std::thread::spawn(move || send.send(register(PathBuf::from("read-twice/font.ttf"), stamp(font.len()), || Some(font.to_vec()))));
            check_first(&first);
            b"not a font".to_vec()
        });
        assert!(second.is_ok_and(|f| !f.is_empty()));
    }

    fn check_first(first: &std::sync::mpsc::Receiver<Result<Vec<String>, Skip>>) {
        let families = first.recv_timeout(Duration::from_secs(60)).expect("the first open waits for the second one's read");
        assert!(families.is_ok_and(|f| !f.is_empty()));
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn sorted_leaves_no_repeats_when_spellings_interleave() {
        let families = ["Inter", "inter", "Inter"].map(String::from).to_vec();
        assert_eq!(sorted(families), ["Inter", "inter"]);
    }

    #[test]
    fn select_keeps_files_in_order_within_the_caps() {
        let mut skipped = Skipped::default();
        let sizes = vec![1, MAX_FILE_BYTES + 1, MAX_FILE_BYTES, MAX_FILE_BYTES, MAX_FILE_BYTES, MAX_FILE_BYTES, 2];
        let kept = select(sizes, |s| *s, &mut skipped);
        assert_eq!(kept, [1, MAX_FILE_BYTES, MAX_FILE_BYTES, MAX_FILE_BYTES, 2]);
        assert_eq!((skipped.too_large, skipped.over_budget), (1, 1));
        assert_eq!(skipped.warnings().len(), 2);
    }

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

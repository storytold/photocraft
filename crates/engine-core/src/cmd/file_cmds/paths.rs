use super::{EngineError, Result, Session, is_history_only};

// ---------- file system (native only) ----------

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn is_file(path: &str) -> bool {
    std::path::Path::new(path).is_file()
}

#[cfg(target_arch = "wasm32")]
pub(super) fn is_file(_path: &str) -> bool {
    false
}

#[cfg(not(target_arch = "wasm32"))]
/// Every file the engine opens is read here: in bounded reads, with a clear error when it does
/// not fit in memory (see [`photocraft_format::read`]).
pub(crate) fn read_file(path: &str) -> Result<Vec<u8>> {
    photocraft_format::read_file(std::path::Path::new(path)).map_err(|e| EngineError::Other(format!("{path}: {e}")))
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn read_file(path: &str) -> Result<Vec<u8>> {
    Err(EngineError::Other(format!("cannot read {path}: no file system on the web")))
}

#[cfg(not(target_arch = "wasm32"))]
/// [`read_file`] with the caller's own byte limit: a larger file is refused without being read,
/// for a caller that has to fit it into what is left of a memory budget. The `io::Error` is
/// returned as is, so the caller can tell a file over its limit (`FileTooLarge`, `OutOfMemory`)
/// from one it could not open or read.
pub(crate) fn read_file_limited(path: &str, max: u64) -> std::io::Result<Vec<u8>> {
    photocraft_format::read_file_limited(std::path::Path::new(path), max)
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn read_file_limited(path: &str, _max: u64) -> std::io::Result<Vec<u8>> {
    Err(std::io::Error::new(std::io::ErrorKind::Unsupported, format!("cannot read {path}: no file system on the web")))
}

#[cfg(not(target_arch = "wasm32"))]
/// Every file the engine writes goes through here: crash-safe (temp file + fsync + rename, see
/// [`photocraft_format::atomic`]), so a failed save never destroys the previous file.
pub(crate) fn write_file(path: &str, bytes: &[u8]) -> Result<()> {
    photocraft_format::atomic_write(std::path::Path::new(path), bytes).map_err(|e| EngineError::Other(e.to_string()))
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn write_file(path: &str, _bytes: &[u8]) -> Result<()> {
    Err(EngineError::Other(format!("cannot write {path}: no file system on the web")))
}

/// Files of a folder that look like images we can open, sorted by name.
pub fn list_images(dir: &str) -> Result<Vec<String>> {
    list_files(dir, false)
}

/// Whether `path` names a file the batch commands open as an image: [`list_images`]'s rule, for
/// a dialog that picks files one by one (Load Files into Stack's Browse…, #14005).
pub fn is_openable_image(path: &str) -> bool {
    openable_name(path)
}

/// Sorted regular files, optionally retaining unsupported names for per-file Batch errors.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn list_files(dir: &str, include_non_images: bool) -> Result<Vec<String>> {
    let mut out: Vec<_> = list_file_paths(std::path::Path::new(dir), include_non_images)?.into_iter().map(|path| path.to_string_lossy().into_owned()).collect();
    out.sort();
    Ok(out)
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn list_file_paths(dir: &std::path::Path, include_non_images: bool) -> Result<Vec<std::path::PathBuf>> {
    let read_error = |error| EngineError::Other(format!("{}: {error}", dir.display()));
    let rd = std::fs::read_dir(dir).map_err(read_error)?;
    let mut out = Vec::new();
    for entry in rd {
        let path = entry.map_err(read_error)?.path();
        if !include_non_images && !openable_name(&path.file_name().unwrap_or_default().to_string_lossy()) {
            continue;
        }
        match std::fs::metadata(&path) {
            Ok(metadata) if metadata.is_file() => out.push(path),
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {} // broken link or entry removed during traversal
            Err(error) => return Err(EngineError::Other(format!("{}: {error}", path.display()))),
        }
    }
    Ok(out)
}

#[cfg(target_arch = "wasm32")]
pub(super) fn list_files(dir: &str, _include_non_images: bool) -> Result<Vec<String>> {
    Err(EngineError::Other(format!("cannot list {dir}: no file system on the web")))
}

/// The web has no folder entries to filter: every name passes, as before.
#[cfg(target_arch = "wasm32")]
pub fn openable_name(_path: &str) -> bool {
    true
}

/// Whether a folder entry is one the batch commands open: an `OPENABLE` extension, an extension
/// of a format `photocraft-codecs` reads in this build, or GIMP's gzipped `.xcf.gz`, whose last
/// extension alone says nothing.
#[cfg(not(target_arch = "wasm32"))]
pub fn openable_name(path: &str) -> bool {
    let lower = file_name(path).to_ascii_lowercase();
    lower.ends_with(".xcf.gz")
        || lower.rsplit_once('.').is_some_and(|(_, ext)| OPENABLE.contains(&ext) || photocraft_codecs::from_extension(ext).is_some_and(|f| f.caps().read))
}

/// Extensions the batch commands pick up from a folder besides the codec formats: the document
/// and vector formats `photocraft_io::import` reads outside `photocraft-codecs`, and the camera
/// raws whose usual files `photocraft_raw::decode` develops. Not CR3, ORF, RAF, RW2, SRF or SR2:
/// CR3, compressed ORF and RAF and RW2 raw formats other than 3, 4 and 5 aren't decoded yet, and
/// import falls back to the embedded JPEG preview with only a warning, which a batch must not
/// process silently. Also `.tx` render textures: they open as the TIFF they are, but `tx` isn't a
/// TIFF extension, so a save under that name isn't a plain TIFF without its MIP levels.
#[cfg(not(target_arch = "wasm32"))]
const OPENABLE: &[&str] = &[
    "pdn", "ora", "xcf", "xcfgz", "kra", "krz", "psd", "psb", "psdt", "pcraft", "svg", "svgz", "af", "afdesign", "afphoto", "afpub", "dng", "cr2", "nef",
    "nrw", "arw", "pef", "tx",
];

/// `path` as an absolute path (as given when the working directory can't be told).
pub(super) fn absolute_path(path: &str) -> String {
    std::path::absolute(path).map_or_else(|_| path.to_string(), |a| a.to_string_lossy().into_owned())
}

pub(crate) fn file_name(path: &str) -> String {
    path.rsplit(['/', '\\']).next().unwrap_or(path).to_string()
}

/// The lower-case extension of the file name in `path` (none for `.hidden` or `name`).
pub fn extension(path: &str) -> Option<String> {
    file_name(path).rsplit_once('.').filter(|(base, ext)| !base.is_empty() && !ext.is_empty()).map(|(_, ext)| ext.to_ascii_lowercase())
}

/// Whether a save without a new path may write back to `path` as far as its format goes: only
/// layered files (PSD, PSB, OpenRaster, .pcraft). A flat file goes through Save As instead, so it
/// is never flattened over the original. Whether this document fits is [`holds_at`].
pub fn saves_in_place(path: &str) -> bool {
    extension(path).is_some_and(|ext| layered_extension(&ext))
}

/// Whether the lower-case extension `ext` names a layered document format (PSD, PSB, OpenRaster,
/// .pcraft). A save to one becomes the document's file; any other format is a copy for automation
/// saves, desktop and headless alike (#1547, #2579).
pub fn layered_extension(ext: &str) -> bool {
    matches!(ext, "psd" | "psb" | "pcraft" | "ora")
}

/// Whether a file in format `ext` (lower-case) holds the whole of `doc`, so it can be the
/// document's own file: its layers ([`holds_layers`]) and its Content Credentials setting, which
/// only .pcraft stores ([`loses_content_credentials`]). A save to a format that doesn't hold the
/// document is a copy, and File › Save goes through Save As, so an editable original is never
/// overwritten with less than it had (#3806).
pub fn holds(doc: &photocraft_doc::Document, ext: &str) -> bool {
    !loses_content_credentials(doc, Some(ext)) && holds_layers(doc, ext)
}

/// Whether a save of `doc` in format `ext` (lower-case) leaves its Content Credentials setting out:
/// it is on and the format isn't .pcraft. Such a save must not leave the document saved (#16838).
pub fn loses_content_credentials(doc: &photocraft_doc::Document, ext: Option<&str>) -> bool {
    doc.content_credentials && ext != Some(photocraft_format::EXTENSION)
}

/// Whether a file in format `ext` (lower-case) keeps the layers of `doc`: .pcraft always; PSD and
/// PSB unless they drop a layer kind only .pcraft keeps (surface mockups, Clarity and dehaze
/// layers, video layers); OpenRaster only when it drops nothing (no adjustment layers, styles,
/// masks…, [`photocraft_io::ora_losses`]; the History Log's own packet doesn't count).
pub fn holds_layers(doc: &photocraft_doc::Document, ext: &str) -> bool {
    match ext {
        "pcraft" => true,
        "psd" | "psb" => layered_losses(doc).is_empty(),
        "ora" => ora_losses(doc).is_empty(),
        _ => false,
    }
}

/// [`holds`] for the file at `path`.
pub fn holds_at(doc: &photocraft_doc::Document, path: &str) -> bool {
    extension(path).is_some_and(|ext| holds(doc, &ext))
}

/// What a save of `doc` to `path` would leave out when its format can't hold it: OpenRaster's
/// [`photocraft_io::ora_losses`] (without the History Log's own packet), what PSD, PSB and layered
/// TIFF have no block for, and, in any format but .pcraft, a Content Credentials setting that is
/// on. Empty otherwise, and for a path without an extension.
pub fn losses_at(doc: &photocraft_doc::Document, path: &str) -> Vec<String> {
    let ext = extension(path);
    let mut out = match ext.as_deref() {
        Some("ora") => ora_losses(doc),
        Some("psd" | "psb" | "tif" | "tiff") => layered_losses(doc),
        _ => Vec::new(),
    };
    if ext.is_some() && loses_content_credentials(doc, ext.as_deref()) {
        out.push("the Content Credentials setting".into());
    }
    out
}

/// [`photocraft_io::ora_losses`] without an XMP packet that holds only the History Log's lines
/// ([`is_history_only`]): logging is no edit, so it doesn't turn a save that keeps the whole
/// document into a copy (#25931). The save still warns that metadata is not written. A History
/// beside other metadata counts with it.
fn ora_losses(doc: &photocraft_doc::Document) -> Vec<String> {
    if !doc.metadata.xmp.as_deref().is_some_and(is_history_only) {
        return photocraft_io::ora_losses(doc);
    }
    let mut kept = doc.clone();
    kept.metadata.xmp = None;
    photocraft_io::ora_losses(&kept)
}

/// What PSD's layer blocks (also a layered TIFF's) can't keep of `doc`.
fn layered_losses(doc: &photocraft_doc::Document) -> Vec<String> {
    let mut out = Vec::new();
    if has_surface_mockups(doc) {
        out.push("editable surface mockups".into());
    }
    let lost = ContentsScan::default().document(doc, NESTED_CONTENTS);
    // Written without their settings until a file shows the block's layout (#22746).
    if lost.clarity_dehaze {
        out.push("Clarity and dehaze adjustment layers".into());
    }
    // A layer record holds one image. The timeline itself is the file's to keep.
    if lost.video_frames {
        out.push("the frames of video layers".into());
    }
    if lost.too_deep {
        out.push(format!("smart objects nested more than {NESTED_CONTENTS} deep"));
    }
    out
}

/// How deep the PSD export converts native smart object contents; deeper ones become pixels.
const NESTED_CONTENTS: u32 = 8;

/// What a PSD can't keep of a document and of the native contents of its smart objects.
#[derive(Clone, Copy, Default)]
struct NestedLoss {
    clarity_dehaze: bool,
    /// Contents nested past [`NESTED_CONTENTS`], which are written as pixels.
    too_deep: bool,
    /// A video layer, which is written as the one frame it shows.
    video_frames: bool,
}

/// Looks for [`NestedLoss`]es. A PSD holds native smart object contents converted, so they lose
/// what the document would. Linked files are left alone: they keep their own.
#[derive(Default)]
struct ContentsScan {
    hasher: std::hash::RandomState,
    /// Contents already looked at, by hash, length and remaining depth: instances share them.
    seen: std::collections::HashMap<(u64, usize, u32), NestedLoss>,
}

impl ContentsScan {
    fn document(&mut self, doc: &photocraft_doc::Document, depth: u32) -> NestedLoss {
        use photocraft_doc::{Adjustment, LayerContent, SmartSource};
        let mut lost = NestedLoss::default();
        for (_, _, l) in doc.walk() {
            lost.video_frames |= l.video.is_some();
            match &l.content {
                LayerContent::Adjustment(Adjustment::ClarityDehaze { .. }) => lost.clarity_dehaze = true,
                LayerContent::Smart(sm) => {
                    if let SmartSource::Embedded { bytes, .. } = &sm.source
                        && photocraft_format::is_pcraft(bytes)
                    {
                        let inside = self.contents(bytes, depth);
                        lost.clarity_dehaze |= inside.clarity_dehaze;
                        lost.too_deep |= inside.too_deep;
                        lost.video_frames |= inside.video_frames;
                    }
                }
                _ => {}
            }
        }
        lost
    }

    fn contents(&mut self, bytes: &[u8], depth: u32) -> NestedLoss {
        use std::hash::BuildHasher;
        if depth == 0 {
            return NestedLoss { too_deep: true, ..Default::default() };
        }
        let key = (self.hasher.hash_one(bytes), bytes.len(), depth);
        if let Some(known) = self.seen.get(&key) {
            return *known;
        }
        let lost = self.read_contents(bytes, depth);
        self.seen.insert(key, lost);
        lost
    }

    /// From the manifest; the file is loaded only when it holds smart objects of its own.
    fn read_contents(&mut self, bytes: &[u8], depth: u32) -> NestedLoss {
        use photocraft_format::manifest::{ContentM, LayerM, SmartSourceM};
        fn any(layers: &[LayerM], test: fn(&LayerM) -> bool) -> bool {
            layers.iter().any(|l| test(l) || matches!(&l.content, ContentM::Group { children, .. } if any(children, test)))
        }
        let Ok(manifest) = photocraft_format::read_manifest(bytes) else { return NestedLoss::default() };
        let layers = &manifest.document.layers;
        let clarity_dehaze = any(layers, |l| matches!(&l.content, ContentM::Adjustment { adjustment: photocraft_doc::Adjustment::ClarityDehaze { .. } }));
        let video_frames = any(layers, |l| l.video.is_some());
        let own = NestedLoss { clarity_dehaze, video_frames, ..Default::default() };
        if !any(layers, |l| matches!(&l.content, ContentM::Smart { source: SmartSourceM::Embedded { .. }, .. })) {
            return own;
        }
        photocraft_format::load_from_bytes(bytes).map_or(own, |d| self.document(&d, depth - 1))
    }
}

/// A surface mockup remains editable only in the native format.
pub fn mockup_export_loses_editability(doc: &photocraft_doc::Document, ext: Option<&str>) -> bool {
    ext != Some(photocraft_format::EXTENSION) && has_surface_mockups(doc)
}

fn has_surface_mockups(doc: &photocraft_doc::Document) -> bool {
    doc.walk().iter().any(|(_, _, layer)| {
        matches!(&layer.content, photocraft_doc::LayerContent::Smart(sm) if sm.smart_filters.iter().any(|f| f.params["__mockupSurface"] == true))
    })
}

/// Whether `path` names a document template (.psdt). A template opens as a new untitled document
/// without its path, so a save never writes over the template.
pub fn is_template(path: &str) -> bool {
    extension(path).as_deref() == Some("psdt")
}

/// The first "`base`-N" that isn't `taken`.
pub fn untitled_name(base: &str, taken: impl Fn(&str) -> bool) -> String {
    (1..).map(|i| format!("{base}-{i}")).find(|n| !taken(n)).unwrap_or_default()
}

/// "`base`-N" with N one above the highest number of that form among the `open` names, or the next
/// one above it that isn't `taken` (#28389). With no number left above it, the first free one.
pub(super) fn name_after_highest<'a>(base: &str, open: impl Iterator<Item = &'a str>, taken: impl Fn(&str) -> bool) -> String {
    let number = |name: &str| name.strip_prefix(base)?.strip_prefix('-')?.parse::<u64>().ok();
    let highest = open.filter_map(number).max().unwrap_or(0);
    let above = highest.checked_add(1).and_then(|next| (next..=u64::MAX).map(|i| format!("{base}-{i}")).find(|n| !taken(n)));
    above.unwrap_or_else(|| untitled_name(base, taken))
}

/// The name a document opened from `path` gets when `path` is a template: the first "Untitled-N"
/// no open document has.
pub fn template_name(s: &Session, path: &str) -> Option<String> {
    is_template(path).then(|| untitled_name("Untitled", |n| s.documents().iter().any(|d| d.doc.name == n)))
}

pub fn stem(path: &str) -> String {
    let n = file_name(path);
    match n.rfind('.') {
        Some(i) if i > 0 => n[..i].to_string(),
        _ => n,
    }
}

/// Whether `a` and `b` name the same file: the same text, or, when both exist, the same file on
/// disk (a hard link, a different case on a case-insensitive volume, `./` or `..` in one of them).
/// Files that could not be read count as different; [`same_file_checked`] tells them apart.
pub fn same_file(a: impl AsRef<std::path::Path>, b: impl AsRef<std::path::Path>) -> bool {
    same_file_checked(a, b).unwrap_or(false)
}

/// [`same_file`], with `None` when the answer is not known: a file exists but could not be read (a share that dropped, a
/// folder that is not allowed), so it may be the same file. A file that is not there is known to be another one.
pub fn same_file_checked(a: impl AsRef<std::path::Path>, b: impl AsRef<std::path::Path>) -> Option<bool> {
    let (a, b) = (a.as_ref(), b.as_ref());
    if a == b {
        return Some(true);
    }
    same_file_on_disk(a, b)
}

/// What a failed read of two files says: `Some(false)` when one of them is not there, as it cannot be the other one
/// whatever happened to that one; else `None`, not known.
#[cfg(any(unix, windows))]
fn unread(errors: [Option<std::io::Error>; 2]) -> Option<bool> {
    // ERROR_BAD_NETPATH and ERROR_BAD_NET_NAME are `NotFound` too, though they only say that the server or share is off.
    let unreachable = |e: &std::io::Error| cfg!(windows) && matches!(e.raw_os_error(), Some(53 | 67));
    let gone = |e: &std::io::Error| !unreachable(e) && matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory);
    errors.iter().flatten().any(gone).then_some(false)
}

#[cfg(unix)]
fn same_file_on_disk(a: &std::path::Path, b: &std::path::Path) -> Option<bool> {
    use std::os::unix::fs::MetadataExt;
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(x), Ok(y)) => Some(x.dev() == y.dev() && x.ino() == y.ino()),
        (x, y) => unread([x.err(), y.err()]),
    }
}

#[cfg(windows)]
fn same_file_on_disk(a: &std::path::Path, b: &std::path::Path) -> Option<bool> {
    // The volume serial number and file index of each, as unix compares dev and inode, so a
    // hard link (another name for the file) is the same file.
    match same_file::is_same_file(a, b) {
        Ok(same) => return Some(same),
        Err(e) => {
            if let Some(known) = unread([Some(e), None]) {
                return Some(known);
            }
        }
    }
    // Should a file not open: NTFS and FAT compare names without case. Other names may still be hard links to one file.
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => (x.to_string_lossy().to_lowercase() == y.to_string_lossy().to_lowercase()).then_some(true),
        (x, y) => unread([x.err(), y.err()]),
    }
}

#[cfg(not(any(unix, windows)))]
fn same_file_on_disk(_: &std::path::Path, _: &std::path::Path) -> Option<bool> {
    Some(false)
}

/// Resolve a future output path component by component. Existing symlinks are followed before
/// applying a later `..`, while components not created yet are kept so a new `x/../file` still
/// resolves to the file it would reach after `x` is created.
#[cfg(not(target_arch = "wasm32"))]
pub fn destination_identity(path: &std::path::Path) -> Option<std::path::PathBuf> {
    use std::path::{Component, PathBuf};
    let absolute = if path.is_absolute() { path.to_path_buf() } else { std::env::current_dir().ok()?.join(path) };
    let mut resolved = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                resolved.pop();
            }
            Component::Normal(_) => {
                resolved.push(component.as_os_str());
                match std::fs::symlink_metadata(&resolved) {
                    Ok(_) => resolved = std::fs::canonicalize(&resolved).ok()?,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(_) => return None,
                }
            }
            Component::Prefix(_) | Component::RootDir => resolved.push(component.as_os_str()),
        }
    }
    Some(resolved)
}

/// Probe the actual destination directory. macOS volumes and Windows directories may use either
/// case behavior; the OS name alone cannot tell whether two future names will alias.
#[cfg(any(target_os = "macos", target_os = "windows"))]
pub(super) fn case_sensitive_destination(path: &std::path::Path) -> Option<bool> {
    let parent = path.ancestors().skip(1).find(|ancestor| ancestor.is_dir())?;
    let probe = tempfile::Builder::new().prefix(".PhotoCraftCaseProbe-").tempfile_in(parent).ok()?;
    let name = probe.path().file_name()?.to_str()?;
    let alternate = parent.join(name.replacen("PhotoCraft", "photocraft", 1));
    match std::fs::metadata(&alternate) {
        Ok(_) => Some(!same_file(probe.path(), &alternate)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(true),
        Err(_) => None,
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn resolved_paths_match(a: &std::path::Path, b: &std::path::Path, case_sensitive: impl FnOnce() -> Option<bool>) -> bool {
    if a == b {
        return true;
    }
    match (a.to_str(), b.to_str()) {
        (Some(a_text), Some(b_text)) if a_text.to_lowercase() == b_text.to_lowercase() => !case_sensitive().unwrap_or(false),
        _ => false,
    }
}

#[cfg(all(test, windows))]
#[test]
fn a_server_that_is_off_does_not_prove_a_file_is_not_there() {
    let error = |code| Some(std::io::Error::from_raw_os_error(code));
    assert_eq!([53, 67].map(|code| unread([error(code), None])), [None, None]);
    assert_eq!(unread([error(53), error(2)]), Some(false), "the other file is known not to be there");
}

#[cfg(all(test, any(target_os = "macos", target_os = "windows")))]
#[test]
fn identical_resolved_paths_conflict_on_a_case_sensitive_volume() {
    let path = std::path::Path::new("/future/result.png");
    assert!(resolved_paths_match(path, path, || Some(true)));
    assert!(!resolved_paths_match(path, std::path::Path::new("/future/other.png"), || panic!("unrelated names must not probe the volume")));
}

/// [`same_destination`] for two paths [`destination_identity`] has already resolved, which are not
/// resolved again: a destination kept from when a save started stays the file that save writes,
/// even after a link in its spelling is retargeted. Files not written yet still match by name
/// under their folder's case rules.
pub fn same_kept_destination(a: impl AsRef<std::path::Path>, b: impl AsRef<std::path::Path>) -> bool {
    let (a, b) = (a.as_ref(), b.as_ref());
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        same_file(a, b) || resolved_paths_match(a, b, || case_sensitive_destination(a))
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        same_file(a, b)
    }
}

/// Whether two paths would name the same destination even before the file exists. This is used
/// when a batch error log must not be allowed to replace a result that will be written later.
pub fn same_destination(a: impl AsRef<std::path::Path>, b: impl AsRef<std::path::Path>) -> bool {
    let (a, b) = (a.as_ref(), b.as_ref());
    same_file(a, b) || same_resolved_destination(a, b)
}

/// [`same_destination`] without the file identity: two paths that resolve (symlinks followed) to
/// one path name the same destination, but a hard link under another name does not, as an atomic
/// write replaces the name and leaves the other link as it was.
pub fn same_resolved_destination(a: impl AsRef<std::path::Path>, b: impl AsRef<std::path::Path>) -> bool {
    let (a, b) = (a.as_ref(), b.as_ref());
    if a == b {
        return true;
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        match (destination_identity(a), destination_identity(b)) {
            (Some(a), Some(b)) => {
                #[cfg(any(target_os = "windows", target_os = "macos"))]
                {
                    resolved_paths_match(&a, &b, || case_sensitive_destination(&a))
                }
                #[cfg(not(any(target_os = "windows", target_os = "macos")))]
                {
                    a == b
                }
            }
            _ => true,
        }
    }
    #[cfg(target_arch = "wasm32")]
    false
}

/// A path as command results report it: `/` between components, whatever the platform.
///
/// `join` already builds with `/`, but a directory from the caller or from `std::path::absolute`
/// carries the native separator, which would leave a reported path mixed. The control channel
/// takes `/` and rejects alternate separators (`AuthorizedWorkspace` in `crates/automation`), so
/// a result spelt this way can be handed straight back to it. Verbatim and UNC prefixes keep
/// theirs: Win32 does not accept `/` after a leading `\\`.
pub(crate) fn forward_slashes(path: String) -> String {
    if path.starts_with(r"\\") { path } else { path.replace('\\', "/") }
}

pub fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else if dir.ends_with('/') || dir.ends_with('\\') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

/// A file-name-safe version of a layer name. A Windows device name (`nul`, `con.v2`) gets a `_`
/// before its first dot, so the file or folder is usable on Windows, wherever it was written.
pub fn sanitize(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_' | ' ' | '.') { c } else { '_' }).collect();
    let s = s.trim_matches(|c: char| c == '.' || c.is_whitespace()).to_string();
    if s.is_empty() { "layer".into() } else { portable_device_name(s) }
}

/// `name` with a `_` before its first dot when it is a Windows device name (`nul` → `nul_`,
/// `com1.v2` → `com1_.v2`); a `_` at the end would leave the device stem in place.
pub fn portable_device_name(name: String) -> String {
    if !is_windows_device_name(&name) {
        return name;
    }
    match name.split_once('.') {
        Some((device, rest)) => format!("{device}_.{rest}"),
        None => format!("{name}_"),
    }
}

/// Whether `component` names a Windows device (`CON`, `NUL`, `COM1`…, with any extension):
/// Windows opens the device instead of a file or folder of that name. `COM` and `LPT` take the
/// superscript digits ¹ ² ³ as well, as Windows does.
pub(crate) fn is_windows_device_name(component: &str) -> bool {
    let stem = component.split('.').next().unwrap_or(component).trim_end_matches(' ').to_ascii_uppercase();
    let port = |n: &str| matches!(n, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³");
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CLOCK$" | "CONIN$" | "CONOUT$")
        || stem.strip_prefix("COM").is_some_and(port)
        || stem.strip_prefix("LPT").is_some_and(port)
}

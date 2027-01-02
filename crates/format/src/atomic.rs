//! Crash-safe file replacement: the one way PhotoCraft writes a document to disk.
//!
//! [`atomic_write`] never truncates the destination. It writes a temporary file in the **same
//! directory**, flushes it to stable storage (`sync_all`), renames it over the destination and,
//! flushes the directory so the rename itself survives a power loss. Failures before replacement
//! keep the destination's previous bytes. On Windows a failed publication flush reports that the
//! new file is in place but its durability could not be confirmed (#7858).
//!
//! - **Windows:** antivirus scanners and the search indexer briefly hold files open, which makes
//!   the replacing rename fail with `PermissionDenied`. The rename is retried with exponential
//!   backoff before giving up. (`std::fs::rename` uses `MoveFileExW(MOVEFILE_REPLACE_EXISTING)`,
//!   i.e. replace semantics.)
//! - **Cross-device (`EXDEV`):** cannot happen while the temporary file sits beside the target;
//!   if it does anyway, the save fails with a clear error. It never falls back to writing the
//!   destination in place.
//! - **Unwritable folder:** the save fails with a clear error instead of writing in place.
//! - **Read-only file:** the save is refused before anything is written (#6600). A rename only
//!   needs the folder to be writable, so without this check Linux and macOS would silently replace
//!   a `chmod 444` file while Windows refuses; now every platform refuses, as Photoshop does, and
//!   the user saves a copy with Save As.
//! - **Desktop portal (Flatpak):** a sandboxed app is handed save targets under the document
//!   portal's mount (`/run/user/<uid>/doc/…`). The save is not refused up front — the portal
//!   can serve a temporary file renamed over the document, and portal saves that work must
//!   keep working. When a save there does fail, the temporary file is cleaned up and the
//!   error names the portal and the remedy (grant direct access, or save to a local folder)
//!   instead of a bare OS error (#11185).
//! - **Network shares (macOS):** `sync_all` asks for a full flush to the disk's platters
//!   (`F_FULLFSYNC`), which SMB shares and some virtual file systems refuse while a plain `fsync`
//!   works. [`sync_file`] falls back to the plain one there (#1336).
//! - **Orphans:** after a successful save, [`sweep_stale_temps`] removes temp files an earlier
//!   interrupted save of the same file left beside it, once their owner process is gone (#6604).
//! - **Hidden flags (network shares):** the temporary file's name never starts with a dot. An SMB
//!   server that hides dot files marks one hidden when it is created, the mark survives the
//!   rename, and the saved document then doesn't show in Finder (#11624). See [`temp_name`].
//! - **Document portal (Flatpak, Linux):** a sandboxed app reaches a file outside its own folders
//!   through the portal's mount (`/run/user/<uid>/doc/<id>/`). For a single-file grant (its Save
//!   dialog) the portal writes through to the host only under the granted file name; a whole-folder
//!   grant maps every name one to one and is unaffected. Any other name under a single-file
//!   grant is kept on the host as a hidden `.xdp-…` staging file, and every step still succeeds,
//!   so the saved file never appears under its name (#20872). After the rename the save asks the
//!   portal where the file went; a staging file is removed and the save fails with an error that
//!   says why.
//!
//! On the web there is no file system: writes go through the platform services (downloads), so
//! this module is never reached there; on `wasm32` every call returns the `std` "unsupported"
//! error.
//!
//! Replacing a file also carries its metadata across — permission bits, extended attributes,
//! the "downloaded from the internet" mark and the access-control list — so that saving a
//! document does not quietly undo a security decision someone made about the file. That part is
//! [`meta`], and it is best effort: it never fails a save and never touches the bytes.
//!
//! [`atomic_write_with`] takes an [`AtomicFs`] so tests can inject failures at each step.

pub mod meta;

use std::fs::{File, OpenOptions};
use std::io::{self, Seek, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// The file-system steps [`atomic_write_with`] performs. [`RealFs`] is the real thing; tests
/// wrap it to inject failures.
pub trait AtomicFs {
    /// Whether the existing file at `path` is marked read-only (a missing file is not). A
    /// read-only destination is never replaced (#6600). By default nothing is read-only.
    fn is_readonly(&self, path: &Path) -> bool {
        let _ = path;
        false
    }
    /// Create `dir` and any missing parents: the target's folder, before the temporary
    /// file is written into it. By default the real thing; a test file system whose
    /// folders are not real directories overrides it.
    fn create_dir(&self, dir: &Path) -> io::Result<()> {
        std::fs::create_dir_all(dir)
    }
    /// Create `tmp` (it must not exist), write all of `bytes` and flush it ([`sync_file`]).
    fn write_new(&self, tmp: &Path, bytes: &[u8]) -> io::Result<()>;
    /// [`write_new`](Self::write_new), reporting the fraction of `bytes` written so far to
    /// `progress` (a save's progress bar, #3389). By default it reports nothing.
    fn write_new_progress(&self, tmp: &Path, bytes: &[u8], progress: &dyn Fn(f32)) -> io::Result<()> {
        let _ = progress;
        self.write_new(tmp, bytes)
    }
    /// Create `tmp` (it must not exist), let `write` fill it as it serializes, and flush it
    /// ([`sync_file`]). By default the bytes are collected in memory and handed to
    /// [`write_new`](Self::write_new) (test doubles); [`RealFs`] streams them into the file, so the
    /// whole file never sits in memory (#6607).
    fn write_new_stream(&self, tmp: &Path, write: &mut StreamWriter<'_>) -> io::Result<()> {
        let mut bytes = io::Cursor::new(Vec::new());
        write(&mut bytes)?;
        self.write_new(tmp, bytes.get_ref())
    }
    /// [`write_new_progress`](Self::write_new_progress) for a temporary file that is going to replace
    /// an existing file (`replacing`). [`RealFs`] then creates it owner-only, so the new bytes are
    /// never readable by more people than the file they replace, whatever the process umask says;
    /// the original's mode follows with [`copy_metadata`](Self::copy_metadata). By default it is
    /// `write_new_progress` (test doubles).
    fn write_new_like(&self, tmp: &Path, bytes: &[u8], progress: &dyn Fn(f32), replacing: bool) -> io::Result<()> {
        let _ = replacing;
        self.write_new_progress(tmp, bytes, progress)
    }
    /// [`write_new_stream`](Self::write_new_stream) for a temporary file that is going to replace an
    /// existing file; see [`write_new_like`](Self::write_new_like).
    fn write_new_stream_like(&self, tmp: &Path, write: &mut StreamWriter<'_>, replacing: bool) -> io::Result<()> {
        let _ = replacing;
        self.write_new_stream(tmp, write)
    }
    /// Rename `from` over `to`, replacing it.
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()>;
    /// Remove a (temporary) file.
    fn remove(&self, path: &Path) -> io::Result<()>;
    /// Flush a directory entry change on Unix and Windows; a no-op elsewhere.
    fn sync_dir(&self, dir: &Path) -> io::Result<()>;
    /// Copy the metadata a replacement should keep — mode, extended attributes, ACL — from the
    /// file about to be replaced onto the temporary file. Best effort; see [`meta`].
    fn copy_metadata(&self, from: &Path, to: &Path) -> io::Result<()>;
    /// Replace the **existing** file `to` with `from`. Everywhere but Windows this is
    /// [`rename`](Self::rename); on Windows it keeps the destination's DACL, named streams and
    /// creation time ([`meta::replace_existing`]). The default is `rename`, which is what the
    /// failure-injecting test file systems want.
    fn replace_existing(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.rename(from, to)
    }
    /// Where the document portal keeps `path` on the host, when `path` is a file in the portal's
    /// mount (see the module docs); `None` for any other file, and also for a file in the mount
    /// for which no host path was reported (the attribute is absent, empty or unreadable). By
    /// default no file is in the portal.
    fn portal_host_path(&self, path: &Path) -> Option<PathBuf> {
        let _ = path;
        None
    }
}

/// A stream [`atomic_write_stream`]'s writer fills: the temporary file (or, in tests, memory).
pub trait WriteSeek: Write + Seek {}
impl<T: Write + Seek + ?Sized> WriteSeek for T {}

/// Fills the temporary file of a streaming atomic write, starting at its beginning.
pub type StreamWriter<'a> = dyn FnMut(&mut dyn WriteSeek) -> io::Result<()> + 'a;

/// A refused permission change (`EPERM`/`ENOTSUP`) is not an error: file systems such as vfat and
/// exFAT drives and many SMB/NTFS mounts reject `chmod` yet save fine, and the file then keeps the
/// mode the mount gives every file. Any other failure is passed on.
pub fn tolerate_chmod_refusal(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(e) if matches!(e.kind(), io::ErrorKind::PermissionDenied | io::ErrorKind::Unsupported) => Ok(()),
        other => other,
    }
}

/// The real file system.
#[derive(Debug, Clone, Copy, Default)]
pub struct RealFs;

/// How much [`RealFs::write_new_progress`] writes between progress reports.
const WRITE_CHUNK: usize = 8 << 20;

/// Create the staging file `tmp` (it must not exist). When it will replace an existing file it is
/// created owner-only on Unix, so a file system that later refuses the permission copy still never
/// holds the new bytes under the process default mode (e.g. 0644) while the original was 0600.
fn open_staging_file(tmp: &Path, identify: bool, replacing: bool) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(identify).write(true).create_new(true);
    #[cfg(unix)]
    if replacing {
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    }
    #[cfg(not(unix))]
    let _ = replacing;
    #[cfg(windows)]
    if identify {
        use std::os::windows::fs::OpenOptionsExt;
        let share = winsafe::co::FILE_SHARE::READ | winsafe::co::FILE_SHARE::DELETE;
        options.share_mode(share.raw());
    }
    options.open(tmp)
}

fn write_bytes_to_new_file(tmp: &Path, bytes: &[u8], progress: &dyn Fn(f32), identify: bool, replacing: bool) -> io::Result<File> {
    let mut file = open_staging_file(tmp, identify, replacing)?;
    let mut written = 0usize;
    for chunk in bytes.chunks(WRITE_CHUNK) {
        file.write_all(chunk)?;
        written = written.saturating_add(chunk.len());
        progress(written as f32 / bytes.len().max(1) as f32);
    }
    sync_file(&file)?;
    Ok(file)
}

fn write_stream_to_new_file(tmp: &Path, write: &mut StreamWriter<'_>, identify: bool, replacing: bool) -> io::Result<File> {
    let file = open_staging_file(tmp, identify, replacing)?;
    let mut out = io::BufWriter::new(file);
    // Only an open failure can be a temporary-name collision. After creating the file,
    // a serialization failure removes the staging file without trying the writer again.
    write(&mut out).map_err(|e| if e.kind() == io::ErrorKind::AlreadyExists { io::Error::other(e) } else { e })?;
    let file = out.into_inner().map_err(io::IntoInnerError::into_error)?;
    sync_file(&file)?;
    Ok(file)
}

impl AtomicFs for RealFs {
    fn write_new(&self, tmp: &Path, bytes: &[u8]) -> io::Result<()> {
        self.write_new_progress(tmp, bytes, &|_| {})
    }
    fn write_new_progress(&self, tmp: &Path, bytes: &[u8], progress: &dyn Fn(f32)) -> io::Result<()> {
        self.write_new_like(tmp, bytes, progress, false)
    }
    fn write_new_like(&self, tmp: &Path, bytes: &[u8], progress: &dyn Fn(f32), replacing: bool) -> io::Result<()> {
        write_bytes_to_new_file(tmp, bytes, progress, false, replacing).map(drop)
    }
    fn write_new_stream(&self, tmp: &Path, write: &mut StreamWriter<'_>) -> io::Result<()> {
        self.write_new_stream_like(tmp, write, false)
    }
    fn write_new_stream_like(&self, tmp: &Path, write: &mut StreamWriter<'_>, replacing: bool) -> io::Result<()> {
        write_stream_to_new_file(tmp, write, false, replacing).map(drop)
    }
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        std::fs::rename(from, to)
    }
    fn remove(&self, path: &Path) -> io::Result<()> {
        std::fs::remove_file(path)
    }
    /// Flush directory publication using a directory handle on Unix and Windows.
    /// Windows requests only `FILE_ADD_FILE`; opening or flushing the handle can fail the save.
    fn sync_dir(&self, dir: &Path) -> io::Result<()> {
        #[cfg(unix)]
        {
            open_dir_for_sync(dir)?.map_or(Ok(()), |d| sync_file(&d))
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;

            // FILE_ADD_FILE is the directory equivalent of FILE_WRITE_DATA. Requesting only
            // this right permits FlushFileBuffers without requiring GENERIC_WRITE's additional
            // directory permissions. BACKUP_SEMANTICS opens a directory, not a volume: no
            // administrative privilege or volume-wide flush is needed.
            const FILE_ADD_FILE: u32 = 0x0002;
            const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
            let directory = std::fs::OpenOptions::new().access_mode(FILE_ADD_FILE).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(dir)?;
            directory.sync_all()
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = dir;
            Ok(())
        }
    }
    fn copy_metadata(&self, from: &Path, to: &Path) -> io::Result<()> {
        meta::copy_metadata(from, to)
    }
    fn replace_existing(&self, from: &Path, to: &Path) -> io::Result<()> {
        meta::replace_existing(from, to)
    }
    fn is_readonly(&self, path: &Path) -> bool {
        std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().readonly())
    }
    fn portal_host_path(&self, path: &Path) -> Option<PathBuf> {
        portal_host_path(path)
    }
}

/// Whether `path` is in the document portal's mount: `/run/user/<uid>/doc/…` on the host and in a
/// Flatpak sandbox, or `/run/flatpak/doc/…` in the sandbox. Only Linux has the portal.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn in_document_portal(path: &Path) -> bool {
    use std::path::Component;
    // `..` would lead out of the mount while the path still starts in it.
    if path.components().any(|c| c == Component::ParentDir) {
        return false;
    }
    let mut parts = path.components();
    if parts.next() != Some(Component::RootDir) {
        return false;
    }
    let mut next = || match parts.next() {
        Some(Component::Normal(name)) => name.to_str(),
        _ => None,
    };
    match (next(), next()) {
        (Some("run"), Some("flatpak")) => next() == Some("doc"),
        (Some("run"), Some("user")) => next().is_some_and(|uid| !uid.is_empty() && uid.bytes().all(|b| b.is_ascii_digit())) && next() == Some("doc"),
        _ => false,
    }
}

/// The extended attribute in which the document portal reports where it keeps a file on the host.
/// The portal refuses to let the app set it.
#[cfg(target_os = "linux")]
const PORTAL_HOST_PATH: &str = "user.document-portal.host-path";

/// Where the document portal keeps `path` on the host, read from [`PORTAL_HOST_PATH`]; `None`
/// outside the portal's mount or when the portal does not say. Only the mount is asked: a file
/// copied out of it with its attributes would carry a stale value. A portal that does not report
/// the attribute leaves the save as it was: failing every save there would also refuse the
/// granted names, which work.
#[cfg(target_os = "linux")]
fn portal_host_path(path: &Path) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    // Checked where the folder really is: a relative path, `..` or a symlinked folder that leads
    // into the mount counts, and one that only reads as if it started there does not.
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let path = std::fs::canonicalize(dir).ok()?.join(path.file_name()?);
    if !in_document_portal(&path) {
        return None;
    }
    let mut value = vec![0u8; 4096];
    let len = rustix::fs::getxattr(&path, PORTAL_HOST_PATH, value.as_mut_slice()).ok()?;
    value.truncate(len.min(value.len()));
    while value.last() == Some(&0) {
        value.pop();
    }
    (!value.is_empty()).then(|| PathBuf::from(std::ffi::OsStr::from_bytes(&value)))
}

/// The document portal is a Linux service: nothing elsewhere is in it.
#[cfg(not(target_os = "linux"))]
fn portal_host_path(_path: &Path) -> Option<PathBuf> {
    None
}

/// Flush `file` to stable storage (`sync_all`). On Apple platforms that is a full flush
/// (`F_FULLFSYNC`); where the file system can't do one (SMB shares refuse it with `ENOTSUP`,
/// #1336; Tart's shared folders with `ENOTTY`) this falls back to a plain `fsync`, as Apple's own
/// `removefile` does. Any other error is returned as it is.
pub fn sync_file(file: &std::fs::File) -> io::Result<()> {
    #[cfg(target_vendor = "apple")]
    {
        or_plain_fsync(file.sync_all(), || rustix::fs::fsync(file).map_err(io::Error::from))
    }
    #[cfg(not(target_vendor = "apple"))]
    {
        file.sync_all()
    }
}

/// `full`, or `fsync()` when `full` failed only because the file system can't do a full flush.
pub fn or_plain_fsync(full: io::Result<()>, fsync: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
    match full {
        Err(e) if full_flush_unsupported(&e) => fsync(),
        other => other,
    }
}

/// Whether `e` is a file system refusing a full flush (`F_FULLFSYNC`): `ENOTSUP` (45, SMB) or
/// `ENOTTY` (25) on Apple platforms. Never elsewhere: there `sync_all` is a plain `fsync`.
fn full_flush_unsupported(e: &io::Error) -> bool {
    const ENOTTY: i32 = 25;
    const ENOTSUP: i32 = 45;
    cfg!(target_vendor = "apple") && matches!(e.raw_os_error(), Some(ENOTSUP | ENOTTY))
}

/// How hard to retry a rename that fails with `PermissionDenied`.
#[derive(Debug, Clone, Copy)]
pub struct RenameRetry {
    /// Retries after the first attempt (0 = no retry).
    pub attempts: u32,
    /// Delay before the first retry; doubles each time.
    pub first_delay_ms: u64,
}

impl RenameRetry {
    /// The platform default: retry on Windows (about 1.3 s in total), never elsewhere, where
    /// `PermissionDenied` is a real permission problem that waiting won't fix.
    pub fn platform() -> Self {
        if cfg!(windows) { Self { attempts: 7, first_delay_ms: 10 } } else { Self { attempts: 0, first_delay_ms: 0 } }
    }
}

/// Atomically replace (or create) `path` with `bytes`. See the module docs.
///
/// Errors keep their [`io::ErrorKind`]. Before replacement they say the original is unchanged;
/// a Windows publication-flush error says the new file may not survive a power loss.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    atomic_write_with(&RealFs, RenameRetry::platform(), path, bytes)
}

/// [`atomic_write`] reporting the fraction of `bytes` written to `progress` as it goes (a save's
/// progress bar, #3389); the flush and rename follow the last report.
pub fn atomic_write_progress(path: &Path, bytes: &[u8], progress: &dyn Fn(f32)) -> io::Result<()> {
    atomic_write_with_progress(&RealFs, RenameRetry::platform(), path, bytes, progress)
}

/// Observe the actual Windows staging file before it is published, through the ordinary
/// atomic replacement and durability path. The observer must not keep a data-access handle open
/// across ReplaceFile, which opens its replacement without sharing.
#[cfg(windows)]
pub fn atomic_write_observed<T>(path: &Path, bytes: &[u8], progress: &dyn Fn(f32), observe: impl Fn(&Path, File) -> T) -> io::Result<T> {
    let (observation, durability) = publish_with(&RealFs, RenameRetry::platform(), path, true, None, false, &mut |tmp, replacing| {
        let writer = write_bytes_to_new_file(tmp, bytes, progress, false, replacing)?;
        Ok(observe(tmp, writer))
    })?;
    durability.map(|()| observation)
}

/// [`atomic_write`] through an explicit file system and retry policy (the failure-injection seam).
pub fn atomic_write_with(fs: &dyn AtomicFs, retry: RenameRetry, path: &Path, bytes: &[u8]) -> io::Result<()> {
    atomic_write_with_progress(fs, retry, path, bytes, &|_| {})
}

/// [`atomic_write_with`] reporting write progress (see [`atomic_write_progress`]).
pub fn atomic_write_with_progress(fs: &dyn AtomicFs, retry: RenameRetry, path: &Path, bytes: &[u8], progress: &dyn Fn(f32)) -> io::Result<()> {
    replace_with(fs, retry, path, true, None, &mut |tmp, replacing| fs.write_new_like(tmp, bytes, progress, replacing))
}

/// [`atomic_write`] that never follows a symlink at `path`: a link there is replaced by the new
/// file (the rename swaps the directory entry), so a link planted between a caller's own check
/// and this write cannot carry it outside the folder (a store managing its own entries).
pub fn atomic_write_no_follow(path: &Path, bytes: &[u8]) -> io::Result<()> {
    replace_with(&RealFs, RenameRetry::platform(), path, false, None, &mut |tmp, replacing| RealFs.write_new_like(tmp, bytes, &|_| {}, replacing))
}

/// A guarded write that installed the staged file at the reserved name.
#[cfg(windows)]
#[derive(Debug)]
pub struct GuardedPublication {
    /// The same open file that received the bytes before publication.
    pub file: File,
    /// The final directory flush. Failure means the name was installed but its durability is uncertain.
    pub durability: io::Result<()>,
}

/// Write to a caller-reserved unused path without resolving a final symbolic link.
/// The caller pins the parent and validates the destination before writing and before
/// each publication attempt. Publication also refuses any file already at that name.
/// `require_directory_flush` keeps an unsupported directory flush a failure for callers
/// that must prove durability before granting another editor the document.
#[cfg(windows)]
pub fn atomic_write_guarded(
    path: &Path,
    bytes: &[u8],
    progress: &dyn Fn(f32),
    validate: &dyn Fn() -> io::Result<()>,
    require_directory_flush: bool,
) -> io::Result<GuardedPublication> {
    let (file, durability) = publish_with(&RealFs, RenameRetry::platform(), path, false, Some(validate), require_directory_flush, &mut |tmp, replacing| {
        write_bytes_to_new_file(tmp, bytes, progress, true, replacing)
    })?;
    Ok(GuardedPublication { file, durability })
}

/// [`atomic_write`] for a file serialized as it is written (#6607): `write` fills the temporary
/// file beside `path` from its start (it may seek back to patch lengths), then the file is
/// flushed and renamed over `path` with [`atomic_write`]'s retries and errors. If `write` fails,
/// the temporary file is removed and `path` is left as it was. `write` runs once (again only if
/// a temporary name collided before anything was written).
pub fn atomic_write_stream(path: &Path, write: &mut StreamWriter<'_>) -> io::Result<()> {
    atomic_write_stream_with(&RealFs, RenameRetry::platform(), path, write)
}

/// Streaming counterpart of [`atomic_write_no_follow`].
pub fn atomic_write_stream_no_follow(path: &Path, write: &mut StreamWriter<'_>) -> io::Result<()> {
    replace_with(&RealFs, RenameRetry::platform(), path, false, None, &mut |tmp, replacing| RealFs.write_new_stream_like(tmp, write, replacing))
}

/// [`atomic_write_stream`] reporting the fraction written to `progress` as it goes: the furthest
/// position reached over `expected_len` (an estimate; capped below 1.0 until `write` is done).
pub fn atomic_write_stream_progress(path: &Path, expected_len: u64, progress: &dyn Fn(f32), write: &mut StreamWriter<'_>) -> io::Result<()> {
    replace_with(&RealFs, RenameRetry::platform(), path, true, None, &mut |tmp, replacing| {
        RealFs.write_new_stream_like(tmp, &mut |file| write_counted(file, expected_len, progress, write), replacing)
    })
}

/// Streaming counterpart of [`atomic_write_observed`].
#[cfg(windows)]
pub fn atomic_write_stream_observed<T>(
    path: &Path,
    expected_len: u64,
    progress: &dyn Fn(f32),
    write: &mut StreamWriter<'_>,
    observe: impl Fn(&Path, File) -> T,
) -> io::Result<T> {
    let (observation, durability) = publish_with(&RealFs, RenameRetry::platform(), path, true, None, false, &mut |tmp, replacing| {
        let writer = write_stream_to_new_file(tmp, &mut |file| write_counted(file, expected_len, progress, write), false, replacing)?;
        Ok(observe(tmp, writer))
    })?;
    durability.map(|()| observation)
}

/// Streaming counterpart of [`atomic_write_guarded`].
#[cfg(windows)]
pub fn atomic_write_stream_guarded(
    path: &Path,
    expected_len: u64,
    progress: &dyn Fn(f32),
    write: &mut StreamWriter<'_>,
    validate: &dyn Fn() -> io::Result<()>,
) -> io::Result<GuardedPublication> {
    let (file, durability) = publish_with(&RealFs, RenameRetry::platform(), path, false, Some(validate), false, &mut |tmp, replacing| {
        write_stream_to_new_file(tmp, &mut |file| write_counted(file, expected_len, progress, write), true, replacing)
    })?;
    Ok(GuardedPublication { file, durability })
}

fn write_counted(file: &mut dyn WriteSeek, expected_len: u64, progress: &dyn Fn(f32), write: &mut StreamWriter<'_>) -> io::Result<()> {
    let mut counted = Progress { w: file, pos: 0, reached: 0, reported: 0, expected: expected_len.max(1), progress };
    write(&mut counted)?;
    progress(1.0);
    Ok(())
}

/// [`atomic_write_stream`] through an explicit file system and retry policy.
pub fn atomic_write_stream_with(fs: &dyn AtomicFs, retry: RenameRetry, path: &Path, write: &mut StreamWriter<'_>) -> io::Result<()> {
    replace_with(fs, retry, path, true, None, &mut |tmp, replacing| fs.write_new_stream_like(tmp, write, replacing))
}

/// A stream reporting how far it has got (see [`atomic_write_stream_progress`]), every
/// [`WRITE_CHUNK`] bytes.
struct Progress<'a, 'p> {
    w: &'a mut dyn WriteSeek,
    /// Tracked here: asking a buffered file for its position flushes it.
    pos: u64,
    reached: u64,
    reported: u64,
    expected: u64,
    progress: &'p dyn Fn(f32),
}

impl Write for Progress<'_, '_> {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        let n = self.w.write(b)?;
        self.pos += n as u64;
        let at = self.pos;
        if at > self.reached {
            self.reached = at;
            if at - self.reported >= WRITE_CHUNK as u64 {
                self.reported = at;
                (self.progress)((at as f64 / self.expected as f64).min(0.999) as f32);
            }
        }
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.w.flush()
    }
}

impl Seek for Progress<'_, '_> {
    fn seek(&mut self, to: io::SeekFrom) -> io::Result<u64> {
        self.pos = self.w.seek(to)?;
        Ok(self.pos)
    }
}

/// The steps every atomic write shares: `write_tmp` fills a fresh temporary file beside the
/// target, which is then renamed over it.
fn replace_with(
    fs: &dyn AtomicFs,
    retry: RenameRetry,
    path: &Path,
    follow: bool,
    validate: Option<&dyn Fn() -> io::Result<()>>,
    write_tmp: &mut dyn FnMut(&Path, bool) -> io::Result<()>,
) -> io::Result<()> {
    publish_with(fs, retry, path, follow, validate, false, write_tmp)?.1
}

fn publish_with<T>(
    fs: &dyn AtomicFs,
    retry: RenameRetry,
    path: &Path,
    follow: bool,
    validate: Option<&dyn Fn() -> io::Result<()>>,
    require_directory_flush: bool,
    write_tmp: &mut dyn FnMut(&Path, bool) -> io::Result<T>,
) -> io::Result<(T, io::Result<()>)> {
    let check = || validate.map_or(Ok(()), |validate| validate());
    check()?;
    let target = if follow { resolve_symlink(path).map_err(|e| context(e, format!("cannot save {}", path.display())))? } else { path.to_path_buf() };
    let name = target.file_name().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, format!("{}: not a file path", path.display())))?;
    let dir = sibling_dir(&target);
    if validate.is_none() {
        fs.create_dir(dir).map_err(|e| context(e, format!("cannot create the folder {}{}", dir.display(), portal_clause(&target))))?;
    } else {
        match std::fs::symlink_metadata(&target) {
            Ok(_) => return Err(io::Error::new(io::ErrorKind::AlreadyExists, "Choose an unused filename with Save As.")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    if validate.is_none() && fs.is_readonly(&target) {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, format!("cannot save {}: the file is read-only; {UNCHANGED}", path.display())));
    }

    // Create a fresh temporary file next to the target (same directory, so the rename never
    // crosses a device). The name is unique per process and call; retry a few on collisions.
    let mut tmp = None;
    // A link at the target has nothing to carry over, whether it is replaced rather than followed or
    // was put there during the write (a followed link is resolved above): reading the target's
    // attributes would take them from whatever it points at (a FIFO with no writer blocks there).
    let replaces_file = || {
        let replaced_link = std::fs::symlink_metadata(&target).is_ok_and(|m| m.file_type().is_symlink());
        validate.is_none() && target.exists() && !replaced_link
    };
    // Asked before the write: a temporary file that will replace a file starts owner-only.
    let owner_only = replaces_file();
    for _ in 0..8 {
        let candidate = dir.join(temp_name(&name.to_string_lossy()));
        match write_tmp(&candidate, owner_only) {
            Ok(written) => {
                tmp = Some((candidate, written));
                break;
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                // A partial temp file may exist; the destination was never touched.
                let _ = fs.remove(&candidate);
                return Err(write_error(e, &target, dir));
            }
        }
    }
    let (tmp, written) = tmp.ok_or_else(|| io::Error::new(io::ErrorKind::AlreadyExists, format!("{}: could not create a temporary file", dir.display())))?;
    if let Err(error) = check() {
        let _ = fs.remove(&tmp);
        return Err(error);
    }

    // Keep what the file being replaced carried: its mode (e.g. 0600) instead of the process
    // default, its extended attributes, and its ACL. Best effort, and before the swap, so the
    // file the user ends up with never passes through a more permissive state.
    let replacing = validate.is_none() && target.exists();
    if replaces_file() {
        let _ = fs.copy_metadata(&target, &tmp);
    }

    // Replacing an existing file goes through `replace_existing`, which on Windows is the one
    // call that can keep the destination's DACL and named streams; creating a new one is a
    // plain rename, with nothing to preserve.
    let swap = || {
        check()?;
        #[cfg(windows)]
        if validate.is_some() {
            // A new guarded name must stay empty until the move. This also
            // rejects a file that appeared after the last ownership check.
            let (Some(temp_name), Some(target_name)) = (tmp.to_str(), target.to_str()) else {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, "save path is not Unicode"));
            };
            return winsafe::MoveFileEx(temp_name, Some(target_name), winsafe::co::MOVEFILE::default())
                .map_err(|error| io::Error::from_raw_os_error(error.raw() as i32));
        }
        if replacing { fs.replace_existing(&tmp, &target) } else { fs.rename(&tmp, &target) }
    };
    if let Err(e) = retry_rename(retry, swap) {
        let _ = fs.remove(&tmp);
        return Err(rename_error(e, &target));
    }
    // In the document portal a name its Save dialog did not grant is only a hidden `.xdp-` staging
    // file on the host, though the rename succeeded (#20872): remove it and say so, instead of
    // reporting a save that left no file under its name. A granted name is the host file itself.
    if let Some(host) = fs.portal_host_path(&target)
        && host.file_name() != Some(name)
    {
        let leftover = match fs.remove(&target) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Some((target.as_path(), e)),
            _ => None,
        };
        return Err(portal_name_error(path, leftover));
    }
    // The new bytes are in place, but until the directory is flushed the rename may not survive
    // a power loss (#4968). Windows fails the save on any failed flush (#7858). Elsewhere a file
    // system that can't flush directories at all counts as done; any other failure is reported,
    // so the caller keeps the document unsaved and its recovery data instead of discarding them
    // on a save that may not last.
    let flush = fs.sync_dir(dir);
    let durability = if require_directory_flush { flush } else { dir_synced(flush) };
    #[cfg(windows)]
    let durability = durability.map_err(|e| publication_error(e, &target));
    #[cfg(not(windows))]
    let durability = durability.map_err(|e| unconfirmed_error(e, &target));
    if durability.is_ok() {
        // The save succeeded: clear any temp files an earlier interrupted save of this file left (#6604).
        sweep_stale_temps(&target);
    }
    Ok((written, durability))
}

/// `dir` opened to flush it, or `None` when it can't be opened for that because it has no read
/// permission (a write-and-search-only folder): no flush can be attempted there, so none failed.
/// Any other error is returned.
#[cfg(unix)]
fn open_dir_for_sync(dir: &Path) -> io::Result<Option<std::fs::File>> {
    match std::fs::File::open(dir) {
        Ok(d) => Ok(Some(d)),
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => Ok(None),
        Err(e) => Err(e),
    }
}

/// `result` of flushing a directory, with "this file system can't flush directories" counted as
/// success: `EINVAL` (Linux file systems without directory fsync), `ENOTSUP`/`EOPNOTSUPP` and,
/// on Apple platforms, `ENOTTY`, or [`io::ErrorKind::Unsupported`]. Waiting or retrying won't
/// change those, and failing every save there would make saving impossible. On Windows that is
/// `ERROR_INVALID_FUNCTION` (1) and `ERROR_NOT_SUPPORTED` (50), which network shares (SMB, #9440)
/// return when asked to flush a directory handle; access denied and I/O errors stay failures.
/// Any other error is returned: the flush was attempted and failed.
pub(crate) fn dir_synced(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(e) if dir_sync_unsupported(&e) => Ok(()),
        other => other,
    }
}

fn dir_sync_unsupported(e: &io::Error) -> bool {
    if e.kind() == io::ErrorKind::Unsupported {
        return true;
    }
    // Win32 codes, not errno: ERROR_INVALID_FUNCTION and ERROR_NOT_SUPPORTED.
    if cfg!(windows) {
        return matches!(e.raw_os_error(), Some(1 | 50));
    }
    // errno values: EINVAL is 22 everywhere; ENOTSUP and EOPNOTSUPP are 95 on Linux and
    // Android, 45 and 102 on Apple platforms, 45 on the BSDs; ENOTTY is 25. Elsewhere 45 means
    // something else (illumos: EDEADLK), so only EINVAL and `Unsupported` count there.
    const EINVAL: i32 = 22;
    let unsupported: &[i32] = if cfg!(any(target_os = "linux", target_os = "android")) {
        &[EINVAL, 95]
    } else if cfg!(target_vendor = "apple") {
        &[EINVAL, 45, 102, 25]
    } else if cfg!(any(target_os = "freebsd", target_os = "openbsd", target_os = "netbsd", target_os = "dragonfly")) {
        &[EINVAL, 45]
    } else if cfg!(unix) {
        &[EINVAL]
    } else {
        &[]
    };
    e.raw_os_error().is_some_and(|code| unsupported.contains(&code))
}

/// The error for a file that was published but whose directory flush failed: same kind, saying
/// the file is in place but may not survive a power loss. (Windows reports `publication_error`.)
#[cfg(not(windows))]
fn unconfirmed_error(e: io::Error, path: &Path) -> io::Error {
    context(
        e,
        format!(
            "{} was written, but the folder could not be flushed to disk, so the save may not survive a power loss or crash; save again or to another folder{}",
            path.display(),
            portal_clause(path)
        ),
    )
}

/// Run `rename`, retrying with backoff while it fails with `PermissionDenied` (see
/// [`RenameRetry`]). For callers that rename through their own handles (capability directories).
pub fn retry_rename(retry: RenameRetry, mut rename: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    let mut delay = retry.first_delay_ms;
    let mut left = retry.attempts;
    loop {
        match rename() {
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied && left > 0 => {
                left -= 1;
                sleep_ms(delay);
                delay = delay.saturating_mul(2);
            }
            r => return r,
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn sleep_ms(ms: u64) {
    std::thread::sleep(std::time::Duration::from_millis(ms));
}
#[cfg(target_arch = "wasm32")]
fn sleep_ms(_ms: u64) {}

/// The clause a failed save to a document-portal folder adds to its error (#11185): the
/// portal serves the file itself but may not serve the temporary file an atomic save
/// creates beside it and renames over it, so the failure names its likely cause and its
/// remedy instead of surfacing as a bare OS error. Empty for any other folder. The save
/// itself is never refused up front: portal saves that work today keep working, and only
/// an actual failure carries the clause.
fn portal_clause(path: &Path) -> String {
    if is_document_portal_path(path) {
        "; the folder is served by the desktop document portal (Flatpak sandbox), which serves the file but may not serve \
         the temporary file an atomic save creates beside it and renames over it — grant PhotoCraft direct access to the folder \
         (for example in Flatseal) or save to a local folder instead"
            .to_string()
    } else {
        String::new()
    }
}

/// Whether `path` lies under the xdg document portal's mount, `$XDG_RUNTIME_DIR/doc`: the
/// mount sits at the filesystem root, so the components must be `run`, `user`, any one name
/// (the uid), `doc` from the root — the same names nested in a local folder are a local
/// folder (#11185).
fn is_document_portal_path(path: &Path) -> bool {
    let is = |c: Option<Component<'_>>, name: &str| matches!(c, Some(Component::Normal(s)) if s == name);
    let mut c = path.components();
    matches!(c.next(), Some(Component::RootDir))
        && is(c.next(), "run")
        && is(c.next(), "user")
        && matches!(c.next(), Some(Component::Normal(_)))
        && is(c.next(), "doc")
}

/// How deep a symlink chain we follow before giving up, like the OS limit.
const MAX_LINK_DEPTH: u32 = 40;

/// Write through a symlink to the file it points at, instead of replacing the link.
///
/// A dangling link (its target, or a folder on the way to it, doesn't exist yet) resolves to its
/// target too, so saving through one creates the target instead of silently turning the link
/// into a regular file (#6605). A chain that never ends is an error, never a link replacement.
fn resolve_symlink(path: &Path) -> io::Result<PathBuf> {
    if !std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
        return Ok(path.to_path_buf());
    }
    // A resolvable chain: canonicalize follows every link and relative target in one go.
    if let Ok(real) = std::fs::canonicalize(path) {
        return Ok(real);
    }
    // Dangling chain: walk the links lexically; the final target may not exist yet.
    let mut current = path.to_path_buf();
    for _ in 0..MAX_LINK_DEPTH {
        let Ok(link) = std::fs::read_link(&current) else {
            return Ok(current); // not (or no longer) a link: the chain ends here
        };
        let base = current.parent().unwrap_or(Path::new(".")).to_path_buf();
        // `..` stays in the path for the OS to resolve: folding it by text is wrong when a folder
        // on the way is itself a symlink.
        current = if link.is_absolute() { link } else { base.join(link) };
        if !std::fs::symlink_metadata(&current).is_ok_and(|m| m.file_type().is_symlink()) {
            return Ok(current);
        }
    }
    Err(io::Error::new(io::ErrorKind::InvalidInput, format!("{}: too many levels of symbolic links", path.display())))
}

/// The directory a write happens beside `path`: its parent, or the current directory for a bare
/// relative name (`doc.psd`'s parent is the empty path, which no file call accepts).
fn sibling_dir(path: &Path) -> &Path {
    match path.parent() {
        Some(d) if !d.as_os_str().is_empty() => d,
        _ => Path::new("."),
    }
}

/// What every [`temp_name`] ends with.
const TEMP_SUFFIX: &str = ".pcsave.tmp";

/// How many characters of the file name a [`temp_name`] keeps.
const TEMP_STEM_CHARS: usize = 64;

/// A unique temporary file name to write beside `file` before renaming over it:
/// `{file}.{pid}-{n}.pcsave.tmp`.
///
/// It does not start with a dot of its own, so it is not hidden: an SMB server that hides dot
/// files sets the hidden flag on such a file when it is created, the flag survives the rename,
/// and the saved document would be invisible in Finder (#11624). The cost is that the file shows
/// in a folder listing while a save writes it, and one an interrupted save leaves beside the
/// document stays visible until it is removed (#6604). The
/// process id, counter and suffix keep it apart from the files people name, and it is created
/// with `create_new`, so it can never replace one. Older versions wrote
/// `.{file}.{pid}-{n}.pcsave.tmp`; [`temp_owner`] recognizes both, and the recovery sweep in
/// [`crate::autosave`] removes both there. A save's own [`sweep_stale_temps`] removes only
/// today's form: the dot-prefixed one is spelled exactly like a dot file's own temp, so its
/// owner cannot be judged (#6662 review).
pub fn temp_name(file: &str) -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    // Keep the name short: a long file name plus the suffix must stay under NAME_MAX.
    let stem: String = file.chars().take(TEMP_STEM_CHARS).collect();
    format!("{stem}.{}-{n}{TEMP_SUFFIX}", std::process::id())
}

/// The id of the process that wrote `name`, if it is a [`temp_name`]: today's
/// `{file}.{pid}-{n}.pcsave.tmp` or the `.{file}.{pid}-{n}.pcsave.tmp` older versions wrote, so
/// their leftovers are still cleaned up.
pub fn temp_owner(name: &str) -> Option<u32> {
    temp_parts(name).map(|(_, pid)| pid)
}

/// The file part and the writer's pid of a [`temp_name`], or `None` when `name` is not a temp
/// file name `temp_name` could have written.
///
/// The file part is at most `TEMP_STEM_CHARS` characters, or one more when the first is the dot
/// older versions put in front of it, and is never empty or the dot alone. `{pid}-{n}` is plain
/// decimal digits with no leading zero (a lone "0" is fine): a `u32` pid and the `u64` counter
/// `temp_name` counts with. Any other name is someone else's file, and a sweep must not delete
/// it.
fn temp_parts(name: &str) -> Option<(&str, u32)> {
    let rest = name.strip_suffix(TEMP_SUFFIX)?;
    let (part, ids) = rest.rsplit_once('.')?;
    let (pid, n) = ids.split_once('-')?;
    // Only a file part `temp_name` writes: at most `TEMP_STEM_CHARS` characters, or one more when
    // the first is the dot older versions put in front of them.
    let chars = part.chars().count();
    if chars > TEMP_STEM_CHARS && !(chars == TEMP_STEM_CHARS + 1 && part.starts_with('.')) {
        return None;
    }
    let decimal = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) && (s == "0" || !s.starts_with('0'));
    let file = part.strip_prefix('.').unwrap_or(part);
    if file.is_empty() || !decimal(pid) || !decimal(n) || n.parse::<u64>().is_err() {
        return None;
    }
    Some((part, pid.parse().ok()?))
}

/// How long a temporary file must have been untouched before a save may remove it when the PID
/// in its name cannot vouch for it: where no PID probe exists (Windows), or when the PID is this
/// process's own and so cannot tell this process's save from an earlier instance's leftover
/// (Flatpak gives every instance the same PID). Far longer than any save takes, so an
/// in-progress write is never mistaken for an orphan (#6604).
const STALE_TEMP_AGE: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

/// How long a temporary file whose owner PID is gone must also have been untouched before a save
/// removes it on Unix. A PID probe only sees this host and PID namespace, so a live save from a
/// sandbox, the host or another machine on a shared folder looks gone; its file is still being
/// written, so it is recent.
#[cfg(unix)]
const ORPHAN_GRACE: std::time::Duration = std::time::Duration::from_secs(60 * 60);

/// Best-effort removal of the temporary files an interrupted save left beside `path` (#6604).
///
/// Removes only regular files named exactly like this file's atomic-write temp of today
/// ({`name`}.{pid}-{n}[`TEMP_SUFFIX`], see [`temp_name`], validated by [`temp_parts`]) whose
/// owner process is gone: on Unix the PID in the name is probed with the null signal and the
/// file must also be untouched for [`ORPHAN_GRACE`]; elsewhere (no PID probe without a new
/// dependency) only files untouched for [`STALE_TEMP_AGE`] go. A temp with this process's own PID
/// goes only after [`STALE_TEMP_AGE`] too (a concurrent save may be mid-write, yet a Flatpak
/// instance shares its PID with every other). Symlinks, directories and names that do not match
/// are never touched. Errors are ignored: cleanup must never fail a save.
///
/// Ownership that cannot be judged is kept, never guessed at (#6662 review): a name only this
/// destination's temp can spell exactly is swept, so `doc.psd.backup`'s orphan — which merely
/// starts with `doc.psd.` — is not; a destination of `TEMP_STEM_CHARS` characters or more is
/// skipped, because `temp_name` truncates and such a name shares its temp prefix with the next
/// one; and every dot-prefixed name is skipped, because `.doc.psd`'s temp is spelled exactly like
/// the `.{file}…` form the versions before #11624 wrote for `doc.psd`, so neither side's
/// ownership can be told apart.
pub fn sweep_stale_temps(path: &Path) {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else { return };
    // `temp_name` truncates the file name to `TEMP_STEM_CHARS` characters: a name that long can
    // share its temp prefix with another destination, so sweeping could delete that file's orphan.
    // Skip the ambiguous case; the temps stay until the file they belong to is saved again.
    if name.chars().count() >= TEMP_STEM_CHARS {
        return;
    }
    // A dot-prefixed destination's temp (`.doc.psd.{pid}-{n}.pcsave.tmp`) is spelled exactly like
    // the `.{file}…` form the versions before #11624 wrote for `doc.psd`, so it cannot be told
    // apart from that other file's orphan (#6662 review). Skip the ambiguous destination.
    if name.starts_with('.') {
        return;
    }
    let dir = sibling_dir(path);
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    // Only a temp whose file part is exactly this destination's name is unambiguously its own:
    // `temp_parts` judges the `{pid}-{n}` part strictly, and the dot-prefixed older form stays
    // with the dot file it is indistinguishable from.
    for e in rd.flatten() {
        let file_name = e.file_name();
        let Some(entry) = file_name.to_str() else { continue };
        let Some((_, pid)) = temp_parts(entry).filter(|(part, _)| *part == name) else { continue };
        if !e.file_type().is_ok_and(|ft| ft.is_file()) {
            continue;
        }
        if temp_is_stale(pid, &e.path()) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Whether a temp file owned by `pid` may be removed while saving beside it.
///
/// A PID only means something in the PID namespace and on the machine that wrote it, and a
/// sandbox (Flatpak) gives every instance the same small PID. So the PID alone never condemns a
/// file, and a write in progress keeps touching its file:
///
/// - A temp carrying this process's PID may be one of its own saves in flight, or a leftover of
///   an earlier instance that had the same PID (every Flatpak instance does). Only
///   [`STALE_TEMP_AGE`] of silence tells the leftover apart.
/// - On Unix, any other PID is probed, and a gone process's file is removed once it has also been
///   untouched for [`ORPHAN_GRACE`]: the probe cannot see a writer in another namespace or on
///   another machine sharing the folder, whose live temp is recent.
/// - Elsewhere there is no probe, and [`STALE_TEMP_AGE`] of silence decides.
fn temp_is_stale(pid: u32, path: &Path) -> bool {
    let untouched = |min: std::time::Duration| {
        std::fs::symlink_metadata(path)
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| std::time::SystemTime::now().duration_since(t).ok())
            .is_some_and(|age| age >= min)
    };
    if pid == std::process::id() {
        return untouched(STALE_TEMP_AGE);
    }
    #[cfg(unix)]
    {
        !pid_is_running(pid) && untouched(ORPHAN_GRACE)
    }
    #[cfg(not(unix))]
    {
        untouched(STALE_TEMP_AGE)
    }
}

/// Whether process `pid` exists right now. `kill(pid, 0)` only checks: success or `EPERM` means
/// the process exists (it may belong to another user), `ESRCH` means it is gone. Any other error
/// (e.g. a seccomp-filtered errno) and a PID that is not a valid `pid_t` are treated as running:
/// keeping a file we cannot judge is the safe call.
#[cfg(unix)]
fn pid_is_running(pid: u32) -> bool {
    let Some(p) = i32::try_from(pid).ok().and_then(rustix::process::Pid::from_raw) else { return true };
    match rustix::process::test_kill_process(p) {
        Ok(()) => true,
        Err(e) => e != rustix::io::Errno::SRCH,
    }
}

fn context(e: io::Error, msg: String) -> io::Error {
    io::Error::new(e.kind(), format!("{msg}: {e}"))
}

const UNCHANGED: &str = "the original file was not changed";

/// Marks the error of a Windows replacement that moved the original to its backup name and then
/// could neither complete the save nor put the original back: the original survives only at that
/// backup, so the destination is not the unchanged original and must never be reported as such
/// (#11178). `rename_error` recognizes the marker and passes the error through untouched.
const RECOVERY_UNRESOLVED: &str = "could not restore the original";

/// The error for that unresolved Windows replacement state: names the recovery copy and says the
/// destination is currently missing, instead of the usual `UNCHANGED` reassurance (#11178).
/// When the restoration failed because the backup itself is gone (`NotFound`), nothing survives
/// at that name and saying so would be a second false comfort after the lost original.
/// Its kind is deliberately not `PermissionDenied`: the retry loop must not pick a fresh backup
/// name over the unresolved recovery and forget where the original is.
#[cfg(any(windows, test))]
pub(crate) fn unresolved_recovery_error(dest: &Path, completion: &io::Error, restoration: &io::Error, recovery: &Path) -> io::Error {
    let msg = if restoration.kind() == io::ErrorKind::NotFound {
        format!(
            "cannot save {}: the previous version moved to its backup name but {RECOVERY_UNRESOLVED} from it \
             (completing the save failed: {completion}; the backup {} no longer exists: {restoration}), \
             so the destination currently holds no file under that name — check whether it was moved",
            dest.display(),
            recovery.display()
        )
    } else {
        format!(
            "cannot save {}: the previous version moved to its backup name but {RECOVERY_UNRESOLVED} from it \
             (completing the save failed: {completion}; restoring the backup failed: {restoration}); \
             your document survives at {}, recover it from there before saving again",
            dest.display(),
            recovery.display()
        )
    };
    io::Error::other(msg)
}

/// Replacement already happened: never claim that the original file is unchanged or undo it.
#[cfg(windows)]
pub(crate) fn publication_error(error: io::Error, path: &Path) -> io::Error {
    io::Error::new(
        error.kind(),
        format!(
            "wrote {}, but could not confirm the save is durable; it may not survive a power loss or crash{}: {error}",
            path.display(),
            portal_clause(path)
        ),
    )
}

/// What to try when Windows refuses a write in a folder the user can otherwise write to.
/// Controlled folder access (Windows Security's ransomware protection) blocks apps it doesn't
/// know from writing to Documents, Pictures, Desktop and other protected folders: the write fails
/// with "Access is denied", and the Save As dialog, which test-creates the file first, reports
/// "File not found" instead (#5750, #7600, #7999). Empty elsewhere.
fn access_denied_hint(windows: bool) -> &'static str {
    if windows {
        ". If Controlled folder access is on in Windows Security, allow PhotoCraft under Ransomware protection › \
         Allow an app through Controlled folder access, or save to a folder outside Documents, Pictures and Desktop"
    } else {
        ""
    }
}

fn write_error(e: io::Error, path: &Path, dir: &Path) -> io::Error {
    let msg = match e.kind() {
        io::ErrorKind::PermissionDenied => {
            format!(
                "cannot save {}: the folder {} is not writable ({e}){}; {UNCHANGED}{}",
                path.display(),
                dir.display(),
                portal_clause(path),
                access_denied_hint(cfg!(windows))
            )
        }
        io::ErrorKind::ReadOnlyFilesystem => {
            format!("cannot save {}: the folder {} is not writable ({e}){}; {UNCHANGED}", path.display(), dir.display(), portal_clause(path))
        }
        io::ErrorKind::StorageFull => format!("cannot save {}: the disk is full ({e}){}; {UNCHANGED}", path.display(), portal_clause(path)),
        _ => format!("cannot save {}: {e}{}; {UNCHANGED}", path.display(), portal_clause(path)),
    };
    io::Error::new(e.kind(), msg)
}

fn rename_error(e: io::Error, path: &Path) -> io::Error {
    // A Windows replacement that moved the original to its backup and failed to restore it is
    // already fully described (with the recovery location); never append the `UNCHANGED`
    // reassurance, which would be false in that state (#11178).
    if e.to_string().contains(RECOVERY_UNRESOLVED) {
        return e;
    }
    let msg = if is_cross_device(&e) {
        format!("cannot save {}: the temporary file is on a different volume than the destination ({e}){}; {UNCHANGED}", path.display(), portal_clause(path))
    } else if e.kind() == io::ErrorKind::PermissionDenied {
        format!("cannot save {}: the file is locked or read-only ({e}){}; {UNCHANGED}", path.display(), portal_clause(path))
    } else {
        format!("cannot save {}: {e}{}; {UNCHANGED}", path.display(), portal_clause(path))
    };
    io::Error::new(e.kind(), msg)
}

/// The error for a save into the document portal under a name the portal did not grant (#20872).
/// `leftover` is the staging file whose removal failed, with the error, so the message names it.
fn portal_name_error(path: &Path, leftover: Option<(&Path, io::Error)>) -> io::Error {
    let mut msg = format!(
        "cannot save {}: the document portal lets the app write only the file name chosen in the save dialog, so no file was saved under this name; \
         save again and choose this name in the dialog, or give the app access to the folder",
        path.display()
    );
    if let Some((staging, cleanup)) = leftover {
        msg.push_str(&format!("; the portal's staging file {} could not be removed and remains ({cleanup})", staging.display()));
    }
    io::Error::new(io::ErrorKind::PermissionDenied, msg)
}

fn is_cross_device(e: &io::Error) -> bool {
    // EXDEV is 18 on Linux, macOS and the BSDs; ERROR_NOT_SAME_DEVICE is 17 on Windows.
    e.kind() == io::ErrorKind::CrossesDevices || (cfg!(unix) && e.raw_os_error() == Some(18)) || (cfg!(windows) && e.raw_os_error() == Some(17))
}

#[cfg(test)]
mod tests;

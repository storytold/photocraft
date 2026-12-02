//! File claims for the cooperating editors of one Windows update.
//!
//! The update host supplies an already authorized, owner-only coordination directory. A name
//! lease survives file replacement and the file-ID lease covers aliases of an existing file.
//! These leases coordinate participating editors, and do not authorize an update or a write.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};

use winsafe::{HFILE, co};

/// The file-claim namespace of one admitted update.
#[derive(Clone)]
pub struct UpdateFileOwnership(Arc<Mutex<Registry>>);

struct Registry {
    root: PathBuf,
    held: HashMap<String, Weak<File>>,
}

/// A native document whose name and physical file remain reserved until this value is dropped.
pub struct UpdateDocumentClaim {
    path: String,
    identity: photocraft_io::FileIdentity,
    _name_lease: Arc<File>,
    _file_lease: Arc<File>,
    _file: File,
}

impl UpdateDocumentClaim {
    pub(crate) fn path(&self) -> &str {
        &self.path
    }

    pub(crate) fn identity(&self) -> photocraft_io::FileIdentity {
        self.identity.clone()
    }
}

impl UpdateFileOwnership {
    /// Uses the existing private directory verified by the update host for this transaction.
    pub fn new(private_directory: &Path) -> io::Result<Self> {
        check_directory(private_directory)?;
        let root = fs::canonicalize(private_directory)?;
        Ok(Self(Arc::new(Mutex::new(Registry { root, held: HashMap::new() }))))
    }

    /// Reserves an existing regular file. Its original spelling is kept for the document's path,
    /// and the decoder will verify the captured identity on the handle it actually reads.
    pub fn claim_document(&self, path: &str) -> io::Result<UpdateDocumentClaim> {
        let requested = Path::new(path);
        if !requested.is_absolute() {
            return Err(invalid("an update file claim requires an absolute path"));
        }
        let _ = ordinary_name(requested)?;
        let resolved = photocraft_engine::file_cmds::destination_identity(requested).ok_or_else(|| invalid("the document path could not be resolved"))?;
        let name = ordinary_name(&resolved)?;
        let parent = resolved.parent().ok_or_else(|| invalid("the document has no parent directory"))?;
        let parent_id = local_directory_id(parent)?;
        let _directory = self.lease(parent_id, "directory", "")?;
        let name_lease = self.lease(parent_id, "name", &name.to_uppercase())?;

        let file = OpenOptions::new().read(true).custom_flags(co::FILE_FLAG::OPEN_REPARSE_POINT.raw()).open(&resolved)?;
        if is_reparse_point(&file.metadata()?) {
            return Err(invalid("the claimed document must be a regular file"));
        }
        let identity = photocraft_io::FileIdentity::of_handle(&file)?;
        let file_id = identity.windows_file_id.filter(|(volume, _)| *volume == parent_id.0).ok_or_else(|| invalid("the document has no usable file ID"))?;
        let file_lease = self.lease(file_id, "file", "")?;
        Ok(UpdateDocumentClaim { path: path.to_owned(), identity, _name_lease: name_lease, _file_lease: file_lease, _file: file })
    }

    fn lease(&self, (volume, index): (u64, u64), kind: &str, name: &str) -> io::Result<Arc<File>> {
        let key = blake3::hash(format!("{kind}:{volume}:{index}:{name}").as_bytes()).to_hex()[..32].to_owned();
        let mut registry = self.0.lock().map_err(|_| io::Error::other("the update file registry stopped"))?;
        // A save can reacquire its document's name and file ID. The directory gate still
        // serializes overlapping operations between threads in that same editor.
        if kind != "directory"
            && let Some(held) = registry.held.get(&key).and_then(Weak::upgrade)
        {
            return Ok(held);
        }
        check_directory(&registry.root)?;
        if fs::canonicalize(&registry.root)? != registry.root {
            return Err(invalid("the update file registry changed"));
        }
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode((co::FILE_SHARE::READ | co::FILE_SHARE::WRITE).raw())
            .custom_flags(co::FILE_FLAG::OPEN_REPARSE_POINT.raw())
            .open(registry.root.join(format!("{key}.lock")))?;
        let metadata = file.metadata()?;
        if !metadata.is_file() || metadata.len() != 0 || is_reparse_point(&metadata) {
            return Err(invalid("an update file lease must be an empty regular file"));
        }
        match file.try_lock() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => return Err(io::Error::new(ErrorKind::WouldBlock, "the file is reserved by another editor")),
            Err(std::fs::TryLockError::Error(error)) => return Err(error),
        }
        let file = Arc::new(file);
        if kind != "directory" {
            registry.held.retain(|_, lease| lease.strong_count() != 0);
            registry.held.insert(key, Arc::downgrade(&file));
        }
        Ok(file)
    }
}

fn ordinary_name(path: &Path) -> io::Result<&str> {
    path.file_name()
        .and_then(std::ffi::OsStr::to_str)
        .filter(|name| !name.contains([':', '\0']) && !name.ends_with([' ', '.']))
        .ok_or_else(|| invalid("the update path does not name an ordinary file"))
}

fn local_directory_id(path: &Path) -> io::Result<(u64, u64)> {
    let path = path.to_str().ok_or_else(|| invalid("file identity requires a Unicode directory"))?;
    let (file, _) = HFILE::CreateFile(
        path,
        co::GENERIC::default(),
        Some(co::FILE_SHARE::READ | co::FILE_SHARE::WRITE | co::FILE_SHARE::DELETE),
        None,
        co::DISPOSITION::OPEN_EXISTING,
        co::FILE_ATTRIBUTE::NORMAL,
        Some(co::FILE_FLAG::BACKUP_SEMANTICS | co::FILE_FLAG::OPEN_REPARSE_POINT),
        None,
        None,
    )
    .map_err(os_error)?;
    let info = file.GetFileInformationByHandle().map_err(os_error)?;
    if !info.dwFileAttributes.has(co::FILE_ATTRIBUTE::DIRECTORY) || info.dwFileAttributes.has(co::FILE_ATTRIBUTE::REPARSE_POINT) || info.nFileIndex() == 0 {
        return Err(invalid("the document's directory has no usable identity"));
    }
    // Use the 64-bit file index only on fixed NTFS volumes.
    let volume = winsafe::GetVolumePathName(path).map_err(os_error)?;
    if winsafe::GetDriveType(Some(&volume)) != co::DRIVE::FIXED {
        return Err(invalid("update file ownership requires a fixed NTFS volume"));
    }
    let mut serial = 0;
    let mut filesystem = String::new();
    winsafe::GetVolumeInformation(Some(&volume), None, Some(&mut serial), None, None, Some(&mut filesystem)).map_err(os_error)?;
    if !filesystem.eq_ignore_ascii_case("NTFS") || serial != info.dwVolumeSerialNumber {
        return Err(invalid("update file ownership requires a fixed NTFS volume"));
    }
    Ok((u64::from(serial), info.nFileIndex()))
}

fn check_directory(path: &Path) -> io::Result<()> {
    if !path.is_absolute() {
        return Err(invalid("the update file registry requires an absolute directory"));
    }
    for directory in path.ancestors() {
        let meta = fs::symlink_metadata(directory)?;
        if !meta.is_dir() || is_reparse_point(&meta) {
            return Err(invalid("the update file registry must use plain directories"));
        }
    }
    Ok(())
}

fn is_reparse_point(meta: &fs::Metadata) -> bool {
    meta.file_attributes() & co::FILE_ATTRIBUTE::REPARSE_POINT.raw() != 0
}

fn os_error(error: co::ERROR) -> io::Error {
    io::Error::from_raw_os_error(error.raw() as i32)
}

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(ErrorKind::InvalidInput, reason)
}

//! One writer at a time across every PhotoCraft process that uses the library. Recovery, publishing
//! a pack and removing one all rename or delete installed packs, so each holds an exclusive lock on
//! `<library>/.lock` while it does: recovery must never see a replacement half way through and put
//! the old pack back over it.
//!
//! Listing and reading take no lock. The operating system drops the lock when its process ends, so
//! a crash cannot leave the library locked. On a file system without file locks nothing could keep two
//! writers apart, so every writer is refused there: installed packs and backups stay as they are, and
//! listing and applying LUTs still work.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::ErrorKind;
use std::time::Duration;

use super::LutLibrary;

const LOCK_FILE: &str = ".lock";
const RETRY: Duration = Duration::from_millis(50);

/// The library's writer lock, released when dropped.
pub(super) struct WriterLock(File);

#[cfg(test)]
thread_local! {
    /// While set, this thread sees a file system without file locks.
    pub(super) static NO_FILE_LOCKS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// `File::try_lock`, which a test can make answer as a file system without file locks does.
fn try_lock_file(file: &File) -> Result<(), TryLockError> {
    #[cfg(test)]
    if NO_FILE_LOCKS.get() {
        return Err(TryLockError::Error(ErrorKind::Unsupported.into()));
    }
    file.try_lock()
}

impl Drop for WriterLock {
    fn drop(&mut self) {
        // Closing the file releases the lock too; this only does it without delay.
        let _ = self.0.unlock();
    }
}

impl LutLibrary {
    /// The writer lock, or `None` while another writer holds it. An error where files cannot be
    /// locked. The library directory must exist.
    pub(super) fn try_lock(&self) -> Result<Option<WriterLock>, String> {
        let path = self.root().join(LOCK_FILE);
        let fail = |e: std::io::Error| format!("{}: {e}", path.display());
        let file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&path).map_err(fail)?;
        match try_lock_file(&file) {
            Ok(()) => Ok(Some(WriterLock(file))),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(e)) if e.kind() == ErrorKind::Unsupported => Err(format!(
                "LUT packs cannot be installed or removed in {}: the drive it is on does not support file locks. Choose a library location that does: set PHOTOCRAFT_CONFIG_DIR to a folder on another drive",
                self.root().display()
            )),
            Err(TryLockError::Error(e)) => Err(fail(e)),
        }
    }

    /// An error where the library's packs cannot be locked, so an install is refused before it copies
    /// anything. A library that does not exist yet is checked once it does.
    pub(super) fn check_lockable(&self) -> Result<(), String> {
        if self.root().is_dir() { self.try_lock().map(drop) } else { Ok(()) }
    }

    /// The writer lock, waited for while `keep_waiting` says so.
    pub(super) fn lock_while(&self, keep_waiting: &mut dyn FnMut() -> bool) -> Result<WriterLock, String> {
        loop {
            if let Some(lock) = self.try_lock()? {
                return Ok(lock);
            }
            if !keep_waiting() {
                return Err("cancelled".into());
            }
            std::thread::sleep(RETRY);
        }
    }
}

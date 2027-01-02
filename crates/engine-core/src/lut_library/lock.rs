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
    /// While set, locking a file fails on this thread with the error it makes, as on a file system
    /// without file locks.
    pub(super) static LOCK_ERROR: std::cell::Cell<Option<fn() -> std::io::Error>> = const { std::cell::Cell::new(None) };
}

/// `File::try_lock`, which a test can make fail as it does on a file system without file locks.
fn try_lock_file(file: &File) -> Result<(), TryLockError> {
    #[cfg(test)]
    if let Some(error) = LOCK_ERROR.get() {
        return Err(TryLockError::Error(error()));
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
            Err(TryLockError::Error(e)) => {
                // The system may report missing locks as another error, so every failure says what to do
                // and keeps the system's own reason.
                let why = if e.kind() == ErrorKind::Unsupported {
                    "the drive it is on does not support file locks".into()
                } else {
                    format!("locking it failed ({e})")
                };
                Err(format!(
                    "LUT packs cannot be installed or removed in {}: {why}. Choose a library location that supports file locks: set PHOTOCRAFT_CONFIG_DIR to a folder on another drive",
                    self.root().display()
                ))
            }
        }
    }

    /// An error where the library's packs cannot be locked, so an install is refused before it copies
    /// or unpacks anything. Creates the library's directory, because only there can it be told.
    pub(super) fn check_lockable(&self) -> Result<(), String> {
        std::fs::create_dir_all(self.root()).map_err(|e| format!("{}: {e}", self.root().display()))?;
        self.try_lock().map(drop)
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

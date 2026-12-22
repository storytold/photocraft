//! One writer at a time across every PhotoCraft process that uses the library. Recovery, publishing
//! a pack and removing one all rename or delete installed packs, so each holds an exclusive lock on
//! `<library>/.lock` while it does: recovery must never see a replacement half way through and put
//! the old pack back over it.
//!
//! Listing and reading take no lock. The operating system drops the lock when its process ends, so
//! a crash cannot leave the library locked. A file system without file locks is used unlocked.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::ErrorKind;
use std::time::Duration;

use super::LutLibrary;

const LOCK_FILE: &str = ".lock";
const RETRY: Duration = Duration::from_millis(50);

/// The library's writer lock, released when dropped. `None` where files cannot be locked.
pub(super) struct WriterLock(Option<File>);

impl Drop for WriterLock {
    fn drop(&mut self) {
        if let Some(file) = &self.0 {
            // Closing the file releases the lock too; this only does it without delay.
            let _ = file.unlock();
        }
    }
}

impl LutLibrary {
    /// The writer lock, or `None` while another writer holds it. The library directory must exist.
    pub(super) fn try_lock(&self) -> Result<Option<WriterLock>, String> {
        let path = self.root().join(LOCK_FILE);
        let fail = |e: std::io::Error| format!("{}: {e}", path.display());
        let file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&path).map_err(fail)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(WriterLock(Some(file)))),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(e)) if e.kind() == ErrorKind::Unsupported => Ok(Some(WriterLock(None))),
            Err(TryLockError::Error(e)) => Err(fail(e)),
        }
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

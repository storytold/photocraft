//! Swapping a staged pack in, and tidying what an interrupted install left behind.
//!
//! Replacing a pack takes two renames: the installed pack moves to a backup directory, then the
//! stage takes its name. Between the two the backup is the only installed copy, so:
//!
//! - a backup is named for its pack (`.replaced-<process>-<time>-<pack>`), so it can be put back
//!   without any other record;
//! - a backup is deleted only when its pack's directory exists again (the replacement was
//!   published); while that directory is missing the backup is renamed back, however old it is;
//! - a failed rollback keeps the backup and says so.
//!
//! Stages hold nothing that is installed, so they are simply removed once they are old.

use std::fs;
use std::path::{Path, PathBuf};

use super::{LutLibrary, STALE_SECS, unique_suffix};

const STAGE_PREFIX: &str = ".installing-";
const BACKUP_PREFIX: &str = ".replaced-";

/// The pack a backup directory named `name` holds, or `None` when the name is not a backup's.
/// The pack part is not held to what [`clean_component`](super::clean_component) produces today:
/// a pack installed by an earlier build must be restorable too. It is one name of a directory
/// entry, so it cannot leave the library; only a hidden name is refused.
fn backup_pack(name: &str) -> Option<&str> {
    let mut parts = name.strip_prefix(BACKUP_PREFIX)?.splitn(3, '-');
    let (process, time, pack) = (parts.next()?, parts.next()?, parts.next()?);
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    (digits(process) && digits(time) && !pack.is_empty() && !pack.starts_with('.')).then_some(pack)
}

fn age_secs(entry: &fs::DirEntry) -> u64 {
    entry.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).map_or(0, |d| d.as_secs())
}

impl LutLibrary {
    /// [`new`](Self::new), then [`recover`](Self::recover): for the one place that attaches the
    /// user's library at start-up. Views that only read a library use `new`, which changes nothing.
    pub fn open(root: impl Into<PathBuf>) -> Self {
        let lib = Self::new(root);
        lib.recover();
        lib
    }

    /// A new, empty staging directory path for one install.
    pub(super) fn stage_dir(&self) -> PathBuf {
        self.root.join(format!("{STAGE_PREFIX}{}", unique_suffix()))
    }

    /// Tidy what an interrupted install left: put back a replaced pack whose replacement never
    /// arrived, delete the backup of one that did, and remove old stages. Every install runs this
    /// first; the desktop app also runs it when it attaches the library ([`open`](Self::open)).
    pub fn recover(&self) {
        let Ok(entries) = fs::read_dir(&self.root) else { return };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some(pack) = backup_pack(&name) {
                let dest = self.root.join(pack);
                if fs::symlink_metadata(&dest).is_ok() {
                    let _ = fs::remove_dir_all(entry.path());
                } else {
                    let _ = fs::rename(entry.path(), &dest);
                }
            } else if (name.starts_with(STAGE_PREFIX) || name.starts_with(BACKUP_PREFIX)) && age_secs(&entry) > STALE_SECS {
                // A stage, or a backup whose name carries no pack (written by an earlier build of
                // this branch), so there is no name to give it back.
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }

    /// Make the staged directory `stage` the pack `pack`, replacing the installed one when
    /// `replaced`. `commit` is asked once, right before the library changes: `false` cancels and
    /// leaves the library as it was. On an error the stage is gone and the old pack is back, or
    /// the error says where it is kept.
    pub(super) fn publish(&self, stage: &Path, pack: &str, replaced: bool, commit: &mut dyn FnMut() -> bool) -> Result<(), String> {
        if !commit() {
            let _ = fs::remove_dir_all(stage);
            return Err("cancelled".into());
        }
        let dest = self.root.join(pack);
        let old = self.root.join(format!("{BACKUP_PREFIX}{}-{pack}", unique_suffix()));
        if replaced && let Err(e) = fs::rename(&dest, &old) {
            let _ = fs::remove_dir_all(stage);
            return Err(format!("{}: {e}", dest.display()));
        }
        if let Err(e) = fs::rename(stage, &dest) {
            let _ = fs::remove_dir_all(stage);
            let kept = if replaced && let Err(back) = fs::rename(&old, &dest) {
                format!("; the installed pack `{pack}` could not be put back ({back}), it is kept in {} and restored by the next install", old.display())
            } else {
                String::new()
            };
            return Err(format!("{}: {e}{kept}", dest.display()));
        }
        if replaced {
            let _ = fs::remove_dir_all(&old);
        }
        Ok(())
    }
}

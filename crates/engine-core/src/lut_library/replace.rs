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
//!
//! All of this happens under the library's writer lock (`lock`). Another process may have changed
//! the library while a pack was being staged, so [`LutLibrary::publish`] recovers, asks whether the
//! pack may be replaced and measures the free room again once it holds the lock.

use std::fs;
use std::path::{Path, PathBuf};

use super::state::is_pack_name;
use super::{LutLibrary, MAX_FILES, STALE_SECS, budget, carry, collect, unique_suffix};

const STAGE_PREFIX: &str = ".installing-";
const BACKUP_PREFIX: &str = ".replaced-";

/// Whether a library entry named `name` is a pack still being staged.
pub(super) fn is_stage(name: &str) -> bool {
    name.starts_with(STAGE_PREFIX)
}

/// A published pack.
pub(super) struct Published {
    pub pack: String,
    pub replaced: bool,
    /// Files of the replaced pack that its install had not put there.
    pub kept: Vec<String>,
}

#[cfg(test)]
thread_local! {
    /// Runs between the two renames of a replacement, for the tests that look at the library there.
    pub(super) static BETWEEN_RENAMES: std::cell::RefCell<Option<Box<dyn FnMut()>>> = const { std::cell::RefCell::new(None) };
}

/// The pack a backup directory named `name` holds, or `None` when the name is not a backup's.
/// The pack part is not held to what [`clean_component`](super::clean_component) produces today:
/// a pack installed by an earlier build must be restorable too. It only has to be a name a pack's
/// directory can have ([`is_pack_name`]).
fn backup_pack(name: &str) -> Option<&str> {
    let mut parts = name.strip_prefix(BACKUP_PREFIX)?.splitn(3, '-');
    let (process, time, pack) = (parts.next()?, parts.next()?, parts.next()?);
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    (digits(process) && digits(time) && is_pack_name(pack)).then_some(pack)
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
    /// Nothing happens while another writer is at work: what it left half done is not a leftover.
    pub fn recover(&self) {
        if self.root.is_dir()
            && let Ok(Some(_lock)) = self.try_lock()
        {
            self.recover_locked(None);
        }
    }

    /// [`recover`](Self::recover) for a caller that holds the writer lock. `own` is its stage.
    pub(super) fn recover_locked(&self, own: Option<&Path>) {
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
            } else if (is_stage(&name) || name.starts_with(BACKUP_PREFIX)) && own != Some(entry.path().as_path()) && age_secs(&entry) > STALE_SECS {
                // A stage, or a backup whose name carries no pack (written by an earlier build of
                // this branch), so there is no name to give it back.
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }

    /// The name under which the pack `wanted` is already installed: `wanted` itself, or the spelling
    /// on disk where the file system takes both for one (`Luts` and `LUTs` on Windows and macOS).
    /// `wanted` when there is no such pack.
    pub(super) fn installed_name(&self, wanted: &str) -> String {
        let dest = self.root.join(wanted);
        if fs::symlink_metadata(&dest).is_err() {
            return wanted.to_string();
        }
        let names: Vec<String> =
            fs::read_dir(&self.root).map(|entries| entries.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
        if names.iter().any(|n| n == wanted) {
            return wanted.to_string();
        }
        let folded = wanted.to_lowercase();
        names
            .into_iter()
            .find(|n| n.to_lowercase() == folded)
            .or_else(|| fs::canonicalize(&dest).ok()?.file_name()?.to_str().map(str::to_string))
            .unwrap_or_else(|| wanted.to_string())
    }

    /// Whether publishing `pack` replaces an installed pack, or why it may not be published.
    pub(super) fn may_publish(&self, pack: &str, replace: bool) -> Result<bool, String> {
        let dest = self.root.join(pack);
        match fs::symlink_metadata(&dest) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(format!("{}: {e}", dest.display())),
            Ok(meta) if !meta.is_dir() => Err(format!("{} is not a folder, so no pack can be installed there", dest.display())),
            Ok(_) if !replace => Err(format!(
                "a LUT pack named `{pack}` is already installed; rename the folder or .zip, or remove that pack first (`replace` updates it and keeps files added by hand)"
            )),
            Ok(_) => Ok(true),
        }
    }

    /// Make the staged directory `stage` the pack `wanted`, replacing an installed one only when
    /// `replace` allows it. `size` is the staged LUTs' bytes and the library's limit. `progress`
    /// can cancel until `commit`, which is asked once, right before the library changes: `false`
    /// cancels and leaves the library as it was. On an error the stage is gone and the old pack is
    /// back, or the error says where it is kept.
    pub(super) fn publish(
        &self,
        stage: &Path,
        wanted: &str,
        replace: bool,
        size: (u64, u64),
        progress: &mut dyn FnMut(f32, &str) -> bool,
        commit: &mut dyn FnMut() -> bool,
    ) -> Result<Published, String> {
        let done = self.publish_locked(stage, wanted, replace, size, progress, commit);
        if done.is_err() {
            let _ = fs::remove_dir_all(stage);
        }
        done
    }

    fn publish_locked(
        &self,
        stage: &Path,
        wanted: &str,
        replace: bool,
        (used, cap): (u64, u64),
        progress: &mut dyn FnMut(f32, &str) -> bool,
        commit: &mut dyn FnMut() -> bool,
    ) -> Result<Published, String> {
        let _lock = self.lock_while(&mut || progress(1.0, wanted))?;
        self.recover_locked(Some(stage));
        let pack = self.installed_name(wanted);
        let replaced = self.may_publish(&pack, replace)?;
        let room = self.budget_for(&pack, cap)?.checked_sub(used).ok_or_else(|| budget::grow_error(cap))?;
        let mut kept = Vec::new();
        if replaced {
            kept = carry::carry_over(&self.root.join(&pack), stage, room, cap, &mut || progress(1.0, wanted))?;
            // A pack over the limit could not be listed any more.
            collect(stage).map_err(|_| format!("the pack `{pack}` would hold more than {MAX_FILES} LUT files with the ones added to it by hand"))?;
        }
        if !commit() {
            return Err("cancelled".into());
        }
        self.swap_in(stage, &pack, replaced)?;
        Ok(Published { pack, replaced, kept })
    }

    /// The renames (see the module header).
    fn swap_in(&self, stage: &Path, pack: &str, replaced: bool) -> Result<(), String> {
        let dest = self.root.join(pack);
        let old = self.root.join(format!("{BACKUP_PREFIX}{}-{pack}", unique_suffix()));
        if replaced {
            fs::rename(&dest, &old).map_err(|e| format!("{}: {e}", dest.display()))?;
        }
        #[cfg(test)]
        BETWEEN_RENAMES.with_borrow_mut(|hook| {
            if let Some(run) = hook {
                run();
            }
        });
        if let Err(e) = fs::rename(stage, &dest) {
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

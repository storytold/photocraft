//! The library size budget, shared by folder and `.zip` installs so both refuse with the same
//! message and a `.zip` is checked before it is unpacked, not after.

use std::fs;
use std::path::Path;

use super::replace::is_stage;
use super::{InstallOptions, LutLibrary, clean_component};

/// The pack name an install will use: the requested one, else `fallback` (the folder or archive
/// name), always rebuilt from the restricted character set.
pub(super) fn pack_name(opts: &InstallOptions, fallback: &str) -> String {
    clean_component(opts.pack.as_deref().map(str::trim).filter(|p| !p.is_empty()).unwrap_or(fallback))
}

/// The refusal for an install that would take the library past `cap` bytes.
pub(super) fn grow_error(cap: u64) -> String {
    format!("the LUT library would grow past {} GiB; remove a pack first", cap >> 30)
}

/// Bytes in all the files below `dir`. An entry that is not there (a missing library, a stage
/// another install just removed) holds nothing; anything else that cannot be read is an error,
/// because counting it as empty would let the library grow past its limit.
fn dir_bytes(dir: &Path) -> Result<u64, String> {
    dir_bytes_without(dir, &|_| false)
}

/// [`dir_bytes`] leaving out the entries directly in `dir` whose name `skip` picks.
fn dir_bytes_without(dir: &Path, skip: &dyn Fn(&str) -> bool) -> Result<u64, String> {
    let gone = |e: &std::io::Error| e.kind() == std::io::ErrorKind::NotFound;
    let fail = |e: std::io::Error| format!("cannot measure the LUT library: {}: {e}", dir.display());
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if gone(&e) => return Ok(0),
        Err(e) => return Err(fail(e)),
    };
    let mut total = 0u64;
    for entry in entries {
        let entry = entry.map_err(fail)?;
        if skip(&entry.file_name().to_string_lossy()) {
            continue;
        }
        let size = match entry.file_type() {
            Ok(kind) if kind.is_dir() => dir_bytes(&entry.path())?,
            Ok(kind) if kind.is_file() => match entry.metadata() {
                Ok(meta) => meta.len(),
                Err(e) if gone(&e) => 0,
                Err(e) => return Err(fail(e)),
            },
            Ok(_) => 0,
            Err(e) if gone(&e) => 0,
            Err(e) => return Err(fail(e)),
        };
        total = total.saturating_add(size);
    }
    Ok(total)
}

impl LutLibrary {
    /// Bytes an install as the pack `pack` may still add: `cap` minus everything published, without
    /// the pack of that name because installing replaces it. Packs still being staged do not count
    /// until they are published, which asks this again under the writer lock. An error when the
    /// library cannot be measured.
    pub(super) fn budget_for(&self, pack: &str, cap: u64) -> Result<u64, String> {
        Ok(cap.saturating_sub(dir_bytes_without(&self.root, &|name| name == pack || is_stage(name))?))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn a_folder_that_cannot_be_read_is_an_error_not_zero_bytes() {
        let root = std::env::temp_dir().join(format!("photocraft-lut-budget-{}", super::super::unique_suffix()));
        let locked = root.join("pack").join("locked");
        fs::create_dir_all(&locked).unwrap();
        fs::write(locked.join("a.cube"), b"0123456789").unwrap();
        assert_eq!(dir_bytes(&root), Ok(10));
        assert_eq!(dir_bytes(&root.join("missing")), Ok(0));
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        // A privileged user reads the folder anyway; there is nothing to check then.
        let unreadable = fs::read_dir(&locked).is_err();
        let measured = dir_bytes(&root);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
        let _ = fs::remove_dir_all(&root);
        if unreadable {
            assert!(measured.is_err(), "{measured:?}");
        }
    }
}

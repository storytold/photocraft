//! Registration for the stable editors that can coexist outside the ordinary file broker.

use std::cell::RefCell;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::windows::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use winsafe::co;

use super::SourceRecovery;

const ACTIVITY_NAME: &str = "explicit-update.activity";

/// Held by every participating stable editor, including a separate launch. The ordinary broker
/// still forwards files before a second process attempts to register as an editor.
pub(crate) struct SourceActivity {
    root: PathBuf,
    file: PathBuf,
    primary: bool,
    shared: RefCell<Option<File>>,
}

#[derive(Debug)]
enum JoinError {
    UpdateActive,
    Unavailable(io::Error),
}

/// A primary editor's exclusive registration while preparing or retaining a delegated file.
pub(crate) struct SourceLease {
    activity: Rc<SourceActivity>,
    exclusive: Option<File>,
}

#[derive(Default)]
pub(crate) struct SourceStartup {
    pub(crate) activity: Option<Rc<SourceActivity>>,
    pub(crate) recovered: Option<(SourceRecovery, SourceLease)>,
}

impl SourceStartup {
    pub(crate) fn check(root: &Path, primary: bool) -> Result<Self, String> {
        let activity = match SourceActivity::join(root, primary) {
            Ok(activity) => activity,
            Err(JoinError::UpdateActive) => return Err("A PhotoCraft update is using the main editor. Open files there.".into()),
            Err(JoinError::Unavailable(error)) => {
                if SourceRecovery::pending(root)? {
                    return Err(format!("PhotoCraft cannot protect its saved update files: {error}"));
                }
                log::warn!("Side-by-side updates are unavailable in this editor: {error}");
                return Ok(Self::default());
            }
        };
        // A process may have arrived after the early installer check. Look again while our
        // registration prevents a new writer grant from being published.
        let recovered = SourceRecovery::load(activity.root())?.map(|recovered| activity.try_reserve().map(|lease| (recovered, lease))).transpose()?;
        Ok(Self { activity: Some(activity), recovered })
    }
}

impl SourceActivity {
    fn join(root: &Path, primary: bool) -> Result<Rc<Self>, JoinError> {
        let data = root.parent().ok_or_else(|| JoinError::Unavailable(io::Error::other("the update store has no data directory")))?;
        fs::create_dir_all(data).map_err(JoinError::Unavailable)?;
        let data = data.canonicalize().map_err(JoinError::Unavailable)?;
        let file = data.join(ACTIVITY_NAME);
        let shared = open(&file, false).map_err(|error| if sharing_violation(&error) { JoinError::UpdateActive } else { JoinError::Unavailable(error) })?;
        let name = root.file_name().ok_or_else(|| JoinError::Unavailable(io::Error::other("the update store has no name")))?;
        Ok(Rc::new(Self { root: data.join(name), file, primary, shared: RefCell::new(Some(shared)) }))
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    pub(crate) fn can_host(&self) -> bool {
        self.primary
    }

    pub(crate) fn try_reserve(self: &Rc<Self>) -> Result<SourceLease, String> {
        if !self.primary {
            return Err("Use the main PhotoCraft window to open a document in the updated editor.".into());
        }
        // Only the primary broker owner may promote. A new editor racing to join either
        // shares first (and this open is refused) or waits until the exclusive handle is freed.
        let mut shared = self.shared.borrow_mut();
        let previous = shared.take().ok_or("PhotoCraft cannot change its current update registration.")?;
        drop(previous);
        match open(&self.file, true) {
            Ok(exclusive) => Ok(SourceLease { activity: self.clone(), exclusive: Some(exclusive) }),
            Err(error) => {
                *shared = Some(open(&self.file, false).map_err(|error| error.to_string())?);
                if sharing_violation(&error) {
                    Err("Close the other PhotoCraft windows before opening a document in the updated editor.".into())
                } else {
                    Err(error.to_string())
                }
            }
        }
    }
}

impl Drop for SourceLease {
    fn drop(&mut self) {
        drop(self.exclusive.take());
        match open(&self.activity.file, false) {
            Ok(shared) => *self.activity.shared.borrow_mut() = Some(shared),
            Err(error) => log::warn!("Could not restore the ordinary editor registration: {error}"),
        }
    }
}

fn open(path: &Path, exclusive: bool) -> io::Result<File> {
    let share = if exclusive { 0 } else { (co::FILE_SHARE::READ | co::FILE_SHARE::WRITE).raw() };
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(share)
        .custom_flags(co::FILE_FLAG::OPEN_REPARSE_POINT.raw())
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() != 0 || meta.file_attributes() & co::FILE_ATTRIBUTE::REPARSE_POINT.raw() != 0 {
        return Err(io::Error::other("the editor activity registration is not an ordinary empty file"));
    }
    Ok(file)
}

fn sharing_violation(error: &io::Error) -> bool {
    error.raw_os_error() == Some(co::ERROR::SHARING_VIOLATION.raw() as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn independent_windows_and_exclusive_update_admission_are_mutually_exclusive() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("explicit-update");
        let primary = SourceActivity::join(&root, true).unwrap();
        let separate = SourceActivity::join(&root, false).unwrap();
        assert!(primary.try_reserve().is_err());
        assert!(separate.try_reserve().is_err());
        drop(separate);

        let writer = primary.try_reserve().unwrap();
        assert!(matches!(SourceActivity::join(&root, false), Err(JoinError::UpdateActive)));
        assert!(primary.try_reserve().is_err());
        drop(writer);

        let _separate = SourceActivity::join(&root, false).unwrap();
        assert!(primary.try_reserve().is_err());
    }
}

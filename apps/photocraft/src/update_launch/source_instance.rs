//! Registration for the stable editors that can coexist outside the ordinary file broker.

use std::cell::RefCell;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::windows::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use winsafe::co;

use super::{
    SourceRecovery,
    source_checkpoint::{self, SourceResume},
};

const ACTIVITY_NAME: &str = "explicit-update.activity";
const PROMOTION_NAME: &str = "explicit-update.promotion";

/// Held by every participating stable editor, including a separate launch. The ordinary broker
/// still forwards files before a second process attempts to register as an editor.
pub(crate) struct SourceActivity {
    root: PathBuf,
    file: PathBuf,
    primary: bool,
    shared: RefCell<Option<File>>,
    blocked_promotion: RefCell<Option<File>>,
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
    promotion: Option<File>,
}

#[derive(Default)]
pub(crate) struct SourceStartup {
    pub(crate) activity: Option<Rc<SourceActivity>>,
    pub(crate) recovered: Option<(SourceRecovery, SourceLease)>,
    pub(crate) precommit: Option<SourceResume>,
}

impl SourceStartup {
    /// Before the ordinary installer or file broker runs, reconcile a finished route with
    /// an already-installed verified replacement. Existing editors keep their registrations.
    pub(crate) fn prepare_stable_startup(root: &Path) -> Result<bool, String> {
        if !SourceRecovery::pending(root)? {
            return source_checkpoint::pending(root);
        }
        let Ok(activity) = SourceActivity::join(root, true) else { return Ok(true) };
        let Ok(_source_lease) = activity.try_reserve() else { return Ok(true) };
        let root = activity.root();
        if !SourceRecovery::pending(root)? {
            return source_checkpoint::pending(root);
        }
        let user = craft::platform::owner_only::current_user_sid().map_err(super::problem)?;
        super::verify_private_directory(root, &user)?;
        let Some(_target_lease) = super::admission::idle_target_writer(root)? else { return Ok(true) };
        let installed = std::env::current_exe().map_err(super::problem)?;
        let compatible = |directory: &Path, ready: &super::Ready| super::verified_installed_replacement(&installed, directory, ready);
        let retired = if super::session_adoption::pending(root)? {
            super::session_adoption::retire_superseded_close(root, &user, compatible)
        } else {
            super::admission::retire_superseded_close(root, &user, compatible)
        };
        if let Err(error) = retired {
            // Leave the authority in place. The exact existing recovery path still decides
            // whether this launch may proceed, including its normal user-facing errors.
            log::warn!("PhotoCraft could not retire an earlier update: {error}");
        }
        Ok(SourceRecovery::pending(root)? || source_checkpoint::pending(root)?)
    }

    /// A committed update may reopen only its exact target. This branch never
    /// attaches an ordinary source editor or its autosave services.
    pub(crate) fn recover_committed_session(root: &Path, files: &[String]) -> Result<Option<usize>, String> {
        if !super::session_adoption::pending(root)? {
            return Ok(None);
        }
        let paths: Vec<String> = files.iter().map(|path| crate::single_instance::absolute(path)).collect();
        if let Some(accepted) = super::session_adoption::forward_to_live_target(root, &paths)? {
            return Ok(Some(accepted));
        }
        // Resolve a committed session before consulting the ordinary file
        // broker. The stable editor registration and exact retained build are
        // sufficient authority to open a replacement after the old writer exits.
        let activity = SourceActivity::join(root, true).map_err(|error| match error {
            JoinError::UpdateActive => "A PhotoCraft update is already using the main editor. Continue in that window.".into(),
            JoinError::Unavailable(error) => format!("PhotoCraft cannot protect the saved update session: {error}"),
        })?;
        let lease = activity.try_reserve()?;
        super::session_adoption::restart_committed(activity.root(), &lease, paths).map(Some)
    }

    /// The ordinary broker did not take these arguments. If source admission
    /// fails, the update may have committed since the early routing check.
    pub(crate) fn check_after_broker(root: &Path, primary: bool, recover_committed: impl FnOnce() -> bool) -> Result<Option<Self>, String> {
        let source = Self::check(root, primary);
        if source.is_err() && recover_committed() { Ok(None) } else { source.map(Some) }
    }

    pub(super) fn check(root: &Path, primary: bool) -> Result<Self, String> {
        let activity = match SourceActivity::join(root, primary) {
            Ok(activity) => activity,
            Err(JoinError::UpdateActive) => return Err("A PhotoCraft update is using the main editor. Open files there.".into()),
            Err(JoinError::Unavailable(error)) => {
                if SourceRecovery::pending(root)? {
                    return Err(format!("PhotoCraft cannot protect its saved update files: {error}"));
                }
                log::warn!("Could not register this editor for side-by-side updates: {error}");
                return Err(format!("PhotoCraft could not safely register this editor: {error}"));
            }
        };
        // A process may have arrived after the early installer check. Look again while our
        // registration prevents a new writer grant from being published.
        let recovered = SourceRecovery::load(activity.root())?.map(|recovered| activity.try_reserve().map(|lease| (recovered, lease))).transpose()?;
        let precommit = if recovered.is_none() && source_checkpoint::pending(activity.root())? {
            let lease = activity.try_reserve()?;
            Some(SourceResume::load(activity.root(), lease)?)
        } else {
            None
        };
        Ok(Self { activity: Some(activity), recovered, precommit })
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
        Ok(Rc::new(Self { root: data.join(name), file, primary, shared: RefCell::new(Some(shared)), blocked_promotion: RefCell::new(None) }))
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
        // Serialize promotion and demotion without blocking ordinary shared
        // registrations. A new editor can still join between our handles and
        // make the exclusive open refuse. No other primary can promote there.
        let mut promotion = match self.blocked_promotion.borrow_mut().take() {
            Some(held) => held,
            None => open(&self.file.with_file_name(PROMOTION_NAME), true).map_err(|error| error.to_string())?,
        };
        if self.shared.borrow().is_none() {
            promotion = self.restore_shared(promotion).map_err(|error| error.to_string())?;
        }
        drop(self.shared.borrow_mut().take());
        match open(&self.file, true) {
            Ok(exclusive) => Ok(SourceLease { activity: self.clone(), exclusive: Some(exclusive), promotion: Some(promotion) }),
            Err(error) => {
                self.restore_shared(promotion).map_err(|error| error.to_string())?;
                if sharing_violation(&error) {
                    Err("Close the other PhotoCraft windows before opening a document in the updated editor.".into())
                } else {
                    Err(error.to_string())
                }
            }
        }
    }

    fn restore_shared(&self, promotion: File) -> io::Result<File> {
        match open(&self.file, false) {
            Ok(shared) => {
                *self.shared.borrow_mut() = Some(shared);
                Ok(promotion)
            }
            Err(error) => {
                // A live editor without a shared handle must keep every other
                // source from gaining exclusive admission until it can rejoin.
                *self.blocked_promotion.borrow_mut() = Some(promotion);
                Err(error)
            }
        }
    }
}

impl SourceLease {
    pub(super) fn require_update_root(&self, root: &Path) -> Result<(), String> {
        if self.exclusive.is_none() || self.activity.root() != root {
            return Err("the source does not hold the matching update registration".into());
        }
        Ok(())
    }
}

impl Drop for SourceLease {
    fn drop(&mut self) {
        drop(self.exclusive.take());
        if let Some(promotion) = self.promotion.take()
            && let Err(error) = self.activity.restore_shared(promotion)
        {
            log::warn!("Could not restore the ordinary editor registration: {error}");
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
    fn lost_registration_blocks_other_promotions_until_the_editor_rejoins() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("explicit-update");
        let activity = SourceActivity::join(&root, true).unwrap();
        let gate = open(&activity.file.with_file_name(PROMOTION_NAME), true).unwrap();
        drop(activity.shared.borrow_mut().take());
        fs::write(&activity.file, b"invalid registration").unwrap();
        assert!(activity.restore_shared(gate).is_err());
        assert!(SourceStartup::check(&root, false).is_err());

        fs::write(&activity.file, b"").unwrap();
        let contender = SourceActivity::join(&root, true).unwrap();
        assert!(contender.try_reserve().is_err());
        drop(contender);
        let writer = activity.try_reserve().unwrap();
        assert!(matches!(SourceActivity::join(&root, false), Err(JoinError::UpdateActive)));
        drop(writer);
        assert!(SourceActivity::join(&root, false).is_ok());
    }

    #[test]
    fn a_late_writer_decision_rechecks_the_route_after_definite_broker_fallthrough() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("explicit-update");
        assert_eq!(SourceStartup::recover_committed_session(&root, &[]).unwrap(), None);
        let source = SourceActivity::join(&root, true).unwrap();
        let _lease = source.try_reserve().unwrap();
        fs::create_dir(&root).unwrap();

        // Before the update commits, keep the ordinary admission error.
        assert!(SourceStartup::check_after_broker(&root, false, || false).is_err());
        fs::write(root.join("session-writer-grant.json"), b"decision present").unwrap();
        // The OS source lease now refuses another local editor. The launch
        // retries the committed route and exits if that route took the arguments.
        let fallback = || {
            assert!(super::super::session_adoption::pending(&root).unwrap());
            true
        };
        assert!(SourceStartup::check_after_broker(&root, false, fallback).unwrap().is_none());
        drop(_lease);
        assert!(SourceStartup::check_after_broker(&root, true, fallback).unwrap().is_none());

        // An ordinary successful registration never calls the recovery route.
        let ordinary = directory.path().join("independent").join("explicit-update");
        assert!(SourceStartup::check_after_broker(&ordinary, true, || panic!("an ordinary startup must not submit the files again")).unwrap().is_some());
    }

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

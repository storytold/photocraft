//! Remove confirmed missing recent files without doing filesystem work on the UI thread.

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use web_time::Instant;

use crate::PhotocraftApp;

/// The filesystem a path was last seen on (`None` where the platform does not report one).
type Volumes = HashMap<String, Option<u64>>;

#[derive(Default)]
pub(crate) struct Runtime {
    pending: Option<(Vec<String>, Receiver<Sweep>)>,
    checked: Vec<String>,
    next_check: Option<Instant>,
    /// Filesystem each recent file was on when a sweep in this session last found it.
    volumes: Volumes,
    /// A file was opened or saved since the running sweep began: what it found missing may be back.
    outdated: bool,
}

impl Runtime {
    /// A recent file was opened or saved, which leaves the list as it was when the file is its first entry already.
    pub(crate) fn note_pushed(&mut self) {
        self.outdated = true;
    }
}

/// One background check of the recent list.
struct Sweep {
    /// Paths confirmed deleted.
    missing: Vec<String>,
    /// Filesystem of each listed path that was found, or its earlier record.
    volumes: Volumes,
}

#[cfg(unix)]
fn volume(meta: &std::fs::Metadata) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    Some(meta.dev())
}

#[cfg(not(unix))]
fn volume(_meta: &std::fs::Metadata) -> Option<u64> {
    None
}

/// Whether the volume a missing file was on is still there. `recorded` is the disk the file was
/// last seen on in this session (`None` when it was not seen, e.g. it went missing while the app
/// was closed; `Some(None)` where the platform reports no disk).
fn volume_is_present(path: &std::path::Path, recorded: Option<Option<u64>>) -> bool {
    let Some(parent) = path.parent() else { return false };
    let Ok(meta) = std::fs::metadata(parent) else { return false };
    match recorded {
        Some(Some(recorded)) => volume(&meta) == Some(recorded),
        // The disk is not known: the parent only counts as a real folder, not the empty
        // mount-point folder an offline volume leaves behind, when it still holds something.
        Some(None) | None => std::fs::read_dir(parent).is_ok_and(|mut entries| entries.next().is_some()),
    }
}

fn sweep(paths: &[String], known: &Volumes) -> Sweep {
    let mut missing = Vec::new();
    let mut volumes = Volumes::new();
    for path in paths {
        let p = std::path::Path::new(path.as_str());
        match std::fs::metadata(p) {
            Ok(meta) => {
                volumes.insert(path.clone(), volume(&meta));
            }
            Err(err) => {
                let recorded = known.get(path).copied();
                if let Some(recorded) = recorded {
                    volumes.insert(path.clone(), recorded);
                }
                // Permission and transient I/O errors do not prove a file was deleted. NotFound
                // proves it only when the file's volume is still there. A parent that is gone is an
                // unplugged drive or share; a parent on another filesystem than the one the file was
                // last seen on is a mount-point directory exposed after unmounting. A link that is still
                // there while its target is not may point to an offline volume.
                let deleted = err.kind() == std::io::ErrorKind::NotFound && std::fs::symlink_metadata(p).is_err() && volume_is_present(p, recorded);
                if deleted {
                    missing.push(path.clone());
                }
            }
        }
    }
    Sweep { missing, volumes }
}

fn apply(app: &mut PhotocraftApp, checked: &[String], missing: &[String]) {
    if app.prefs_rt.recent_files.outdated || *app.ui.recent_files != checked {
        return;
    }
    for path in missing {
        app.remove_recent(path);
    }
}

fn finish(app: &mut PhotocraftApp, checked: &[String], sweep: Sweep) {
    app.prefs_rt.recent_files.volumes = sweep.volumes;
    apply(app, checked, &sweep.missing);
}

pub(crate) fn tick(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let rt = &mut app.prefs_rt.recent_files;
    if let Some((_, rx)) = &rt.pending {
        match rx.try_recv() {
            Ok(result) => {
                let Some((checked, _)) = rt.pending.take() else { return };
                finish(app, &checked, result);
            }
            Err(TryRecvError::Disconnected) => rt.pending = None,
            Err(TryRecvError::Empty) => return,
        }
    }
    let rt = &mut app.prefs_rt.recent_files;
    let now = Instant::now();
    if rt.checked == *app.ui.recent_files && rt.next_check.is_some_and(|next| now < next) {
        ctx.request_repaint_after(Duration::from_secs(30));
        return;
    }
    rt.checked = (*app.ui.recent_files).clone();
    rt.next_check = Some(now + Duration::from_secs(30));
    if rt.checked.is_empty() {
        return;
    }
    ctx.request_repaint_after(Duration::from_secs(30));
    rt.outdated = false;
    let paths = rt.checked.clone();
    let known = rt.volumes.clone();
    let (tx, rx) = mpsc::channel();
    let ctx = ctx.clone();
    match std::thread::Builder::new().name("recent-files".into()).spawn(move || {
        let _ = tx.send(sweep(&paths, &known));
        ctx.request_repaint();
    }) {
        Ok(_) => rt.pending = Some((rt.checked.clone(), rx)),
        Err(err) => log::warn!("Could not check recent files: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "photocraft-recents-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir(&dir).unwrap();
        dir
    }

    /// Start a sweep of the current list, wait for the worker and apply its result; returns the
    /// list it checked and the paths it found missing.
    fn sweep_now(app: &mut PhotocraftApp) -> (Vec<String>, Vec<String>) {
        app.prefs_rt.recent_files.next_check = None;
        tick(app, &egui::Context::default());
        let (checked, rx) = app.prefs_rt.recent_files.pending.take().unwrap();
        let result = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let missing = result.missing.clone();
        finish(app, &checked, result);
        (checked, missing)
    }

    #[test]
    fn missing_recent_files_leave_both_lists_and_preferences() {
        let dir = temp_dir("deleted");
        let kept = dir.join("kept.png");
        let deleted = dir.join("deleted.psd");
        std::fs::write(&kept, b"present").unwrap();
        std::fs::write(&deleted, b"present").unwrap();
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.push_recent(kept.to_str().unwrap());
        app.push_recent(deleted.to_str().unwrap());
        let listed = (*app.ui.recent_files).clone();
        let (_, missing) = sweep_now(&mut app);
        assert!(missing.is_empty(), "present files are not missing: {missing:?}");
        assert_eq!(*app.ui.recent_files, listed);
        std::fs::remove_file(&deleted).unwrap();
        let (checked, missing) = sweep_now(&mut app);
        assert_eq!(checked, listed);
        assert_eq!(missing, vec![deleted.to_string_lossy().to_string()]);
        assert_eq!(*app.ui.recent_files, vec![kept.to_string_lossy().to_string()]);
        assert_eq!(app.session.prefs().file_handling.recent_files, *app.ui.recent_files);
        std::fs::remove_file(kept).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn stale_recent_check_does_not_remove_a_newer_list() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.push_recent("missing.psd");
        let checked = (*app.ui.recent_files).clone();
        app.push_recent("new.png");
        let before = (*app.ui.recent_files).clone();
        apply(&mut app, &checked, &checked);
        assert_eq!(*app.ui.recent_files, before);
    }

    /// Saving the first entry again leaves the list as it was, so the list alone cannot tell the check is old.
    #[test]
    fn a_file_saved_during_a_check_stays_listed() {
        let dir = temp_dir("saved");
        let kept = dir.join("kept.png");
        std::fs::write(&kept, b"present").unwrap();
        let saved = dir.join("saved.psd").to_string_lossy().to_string();
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.push_recent(&saved);
        tick(&mut app, &egui::Context::default());
        let (checked, rx) = app.prefs_rt.recent_files.pending.take().unwrap();
        let result = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(result.missing, vec![saved.clone()]);
        app.push_recent(&saved);
        finish(&mut app, &checked, result);
        assert_eq!(*app.ui.recent_files, vec![saved]);
        // The next check starts after the save, so what it finds missing goes.
        sweep_now(&mut app);
        assert!(app.ui.recent_files.is_empty());
        std::fs::remove_file(kept).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_an_offline_target_is_kept() {
        let dir = temp_dir("link");
        let link = dir.join("link.psd");
        std::os::unix::fs::symlink(dir.join("offline").join("target.psd"), &link).unwrap();
        let path = link.to_string_lossy().to_string();
        assert!(sweep(std::slice::from_ref(&path), &Volumes::new()).missing.is_empty(), "the link is still there");
        // Something else in the folder, so the folder counts as a real one once the link is gone.
        let kept = dir.join("kept.png");
        std::fs::write(&kept, b"present").unwrap();
        std::fs::remove_file(&link).unwrap();
        assert_eq!(sweep(std::slice::from_ref(&path), &Volumes::new()).missing, vec![path]);
        std::fs::remove_file(kept).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn a_missing_parent_directory_does_not_count_as_a_deleted_file() {
        let dir = temp_dir("gone");
        let gone = dir.join("unplugged").join("share.psd").to_string_lossy().to_string();
        let dir_volume = volume(&std::fs::metadata(&dir).unwrap());
        let known = Volumes::from([(gone.clone(), dir_volume)]);
        let missing = sweep(std::slice::from_ref(&gone), &known).missing;
        assert!(missing.is_empty(), "parent gone is an unmounted volume, not a deleted file: {missing:?}");
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn a_file_deleted_while_the_app_was_closed_is_pruned_without_a_record() {
        let dir = temp_dir("closed");
        let kept = dir.join("kept.png");
        std::fs::write(&kept, b"present").unwrap();
        let gone = dir.join("gone.psd").to_string_lossy().to_string();
        let paths = vec![kept.to_string_lossy().to_string(), gone.clone()];
        let missing = sweep(&paths, &Volumes::new()).missing;
        assert_eq!(missing, vec![gone]);
        std::fs::remove_file(kept).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn an_unrecorded_file_in_an_empty_folder_is_kept() {
        let dir = temp_dir("empty");
        let path = dir.join("maybe-mount-point.psd").to_string_lossy().to_string();
        let missing = sweep(std::slice::from_ref(&path), &Volumes::new()).missing;
        assert!(missing.is_empty(), "an empty folder may be an offline mount point: {missing:?}");
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn an_offline_volume_with_an_exposed_mount_point_keeps_its_recent_entry() {
        let dir = temp_dir("mount");
        let file = dir.join("on-volume.psd");
        std::fs::write(&file, b"present").unwrap();
        let path = file.to_string_lossy().to_string();
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.push_recent(&path);
        sweep_now(&mut app);
        let listed = (*app.ui.recent_files).clone();
        assert_eq!(listed, vec![path.clone()]);
        // The file was seen on a mounted filesystem that is now gone; the mount-point directory
        // left behind is on another filesystem, so the file's volume is not confirmed present.
        let dir_volume = volume(&std::fs::metadata(&dir).unwrap());
        let mounted = Some(dir_volume.map_or(1, |v| v.wrapping_add(1)));
        app.prefs_rt.recent_files.volumes.insert(path.clone(), mounted);
        std::fs::remove_file(&file).unwrap();
        let (_, missing) = sweep_now(&mut app);
        assert!(missing.is_empty(), "an offline volume is not a deleted file: {missing:?}");
        assert_eq!(*app.ui.recent_files, listed);
        assert_eq!(app.session.prefs().file_handling.recent_files, listed);
        assert_eq!(app.prefs_rt.recent_files.volumes.get(&path), Some(&mounted), "the record waits for the volume to return");
        std::fs::remove_dir(dir).unwrap();
    }
}

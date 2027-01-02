//! Native process side of the PhotoCraft external-editor bridge.
//!
//! Every tool is declared by a user-placed JSON manifest (see
//! `photocraft_ui_egui::external_editors`); this module never compiles in a tool table or a
//! launcher path. Two return policies exist:
//!
//! - `InPlace`: the editor overwrites the TIFF it was given. PhotoCraft writes the TIFF into a
//!   private session folder, launches the editor, waits for it to close, and reads the TIFF back.
//! - `WatchedOutput`: the editor writes a TIFF into a fixed, reusable folder (for editors that
//!   cannot write to an arbitrary path). PhotoCraft launches the editor, waits for it to close,
//!   then watches the folder until a new TIFF is stable and returns it.
//!
//! Invocation contract: `$1` is the TIFF path, `$2` is the validated parameter JSON (never shell
//! code), and — for manifests with `inputContext` — `$3` names a JSON sidecar describing an
//! optional full-canvas grayscale selection PNG written beside the TIFF.

use photocraft_ui_egui::external_editors::{self, ManifestTool, ReturnPolicyKind};
use photocraft_ui_egui::{ExternalEditorFn, ExternalEditorSession};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The TIFF handed to the editor and read back from it.
const TIFF_NAME: &str = "PhotoCraft-External-Editor.tif";
static NEXT_SESSION: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ReturnPolicy {
    InPlace,
    WatchedOutput,
}

struct EditorSession {
    editor: &'static str,
    policy: ReturnPolicy,
    result_rx: Receiver<Result<Vec<u8>, String>>,
}

pub(crate) fn service() -> Option<ExternalEditorFn> {
    Some(Box::new(|tool, bytes, params, selection| start(tool, bytes, params, selection)))
}

fn start(tool: &'static str, bytes: Vec<u8>, params: serde_json::Value, selection: Option<Vec<u8>>) -> Result<Box<dyn ExternalEditorSession>, String> {
    // The manifest is the only source of the launcher and return policy; nothing is compiled in.
    let m = external_editors::find(tool).ok_or_else(|| format!("Unknown external editor: {tool}"))?;
    start_with_manifest(m, tool, bytes, params, selection)
}

fn start_with_manifest(m: &'static ManifestTool, tool: &'static str, bytes: Vec<u8>, params: serde_json::Value, selection: Option<Vec<u8>>) -> Result<Box<dyn ExternalEditorSession>, String> {
    let editor = m.name.as_str();
    let launcher = m.launcher.as_str();
    let policy = match m.return_policy {
        ReturnPolicyKind::InPlace => ReturnPolicy::InPlace,
        ReturnPolicyKind::WatchedOutput => ReturnPolicy::WatchedOutput,
    };
    if bytes.is_empty() {
        return Err(format!("PhotoCraft supplied an empty TIFF to {editor}"));
    }

    // `WatchedOutput` tools share one fixed folder per tool id: take its cross-process lock
    // first so a second PhotoCraft window fails fast instead of wiping the first session's
    // files. `InPlace` sessions get a private folder and need no lock.
    let (dir, work_lock) = if policy == ReturnPolicy::WatchedOutput {
        let lock = acquire_work_folder_lock(tool)?;
        (prepare_fixed_dir(tool)?, lock)
    } else {
        (make_session_dir()?, None)
    };
    let input = dir.join(TIFF_NAME);
    if let Err(error) = fs::write(&input, bytes) {
        let _ = fs::remove_dir_all(&dir);
        return Err(format!("Could not write the {editor} input TIFF: {error}"));
    }

    let mut command = Command::new(launcher);
    command.arg(&input);
    // Validated manifest parameters are a single JSON argument, never shell code.
    command.arg(params.to_string());
    // Sidecar capability is opt-in; manifests without it receive the exact two-argument invocation.
    if m.input_context {
        let mask = if let Some(bytes) = selection {
            fs::write(dir.join("selection.png"), bytes).map_err(|e| e.to_string())?;
            Some("selection.png")
        } else { None };
        let context = serde_json::json!({"version":1,"image":TIFF_NAME,
            "selection":mask,"coordinates":"full-canvas","white":"editable","black":"protected","gray":"soft-transition"});
        let path = dir.join("input-context.json");
        fs::write(&path, context.to_string()).map_err(|e| e.to_string())?;
        command.arg(path);
    }
    let (result_tx, result_rx) = mpsc::channel();
    // The monitor thread is started *before* the editor and waits on this channel for the
    // `Child`. If the thread cannot start, no editor has been spawned yet, so nothing is
    // orphaned and the work folder is left untouched for a retry.
    let (child_tx, child_rx) = mpsc::channel::<Child>();

    if policy == ReturnPolicy::WatchedOutput {
        let monitor_dir = dir.clone();
        let monitor_input = input.clone();
        thread::Builder::new()
            .name("photocraft-external-editor-return-monitor".into())
            .spawn(move || {
                // Holding the lock file keeps the cross-process flock until monitoring and
                // cleanup finish; it is released when this thread ends.
                let _work_lock = work_lock;
                let child = match child_rx.recv() {
                    Ok(child) => child,
                    // The editor never started (its spawn failed); nothing to monitor.
                    Err(_) => return,
                };
                let result = wait_for_watched_output(child, monitor_dir, monitor_input);
                let _ = result_tx.send(result);
            })
            .map_err(|error| format!("Could not start the {editor} return monitor: {error}"))?;
        let child = match command.spawn() {
            Ok(child) => child,
            Err(error) => {
                let _ = fs::remove_dir_all(&dir);
                drop(child_tx);
                return Err(format!("Could not start {editor} using {launcher}: {error}"));
            }
        };
        let _ = child_tx.send(child);
        return Ok(Box::new(EditorSession { editor, policy, result_rx }));
    }

    let monitor_require_success = m.input_context;
    let monitor_editor = editor;
    let monitor_dir = dir.clone();
    let monitor_input = input.clone();
    thread::Builder::new()
        .name("photocraft-external-editor-monitor".into())
        .spawn(move || {
            let child = match child_rx.recv() {
                Ok(child) => child,
                // The editor never started (its spawn failed); nothing to monitor.
                Err(_) => return,
            };
            let result = wait_for_editor_result(child, monitor_editor, monitor_dir, monitor_input, monitor_require_success);
            let _ = result_tx.send(result);
        })
        .map_err(|error| {
            let _ = fs::remove_dir_all(&dir);
            format!("Could not start the {editor} return monitor: {error}")
        })?;
    let child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            let _ = fs::remove_dir_all(&dir);
            drop(child_tx);
            return Err(format!("Could not start {editor} using {launcher}: {error}"));
        }
    };
    let _ = child_tx.send(child);

    Ok(Box::new(EditorSession { editor, policy, result_rx }))
}

fn make_session_dir() -> Result<PathBuf, String> {
    let root = std::env::temp_dir();
    for _ in 0..32 {
        let serial = NEXT_SESSION.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default();
        let dir = root.join(format!("photocraft-external-{}-{}-{serial}", std::process::id(), nanos));
        match fs::create_dir(&dir) {
            Ok(()) => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if let Err(error) = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)) {
                        let _ = fs::remove_dir(&dir);
                        return Err(format!("Could not secure the temporary editor folder: {error}"));
                    }
                }
                return Ok(dir);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(format!("Could not create a temporary editor folder: {error}")),
        }
    }
    Err("Could not allocate a unique temporary editor folder after 32 attempts".into())
}

/// The fixed, reusable folder a `WatchedOutput` editor writes into, one per tool id, under the
/// system temp directory. Cleared of its immediate files before each session; never touches
/// neighboring files.
fn fixed_dir(tool: &str) -> PathBuf {
    std::env::temp_dir().join(format!("photocraft-external-editor-{tool}"))
}

fn prepare_fixed_dir(tool: &str) -> Result<PathBuf, String> {
    let dir = fixed_dir(tool);
    // `create_dir` (not `create_dir_all`) fails when the path already exists as a symlink, so a
    // symlink planted in the shared temp directory by another local user cannot be silently
    // adopted; an existing folder is validated instead (see `validate_fixed_dir`).
    match fs::create_dir(&dir) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => validate_fixed_dir(&dir)?,
        Err(error) => return Err(format!("Could not prepare the fixed work folder: {error}")),
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).map_err(|error| format!("Could not secure the fixed work folder: {error}"))?;
    }
    // This dedicated folder is reused for one photo at a time. Clear its immediate contents only.
    for entry in fs::read_dir(&dir).map_err(|error| format!("Could not inspect the fixed work folder: {error}"))? {
        let entry = entry.map_err(|error| format!("Could not inspect a work-folder entry: {error}"))?;
        let kind = entry.file_type().map_err(|error| format!("Could not inspect a work-folder entry: {error}"))?;
        if kind.is_file() || kind.is_symlink() {
            fs::remove_file(entry.path()).map_err(|error| format!("Could not overwrite the prior work file: {error}"))?;
        } else {
            return Err(format!("The fixed work folder contains an unexpected subfolder: {}", entry.path().display()));
        }
    }
    Ok(dir)
}

/// Reject a pre-existing fixed work folder that is a symlink, is not a directory, or is owned by
/// another user. Any of these could be planted in the shared temp directory by another local user
/// to make us change permissions on, or delete files in, a folder we do not control (CWE-59).
#[cfg(unix)]
fn validate_fixed_dir(dir: &Path) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;
    let meta = fs::symlink_metadata(dir).map_err(|error| format!("Could not inspect the fixed work folder: {error}"))?;
    let file_type = meta.file_type();
    if file_type.is_symlink() {
        return Err("The fixed work folder is a symlink; refusing to use it".into());
    }
    if !file_type.is_dir() {
        return Err("The fixed work folder is not a directory; refusing to use it".into());
    }
    if meta.uid() != rustix::process::geteuid().as_raw() {
        return Err("The fixed work folder is owned by another user; refusing to use it".into());
    }
    Ok(())
}

/// On Windows the fixed folder lives in a per-user temp location. `symlink_metadata` does not
/// follow links, so a junction or symlink planted at this path is caught as a reparse point
/// (`FILE_ATTRIBUTE_REPARSE_POINT` covers both directory symlinks and junctions) and rejected
/// before `prepare_fixed_dir` clears the entries of whatever the link points at (CWE-59).
#[cfg(windows)]
fn validate_fixed_dir(dir: &Path) -> Result<(), String> {
    use std::os::windows::fs::MetadataExt;
    /// Windows file attribute marking a reparse point (directory symlink or junction).
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    let meta = fs::symlink_metadata(dir).map_err(|error| format!("Could not inspect the fixed work folder: {error}"))?;
    if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err("The fixed work folder is a symlink or junction; refusing to use it".into());
    }
    if !meta.is_dir() {
        return Err("The fixed work folder is not a directory; refusing to use it".into());
    }
    Ok(())
}

/// Non-Unix, non-Windows target: no reparse-point API is available, so only the directory check
/// applies (the fixed folder lives in a per-user temp location there).
#[cfg(all(not(unix), not(windows)))]
fn validate_fixed_dir(dir: &Path) -> Result<(), String> {
    let meta = fs::metadata(dir).map_err(|error| format!("Could not inspect the fixed work folder: {error}"))?;
    if !meta.is_dir() {
        return Err("The fixed work folder is not a directory; refusing to use it".into());
    }
    Ok(())
}

/// Path of the cross-process lock file for a tool's fixed work folder.
///
/// The lock lives in a **separate namespace** from the work folders so it can never collide with
/// one: work folders are `photocraft-external-editor-{id}` (one path component under the temp
/// directory), while a lock is `photocraft-editor-lock-{id}-{uid}` — a different prefix that no
/// work-folder id can reproduce, so valid ids such as `foo` and `foo.lock` each get their own
/// work folder and lock without colliding. The name carries the numeric uid so that, on a shared
/// temp directory, one user's persistent lock file cannot block another user from running the
/// same tool. The path is built by joining native `OsStr` components: `temp_dir()` may carry
/// non-UTF-8 bytes from `$TMPDIR`, and routing them through `display()` would corrupt them.
///
/// Unix-only: the lock path embeds the numeric uid via `rustix`, which is a
/// `[target.'cfg(unix)'.dependencies]` crate. The non-Unix `acquire_work_folder_lock`
/// returns `Ok(None)` without calling this helper, and every test that calls it is
/// `#[cfg(unix)]`, so gating the helper here keeps the Windows build compiling.
#[cfg(unix)]
fn fixed_dir_lock_path(tool: &str) -> PathBuf {
    let uid = rustix::process::geteuid().as_raw();
    std::env::temp_dir()
        .join(format!("photocraft-editor-lock-{tool}-{uid}"))
}

/// Acquire an exclusive, non-blocking cross-process lock on a tool's fixed work folder.
///
/// Two PhotoCraft windows (launched with `--new-instance`) running the same `WatchedOutput`
/// tool would otherwise share — and wipe — one folder. The lock file lives outside the folder,
/// and `flock` is released automatically when the holding process dies, so a crash cannot wedge
/// the tool. A second session gets an error instead of silently sharing the folder: fail fast,
/// never block the UI.
#[cfg(unix)]
fn acquire_work_folder_lock(tool: &str) -> Result<Option<File>, String> {
    use rustix::fs::{flock, fstat, open, FileType, FlockOperation, Mode, OFlags};
    let path = fixed_dir_lock_path(tool);
    // Open without following symlinks and without blocking: on a shared temp directory another
    // local user could plant a symlink (which `O_CREAT` would otherwise create the target of)
    // or a FIFO (which a plain write-only open would block on until a reader appears, freezing
    // the UI). `O_NOFOLLOW` rejects a symlink at open time; `O_NONBLOCK` lets a FIFO open
    // return immediately so the descriptor check below can reject it. `O_CLOEXEC` keeps the
    // descriptor out of the editor process, exactly as `std::fs::File` would.
    let oflags = OFlags::WRONLY | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let file = File::from(
        open(&path, oflags, Mode::from_raw_mode(0o600))
            .map_err(|error| format!("Could not open the work-folder lock {}: {error}", path.display()))?,
    );
    // Validate the *opened descriptor*, not the pathname: between open and a pathname check an
    // attacker could swap the file, so inspect what we actually hold (CWE-59).
    let stat = fstat(&file).map_err(|error| format!("Could not inspect the work-folder lock: {error}"))?;
    if !FileType::from_raw_mode(stat.st_mode).is_file() {
        return Err("The work-folder lock is not a regular file; refusing to use it".into());
    }
    if stat.st_uid != rustix::process::geteuid().as_raw() {
        return Err("The work-folder lock is owned by another user; refusing to use it".into());
    }
    match flock(&file, FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => Ok(Some(file)),
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => Err(format!(
            "Another PhotoCraft window is already running this editor's work folder; \
             wait for it to finish, or close the other window"
        )),
        Err(error) => Err(format!("Could not lock the work folder: {error}")),
    }
}

/// Windows: the fixed folder lives in the per-user temp directory, so only same-user
/// multi-instance sessions could collide. A safe cross-process lock would need a new
/// dependency (the workspace forbids `unsafe`), so this is a documented no-op for now.
#[cfg(not(unix))]
fn acquire_work_folder_lock(_tool: &str) -> Result<Option<File>, String> {
    Ok(None)
}

impl ExternalEditorSession for EditorSession {
    fn poll(&mut self) -> Option<Result<Vec<u8>, String>> {
        match self.result_rx.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err(format!("The {} return monitor stopped unexpectedly", self.editor))),
        }
    }

    fn return_instructions(&self) -> Option<String> {
        (self.policy == ReturnPolicy::WatchedOutput).then(|| {
            format!(
                "{} is open. Save the edited image as a TIFF into its work folder, then close {} — \
                 PhotoCraft imports the saved TIFF automatically once it is stable.",
                self.editor, self.editor
            )
        })
    }
}

const RETURN_POLL_INTERVAL: Duration = Duration::from_millis(200);
const OUTPUT_STABLE_POLLS: usize = 6;
/// How long to keep watching the fixed folder for a saved output after the editor closed.
const OUTPUT_WAIT_TIMEOUT: Duration = Duration::from_secs(600);

fn tiff_outputs(dir: &Path, input: &Path, started: SystemTime) -> Vec<(PathBuf, u64, Option<SystemTime>)> {
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    let mut outputs: Vec<_> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if path == input {
                return None;
            }
            let extension = path.extension()?.to_string_lossy();
            if !extension.eq_ignore_ascii_case("tif") && !extension.eq_ignore_ascii_case("tiff") {
                return None;
            }
            let metadata = fs::metadata(&path).ok()?;
            if !metadata.is_file() || metadata.len() == 0 {
                return None;
            }
            let modified = metadata.modified().ok();
            if modified.is_some_and(|modified| modified < started) {
                return None;
            }
            Some((path, metadata.len(), modified))
        })
        .collect();
    outputs.sort_by(|left, right| right.2.cmp(&left.2));
    outputs
}

/// `WatchedOutput`: wait for the editor to close, then watch the fixed folder until a new TIFF is
/// stable (unchanged across [`OUTPUT_STABLE_POLLS`] polls) and return it.
fn wait_for_watched_output(child: Child, dir: PathBuf, input: PathBuf) -> Result<Vec<u8>, String> {
    wait_for_watched_output_with(child, dir, input, OUTPUT_WAIT_TIMEOUT)
}

/// The wait timeout counts from the moment the editor closes, not from the moment the session
/// starts: editing time must not eat into the post-exit wait for the saved TIFF.
fn wait_for_watched_output_with(mut child: Child, dir: PathBuf, input: PathBuf, timeout: Duration) -> Result<Vec<u8>, String> {
    let started = SystemTime::now();
    let mut deadline: Option<std::time::Instant> = None;
    let mut previous: Option<(PathBuf, u64, Option<SystemTime>)> = None;
    let mut stable_polls = 0usize;
    let mut child_status = None;
    loop {
        if child_status.is_none() {
            if let Some(status) = child.try_wait().ok().flatten() {
                child_status = Some(status);
                deadline = Some(std::time::Instant::now() + timeout);
            }
        }
        let candidates = tiff_outputs(&dir, &input, started);
        let candidate = candidates.first().cloned();
        if candidate == previous && candidate.is_some() {
            stable_polls += 1;
        } else {
            stable_polls = 0;
            previous = candidate;
        }
        if child_status.is_some() && stable_polls >= OUTPUT_STABLE_POLLS {
            if let Some((path, _, _)) = previous {
                let bytes = fs::read(&path).map_err(|error| format!("Could not read the result {}: {error}", path.display()))?;
                let _ = fs::remove_dir_all(&dir);
                return Ok(bytes);
            }
            return Err("The editor closed without saving a new TIFF in its work folder".into());
        }
        if child_status.is_some() && deadline.is_some_and(|d| std::time::Instant::now() >= d) {
            return Err("No saved TIFF appeared in the work folder within the wait timeout".into());
        }
        thread::sleep(RETURN_POLL_INTERVAL);
    }
}

fn wait_for_editor_result(mut child: Child, editor: &'static str, dir: PathBuf, input: PathBuf, require_success: bool) -> Result<Vec<u8>, String> {
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if require_success && !status.success() {
                    let message = fs::read_to_string(dir.join("editor-error.txt")).unwrap_or_else(|_| format!("{editor} cancelled or failed ({status}); no image imported"));
                    let _ = fs::remove_dir_all(&dir);
                    return Err(message);
                }
                break;
            },
            Ok(None) => thread::sleep(Duration::from_millis(150)),
            Err(error) => return Err(format!("Could not check whether {editor} closed: {error}")),
        }
    }
    let metadata = fs::metadata(&input).map_err(|error| format!("Could not inspect the in-place TIFF: {error}"))?;
    if !metadata.is_file() || metadata.len() == 0 {
        return Err(format!("{editor} closed without a usable in-place TIFF"));
    }
    let bytes = fs::read(&input).map_err(|error| format!("Could not read the return image: {error}"))?;
    let _ = fs::remove_dir_all(&dir);
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A launcher that copies `result` over its first argument (the input TIFF), standing in for an
    /// editor that edits in place. Unix gets a `/bin/sh` script; Windows gets a `.bat` file so the
    /// round-trip test also runs on the Windows CI gate instead of assuming `/bin/sh` exists.
    fn copy_launcher(root: &Path, result: &Path) -> PathBuf {
        #[cfg(unix)]
        {
            let launcher = root.join("launcher.sh");
            fs::write(&launcher, format!("#!/bin/sh\ncp '{}' \"$1\"\n", result.display())).expect("launcher");
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&launcher, fs::Permissions::from_mode(0o755)).expect("launcher executable");
            launcher
        }
        #[cfg(windows)]
        {
            let launcher = root.join("launcher.bat");
            fs::write(&launcher, format!("@echo off\r\ncopy /Y \"{}\" \"%~1\" >nul\r\n", result.display())).expect("launcher");
            launcher
        }
    }

    /// A launcher that waits longer than the post-exit timeout, then saves a new TIFF beside the
    /// input and exits — used to prove the timeout counts from editor exit, not session start.
    /// Unix gets a `/bin/sh` script; Windows gets a `.bat` file (`ping -n 7` waits ~6s).
    fn slow_copy_launcher(root: &Path, result: &Path) -> PathBuf {
        #[cfg(unix)]
        {
            let launcher = root.join("launcher.sh");
            fs::write(&launcher, format!("#!/bin/sh\nsleep 6\ncp '{}' \"$(dirname \"$1\")/out.tif\"\n", result.display())).expect("launcher");
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&launcher, fs::Permissions::from_mode(0o755)).expect("launcher executable");
            launcher
        }
        #[cfg(windows)]
        {
            let launcher = root.join("launcher.bat");
            fs::write(&launcher, format!("@echo off\r\nping -n 7 127.0.0.1 >nul\r\ncopy /Y \"{}\" \"%~dp1out.tif\" >nul\r\n", result.display())).expect("launcher");
            launcher
        }
    }

    /// A launcher that immediately saves a new TIFF beside its input and exits — the fast
    /// `WatchedOutput` counterpart of `slow_copy_launcher`, used to exercise a full session.
    /// Unix gets a `/bin/sh` script; Windows gets a `.bat` file.
    fn watched_copy_launcher(root: &Path, result: &Path) -> PathBuf {
        #[cfg(unix)]
        {
            let launcher = root.join("watched-launcher.sh");
            fs::write(&launcher, format!("#!/bin/sh\ncp '{}' \"$(dirname \"$1\")/out.tif\"\n", result.display())).expect("launcher");
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&launcher, fs::Permissions::from_mode(0o755)).expect("launcher executable");
            launcher
        }
        #[cfg(windows)]
        {
            let launcher = root.join("watched-launcher.bat");
            fs::write(&launcher, format!("@echo off\r\ncopy /Y \"{}\" \"%~dp1out.tif\" >nul\r\n", result.display())).expect("launcher");
            launcher
        }
    }

    #[test]
    fn fixed_dir_is_per_tool_under_temp() {
        assert_eq!(fixed_dir("skin-smooth"), std::env::temp_dir().join("photocraft-external-editor-skin-smooth"));
    }

    /// A pre-existing fixed work folder that is a symlink must be rejected, not adopted: another
    /// local user could plant one in the shared temp directory to make us chmod/delete inside a
    /// folder we do not control. A real directory we own is accepted.
    #[cfg(unix)]
    #[test]
    fn validate_fixed_dir_rejects_symlink_but_accepts_real_directory() {
        let root = std::env::temp_dir().join(format!("photocraft-validate-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("test folder");
        let real = root.join("real");
        fs::create_dir(&real).expect("real dir");
        validate_fixed_dir(&real).expect("a real owned directory is accepted");
        let target = root.join("target");
        fs::create_dir(&target).expect("target dir");
        let link = root.join("link");
        std::os::unix::fs::symlink(&target, &link).expect("symlink");
        assert!(validate_fixed_dir(&link).is_err(), "a symlink must be rejected");
        let _ = fs::remove_dir_all(&root);
    }

    /// On Windows a junction planted at the fixed folder path must be rejected without following
    /// it: `prepare_fixed_dir` clears the folder's entries, so adopting a junction would delete
    /// files in whatever the link points at (CWE-59). Junctions need no admin rights (unlike
    /// directory symlinks); both carry `FILE_ATTRIBUTE_REPARSE_POINT`, which the check rejects.
    #[cfg(windows)]
    #[test]
    fn validate_fixed_dir_rejects_junction_but_accepts_real_directory() {
        let root = std::env::temp_dir().join(format!("photocraft-validate-junction-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("test folder");
        let real = root.join("real");
        fs::create_dir(&real).expect("real dir");
        validate_fixed_dir(&real).expect("a real owned directory is accepted");
        let target = root.join("target");
        fs::create_dir(&target).expect("target dir");
        let marker = target.join("marker.txt");
        fs::write(&marker, b"must survive").expect("marker file");
        let link = root.join("link");
        // `mklink` is a cmd built-in; `/J` junctions need no admin rights or developer mode.
        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&target)
            .status()
            .expect("mklink runs");
        assert!(status.success(), "mklink /J must succeed");
        assert!(validate_fixed_dir(&link).is_err(), "a junction must be rejected");
        assert!(marker.exists(), "rejecting the junction must not touch its target");
        // Remove the junction itself first (`remove_dir` does not follow it), then the rest.
        let _ = fs::remove_dir(&link);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn saved_suffix_tiff_is_found_beside_input() {
        let dir = std::env::temp_dir().join(format!("external-editor-watch-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir(&dir).expect("test folder");
        let input = dir.join(TIFF_NAME);
        let output = dir.join("PhotoCraft-External-Editor_edited.tif");
        fs::write(&input, b"input").expect("input TIFF");
        fs::write(&output, b"saved output").expect("output TIFF");

        let outputs = tiff_outputs(&dir, &input, SystemTime::UNIX_EPOCH);
        assert_eq!(outputs.len(), 1);
        assert_eq!(outputs[0].0, output);
        let _ = fs::remove_dir_all(dir);
    }

    /// A real round trip through the platform service: a real launcher script that "edits" the
    /// TIFF in place, and real TIFF bytes end to end. The bytes that come back must be exactly
    /// what the launcher wrote. The manifest is injected directly (no registry, no environment).
    #[test]
    fn real_round_trip_returns_the_edited_tiff() {
        use photocraft_color::{ColorMode, PixelFormat, SampleType};
        use photocraft_doc::{Document, Layer, LayerContent};
        use photocraft_geom::Size;
        use photocraft_raster::Surface;

        // Two different real RGB U8 TIFFs: the input and the "edited result".
        let doc = |name: &str, fill: [f32; 4]| {
            let mut doc = Document::new(name, Size::new(4, 3), ColorMode::Rgb, SampleType::U8);
            let mut surface = Surface::new(PixelFormat::RGBA8);
            surface.fill_rect(doc.bounds(), &fill);
            doc.layers.push(Layer::new("bg", LayerContent::Raster(surface)));
            doc
        };
        let input_bytes = photocraft_io::export(&doc("input", [0.0, 0.0, 0.0, 1.0]), "in.tif", &Default::default()).unwrap().bytes;
        let result_bytes = photocraft_io::export(&doc("result", [1.0, 0.0, 0.0, 1.0]), "out.tif", &Default::default()).unwrap().bytes;
        assert_ne!(input_bytes, result_bytes, "the test result must differ from the input");

        // A launcher that "edits" by overwriting the TIFF with the result.
        let root = std::env::temp_dir().join(format!("photocraft-roundtrip-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("test folder");
        let result_file = root.join("result.tif");
        fs::write(&result_file, &result_bytes).expect("result file");
        let launcher = copy_launcher(&root, &result_file);
        // Build the manifest with serde_json so platform paths (Windows backslashes, spaces) are
        // escaped correctly instead of being interpolated into a JSON string by hand.
        let manifest = serde_json::json!({"id": "roundtrip", "name": "Round Trip", "launcher": launcher.display().to_string()});
        let m: &'static ManifestTool = Box::leak(Box::new(serde_json::from_value(manifest).expect("manifest")));
        let mut session = start_with_manifest(m, "roundtrip", input_bytes, serde_json::json!({}), None).expect("the session starts");
        let mut result = None;
        for _ in 0..200 {
            result = session.poll();
            if result.is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
        let bytes = result.expect("a result arrived within 10s").expect("the round trip reported no error");
        assert_eq!(bytes, result_bytes, "the returned bytes must be exactly what the launcher wrote");
        let _ = fs::remove_dir_all(&root);
    }

    /// The wait timeout counts from the moment the editor closes, not from the moment the session
    /// starts: an edit longer than the timeout must not eat the post-exit wait for the saved TIFF.
    #[test]
    fn watched_output_timeout_counts_from_editor_exit_not_session_start() {
        let root = std::env::temp_dir().join(format!("photocraft-timeout-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("test folder");
        let input = root.join("input.tif");
        fs::write(&input, b"input").expect("input TIFF");
        let result_file = root.join("result.tif");
        fs::write(&result_file, b"edited result").expect("result file");
        // The launcher "edits" for longer than the wait timeout, then saves a new TIFF beside the
        // input and exits.
        let launcher = slow_copy_launcher(&root, &result_file);
        let child = Command::new(&launcher).arg(&input).spawn().expect("launcher starts");
        // Timeout 4s < the 6s edit: before the fix the deadline expired during editing and the
        // saved TIFF was rejected; now the wait starts when the editor closes. The post-exit
        // stability check needs ~1.2s (6 polls x 200ms), so 4s keeps headroom on a loaded machine.
        let result = wait_for_watched_output_with(child, root.clone(), input.clone(), Duration::from_secs(4));
        let _ = fs::remove_dir_all(&root);
        let bytes = result.expect("the saved TIFF must be imported despite the long edit");
        assert_eq!(bytes, b"edited result");
    }

    /// Two acquisitions of the same tool's lock in one process must collide: `flock` is per open
    /// file description, so a second `File` on the same path cannot take the lock while the first
    /// holds it. This is the mechanism behind "a second window gets an error, not a shared folder".
    #[cfg(unix)]
    #[test]
    fn work_folder_lock_is_exclusive_across_handles() {
        let tool = format!("lock-unit-{}", std::process::id());
        let first = acquire_work_folder_lock(&tool)
            .unwrap_or_else(|error| panic!("first lock: {error}"))
            .expect("unix takes a real lock file");
        let second = acquire_work_folder_lock(&tool);
        assert!(second.is_err(), "a second handle must not take the lock");
        assert!(second.unwrap_err().contains("Another PhotoCraft window"), "the error must name the collision");
        drop(first);
        // A parallel test's launcher fork can transiently inherit this lock's file descriptor:
        // `flock` is per open file description, so the child keeps the lock alive until it execs
        // (CLOEXEC closes the descriptor at exec). Retry briefly so the test reflects production,
        // where the return-monitor thread holds the lock for the whole session and this fork/exec
        // race never surfaces.
        let mut third = None;
        for _ in 0..100 {
            match acquire_work_folder_lock(&tool) {
                Ok(acquired) => { third = Some(acquired); break; }
                Err(error) if error.contains("Another PhotoCraft window") => thread::sleep(Duration::from_millis(5)),
                Err(error) => panic!("unexpected lock error after the holder drops: {error}"),
            }
        }
        let third = third.expect("the lock is free again after the holder drops");
        drop(third);
        let _ = fs::remove_file(fixed_dir_lock_path(&tool));
    }

    /// A `WatchedOutput` session must be rejected while another session holds the tool's lock,
    /// and accepted once the lock is free — the fail-fast behaviour chosen for multi-window use.
    #[cfg(unix)]
    #[test]
    fn watched_output_session_fails_while_another_session_holds_the_lock() {
        let tool: &'static str = Box::leak(format!("lock-session-{}", std::process::id()).into_boxed_str());
        let root = std::env::temp_dir().join(format!("photocraft-lock-session-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("test folder");
        let result_file = root.join("result.tif");
        fs::write(&result_file, b"watched result").expect("result file");
        let launcher = watched_copy_launcher(&root, &result_file);
        let manifest = serde_json::json!({"id": "lock-session", "name": "Lock Session",
            "launcher": launcher.display().to_string(), "returnPolicy": "WatchedOutput"});
        let m: &'static ManifestTool = Box::leak(Box::new(serde_json::from_value(manifest).expect("manifest")));

        // Hold the lock as if another window's session were running.
        let lock = acquire_work_folder_lock(tool).expect("the test takes the lock first");
        let err = match start_with_manifest(m, tool, b"input".to_vec(), serde_json::json!({}), None) {
            Ok(_) => panic!("a second session must be rejected while the lock is held"),
            Err(err) => err,
        };
        assert!(err.contains("Another PhotoCraft window"), "unexpected error: {err}");
        drop(lock);

        // With the lock free, the same session starts and completes end to end. A parallel test's
        // launcher fork can transiently inherit the lock's file descriptor (`flock` is per open file
        // description, so the child keeps the lock alive until it execs); retry briefly so this
        // reflects production, where the return-monitor thread holds the lock and the fork/exec race
        // never surfaces.
        let mut second = None;
        for _ in 0..100 {
            match start_with_manifest(m, tool, b"input".to_vec(), serde_json::json!({}), None) {
                Ok(session) => { second = Some(session); break; }
                Err(err) if err.contains("Another PhotoCraft window") => thread::sleep(Duration::from_millis(5)),
                Err(err) => panic!("unexpected error starting the session once the lock is free: {err}"),
            }
        }
        let mut session = second.expect("the session starts once the lock is free");
        let mut result = None;
        for _ in 0..200 {
            result = session.poll();
            if result.is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
        let bytes = result.expect("a result arrived within 10s").expect("the round trip reported no error");
        assert_eq!(bytes, b"watched result");
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_file(fixed_dir_lock_path(tool));
    }

    /// A symlink planted at the lock path (by another local user on a shared temp directory) must
    /// be rejected at open time by `O_NOFOLLOW`, and must not cause the link's target to be
    /// created (which a plain `O_CREAT` open would do before the old pathname check ran).
    #[cfg(unix)]
    #[test]
    fn planted_symlink_at_lock_path_is_rejected_without_creating_target() {
        let tool = format!("lock-symlink-{}", std::process::id());
        let lock_path = fixed_dir_lock_path(&tool);
        let _ = fs::remove_file(&lock_path);
        let root = std::env::temp_dir().join(format!("photocraft-lock-symlink-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("test folder");
        let target = root.join("should-not-exist");
        std::os::unix::fs::symlink(&target, &lock_path).expect("plant symlink at lock path");
        let result = acquire_work_folder_lock(&tool);
        assert!(result.is_err(), "a symlink at the lock path must be rejected");
        assert!(!target.exists(), "O_NOFOLLOW must prevent creating the symlink target");
        let _ = fs::remove_file(&lock_path);
        let _ = fs::remove_dir_all(&root);
    }

    /// A FIFO planted at the lock path must not wedge the UI: `O_NONBLOCK` lets the write-only
    /// open return immediately (instead of blocking until a reader appears), and the descriptor
    /// check then rejects it as a non-regular file. The acquire must return promptly, not hang.
    #[cfg(unix)]
    #[test]
    fn planted_fifo_at_lock_path_returns_error_promptly() {
        let tool = format!("lock-fifo-{}", std::process::id());
        let lock_path = fixed_dir_lock_path(&tool);
        let _ = fs::remove_file(&lock_path);
        let status = std::process::Command::new("mkfifo").arg(&lock_path).status().expect("mkfifo runs");
        assert!(status.success(), "mkfifo must succeed");
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(acquire_work_folder_lock(&tool));
        });
        let result = rx.recv_timeout(Duration::from_secs(5)).expect("acquire must not block on a planted FIFO");
        assert!(result.is_err(), "a FIFO at the lock path must be rejected");
        let _ = fs::remove_file(&lock_path);
    }
}

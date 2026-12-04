//! The receiving end of the desktop update launch. The private profile and editor fence are
//! established before the first native frame and before any user-selected file is read.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, IsTerminal as _, Read, Write};
use std::os::windows::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, ChildStdout};
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, SyncSender},
};
use std::time::{Duration, Instant};

use craft::platform::owner_only;
use craft_update::{
    Stop,
    detect::windows::executable_version,
    http::sha256_file,
    self_update::{AuthenticodePublisher, StagedWindowsChild, StagedWindowsPortable},
    updater::InstallHold,
};
use photocraft_automation::security::{LineRead, generate_token, read_bounded_line};
use photocraft_ui_egui::update_file_ownership::UpdateFileOwnership;
use photocraft_ui_egui::update_receiver::{ExplicitUpdateChannel, ExplicitUpdateOffer, GrantedDocument};
use photocraft_ui_egui::{PhotocraftApp, os_window};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use winsafe::{HPROCESS, HPROCESSLIST, HVERSIONINFO, LANGID, co};

mod admission;
mod source;
mod source_instance;

pub(crate) use admission::SourceRecovery;
pub(crate) use source::{observe_recovered_close, register_source_open};
pub(crate) use source_instance::SourceStartup;

const SWITCH: &str = "--internal-explicit-update-v1";
const MAX_BOOTSTRAP_BYTES: usize = 4096;
const STARTUP_LIMIT: Duration = Duration::from_secs(45);
const STARTUP_POLL: Duration = Duration::from_millis(100);
const TARGET_WRITER_NAME: &str = "target.writer";

// eframe can finish private-profile writes after the App is dropped. Keep the writer lease
// until the native process exits, including after the inherited channel closes.
static TARGET_WRITER: OnceLock<File> = OnceLock::new();

#[derive(Clone, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
struct Launch {
    nonce: String,
    source_pid: u32,
    source_created: u64,
    source_sha256: String,
    package_sha256: String,
    target_sha256: String,
    version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    recovery_grant: Option<String>,
}

impl Launch {
    fn from_running_source(package_sha256: String, target_sha256: String, version: String, recovery_grant: Option<String>) -> Result<(Self, File), String> {
        let running = std::env::current_exe().map_err(problem)?;
        let source_image = pinned_regular_file(&running)?;
        let launch = Self {
            nonce: generate_token().map_err(|error| error.to_string())?,
            source_pid: std::process::id(),
            source_created: creation_time(&HPROCESS::GetCurrentProcess())?,
            source_sha256: sha256_file(&running)?,
            package_sha256,
            target_sha256,
            version,
            recovery_grant,
        };
        Ok((launch, source_image))
    }
}

#[derive(Clone, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
struct Ready {
    launch: Launch,
    target_pid: u32,
    target_created: u64,
}

pub(crate) struct Bootstrap {
    launch: Launch,
    owner: UpdateFileOwnership,
    directory: PathBuf,
    recovery: Option<GrantedDocument>,
}

pub(crate) struct WaitingEditor {
    ready: Ready,
    send: Option<SyncSender<ExplicitUpdateOffer>>,
    directory: PathBuf,
}

pub(crate) struct CloseWitness {
    completed: Arc<AtomicBool>,
    ready: Ready,
    directory: PathBuf,
}

impl CloseWitness {
    /// Called only after the native event loop has returned successfully.
    pub(crate) fn record(&self) -> Result<(), String> {
        if self.completed.load(Ordering::Acquire) && TARGET_WRITER.get().is_some() {
            admission::record_native_close(&self.directory, &self.ready)?;
        }
        Ok(())
    }
}

/// A prepared child whose native window, launch identity and input fence were confirmed.
/// The desktop retains this while deciding whether to publish the durable writer grant.
#[must_use = "dropping an uncommitted receiver stops it"]
pub(crate) struct ReadySource {
    child: StagedWindowsChild,
    owner: UpdateFileOwnership,
    ready: Ready,
    channel: ExplicitUpdateChannel,
    input: BufReader<ChildStdout>,
    output: ChildStdin,
    install_hold: InstallHold,
}

/// Start B from the verified stage on the source's worker. The returned owner keeps the normal
/// installer held until the desktop resolves admission. Startup carries no document path.
pub(crate) fn start_source(stage: &StagedWindowsPortable, root: &Path, stop: &Stop, install_hold: InstallHold) -> Result<ReadySource, String> {
    stop.check()?;
    let user = owner_only::current_user_sid().map_err(problem)?;
    verify_private_directory(root, &user)?;
    let ownership = root.join("ownership");
    owner_only::create_private_dir(&ownership, &user).map_err(problem)?;
    let owner = UpdateFileOwnership::new(&ownership).map_err(problem)?;
    let (launch, _source_image) =
        Launch::from_running_source(stage.package_sha256().into(), stage.executable_sha256().into(), stage.version().to_string(), None)?;
    let mut child = stage.spawn_isolated(root, &launch.nonce, OsStr::new(SWITCH), stop, verify_capability)?;
    let (ready, input, output) = await_ready(&mut child, root, &launch, stop)?;
    let channel = ExplicitUpdateChannel::new(launch.nonce.clone())?;
    Ok(ReadySource { child, owner, ready, channel, input, output, install_hold })
}

fn verify_capability(image: &Path) -> Result<(), String> {
    let path = image.to_str().ok_or("the staged image path is not Unicode")?;
    let info = HVERSIONINFO::GetFileVersionInfo(path).map_err(|error| error.to_string())?;
    let listed = info.langs_and_cps().map(<[_]>::to_vec).unwrap_or_default();
    let english = LANGID::new(co::LANG::ENGLISH, co::SUBLANG::ENGLISH_US);
    let mut versions = listed
        .into_iter()
        .chain([(english, co::CP::UTF16), (english, co::CP::WINDOWS_1252)])
        .filter_map(|table| info.str_val(table, "PhotoCraftExplicitUpdateProtocol").ok());
    if versions.next().as_deref() != Some("1") || versions.any(|version| version != "1") {
        return Err("this release does not support the explicit Windows document handoff".into());
    }
    Ok(())
}

fn await_ready(
    child: &mut StagedWindowsChild,
    root: &Path,
    launch: &Launch,
    stop: &Stop,
) -> Result<(Ready, BufReader<ChildStdout>, ChildStdin), String> {
    let reopening = launch.recovery_grant.is_some();
    let (mut output, input) = child.take_pipes().ok_or(if reopening {
        "the reopened editor has no startup pipes"
    } else {
        "the update process has no startup pipes"
    })?;
    let mut input = BufReader::new(input);
    let frame = bootstrap_frame(launch)?;
    let (send, result) = mpsc::sync_channel(1);
    let deadline = Instant::now() + STARTUP_LIMIT;
    std::thread::Builder::new()
        .name("photocraft-update-readiness".into())
        .spawn(move || {
            let answer = (|| -> Result<_, String> {
                output.write_all(&frame).and_then(|()| output.flush()).map_err(problem)?;
                let ready: Ready = read_bootstrap(&mut input)?;
                Ok((ready, input, output))
            })();
            let _ = send.send(answer);
        })
        .map_err(problem)?;
    loop {
        stop.check()?;
        if child.try_wait().map_err(problem)?.is_some() {
            return Err("the verified update editor exited before readiness".into());
        }
        let remaining = deadline.checked_duration_since(Instant::now()).ok_or("the update editor did not become ready in time")?;
        match result.recv_timeout(remaining.min(STARTUP_POLL)) {
            Ok(answer) => {
                let (ready, input, output) = answer?;
                let target = HPROCESS::OpenProcess(co::PROCESS::QUERY_LIMITED_INFORMATION, false, child.id()).map_err(|error| error.to_string())?;
                confirm_ready(launch, child.id(), creation_time(&target)?, &ready)?;
                stop.check()?;
                if child.try_wait().map_err(problem)?.is_some() {
                    return Err("the verified update editor exited during readiness".into());
                }
                confirm_target_writer(root)?;
                if child.try_wait().map_err(problem)?.is_some() {
                    let error = if reopening {
                        "the reopened editor exited before it could restore its work"
                    } else {
                        "the verified update editor exited after readiness"
                    };
                    return Err(error.into());
                }
                return Ok((ready, input, output));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err("the update startup channel ended before readiness".into()),
        }
    }
}

fn confirm_ready(launch: &Launch, child_pid: u32, child_created: u64, ready: &Ready) -> Result<(), String> {
    if ready.target_pid != child_pid || ready.target_created != child_created || &ready.launch != launch {
        return Err("the ready reply does not match the original child and release".into());
    }
    Ok(())
}

fn bootstrap_frame(value: &impl Serialize) -> Result<Vec<u8>, String> {
    let mut frame = serde_json::to_vec(value).map_err(|error| error.to_string())?;
    if frame.len() >= MAX_BOOTSTRAP_BYTES {
        return Err("the update startup frame is too large".into());
    }
    frame.push(b'\n');
    Ok(frame)
}

fn read_bootstrap<T: DeserializeOwned>(input: &mut impl BufRead) -> Result<T, String> {
    let mut line = String::new();
    let mut bounded = Read::take(input, (MAX_BOOTSTRAP_BYTES + 1) as u64);
    if read_bounded_line(&mut bounded, &mut line).map_err(problem)? != LineRead::Line || line.len() > MAX_BOOTSTRAP_BYTES || !line.ends_with('\n') {
        return Err("the update startup frame is incomplete or too large".into());
    }
    serde_json::from_str(&line).map_err(|error| error.to_string())
}

pub(crate) fn requested(mut args: impl Iterator<Item = OsString>) -> bool {
    args.next().is_some_and(|arg| arg == SWITCH) && args.next().is_none()
}

impl Bootstrap {
    pub(crate) fn receive() -> Result<Self, String> {
        if crate::build_flavor::COMPILED != crate::build_flavor::BuildFlavor::Stable || io::stdin().is_terminal() || io::stdout().is_terminal() {
            return Err("update startup requires the stable app and a private startup channel".into());
        }
        let target = std::env::current_exe().map_err(problem)?;
        let source = signed_source(&target)?;
        let launch: Launch = read_bootstrap(&mut io::stdin().lock())?;
        if ![&launch.nonce, &launch.source_sha256, &launch.package_sha256, &launch.target_sha256].into_iter().all(|value| lower_hex(value))
            || launch.version != env!("PHOTOCRAFT_BUILT_VERSION")
            || launch.target_sha256 != source.target_sha256
            || launch.source_pid != source.pid
            || launch.source_created != source.created
            || launch.source_sha256 != source.sha256
        {
            return Err("the startup offer differs from the running app pair".into());
        }
        let directory = target.parent().ok_or("missing update launch directory")?;
        let prefix = format!(".standby-{}-", &launch.nonce[..32]);
        if (launch.recovery_grant.is_none() && !directory.file_name().and_then(|name| name.to_str()).is_some_and(|name| name.starts_with(&prefix)))
            || std::env::current_dir().and_then(|current| current.canonicalize()).map_err(problem)? != directory.canonicalize().map_err(problem)?
        {
            return Err("this editor did not start in its private update directory".into());
        }
        let parent = directory.parent().ok_or("missing update transaction directory")?;
        let ownership = parent.join("ownership");
        let user = owner_only::current_user_sid().map_err(problem)?;
        for dir in [parent, directory, &ownership] {
            verify_private_directory(dir, &user)?;
        }
        let profile = directory.join("profile");
        let (writer, recovery) = if launch.recovery_grant.is_some() {
            verify_private_directory(&profile, &user)?;
            let writer = writer_handle(parent, false)?;
            writer.try_lock().map_err(|error| error.to_string())?;
            let recovery = admission::authorize_recovery(directory, &launch)?;
            (writer, Some(recovery))
        } else {
            owner_only::create_private_dir(&profile, &user).map_err(problem)?;
            (acquire_target_writer(parent)?, None)
        };
        crate::app_dirs::install_update_profile(profile)?;
        os_window::select_identity(os_window::LaunchIdentity::UpdateReceiver)?;
        let owner = UpdateFileOwnership::new(&ownership).map_err(problem)?;
        TARGET_WRITER.set(writer).map_err(|_| "the updated profile already has a writer")?;
        Ok(Self { launch, owner, directory: directory.to_owned(), recovery })
    }

    pub(crate) fn attach(self, app: &mut PhotocraftApp) -> Result<(WaitingEditor, CloseWitness), String> {
        let ready = Ready { launch: self.launch, target_pid: std::process::id(), target_created: creation_time(&HPROCESS::GetCurrentProcess())? };
        let send = if let Some(recovery) = self.recovery {
            app.restore_updated_profile(self.owner, recovery)?;
            None
        } else {
            let (send, offers) = mpsc::sync_channel(1);
            app.wait_for_explicit_update(self.owner, offers)?;
            Some(send)
        };
        let completed = Arc::new(AtomicBool::new(false));
        app.track_update_receiver_close(Arc::clone(&completed));
        let close = CloseWitness { completed, ready: ready.clone(), directory: self.directory.clone() };
        Ok((WaitingEditor { ready, send, directory: self.directory }, close))
    }
}

impl WaitingEditor {
    pub(crate) fn announce(self, app: &PhotocraftApp) -> Result<(), String> {
        if self.send.is_some() && !app.update_receiver_is_waiting() {
            return Err("the receiving editor did not keep its startup input fence".into());
        }
        let context = app.ctx().clone();
        let channel = ExplicitUpdateChannel::new(self.ready.launch.nonce.clone())?;
        let ready = self.ready;
        std::thread::Builder::new()
            .name("photocraft-update-receiver".into())
            .spawn(move || {
                let mut output = io::stdout().lock();
                let result = (|| -> Result<(), String> {
                    let frame = bootstrap_frame(&ready)?;
                    output.write_all(&frame).and_then(|()| output.flush()).map_err(problem)?;
                    if let Some(send) = self.send {
                        channel
                            .receive(&mut io::stdin().lock(), &mut output, send, &context, |path| admission::authorize_offer(&self.directory, &ready, path))?;
                    }
                    Ok(())
                })();
                if let Err(error) = result {
                    log::warn!("PhotoCraft update receiver: {error}");
                }
                context.request_repaint();
            })
            .map(|_| ())
            .map_err(problem)
    }
}

struct SignedSource {
    pid: u32,
    created: u64,
    sha256: String,
    target_sha256: String,
}

fn signed_source(target: &Path) -> Result<SignedSource, String> {
    let child_pid = std::process::id();
    let mut processes = HPROCESSLIST::CreateToolhelp32Snapshot(co::TH32CS::SNAPPROCESS, None).map_err(|error| error.to_string())?;
    let mut parent_pid = None;
    for entry in processes.iter_processes() {
        let entry = entry.map_err(|error| error.to_string())?;
        if entry.th32ProcessID == child_pid {
            parent_pid = Some(entry.th32ParentProcessID);
            break;
        }
    }
    let pid = parent_pid.filter(|pid| *pid != 0).ok_or("the update source process is missing")?;
    let source = HPROCESS::OpenProcess(co::PROCESS::QUERY_LIMITED_INFORMATION | co::PROCESS::SYNCHRONIZE, false, pid).map_err(|error| error.to_string())?;
    let created = creation_time(&source)?;
    if created > creation_time(&HPROCESS::GetCurrentProcess())? {
        return Err("the update source PID was reused".into());
    }
    let source_path: PathBuf = source.QueryFullProcessImageName(co::PROCESS_NAME::WIN32).map_err(|error| error.to_string())?.into();
    if !source_path.file_name().is_some_and(|name| name.eq_ignore_ascii_case("photocraft.exe")) {
        return Err("the update source is not a PhotoCraft desktop process".into());
    }
    let _source_file = pinned_regular_file(&source_path)?;
    let _target_file = pinned_regular_file(target)?;
    let a = executable_version(&source_path).ok_or("missing signed source version")?;
    let b = executable_version(target).ok_or("missing signed target version")?;
    if !a.pre.is_empty()
        || !b.pre.is_empty()
        || !craft_update::is_newer(&b, &a)
        || AuthenticodePublisher::verify(&source_path)? != AuthenticodePublisher::verify(target)?
    {
        return Err("the startup requires a newer stable PhotoCraft from the same verified publisher".into());
    }
    let sha256 = sha256_file(&source_path)?;
    let target_sha256 = sha256_file(target)?;
    if source.WaitForSingleObject(Some(0)).map_err(|error| error.to_string())? != co::WAIT::TIMEOUT {
        return Err("the update source has exited".into());
    }
    Ok(SignedSource { pid, created, sha256, target_sha256 })
}

fn creation_time(process: &HPROCESS) -> Result<u64, String> {
    process.GetProcessTimes().map(|times| times.0.into()).map_err(|error| error.to_string())
}

fn pinned_regular_file(path: &Path) -> Result<File, String> {
    let file = OpenOptions::new()
        .read(true)
        .share_mode(co::FILE_SHARE::READ.raw())
        .custom_flags(co::FILE_FLAG::OPEN_REPARSE_POINT.raw())
        .open(path)
        .map_err(problem)?;
    let metadata = file.metadata().map_err(problem)?;
    if !metadata.is_file() || metadata.file_attributes() & co::FILE_ATTRIBUTE::REPARSE_POINT.raw() != 0 {
        return Err("the update path must name an ordinary file".into());
    }
    Ok(file)
}

fn writer_handle(root: &Path, create: bool) -> Result<File, String> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(create)
        .truncate(false)
        .share_mode((co::FILE_SHARE::READ | co::FILE_SHARE::WRITE).raw())
        .custom_flags(co::FILE_FLAG::OPEN_REPARSE_POINT.raw())
        .open(root.join(TARGET_WRITER_NAME))
        .map_err(problem)?;
    let meta = file.metadata().map_err(problem)?;
    if !meta.is_file() || meta.len() != 0 || meta.file_attributes() & co::FILE_ATTRIBUTE::REPARSE_POINT.raw() != 0 {
        return Err("the update writer lease is not an ordinary empty file".into());
    }
    Ok(file)
}

fn acquire_target_writer(root: &Path) -> Result<File, String> {
    let file = writer_handle(root, true)?;
    file.try_lock().map_err(|error| error.to_string())?;
    admission::require_uncommitted(root)?;
    Ok(file)
}

fn confirm_target_writer(root: &Path) -> Result<(), String> {
    let file = writer_handle(root, false)?;
    match file.try_lock() {
        Err(fs::TryLockError::WouldBlock) => Ok(()),
        Ok(()) => Err("the receiving editor does not hold its writer lease".into()),
        Err(fs::TryLockError::Error(error)) => Err(problem(error)),
    }
}

fn lower_hex(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn verify_private_directory(path: &Path, user: &str) -> Result<(), String> {
    let metadata = fs::symlink_metadata(path).map_err(problem)?;
    if !metadata.is_dir() || metadata.file_attributes() & co::FILE_ATTRIBUTE::REPARSE_POINT.raw() != 0 {
        return Err("the update transaction requires ordinary private directories".into());
    }
    let sddl = owner_only::sddl_of(path).map_err(problem)?;
    if owner_only::foreign_access(&sddl, user).is_some() {
        return Err("the update transaction directory is not owner-only".into());
    }
    Ok(())
}

fn problem(error: io::Error) -> String {
    error.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readiness_requires_the_original_child_and_exact_release_identity() {
        let launch = Launch {
            nonce: "21".repeat(32),
            source_pid: 100,
            source_created: 11,
            source_sha256: "32".repeat(32),
            package_sha256: "43".repeat(32),
            target_sha256: "54".repeat(32),
            version: "1.2.3".into(),
            recovery_grant: None,
        };
        let frame = bootstrap_frame(&Ready { launch: launch.clone(), target_pid: 200, target_created: 22 }).unwrap();
        let ready: Ready = read_bootstrap(&mut frame.as_slice()).unwrap();
        assert!(confirm_ready(&launch, 200, 22, &ready).is_ok());
        assert!(confirm_ready(&launch, 201, 22, &ready).is_err());
        assert!(confirm_ready(&launch, 200, 23, &ready).is_err());
        let mut changed_release = launch.clone();
        changed_release.package_sha256 = "65".repeat(32);
        assert!(confirm_ready(&changed_release, 200, 22, &ready).is_err());
        assert!(read_bootstrap::<Ready>(&mut &frame[..frame.len() - 1]).is_err());
    }

    #[test]
    fn an_update_writer_must_hold_its_lease() {
        let directory = tempfile::tempdir().unwrap();
        assert!(confirm_target_writer(directory.path()).is_err());
        let writer = acquire_target_writer(directory.path()).unwrap();
        assert!(confirm_target_writer(directory.path()).is_ok());
        assert!(acquire_target_writer(directory.path()).is_err());
        drop(writer);
        assert!(confirm_target_writer(directory.path()).is_err());
        assert!(acquire_target_writer(directory.path()).is_ok());
        fs::write(directory.path().join(admission::GRANT_NAME), []).unwrap();
        assert!(acquire_target_writer(directory.path()).is_err());
        assert!(confirm_target_writer(directory.path()).is_err());
    }
}

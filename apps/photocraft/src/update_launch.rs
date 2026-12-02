//! The receiving end of the desktop update launch. The private profile and editor fence are
//! established before the first native frame and before any user-selected file is read.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, IsTerminal as _, Read as _, Write as _};
use std::os::windows::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, SyncSender};

use craft::platform::owner_only;
use craft_update::{detect::windows::executable_version, http::sha256_file, self_update::AuthenticodePublisher};
use photocraft_automation::security::{LineRead, read_bounded_line};
use photocraft_ui_egui::update_file_ownership::UpdateFileOwnership;
use photocraft_ui_egui::update_receiver::{ExplicitUpdateChannel, ExplicitUpdateOffer};
use photocraft_ui_egui::{PhotocraftApp, os_window};
use serde::{Deserialize, Serialize};
use winsafe::{HPROCESS, HPROCESSLIST, co};

const SWITCH: &str = "--internal-explicit-update-v1";
const MAX_BOOTSTRAP_BYTES: usize = 4096;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Launch {
    nonce: String,
    source_pid: u32,
    source_sha256: String,
    package_sha256: String,
    target_sha256: String,
    version: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Ready {
    launch: Launch,
    target_pid: u32,
}

pub(crate) struct Bootstrap {
    launch: Launch,
    owner: UpdateFileOwnership,
}

pub(crate) struct WaitingEditor {
    launch: Launch,
    send: SyncSender<ExplicitUpdateOffer>,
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
        let mut line = String::new();
        let mut input = io::stdin().lock().take((MAX_BOOTSTRAP_BYTES + 1) as u64);
        if read_bounded_line(&mut input, &mut line).map_err(problem)? != LineRead::Line || line.len() > MAX_BOOTSTRAP_BYTES || !line.ends_with('\n') {
            return Err("the update startup frame is incomplete or too large".into());
        }
        let launch: Launch = serde_json::from_str(&line).map_err(|error| error.to_string())?;
        if ![&launch.nonce, &launch.source_sha256, &launch.package_sha256, &launch.target_sha256].into_iter().all(|value| lower_hex(value))
            || launch.version != env!("PHOTOCRAFT_BUILT_VERSION")
            || launch.target_sha256 != source.target_sha256
            || launch.source_pid != source.pid
            || launch.source_sha256 != source.sha256
        {
            return Err("the startup offer differs from the running app pair".into());
        }
        let directory = target.parent().ok_or("missing update launch directory")?;
        let prefix = format!(".standby-{}-", &launch.nonce[..32]);
        if !directory.file_name().and_then(|name| name.to_str()).is_some_and(|name| name.starts_with(&prefix))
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
        owner_only::create_private_dir(&profile, &user).map_err(problem)?;
        crate::app_dirs::install_update_profile(profile)?;
        os_window::select_identity(os_window::LaunchIdentity::UpdateReceiver)?;
        let owner = UpdateFileOwnership::new(&ownership).map_err(problem)?;
        Ok(Self { launch, owner })
    }

    pub(crate) fn attach(self, app: &mut PhotocraftApp) -> Result<WaitingEditor, String> {
        let (send, offers) = mpsc::sync_channel(1);
        app.wait_for_explicit_update(self.owner, offers)?;
        Ok(WaitingEditor { launch: self.launch, send })
    }
}

impl WaitingEditor {
    pub(crate) fn announce(self, app: &PhotocraftApp) -> Result<(), String> {
        if !app.update_receiver_is_waiting() {
            return Err("the receiving editor did not keep its startup input fence".into());
        }
        let context = app.ctx().clone();
        let channel = ExplicitUpdateChannel::new(self.launch.nonce.clone())?;
        let ready = Ready { launch: self.launch, target_pid: std::process::id() };
        std::thread::Builder::new()
            .name("photocraft-update-receiver".into())
            .spawn(move || {
                let mut output = io::stdout().lock();
                let result = (|| -> Result<(), String> {
                    let mut frame = serde_json::to_vec(&ready).map_err(|error| error.to_string())?;
                    frame.push(b'\n');
                    output.write_all(&frame).and_then(|()| output.flush()).map_err(problem)?;
                    channel.receive(&mut io::stdin().lock(), &mut output, self.send, &context)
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
    let source_created = source.GetProcessTimes().map_err(|error| error.to_string())?.0;
    let target_created = HPROCESS::GetCurrentProcess().GetProcessTimes().map_err(|error| error.to_string())?.0;
    if u64::from(source_created) > u64::from(target_created) {
        return Err("the update source PID was reused".into());
    }
    let source_path: PathBuf = source.QueryFullProcessImageName(co::PROCESS_NAME::WIN32).map_err(|error| error.to_string())?.into();
    if !source_path.file_name().is_some_and(|name| name.eq_ignore_ascii_case("photocraft.exe")) {
        return Err("the update source is not a PhotoCraft desktop process".into());
    }
    let _source_file = pinned_image(&source_path)?;
    let _target_file = pinned_image(target)?;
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
    Ok(SignedSource { pid, sha256, target_sha256 })
}

fn pinned_image(path: &Path) -> Result<File, String> {
    let file = OpenOptions::new()
        .read(true)
        .share_mode(co::FILE_SHARE::READ.raw())
        .custom_flags(co::FILE_FLAG::OPEN_REPARSE_POINT.raw())
        .open(path)
        .map_err(problem)?;
    let metadata = file.metadata().map_err(problem)?;
    if !metadata.is_file() || metadata.file_attributes() & co::FILE_ATTRIBUTE::REPARSE_POINT.raw() != 0 {
        return Err("the signed image must be an ordinary file".into());
    }
    Ok(file)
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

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
    mpsc::{self, Receiver, SyncSender},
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
use photocraft_ui_egui::update_receiver::{ExplicitUpdateChannel, ExplicitUpdateOffer, UpdateNewDocumentRequest, UpdateSessionRequest};
use photocraft_ui_egui::{PhotocraftApp, os_window};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use winsafe::{HPROCESS, HPROCESSLIST, HVERSIONINFO, LANGID, co};

mod admission;
mod draft_profile;
mod live_document;
mod live_files;
mod session_adoption;
mod session_rehearsal;
mod session_source;
mod source;
mod source_checkpoint;
mod source_instance;
mod startup_files;
mod startup_recovery_copies;

pub(crate) use admission::SourceRecovery;
pub(crate) use source::{observe_recovered_close, register_source_open};
pub(crate) use source_instance::SourceStartup;
pub(crate) use startup_recovery_copies::offer_startup_recovery_copies;

const SWITCH: &str = "--internal-explicit-update-v1";
const NEW_DOCUMENT_PROTOCOL: &str = "PhotoCraftUpdateNewDocumentProtocol";
const RECOVERY_NEW_DOCUMENT_PROTOCOL: &str = "PhotoCraftUpdateRecoveryNewDocumentProtocol";
const NEW_DOCUMENTS_ONLY_PROTOCOL: &str = "PhotoCraftUpdateNewDocumentsOnlyProtocol";
const DRAFT_REOPEN_PROTOCOL: &str = "PhotoCraftUpdateDraftReopenProtocol";
const LIVE_FILE_PROTOCOL: &str = "PhotoCraftUpdateLiveFileProtocol";
const SESSION_REHEARSAL_PROTOCOL: &str = "PhotoCraftUpdateSessionRehearsalProtocol";
const REHEARSAL_REFUSAL_PROTOCOL: &str = "PhotoCraftUpdateRehearsalRefusalProtocol";
const SESSION_ADOPTION_PROTOCOL: &str = "PhotoCraftUpdateSessionStartupProtocol";
const INSTALLED_RECOVERY_PROTOCOL: &str = "PhotoCraftUpdateInstalledRecoveryProtocol";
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
    #[serde(skip_serializing_if = "Option::is_none")]
    recovery_launcher_version: Option<String>,
}

#[derive(Clone, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
struct Ready {
    launch: Launch,
    target_pid: u32,
    target_created: u64,
}

enum StartupRecovery {
    Retained(admission::RecoveryGrant),
    Session(Box<session_adoption::SessionRecovery>),
}

pub(crate) struct Bootstrap {
    launch: Launch,
    owner: UpdateFileOwnership,
    directory: PathBuf,
    recovery: Option<StartupRecovery>,
    new_document_protocol: bool,
    new_documents_only_protocol: bool,
    session_rehearsal_protocol: bool,
    rehearsal_refusal_protocol: bool,
    session_adoption_protocol: bool,
}

pub(crate) struct WaitingEditor {
    ready: Ready,
    send: Option<SyncSender<ExplicitUpdateOffer>>,
    new_documents: Option<SyncSender<UpdateNewDocumentRequest>>,
    recovery_drained: Option<Receiver<()>>,
    directory: PathBuf,
    session_rehearsal_protocol: bool,
    rehearsal_refusal_protocol: bool,
    session_adoption_protocol: bool,
    new_documents_only_protocol: bool,
    session_requests: Option<SyncSender<UpdateSessionRequest>>,
    session_recovery: Option<session_adoption::SessionRecovery>,
}

pub(crate) struct CloseWitness {
    completed: Arc<AtomicBool>,
    session_completed: Arc<AtomicBool>,
    ready: Ready,
    directory: PathBuf,
}

impl CloseWitness {
    /// Called only after the native event loop has returned successfully.
    pub(crate) fn record(&self) -> Result<(), String> {
        live_files::shutdown();
        if self.completed.load(Ordering::Acquire) && TARGET_WRITER.get().is_some() {
            let root = self.directory.parent().ok_or("the update editor has no private transaction directory")?;
            if self.session_completed.load(Ordering::Acquire) {
                session_adoption::record_native_close(&self.directory, &self.ready)?;
            } else if !session_adoption::pending(root)? {
                admission::record_native_close(&self.directory, &self.ready)?;
            }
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
    pipes: Option<(BufReader<ChildStdout>, ChildStdin)>,
    install_hold: InstallHold,
    session_package: Option<StagedWindowsPortable>,
    new_document_protocol: bool,
    new_documents_only_protocol: bool,
    draft_reopen_protocol: bool,
    live_file_protocol: bool,
    next_rehearsal: Option<u64>,
    session_adoption_protocol: bool,
}

struct FrozenSession {
    adoption: session_adoption::Adoption,
}

struct ArmedSession {
    source: ReadySource,
    grant: session_adoption::SessionGrant,
}

struct DecidingSession {
    source: ReadySource,
    grant: session_adoption::SessionGrant,
}

struct SessionDecisionResult {
    source: ReadySource,
    grant: session_adoption::SessionGrant,
    precommit: Option<source_checkpoint::Checkpoint>,
    confirmation: Result<session_adoption::ActiveSessionTarget, String>,
}

/// Start B from the verified stage on the source's worker. The returned owner keeps the normal
/// installer held until the desktop resolves admission. Startup carries no document path.
pub(crate) fn start_source(stage: StagedWindowsPortable, root: &Path, stop: &Stop, install_hold: InstallHold) -> Result<ReadySource, String> {
    stop.check()?;
    let user = owner_only::current_user_sid().map_err(problem)?;
    verify_private_directory(root, &user)?;
    let ownership = root.join("ownership");
    owner_only::create_private_dir(&ownership, &user).map_err(problem)?;
    let owner = UpdateFileOwnership::new(&ownership).map_err(problem)?;
    let running = std::env::current_exe().map_err(problem)?;
    let _source_image = pinned_regular_file(&running)?;
    let launch = Launch {
        nonce: generate_token().map_err(|error| error.to_string())?,
        source_pid: std::process::id(),
        source_created: creation_time(&HPROCESS::GetCurrentProcess())?,
        source_sha256: sha256_file(&running)?,
        package_sha256: stage.package_sha256().into(),
        target_sha256: stage.executable_sha256().into(),
        version: stage.version().to_string(),
        recovery_grant: None,
        recovery_launcher_version: None,
    };
    let mut new_document_protocol = has_new_document_protocol(&running);
    let mut new_documents_only_protocol = has_new_documents_only_protocol(&running);
    let mut draft_reopen_protocol = has_draft_reopen_protocol(&running);
    let mut live_file_protocol = image_advertises(&running, LIVE_FILE_PROTOCOL);
    let mut session_rehearsal_protocol = image_advertises(&running, SESSION_REHEARSAL_PROTOCOL);
    let mut session_adoption_protocol = image_advertises(&running, SESSION_ADOPTION_PROTOCOL);
    let mut child = stage.spawn_isolated(root, &launch.nonce, OsStr::new(SWITCH), stop, |image| {
        verify_capability(image)?;
        // This is the pinned, digest-checked executable that will be started.
        new_document_protocol &= has_new_document_protocol(image);
        new_documents_only_protocol &= has_new_documents_only_protocol(image);
        draft_reopen_protocol &= has_draft_reopen_protocol(image);
        live_file_protocol &= image_advertises(image, LIVE_FILE_PROTOCOL);
        session_rehearsal_protocol &= image_advertises(image, SESSION_REHEARSAL_PROTOCOL);
        session_adoption_protocol &= image_advertises(image, SESSION_ADOPTION_PROTOCOL);
        Ok(())
    })?;
    let (output, input) = child.take_pipes().ok_or("the update process has no startup pipes")?;
    let (ready, input, output) = await_ready(&mut child, &launch, BufReader::new(input), output, stop)?;
    confirm_target_writer(root)?;
    if child.try_wait().map_err(problem)?.is_some() {
        return Err("the verified update editor exited after readiness".into());
    }
    let channel = ExplicitUpdateChannel::new(launch.nonce.clone())?;
    let next_rehearsal = session_rehearsal_protocol.then_some(1);
    Ok(ReadySource {
        child,
        owner,
        ready,
        channel,
        pipes: Some((input, output)),
        install_hold,
        session_package: session_adoption_protocol.then_some(stage),
        new_document_protocol,
        new_documents_only_protocol,
        draft_reopen_protocol,
        live_file_protocol: draft_reopen_protocol && live_file_protocol,
        next_rehearsal,
        session_adoption_protocol,
    })
}

impl ReadySource {
    fn target_version(&self) -> &str {
        &self.ready.launch.version
    }

    /// Capture on the source editor thread. A missing marker cannot send a
    /// session envelope to a legacy file receiver.
    fn capture_session(&self, app: &PhotocraftApp) -> Result<session_rehearsal::Checkpoint, String> {
        let generation = self.next_rehearsal.ok_or("the app pair does not support session rehearsal")?;
        session_rehearsal::Checkpoint::capture(app, &self.ready, generation)
    }

    /// Rehearse off the source editor thread. Any lost receipt, stopped child or
    /// cancelled exchange drops this still-uncommitted child and its staging.
    fn rehearse_session(mut self, checkpoint: session_rehearsal::Checkpoint, stop: &Stop) -> Result<(Self, session_rehearsal::Reply), String> {
        let generation = self.next_rehearsal.ok_or("the app pair does not support session rehearsal")?;
        let receipt = self
            .session_exchange(stop, move |ready, directory, input, output| session_rehearsal::send(ready, generation, directory, checkpoint, input, output))?;
        self.next_rehearsal = Some(generation + 1);
        Ok((self, receipt))
    }

    /// Freeze source input only while the latest complete source state matches.
    fn freeze_rehearsed_session(&self, receipt: &session_rehearsal::Rehearsed, app: &mut PhotocraftApp) -> Result<Option<FrozenSession>, String> {
        if !self.session_adoption_protocol {
            return Err("this verified app pair cannot adopt an editing session".into());
        }
        let generation = self.next_rehearsal.filter(|next| *next > 1).ok_or("a session rehearsal has not completed for this editor")? - 1;
        if !receipt.freeze_source(&self.ready, generation, app)? {
            return Ok(None);
        }
        Ok(Some(FrozenSession { adoption: receipt.adoption() }))
    }

    /// Wait for the target's immutable baseline while it is still behind its input fence.
    fn arm_frozen_session(mut self, frozen: FrozenSession, stop: &Stop) -> Result<ArmedSession, String> {
        let package = self.session_package.as_ref().ok_or("the verified update package is unavailable")?;
        let retained = session_adoption::RetainedPackage::from_stage(package)?;
        let grant = self.session_exchange(stop, move |ready, directory, input, output| {
            session_adoption::request_stage(directory, ready, &frozen.adoption, retained, input, output)
        })?;
        Ok(ArmedSession { source: self, grant })
    }

    fn session_exchange<T: Send + 'static>(
        &mut self,
        stop: &Stop,
        exchange: impl FnOnce(&Ready, &Path, &mut BufReader<ChildStdout>, &mut ChildStdin) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        stop.check()?;
        let (mut input, mut output) = self.pipes.take().ok_or("the verified update channel is unavailable")?;
        let directory = self.child.directory().to_path_buf();
        let ready = self.ready.clone();
        let (send, result) = mpsc::sync_channel(1);
        let deadline = Instant::now() + session_rehearsal::REPLAY_LIMIT + STARTUP_POLL;
        std::thread::Builder::new()
            .name("photocraft-update-session-exchange".into())
            .spawn(move || {
                let answer = exchange(&ready, &directory, &mut input, &mut output);
                let _ = send.send(answer.map(|receipt| (receipt, input, output)));
            })
            .map_err(problem)?;
        loop {
            stop.check()?;
            if self.child.try_wait().map_err(problem)?.is_some() {
                return Err("the verified update editor exited during the session exchange".into());
            }
            let remaining = deadline.checked_duration_since(Instant::now()).ok_or("the update session exchange did not finish in time")?;
            match result.recv_timeout(remaining.min(STARTUP_POLL)) {
                Ok(answer) => {
                    let (receipt, input, output) = answer?;
                    stop.check()?;
                    if self.child.try_wait().map_err(problem)?.is_some() {
                        return Err("the verified update editor exited after the session exchange".into());
                    }
                    self.pipes = Some((input, output));
                    return Ok(receipt);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err("the update channel ended during the session exchange".into()),
            }
        }
    }
}

impl ArmedSession {
    /// Latch commit uncertainty on the UI thread before doing anything that
    /// could create the authoritative grant. Keep the child and its baseline.
    fn begin_decision(mut self, app: &mut PhotocraftApp, lease: &source_instance::SourceLease) -> Result<DecidingSession, String> {
        let root = self.source.child.directory().parent().ok_or("the session decision has no private transaction directory")?;
        lease.require_update_root(root)?;
        confirm_target_writer(root)?;
        if self.source.child.try_wait().map_err(problem)?.is_some() {
            return Err("the staged editor exited before the writer decision".into());
        }
        let package = self.source.session_package.take().ok_or("the verified update package is unavailable")?;
        app.begin_handoff_source_publication(&self.grant.baseline.adoption.envelope_revision)?;
        self.source.child.retain_for_recovery();
        let _ = package.keep();
        Ok(DecidingSession { source: self.source, grant: self.grant })
    }
}

impl DecidingSession {
    /// The launcher retains the returned child/installer state even on a
    /// publication error or missing reply. No response can thaw the old editor.
    fn publish(mut self) -> SessionDecisionResult {
        let stop = Stop::default();
        let directory = self.source.child.directory().to_owned();
        let mut precommit = None;
        let confirmation = (|| {
            let checkpoint = source_checkpoint::Checkpoint::new(&directory, &self.source.ready, &self.grant.baseline.adoption)?;
            precommit = Some(checkpoint.clone());
            checkpoint.publish(&directory)?;
            match self.grant.publish(&directory, &self.source.ready)? {
                admission::Publication::Published => {}
                admission::Publication::Indeterminate(error) => return Err(error),
            }
            if let Err(error) = checkpoint.retire(&directory) {
                log::warn!("Could not retire the old editor's recovery locator after transfer: {error}");
            }
            let grant = self.grant.clone();
            self.source.session_exchange(&stop, move |_, _, input, output| {
                session_adoption::confirm_commit(&grant, input, output)?;
                session_adoption::request_activation(&grant, input, output)
            })?;
            let root = directory.parent().ok_or("the session decision has no private transaction directory")?;
            session_adoption::ActiveSessionTarget::from_ready(&self.source.ready, root)
        })();
        if confirmation.is_err() {
            // A parked target can relinquish its lease when the source falls
            // silent. An already active target survives a lost receipt.
            drop(self.source.pipes.take());
        }
        SessionDecisionResult { source: self.source, grant: self.grant, precommit, confirmation }
    }
}

fn verify_capability(image: &Path) -> Result<(), String> {
    if image_advertises(image, "PhotoCraftExplicitUpdateProtocol") {
        Ok(())
    } else {
        Err("this release does not support the explicit Windows document handoff".into())
    }
}

fn has_new_document_protocol(image: &Path) -> bool {
    image_advertises(image, NEW_DOCUMENT_PROTOCOL)
}

fn has_recovery_new_document_protocol(image: &Path) -> bool {
    image_advertises(image, RECOVERY_NEW_DOCUMENT_PROTOCOL)
}

fn has_new_documents_only_protocol(image: &Path) -> bool {
    has_new_document_protocol(image) && has_recovery_new_document_protocol(image) && image_advertises(image, NEW_DOCUMENTS_ONLY_PROTOCOL)
}

fn has_draft_reopen_protocol(image: &Path) -> bool {
    has_new_documents_only_protocol(image) && image_advertises(image, DRAFT_REOPEN_PROTOCOL)
}

fn image_advertises(image: &Path, resource: &str) -> bool {
    let Some(info) = image.to_str().and_then(|path| HVERSIONINFO::GetFileVersionInfo(path).ok()) else { return false };
    let listed = info.langs_and_cps().map(<[_]>::to_vec).unwrap_or_default();
    let english = LANGID::new(co::LANG::ENGLISH, co::SUBLANG::ENGLISH_US);
    let mut versions =
        listed.into_iter().chain([(english, co::CP::UTF16), (english, co::CP::WINDOWS_1252)]).filter_map(|table| info.str_val(table, resource).ok());
    versions.next().as_deref() == Some("1") && versions.all(|version| version == "1")
}

fn await_ready(
    child: &mut StagedWindowsChild,
    launch: &Launch,
    mut input: BufReader<ChildStdout>,
    mut output: ChildStdin,
    stop: &Stop,
) -> Result<(Ready, BufReader<ChildStdout>, ChildStdin), String> {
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
            || launch.recovery_launcher_version != source.recovery_launcher_version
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
        let settings = directory.join("profile");
        let recovering = launch.recovery_grant.is_some();
        let committed_session = recovering && session_adoption::pending(parent)?;
        if (source.sha256 == source.target_sha256 || source.recovery_launcher_version.is_some()) && !committed_session {
            return Err("this installed editor can only reopen a committed editing session".into());
        }
        let (writer, recovery, recovery_root) = if recovering {
            let writer = writer_handle(parent, false)?;
            writer.try_lock().map_err(|error| error.to_string())?;
            let recovery = if committed_session {
                StartupRecovery::Session(Box::new(session_adoption::SessionGrant::recover(directory, &launch)?))
            } else {
                let grant = admission::authorize_recovery(directory, &launch)?;
                if matches!(grant, admission::RecoveryGrant::NewDocuments { .. }) && !source.new_documents_only_protocol {
                    return Err("the verified editor pair does not support the retained New Document profile".into());
                }
                StartupRecovery::Retained(grant)
            };
            let recovery_root = match &recovery {
                StartupRecovery::Retained(admission::RecoveryGrant::NewDocuments { profile, .. }) => profile.clone(),
                _ => settings.clone(),
            };
            verify_private_directory(&recovery_root, &user)?;
            (writer, Some(recovery), recovery_root)
        } else {
            owner_only::create_private_dir(&settings, &user).map_err(problem)?;
            (acquire_target_writer(parent)?, None, settings.clone())
        };
        verify_private_directory(&settings, &user)?;
        crate::app_dirs::install_update_profile(settings, recovery_root)?;
        os_window::select_identity(os_window::LaunchIdentity::UpdateReceiver)?;
        let owner = UpdateFileOwnership::new(&ownership).map_err(problem)?;
        TARGET_WRITER.set(writer).map_err(|_| "the updated profile already has a writer")?;
        let new_document_protocol = match &recovery {
            Some(StartupRecovery::Retained(_)) => source.recovery_new_document_protocol,
            Some(StartupRecovery::Session(_)) => false,
            None => source.new_document_protocol,
        };
        let session_rehearsal_protocol = recovery.is_none() && source.session_rehearsal_protocol;
        let session_adoption_protocol = session_rehearsal_protocol && source.session_adoption_protocol;
        let new_documents_only_protocol = recovery.is_none() && source.new_documents_only_protocol;
        Ok(Self {
            launch,
            owner,
            directory: directory.to_owned(),
            recovery,
            new_document_protocol,
            new_documents_only_protocol,
            session_rehearsal_protocol,
            rehearsal_refusal_protocol: source.rehearsal_refusal_protocol,
            session_adoption_protocol,
        })
    }

    pub(crate) fn attach(self, app: &mut PhotocraftApp) -> Result<(WaitingEditor, CloseWitness), String> {
        let ready = Ready { launch: self.launch, target_pid: std::process::id(), target_created: creation_time(&HPROCESS::GetCurrentProcess())? };
        let reopened_draft = matches!(self.recovery, Some(StartupRecovery::Retained(admission::RecoveryGrant::NewDocuments { .. })));
        let reopened_requests = reopened_draft && admission::verify_live_files(&self.directory, &ready)?.is_some();
        let (send, session_recovery) = match self.recovery {
            Some(StartupRecovery::Retained(admission::RecoveryGrant::File(recovery))) => {
                app.restore_updated_profile(self.owner, recovery)?;
                (None, None)
            }
            Some(StartupRecovery::Retained(admission::RecoveryGrant::NewDocuments { grant_digest, files, .. })) => {
                app.restore_new_document_profile(self.owner.clone(), grant_digest.clone())?;
                for file in files {
                    self.owner.admit_receiver_file(file, &grant_digest).map_err(problem)?;
                }
                (None, None)
            }
            recovery => {
                let (send, offers) = mpsc::sync_channel(1);
                app.wait_for_explicit_update(self.owner, offers)?;
                let session_recovery = match recovery {
                    Some(StartupRecovery::Session(session)) => Some(*session),
                    _ => None,
                };
                (Some(send), session_recovery)
            }
        };
        let mut recovery_drained = None;
        let new_documents = self.new_document_protocol.then(|| {
            let (route_send, requests) = mpsc::sync_channel(1);
            let ready = send.is_none().then(|| {
                let (ready, drained) = mpsc::channel();
                recovery_drained = Some(drained);
                ready
            });
            app.receive_update_new_documents(requests, ready);
            route_send
        });
        let session_requests = if self.session_adoption_protocol || session_recovery.is_some() || self.new_documents_only_protocol || reopened_requests {
            let (session_send, requests) = mpsc::sync_channel(1);
            if reopened_requests {
                app.receive_live_update_session(requests)?;
            } else {
                app.receive_update_session(requests)?;
            }
            Some(session_send)
        } else {
            None
        };
        let completed = Arc::new(AtomicBool::new(false));
        app.track_update_receiver_close(Arc::clone(&completed));
        let session_completed = Arc::new(AtomicBool::new(false));
        app.track_update_session_close(Arc::clone(&session_completed));
        let close = CloseWitness { completed, session_completed, ready: ready.clone(), directory: self.directory.clone() };
        Ok((
            WaitingEditor {
                ready,
                send,
                new_documents,
                recovery_drained,
                directory: self.directory,
                session_rehearsal_protocol: self.session_rehearsal_protocol,
                rehearsal_refusal_protocol: self.rehearsal_refusal_protocol,
                session_adoption_protocol: self.session_adoption_protocol,
                new_documents_only_protocol: self.new_documents_only_protocol,
                session_requests,
                session_recovery,
            },
            close,
        ))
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
                    if let Some(recovery) = self.session_recovery {
                        let requests = self.session_requests.ok_or("the receiving editor has no recovery channel")?;
                        let (reply, result) = mpsc::channel();
                        requests
                            .try_send(UpdateSessionRequest::Recover {
                                checkpoint: recovery.checkpoint,
                                receiver_build: ready.launch.target_sha256.clone(),
                                adoption_revision: recovery.adoption_revision,
                                reply,
                            })
                            .map_err(|_| "the target editor cannot restore its committed recovery")?;
                        context.request_repaint();
                        result.recv_timeout(session_rehearsal::REPLAY_LIMIT).map_err(|error| error.to_string())??;
                        log::info!("Staged PhotoCraft session recovery checkpoint {}", recovery.sequence);
                        activate_session(&requests, &context, &ready, &self.directory, recovery.grant.clone(), recovery.sequence)?;
                        // A verified recovery is already owned by this target, even if its launcher loses this reply.
                        output.write_all(&frame).and_then(|()| output.flush()).map_err(problem)?;
                        let mut input = io::stdin().lock();
                        let binding = startup_files::Binding::from_recovery(&ready.launch)?;
                        return startup_files::receive(&binding, &mut input, &mut output, |paths| {
                            if TARGET_WRITER.get().is_none() {
                                return Err("the updated editor no longer holds its writer lease".into());
                            }
                            recovery.grant.require_durable_grant(&self.directory)?;
                            let (reply, result) = mpsc::channel();
                            requests
                                .try_send(UpdateSessionRequest::OpenStartupPaths { paths, reply })
                                .map_err(|_| "the updated editor is not accepting startup files")?;
                            context.request_repaint();
                            result.recv_timeout(session_rehearsal::REPLAY_LIMIT).map_err(|error| error.to_string())?
                        });
                    }
                    let announced = output.write_all(&frame).and_then(|()| output.flush()).map_err(problem);
                    // A durable recovered draft can finish opening even if its original launcher exits.
                    if let Err(error) = announced
                        && !(self.send.is_none() && admission::verify_live_draft(&self.directory, &ready, None).unwrap_or(false))
                    {
                        return Err(error);
                    }
                    let start_draft_route = || {
                        if let Some(requests) = &self.new_documents
                            && let Err(error) =
                                live_files::start_new_documents(&self.directory, &ready, requests.clone(), self.session_requests.as_ref(), &context)
                        {
                            log::warn!("Could not register New Document in the running updated editor: {error}");
                        }
                    };
                    let mut input = io::stdin().lock();
                    let route_ready = if let Some(send) = self.send {
                        let mut transferred = false;
                        if self.session_rehearsal_protocol {
                            let candidate = session_rehearsal::receive(&ready, &self.directory, self.rehearsal_refusal_protocol, &mut input, &mut output)?;
                            if let Some(session_requests) = self.session_requests.as_ref().filter(|_| self.session_adoption_protocol)
                                && let Some(baseline) =
                                    session_adoption::receive_stage(&self.directory, &ready, candidate, &mut input, &mut output, |prepared, adoption| {
                                        let (reply, result) = mpsc::channel();
                                        session_requests
                                            .try_send(UpdateSessionRequest::Stage {
                                                prepared,
                                                verification: adoption.verification(),
                                                receiver_build: ready.launch.target_sha256.clone(),
                                                reply,
                                            })
                                            .map_err(|_| "the target editor cannot stage this session")?;
                                        context.request_repaint();
                                        result.recv_timeout(session_rehearsal::REPLAY_LIMIT).map_err(|error| error.to_string())?
                                    })?
                            {
                                if TARGET_WRITER.get().is_none() {
                                    return Err("the prepared editor no longer holds its writer lease".into());
                                }
                                let grant = session_adoption::receive_commit(&self.directory, &ready, &baseline, &mut input, &mut output)?;
                                session_adoption::receive_activation(&grant, &mut input, &mut output, || {
                                    activate_session(session_requests, &context, &ready, &self.directory, grant.clone(), 0)
                                })?;
                                transferred = true;
                            }
                        }
                        if transferred {
                            true
                        } else if self.new_documents_only_protocol && input.fill_buf().map_err(problem)?.first() == Some(&admission::OPEN_FOR_NEW_DOCUMENTS) {
                            input.consume(1);
                            let grant_digest = require_draft_grant(&self.directory, &ready)?;
                            let requests = self.session_requests.as_ref().ok_or("the updated editor has no activation channel")?;
                            let drained = activate_draft_editor(requests, grant_digest, &context)?;
                            channel.announce_recovered_new_document_route(drained, start_draft_route, &mut output)?;
                            true
                        } else {
                            channel.receive(&mut input, &mut output, send, &context, |path| admission::authorize_offer(&self.directory, &ready, path))?
                        }
                    } else if let Some(drained) = self.recovery_drained {
                        channel.announce_recovered_new_document_route(drained, start_draft_route, &mut output)?;
                        true
                    } else {
                        false
                    };
                    if route_ready && let Some(new_documents) = self.new_documents {
                        channel.receive_new_documents(&mut input, &mut output, new_documents, &context)?;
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

fn require_draft_grant(directory: &Path, ready: &Ready) -> Result<String, String> {
    if TARGET_WRITER.get().is_none() {
        return Err("the updated editor no longer holds its writer lease".into());
    }
    admission::authorize_new_documents(directory, ready)
}

fn activate_draft_editor(requests: &SyncSender<UpdateSessionRequest>, grant_digest: String, context: &egui::Context) -> Result<Receiver<()>, String> {
    let (drained, when_drained) = mpsc::channel();
    let (reply, result) = mpsc::channel();
    requests
        .try_send(UpdateSessionRequest::OpenForNewDocuments { grant_digest, drained, reply })
        .map_err(|_| "the updated editor cannot activate its private profile")?;
    context.request_repaint();
    result.recv_timeout(session_rehearsal::REPLAY_LIMIT).map_err(|error| error.to_string())??;
    Ok(when_drained)
}

fn activate_session(
    requests: &SyncSender<UpdateSessionRequest>,
    context: &egui::Context,
    ready: &Ready,
    directory: &Path,
    grant: session_adoption::SessionGrant,
    sequence: u64,
) -> Result<(), String> {
    if TARGET_WRITER.get().is_none() {
        return Err("the receiving editor no longer holds its writer lease".into());
    }
    let adoption_revision = grant.baseline.adoption.envelope_revision.clone();
    let broker = match live_files::start(directory, ready, &grant) {
        Ok(broker) => Some(broker),
        Err(error) => {
            log::warn!("Could not register the updated editor for later launches: {error}");
            None
        }
    };
    let os_events = broker.as_ref().map(|broker| broker.connect_update(context));
    let recovery_directory = directory.to_owned();
    let recovery_grant = grant.clone();
    let activated_directory = directory.to_owned();
    let activated_ready = ready.clone();
    let (reply, result) = mpsc::channel::<Result<(), String>>();
    let (confirmed, confirmation) = mpsc::sync_channel(1);
    // Keep observing the target UI if the bounded reply window closes first.
    // Once it takes ownership, the original launcher no longer controls the receipt.
    std::thread::Builder::new()
        .name("photocraft-update-activation".into())
        .spawn(move || {
            let result = result.recv().map_err(|error| error.to_string()).and_then(|result| result);
            if result.is_ok() {
                if let Some(broker) = broker {
                    live_files::retain(broker);
                }
                if let Err(error) = grant.record_activation(&activated_directory, &activated_ready) {
                    log::warn!("Could not record which editor activated the committed session: {error}");
                }
            }
            let _ = confirmed.send(result);
        })
        .map_err(problem)?;
    requests
        .try_send(UpdateSessionRequest::Activate {
            receiver_build: ready.launch.target_sha256.clone(),
            adoption_revision,
            sequence,
            write: Arc::new(move |previous, bytes| recovery_grant.advance_current(&recovery_directory, previous, bytes)),
            os_events,
            reply,
        })
        .map_err(|_| "the target editor cannot activate its committed session")?;
    context.request_repaint();
    confirmation.recv_timeout(session_rehearsal::REPLAY_LIMIT).map_err(|error| error.to_string())?
}

struct SignedSource {
    pid: u32,
    created: u64,
    sha256: String,
    target_sha256: String,
    recovery_launcher_version: Option<String>,
    new_document_protocol: bool,
    recovery_new_document_protocol: bool,
    new_documents_only_protocol: bool,
    session_rehearsal_protocol: bool,
    rehearsal_refusal_protocol: bool,
    session_adoption_protocol: bool,
}

/// Confirm this stable installation against the exact retained target and its
/// publisher. Callers still check the committed session's ownership and state.
fn verified_installed_replacement(installed: &Path, directory: &Path, receiver: &Ready) -> Result<bool, String> {
    let Some(candidate) = executable_version(installed) else { return Ok(false) };
    let Some(expected) = craft_update::parse_version(&receiver.launch.version) else { return Ok(false) };
    if !candidate.pre.is_empty() || (candidate != expected && !craft_update::is_newer(&candidate, &expected)) {
        return Ok(false);
    }
    let _installed_pin = pinned_regular_file(installed)?;
    let installed_digest = sha256_file(installed)?;
    if executable_version(installed).as_ref() != Some(&candidate) || installed_digest == receiver.launch.source_sha256 {
        return Ok(false);
    }
    if installed_digest == receiver.launch.target_sha256 {
        // The durable decision names this exact previously authenticated image.
        // Its ordinary installation need not keep a second executable in the private profile.
        AuthenticodePublisher::verify(installed)?;
        return Ok(candidate == expected);
    }
    let target = directory.join(format!("{}.exe", photocraft_ui_egui::UPDATE_APP.id));
    let _target_pin = pinned_regular_file(&target)?;
    if executable_version(&target).as_ref() != Some(&expected) || sha256_file(&target)? != receiver.launch.target_sha256 {
        return Ok(false);
    }
    let installed_publisher = AuthenticodePublisher::verify(installed)?;
    let target_publisher = AuthenticodePublisher::verify(&target)?;
    Ok(installed_publisher == target_publisher)
}

fn later_stable_version(candidate: &craft_update::Version, target: &craft_update::Version) -> bool {
    candidate.pre.is_empty() && target.pre.is_empty() && craft_update::is_newer(candidate, target)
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
    if !a.pre.is_empty() || !b.pre.is_empty() || AuthenticodePublisher::verify(&source_path)? != AuthenticodePublisher::verify(target)? {
        return Err("the startup requires stable PhotoCraft images from the same verified publisher".into());
    }
    let sha256 = sha256_file(&source_path)?;
    let target_sha256 = sha256_file(target)?;
    // A newer signed launcher may only start the exact committed target.
    // Bootstrap still binds the frame to this parent and checks the grant.
    let recovery_launcher_version =
        (later_stable_version(&a, &b) && image_advertises(&source_path, INSTALLED_RECOVERY_PROTOCOL) && image_advertises(target, INSTALLED_RECOVERY_PROTOCOL))
            .then(|| a.to_string());
    if !craft_update::is_newer(&b, &a) && (a != b || sha256 != target_sha256) && recovery_launcher_version.is_none() {
        return Err("the startup requires a newer stable PhotoCraft or a verified launcher for the committed editor".into());
    }
    if source.WaitForSingleObject(Some(0)).map_err(|error| error.to_string())? != co::WAIT::TIMEOUT {
        return Err("the update source has exited".into());
    }
    let new_document_protocol = has_new_document_protocol(&source_path) && has_new_document_protocol(target);
    let recovery_new_document_protocol = has_recovery_new_document_protocol(&source_path) && has_recovery_new_document_protocol(target);
    let new_documents_only_protocol = has_new_documents_only_protocol(&source_path) && has_new_documents_only_protocol(target);
    let session_rehearsal_protocol = image_advertises(&source_path, SESSION_REHEARSAL_PROTOCOL) && image_advertises(target, SESSION_REHEARSAL_PROTOCOL);
    let session_adoption_protocol = image_advertises(&source_path, SESSION_ADOPTION_PROTOCOL) && image_advertises(target, SESSION_ADOPTION_PROTOCOL);
    Ok(SignedSource {
        pid,
        created,
        sha256,
        target_sha256,
        recovery_launcher_version,
        new_document_protocol,
        recovery_new_document_protocol,
        new_documents_only_protocol,
        session_rehearsal_protocol,
        rehearsal_refusal_protocol: image_advertises(&source_path, REHEARSAL_REFUSAL_PROTOCOL) && image_advertises(target, REHEARSAL_REFUSAL_PROTOCOL),
        session_adoption_protocol,
    })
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
    open_writer_lease(root, create).map_err(problem)
}

fn open_writer_lease(root: &Path, create: bool) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(create)
        .truncate(false)
        .share_mode((co::FILE_SHARE::READ | co::FILE_SHARE::WRITE).raw())
        .custom_flags(co::FILE_FLAG::OPEN_REPARSE_POINT.raw())
        .open(root.join(TARGET_WRITER_NAME))?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() != 0 || meta.file_attributes() & co::FILE_ATTRIBUTE::REPARSE_POINT.raw() != 0 {
        return Err(io::Error::other("the update writer lease is not an ordinary empty file"));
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
            recovery_launcher_version: None,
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

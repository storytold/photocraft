//! Durable whole-session ownership data for the Windows desktop updater.
//! A baseline alone does not grant editing authority.

use std::ffi::OsStr;
use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;

use craft::platform::owner_only;
use craft_update::{
    Stop,
    http::sha256_file,
    self_update::{StagedWindowsChild, StagedWindowsPortable},
};

use photocraft_engine::handoff::{ReplayReport, ReplayStatus};
use photocraft_ui_egui::{MAX_SESSION_HANDOFF_BYTES, PreparedSessionHandoff, SessionHandoffVerification};
use serde::{Deserialize, Serialize};
use winsafe::{HPROCESS, co, guard::CloseHandleGuard};

use super::admission::{Publication, directory_name, path_exists, publish_bytes_once, publish_once, read_record, require_uncommitted};
use super::{
    Launch, Ready, bootstrap_frame, lower_hex, pinned_regular_file, problem, read_bootstrap,
    session_rehearsal::{Candidate, MAX_GENERATIONS},
};

const SCHEMA: u32 = 1;
const GRANT_NAME: &str = "session-writer-grant.json";
const RETIRED_NAME: &str = "session-writer-grant.closed.json";
const BASELINE_NAME: &str = "session-recovery-baseline.json";
const CURRENT_NAME: &str = "session-recovery-current";
const ACTIVATION_NAME: &str = "session-active-editor.json";
const PACKAGE_NAME: &str = "release.zip";
const MAX_PACKAGE_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const STAGE: u8 = b'S';
const COMMIT: u8 = b'C';
const ACTIVATE: u8 = b'A';

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Adoption {
    pub(super) launch_nonce: String,
    pub(super) generation: u64,
    pub(super) envelope_revision: String,
    pub(super) replay_revision: String,
    pub(super) operations: usize,
}

impl Adoption {
    pub(super) fn validate(&self, ready: &Ready) -> Result<(), String> {
        if self.launch_nonce != ready.launch.nonce
            || !(1..=MAX_GENERATIONS).contains(&self.generation)
            || !lower_hex(&self.envelope_revision)
            || !lower_hex(&self.replay_revision)
        {
            return Err("the session adoption differs from the authenticated update and replay".into());
        }
        Ok(())
    }

    pub(super) fn verification(&self) -> SessionHandoffVerification {
        SessionHandoffVerification {
            envelope_revision: self.envelope_revision.clone(),
            replay: ReplayReport {
                revision: self.replay_revision.clone(),
                completed_operations: self.operations,
                status: ReplayStatus::UnchangedUnderChecks,
                reason: None,
            },
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Baseline {
    pub(super) adoption: Adoption,
    bytes: usize,
    digest: String,
}

impl Baseline {
    /// Only the fenced target writes this immutable initial recovery snapshot.
    fn publish(directory: &Path, receiver: &Ready, adoption: Adoption, package: RetainedPackage, bytes: &[u8]) -> Result<Self, String> {
        adoption.validate(receiver)?;
        let baseline = Self { adoption, bytes: bytes.len(), digest: blake3::hash(bytes).to_hex().to_string() };
        baseline.validate_size()?;
        match publish_bytes_once(&directory.join(BASELINE_NAME), bytes)? {
            Publication::Published => {}
            Publication::Indeterminate(error) => return Err(error),
        }
        let grant = SessionGrant { schema: SCHEMA, receiver: receiver.clone(), launch_directory: directory_name(directory)?.into(), package, baseline };
        grant.validate(directory, receiver)?;
        let initial = RecoveryHead { schema: SCHEMA, grant_digest: grant.digest()?, location: RecoveryLocation::Baseline };
        match publish_once(&directory.join(CURRENT_NAME), &initial)? {
            Publication::Published => Ok(grant.baseline),
            Publication::Indeterminate(error) => Err(error),
        }
    }

    fn validate_size(&self) -> Result<(), String> {
        if !lower_hex(&self.digest) || !(1..=MAX_SESSION_HANDOFF_BYTES).contains(&self.bytes) {
            return Err("the target recovery baseline is invalid or exceeds the session bound".into());
        }
        Ok(())
    }

    fn payload(&self, directory: &Path) -> Result<RecoveryPayload, String> {
        self.validate_size()?;
        let file = pinned_regular_file(&directory.join(BASELINE_NAME))?;
        if file.metadata().map_err(problem)?.len() != self.bytes as u64 {
            return Err("the target recovery baseline has the wrong size".into());
        }
        Ok(RecoveryPayload { input: BufReader::new(file), bytes: self.bytes, digest: self.digest.clone() })
    }
}

/// An already bounded payload read through the pinned recovery file handle.
struct RecoveryPayload {
    input: BufReader<File>,
    bytes: usize,
    digest: String,
}

impl RecoveryPayload {
    fn scan(mut self, mut accept: impl FnMut(&[u8])) -> Result<(), String> {
        let invalid = "the current recovery checkpoint is incomplete or corrupt";
        let mut hasher = blake3::Hasher::new();
        let mut remaining = self.bytes;
        while remaining != 0 {
            let available = self.input.fill_buf().map_err(problem)?;
            if available.is_empty() {
                return Err(invalid.into());
            }
            let count = available.len().min(remaining);
            let chunk = &available[..count];
            hasher.update(chunk);
            accept(chunk);
            self.input.consume(count);
            remaining -= count;
        }
        if !self.input.fill_buf().map_err(problem)?.is_empty() || hasher.finalize().to_hex().as_str() != self.digest {
            return Err(invalid.into());
        }
        Ok(())
    }

    fn read(self) -> Result<Vec<u8>, String> {
        let mut bytes = Vec::with_capacity(self.bytes);
        self.scan(|chunk| bytes.extend_from_slice(chunk))?;
        Ok(bytes)
    }

    fn matches(self, mut expected: &[u8]) -> Result<bool, String> {
        if self.bytes != expected.len() {
            return Ok(false);
        }
        let mut identical = true;
        self.scan(|chunk| {
            let (next, rest) = expected.split_at(chunk.len());
            identical &= chunk == next;
            expected = rest;
        })?;
        Ok(identical)
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RecoveryHead {
    schema: u32,
    grant_digest: String,
    location: RecoveryLocation,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum RecoveryLocation {
    Baseline,
    Checkpoint { sequence: u64, bytes: usize, digest: String },
    Closed { sequence: u64 },
}

/// A live OS process bound to a confirmed activation of the committed grant.
pub(super) struct ActiveSessionTarget(CloseHandleGuard<HPROCESS>);

impl ActiveSessionTarget {
    /// Only called for a Ready frame already bound to a verified child and a
    /// successful activation or recovery reply on that child's private pipe.
    pub(super) fn from_ready(ready: &Ready, root: &Path) -> Result<Self, String> {
        let process = HPROCESS::OpenProcess(co::PROCESS::QUERY_LIMITED_INFORMATION | co::PROCESS::SYNCHRONIZE, false, ready.target_pid)
            .map_err(|error| error.to_string())?;
        if super::creation_time(&process)? != ready.target_created {
            return Err("the activated editor's process identity changed".into());
        }
        super::confirm_target_writer(root)?;
        let target = Self(process);
        if !target.is_running()? {
            return Err("the updated editor exited after restoring its editing session".into());
        }
        Ok(target)
    }

    pub(super) fn is_running(&self) -> Result<bool, String> {
        self.0.WaitForSingleObject(Some(0)).map(|status| status == co::WAIT::TIMEOUT).map_err(|error| error.to_string())
    }
}

pub(super) struct SessionRecovery {
    pub(super) grant: SessionGrant,
    pub(super) adoption_revision: String,
    pub(super) sequence: u64,
    pub(super) checkpoint: Option<Vec<u8>>,
}

#[derive(Clone, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RetainedPackage {
    directory: String,
    bytes: u64,
}

impl RetainedPackage {
    pub(super) fn from_stage(stage: &StagedWindowsPortable) -> Result<Self, String> {
        let package = Self { directory: directory_name(stage.directory())?.into(), bytes: stage.archive_bytes() };
        if stage.archive() != stage.directory().join(PACKAGE_NAME) {
            return Err("the verified package does not use the retained staging path".into());
        }
        Ok(package)
    }

    fn verify(&self, standby: &Path, digest: &str) -> Result<std::fs::File, String> {
        if !(1..=MAX_PACKAGE_BYTES).contains(&self.bytes)
            || !self.directory.strip_prefix(".preparing-").is_some_and(|suffix| !suffix.is_empty() && suffix.bytes().all(|byte| byte.is_ascii_alphanumeric()))
        {
            return Err("the retained update package has an invalid path or size".into());
        }
        let root = standby.parent().ok_or("the session decision has no private transaction directory")?;
        let directory = root.join(&self.directory);
        let user = owner_only::current_user_sid().map_err(problem)?;
        super::verify_private_directory(&directory, &user)?;
        let archive = directory.join(PACKAGE_NAME);
        let pin = pinned_regular_file(&archive)?;
        if pin.metadata().map_err(problem)?.len() != self.bytes || sha256_file(&archive)? != digest {
            return Err("the retained update package differs from the verified release".into());
        }
        Ok(pin)
    }
}

#[derive(Clone, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SessionGrant {
    schema: u32,
    receiver: Ready,
    launch_directory: String,
    package: RetainedPackage,
    pub(super) baseline: Baseline,
}

impl SessionGrant {
    /// Recheck the persisted target baseline before the source starts its
    /// final authority publication. This preparation has no ownership effect.
    pub(super) fn prepare(directory: &Path, receiver: &Ready, baseline: Baseline, package: RetainedPackage) -> Result<Self, String> {
        let grant = Self { schema: SCHEMA, receiver: receiver.clone(), launch_directory: directory_name(directory)?.into(), package, baseline };
        grant.validate(directory, receiver)?;
        grant.require_initial_recovery(directory)?;
        Ok(grant)
    }

    pub(super) fn digest(&self) -> Result<String, String> {
        Ok(blake3::hash(&bootstrap_frame(self)?).to_hex().to_string())
    }

    fn require_initial_recovery(&self, directory: &Path) -> Result<(), String> {
        let (sequence, payload) = self.current_payload(directory)?;
        if sequence != 0 {
            return Err("the target recovery has already advanced past the adoption baseline".into());
        }
        payload.ok_or("the target recovery baseline is missing")?.scan(|_| {})
    }

    /// Read only the current owner-bound recovery. It starts as a reference to
    /// the immutable baseline. After advancement it carries the complete newer
    /// snapshot and damage to that file must never send a restart back to A.
    pub(super) fn read_current(&self, directory: &Path) -> Result<(u64, Option<Vec<u8>>), String> {
        let (sequence, payload) = self.current_payload(directory)?;
        Ok((sequence, payload.map(RecoveryPayload::read).transpose()?))
    }

    fn current_payload(&self, directory: &Path) -> Result<(u64, Option<RecoveryPayload>), String> {
        let file = pinned_regular_file(&directory.join(CURRENT_NAME))?;
        let mut input = BufReader::new(file);
        match self.read_recovery_head(&mut input)?.location {
            RecoveryLocation::Baseline => {
                if !input.fill_buf().map_err(problem)?.is_empty() {
                    return Err("the initial recovery locator has trailing bytes".into());
                }
                Ok((0, Some(self.baseline.payload(directory)?)))
            }
            RecoveryLocation::Checkpoint { sequence, bytes, digest } => {
                Ok((sequence, Some(checkpoint_payload(input, sequence, bytes, digest)?)))
            }
            RecoveryLocation::Closed { sequence } => {
                Self::validate_closed_head(sequence, &mut input)?;
                Ok((sequence, None))
            }
        }
    }

    fn read_recovery_head(&self, input: &mut impl BufRead) -> Result<RecoveryHead, String> {
        let head: RecoveryHead = read_bootstrap(input)?;
        if head.schema != SCHEMA || head.grant_digest != self.digest()? {
            return Err("the current recovery belongs to a different session decision".into());
        }
        Ok(head)
    }

    fn validate_closed_head(sequence: u64, input: &mut impl BufRead) -> Result<(), String> {
        if sequence == 0 || !input.fill_buf().map_err(problem)?.is_empty() {
            return Err("the closed session recovery checkpoint is invalid".into());
        }
        Ok(())
    }

    fn has_clean_close(&self, directory: &Path) -> Result<bool, String> {
        let mut input = BufReader::new(pinned_regular_file(&directory.join(CURRENT_NAME))?);
        let RecoveryLocation::Closed { sequence } = self.read_recovery_head(&mut input)?.location else { return Ok(false) };
        Self::validate_closed_head(sequence, &mut input)?;
        Ok(true)
    }

    /// The receiving editor holds the OS writer lease and serializes its own
    /// recovery jobs. Compare the previous durable sequence before replacement.
    pub(super) fn advance_current(&self, directory: &Path, previous: u64, bytes: &[u8]) -> Result<u64, String> {
        self.require_durable_grant(directory)?;
        let sequence = previous.checked_add(1).ok_or("the recovery sequence is exhausted")?;
        let invalid = "the target recovery checkpoint is stale or exceeds the session bound";
        if !(1..=MAX_SESSION_HANDOFF_BYTES).contains(&bytes.len()) {
            return Err(invalid.into());
        }
        let (current, saved) = self.current_payload(directory)?;
        // A failed flush can follow a completed replacement. Retry those exact
        // bytes and synchronize them before acknowledging their sequence.
        if current == previous {
            if let Some(saved) = saved {
                saved.scan(|_| {})?;
            }
        } else if current != sequence || !saved.ok_or(invalid)?.matches(bytes)? {
            return Err(invalid.into());
        }
        let head = RecoveryHead {
            schema: SCHEMA,
            grant_digest: self.digest()?,
            location: RecoveryLocation::Checkpoint { sequence, bytes: bytes.len(), digest: blake3::hash(bytes).to_hex().to_string() },
        };
        let frame = bootstrap_frame(&head)?;
        photocraft_format::atomic::atomic_write_stream_no_follow(&directory.join(CURRENT_NAME), &mut |output| {
            output.write_all(&frame)?;
            output.write_all(bytes)
        })
        .map_err(problem)?;
        Ok(sequence)
    }

    /// Written only after the receiving UI acknowledges the committed session.
    pub(super) fn record_activation(&self, directory: &Path, ready: &Ready) -> Result<(), String> {
        self.require_active_pair(directory, ready)?;
        photocraft_format::atomic_write_no_follow(&directory.join(ACTIVATION_NAME), &bootstrap_frame(ready)?).map_err(problem)
    }

    /// A grant or a staged baseline cannot substitute for a receiver that became active.
    fn active_receipt(&self, directory: &Path) -> Result<Option<Ready>, String> {
        let path = directory.join(ACTIVATION_NAME);
        if !path_exists(&path)? {
            return Ok(None);
        }
        let ready = read_record(&path)?;
        self.require_active_pair(directory, &ready)?;
        Ok(Some(ready))
    }

    pub(super) fn live_activation(&self, directory: &Path) -> Result<Option<ActiveSessionTarget>, String> {
        let Some(ready) = self.active_receipt(directory)? else { return Ok(None) };
        let root = directory.parent().ok_or("the session decision has no private transaction directory")?;
        let Ok(process) = super::live_files::active_process(directory, &ready) else { return Ok(None) };
        super::confirm_target_writer(root)?;
        Ok(Some(ActiveSessionTarget(process)))
    }

    fn record_close(&self, directory: &Path, ready: &Ready) -> Result<(), String> {
        self.require_active_pair(directory, ready)?;
        let (current, payload) = self.current_payload(directory)?;
        let Some(payload) = payload else { return Ok(()) };
        payload.scan(|_| {})?;
        let sequence = current.checked_add(1).ok_or("the recovery sequence is exhausted")?;
        let head = RecoveryHead { schema: SCHEMA, grant_digest: self.digest()?, location: RecoveryLocation::Closed { sequence } };
        let data = bootstrap_frame(&head)?;
        photocraft_format::atomic::atomic_write_no_follow(&directory.join(CURRENT_NAME), &data).map_err(problem)
    }

    pub(super) fn require_active_pair(&self, directory: &Path, ready: &Ready) -> Result<(), String> {
        self.validate(directory, &self.receiver)?;
        self.require_durable_grant(directory)?;
        if ready.launch.recovery_grant.is_some() {
            self.verify_recovery_launch(&ready.launch)?;
        } else if ready != &self.receiver {
            return Err("the editor does not own the committed session".into());
        }
        Ok(())
    }

    /// Authorize the pinned current executable as a launcher or file broker.
    /// It never receives the profile or the target writer lease.
    fn recovery_launcher_version(&self, source: &Path, source_sha256: &str, directory: &Path) -> Result<Option<String>, String> {
        if self.permits_recovery_source(source_sha256) {
            return Ok(None);
        }
        let candidate = super::executable_version(source).ok_or("the installed PhotoCraft version could not be verified")?;
        let target = craft_update::parse_version(&self.receiver.launch.version).ok_or("the committed editor's version is invalid")?;
        if !super::later_stable_version(&candidate, &target)
            || !super::image_advertises(source, super::INSTALLED_RECOVERY_PROTOCOL)
            || !super::verified_installed_replacement(source, directory, &self.receiver)?
        {
            return Err("the saved editing session requires its original or a newer verified PhotoCraft launcher".into());
        }
        Ok(Some(candidate.to_string()))
    }

    pub(super) fn require_durable_grant(&self, directory: &Path) -> Result<(), String> {
        let root = directory.parent().ok_or("the session decision has no private transaction directory")?;
        let actual: Self = read_record(&root.join(GRANT_NAME))?;
        if &actual != self || directory_name(directory)? != self.launch_directory || path_exists(&root.join(super::admission::GRANT_NAME))? {
            return Err("the committed writer does not own this recovery checkpoint".into());
        }
        Ok(())
    }

    /// Authorize a new process of the same verified target after its launcher
    /// has acquired the target OS writer lease. Restart reads only the owner’s
    /// current recovery, including after a newer checkpoint has replaced it.
    pub(super) fn recover(directory: &Path, launch: &Launch) -> Result<SessionRecovery, String> {
        let root = directory.parent().ok_or("the session decision has no private transaction directory")?;
        let grant: Self = read_record(&root.join(GRANT_NAME))?;
        grant.validate(directory, &grant.receiver)?;
        grant.require_durable_grant(directory)?;
        grant.verify_recovery_launch(launch)?;
        let _archive = grant.package.verify(directory, &launch.package_sha256)?;
        let (sequence, checkpoint) = grant.read_current(directory)?;
        Ok(SessionRecovery { adoption_revision: grant.baseline.adoption.envelope_revision.clone(), grant, sequence, checkpoint })
    }

    fn permits_recovery_source(&self, source_sha256: &str) -> bool {
        let original = &self.receiver.launch;
        source_sha256 == original.source_sha256 || source_sha256 == original.target_sha256
    }

    // The live bootstrap verifies the parent image, signature and version
    // independently. A stored activation receipt retains that verified identity.
    fn matches_recovery_launcher(&self, launch: &Launch) -> bool {
        let known = self.permits_recovery_source(&launch.source_sha256);
        let Some(version) = launch.recovery_launcher_version.as_deref() else { return known };
        let Some(candidate) = craft_update::parse_version(version) else { return false };
        let Some(target) = craft_update::parse_version(&self.receiver.launch.version) else { return false };
        !known && lower_hex(&launch.source_sha256) && candidate.to_string() == version && super::later_stable_version(&candidate, &target)
    }

    fn verify_recovery_launch(&self, launch: &Launch) -> Result<(), String> {
        let original = &self.receiver.launch;
        if !lower_hex(&launch.nonce)
            || launch.nonce == original.nonce
            || launch.recovery_grant.as_deref() != Some(self.digest()?.as_str())
            || !self.matches_recovery_launcher(launch)
            || launch.target_sha256 != original.target_sha256
            || launch.package_sha256 != original.package_sha256
            || launch.version != original.version
        {
            return Err("the recovery launch does not match the committed publisher-verified session".into());
        }
        Ok(())
    }

    fn recovery_launch(
        &self,
        nonce: String,
        source_pid: u32,
        source_created: u64,
        source_sha256: String,
        recovery_launcher_version: Option<String>,
    ) -> Result<Launch, String> {
        let mut launch = self.receiver.launch.clone();
        launch.nonce = nonce;
        launch.source_pid = source_pid;
        launch.source_created = source_created;
        launch.source_sha256 = source_sha256;
        launch.recovery_grant = Some(self.digest()?);
        launch.recovery_launcher_version = recovery_launcher_version;
        self.verify_recovery_launch(&launch)?;
        Ok(launch)
    }

    fn validate(&self, directory: &Path, receiver: &Ready) -> Result<(), String> {
        let launch = &self.receiver.launch;
        let ids = [&launch.nonce, &launch.source_sha256, &launch.package_sha256, &launch.target_sha256];
        if self.schema != SCHEMA
            || &self.receiver != receiver
            || directory_name(directory)? != self.launch_directory
            || launch.recovery_grant.is_some()
            || launch.recovery_launcher_version.is_some()
            || !ids.into_iter().all(|value| lower_hex(value))
            || craft_update::parse_version(&launch.version).is_none_or(|version| !version.pre.is_empty())
            || launch.source_pid == 0
            || launch.source_pid == self.receiver.target_pid
            || self.receiver.target_pid == 0
            || launch.source_created == 0
            || self.receiver.target_created < launch.source_created
        {
            return Err("the session decision does not match the original verified process pair".into());
        }
        let prefix = format!(".standby-{}-", &launch.nonce[..32]);
        if !self.launch_directory.strip_prefix(&prefix).is_some_and(|suffix| !suffix.is_empty() && suffix.bytes().all(|byte| byte.is_ascii_alphanumeric())) {
            return Err("the session decision names a different standby directory".into());
        }
        self.baseline.adoption.validate(receiver)
    }

    /// The caller retains the source fence and native leases through any
    /// uncertain result. Both update modes share the same root admission guard.
    pub(super) fn publish(&self, directory: &Path, receiver: &Ready) -> Result<Publication, String> {
        self.validate(directory, receiver)?;
        let root = directory.parent().ok_or("the session decision has no private transaction directory")?;
        require_uncommitted(root)?;
        let _archive = self.package.verify(directory, &receiver.launch.package_sha256)?;
        self.require_initial_recovery(directory)?;
        publish_once(&root.join(GRANT_NAME), self)
    }

    /// Re-read the decision and baseline on B, with the original receiver
    /// writer lease held by the launcher. Neither a matching pipe reply nor a
    /// baseline by itself authorizes a target.
    pub(super) fn authorize(directory: &Path, receiver: &Ready, baseline: &Baseline) -> Result<Self, String> {
        let root = directory.parent().ok_or("the session decision has no private transaction directory")?;
        let grant: Self = read_record(&root.join(GRANT_NAME))?;
        grant.validate(directory, receiver)?;
        if &grant.baseline != baseline || path_exists(&root.join(super::admission::GRANT_NAME))? {
            return Err("the committed writer does not match the staged session baseline".into());
        }
        let _archive = grant.package.verify(directory, &receiver.launch.package_sha256)?;
        grant.require_initial_recovery(directory)?;
        Ok(grant)
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct StageRequest {
    adoption: Adoption,
    package: RetainedPackage,
}

/// Request attachment and baseline publication, while the source is fenced and
/// still owns the session. This exchange grants the standby no editing rights.
pub(super) fn request_stage(
    directory: &Path,
    receiver: &Ready,
    adoption: &Adoption,
    package: RetainedPackage,
    input: &mut impl BufRead,
    output: &mut impl Write,
) -> Result<SessionGrant, String> {
    adoption.validate(receiver)?;
    send_frame(STAGE, &StageRequest { adoption: adoption.clone(), package: package.clone() }, output)?;
    let baseline: Baseline = read_bootstrap(input)?;
    if &baseline.adoption != adoption {
        return Err("the baseline reply does not match the rehearsed session".into());
    }
    SessionGrant::prepare(directory, receiver, baseline, package)
}

/// Use only after the source has published the exact decision. The receipt
/// confirms the target read the grant. Activation is a separate operation.
pub(super) fn confirm_commit(grant: &SessionGrant, input: &mut impl BufRead, output: &mut impl Write) -> Result<(), String> {
    send_frame(COMMIT, &grant.baseline, output)?;
    let confirmed: Baseline = read_bootstrap(input)?;
    if confirmed != grant.baseline {
        return Err("the receiving editor did not confirm the committed decision".into());
    }
    Ok(())
}

fn send_frame(tag: u8, record: &impl Serialize, output: &mut impl Write) -> Result<(), String> {
    let frame = bootstrap_frame(record)?;
    output.write_all(&[tag]).and_then(|()| output.write_all(&frame)).and_then(|()| output.flush()).map_err(problem)
}

/// A legacy offer stays on the original pipe path without consuming its first byte.
pub(super) fn receive_stage(
    directory: &Path,
    receiver: &Ready,
    candidate: Option<Candidate>,
    input: &mut impl BufRead,
    output: &mut impl Write,
    stage: impl FnOnce(PreparedSessionHandoff, &Adoption) -> Result<Vec<u8>, String>,
) -> Result<Option<Baseline>, String> {
    if input.fill_buf().map_err(problem)?.first() != Some(&STAGE) {
        return Ok(None);
    }
    input.consume(1);
    let StageRequest { adoption: requested, package } = read_bootstrap(input)?;
    requested.validate(receiver)?;
    let candidate = candidate.ok_or("the update receiver has no successful session rehearsal")?;
    if requested != candidate.adoption || candidate.prepared.verification() != &requested.verification() {
        return Err("the staged session does not match the last verified rehearsal".into());
    }
    let _archive = package.verify(directory, &receiver.launch.package_sha256)?;
    let data = stage(candidate.prepared, &requested)?;
    let baseline = Baseline::publish(directory, receiver, requested, package, &data)?;
    output.write_all(&bootstrap_frame(&baseline)?).and_then(|()| output.flush()).map_err(problem)?;
    Ok(Some(baseline))
}

pub(super) fn receive_commit(
    directory: &Path,
    receiver: &Ready,
    baseline: &Baseline,
    input: &mut impl BufRead,
    output: &mut impl Write,
) -> Result<SessionGrant, String> {
    if input.fill_buf().map_err(problem)?.first() != Some(&COMMIT) {
        return Err("the source ended the update before confirming its writer decision".into());
    }
    input.consume(1);
    let announced: Baseline = read_bootstrap(input)?;
    if &announced != baseline {
        return Err("the source announced another session decision".into());
    }
    let grant = SessionGrant::authorize(directory, receiver, baseline)?;
    output.write_all(&bootstrap_frame(baseline)?).and_then(|()| output.flush()).map_err(problem)?;
    Ok(grant)
}

pub(super) fn request_activation(grant: &SessionGrant, input: &mut impl BufRead, output: &mut impl Write) -> Result<(), String> {
    let digest = grant.digest()?;
    send_frame(ACTIVATE, &digest, output)?;
    let active: String = read_bootstrap(input)?;
    if active != digest {
        return Err("the receiving editor did not acknowledge the activated writer".into());
    }
    Ok(())
}

pub(super) fn receive_activation(
    grant: &SessionGrant,
    input: &mut impl BufRead,
    output: &mut impl Write,
    activate: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    if input.fill_buf().map_err(problem)?.first() != Some(&ACTIVATE) {
        return Err("the source ended the update before activating the committed editor".into());
    }
    input.consume(1);
    let announced: String = read_bootstrap(input)?;
    if announced != grant.digest()? {
        return Err("the source requested activation of another writer decision".into());
    }
    activate()?;
    output.write_all(&bootstrap_frame(&announced)?).and_then(|()| output.flush()).map_err(problem)
}

/// Launch the exact target of an existing session decision. The source never
/// opens either editor profile. The target independently checks the signed pair,
/// takes the same writer lease, restores the current checkpoint and then replies.
pub(super) fn restart_committed(root: &Path, lease: &super::source_instance::SourceLease, paths: Vec<String>) -> Result<usize, String> {
    lease.require_update_root(root)?;
    restart_target(root, None, paths).map(|(opened, _)| opened)
}

/// The caller retains the exclusive source registration for the duration of the worker.
pub(super) fn restart_with_decision(root: &Path, expected: &SessionGrant) -> Result<ActiveSessionTarget, String> {
    restart_target(root, Some(expected), Vec::new()).map(|(_, target)| target)
}

fn restart_target(root: &Path, expected: Option<&SessionGrant>, paths: Vec<String>) -> Result<(usize, ActiveSessionTarget), String> {
    let user = owner_only::current_user_sid().map_err(problem)?;
    super::verify_private_directory(root, &user)?;
    let probe = super::writer_handle(root, false)?;
    probe.try_lock().map_err(|error| format!("PhotoCraft cannot take the updated editor's writer lease. If it is open, continue there. {error}"))?;

    let grant: SessionGrant = read_record(&root.join(GRANT_NAME))?;
    if expected.is_some_and(|expected| expected != &grant) {
        return Err("the durable decision changed before reopening the updated editor".into());
    }
    let directory = root.join(&grant.launch_directory);
    grant.validate(&directory, &grant.receiver)?;
    grant.require_durable_grant(&directory)?;
    super::verify_private_directory(&directory, &user)?;
    super::verify_private_directory(&directory.join("profile"), &user)?;

    let source = std::env::current_exe().map_err(problem)?;
    let _pin = pinned_regular_file(&source)?;
    let source_sha256 = sha256_file(&source)?;
    let recovery_launcher_version = grant.recovery_launcher_version(&source, &source_sha256, &directory)?;
    let launch = grant.recovery_launch(
        photocraft_automation::security::generate_token().map_err(|error| error.to_string())?,
        std::process::id(),
        super::creation_time(&winsafe::HPROCESS::GetCurrentProcess())?,
        source_sha256,
        recovery_launcher_version,
    )?;
    let _archive = grant.package.verify(&directory, &launch.package_sha256)?;
    let image = directory.join(format!("{}.exe", photocraft_ui_egui::UPDATE_APP.id));
    // The exact target must acquire this same OS lease before using the profile.
    drop(probe);
    let stop = Stop::default();
    let mut child = StagedWindowsChild::restart_isolated(root, &image, &launch.target_sha256, OsStr::new(super::SWITCH), &stop, |image| {
        super::verify_capability(image)?;
        if super::executable_version(image) != craft_update::parse_version(&launch.version) {
            return Err("the staged editor's executable version differs from the committed release".into());
        }
        if !super::image_advertises(image, super::SESSION_ADOPTION_PROTOCOL) {
            return Err("the committed editor cannot restore this editing-session format".into());
        }
        if launch.recovery_launcher_version.is_some() && !super::image_advertises(image, super::INSTALLED_RECOVERY_PROTOCOL) {
            return Err("the saved editor requires its original PhotoCraft version to launch recovery".into());
        }
        Ok(())
    })?;
    // A lost readiness receipt does not revoke the target's durable authority.
    child.retain_for_recovery();
    let (send, receive) = child.take_pipes().ok_or("the updated editor has no recovery startup pipes")?;
    let (ready, mut input, mut output) = super::await_ready(&mut child, &launch, BufReader::new(receive), send, &stop)?;
    let target = ActiveSessionTarget::from_ready(&ready, root)?;
    if paths.is_empty() {
        return Ok((0, target));
    }
    let binding = super::startup_files::Binding::from_recovery(&launch)?;
    let (send, result) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("photocraft-update-startup-files".into())
        .spawn(move || {
            let _ = send.send(super::startup_files::send(binding, paths, &mut input, &mut output));
        })
        .map_err(problem)?;
    let opened = result
        .recv_timeout(super::session_rehearsal::REPLAY_LIMIT)
        .map_err(|_| "PhotoCraft could not confirm that the updated editor received the requested files.".to_owned())??;
    Ok((opened, target))
}

pub(super) fn forward_to_live_target(root: &Path, files: &[String]) -> Result<Option<usize>, String> {
    let user = owner_only::current_user_sid().map_err(problem)?;
    super::verify_private_directory(root, &user)?;
    let probe = super::writer_handle(root, false)?;
    match probe.try_lock() {
        Ok(()) => return Ok(None),
        Err(std::fs::TryLockError::WouldBlock) => {}
        Err(std::fs::TryLockError::Error(error)) => return Err(problem(error)),
    }
    let grant: SessionGrant = read_record(&root.join(GRANT_NAME))?;
    let directory = root.join(&grant.launch_directory);
    grant.validate(&directory, &grant.receiver)?;
    grant.require_durable_grant(&directory)?;
    super::verify_private_directory(&directory, &user)?;
    let source = std::env::current_exe().map_err(problem)?;
    let _pin = pinned_regular_file(&source)?;
    grant.recovery_launcher_version(&source, &sha256_file(&source)?, &directory)?;
    super::live_files::forward(&directory, &grant, files)?;
    Ok(Some(files.len()))
}

/// Attest an ordinary close only from the active target's native close witness.
pub(super) fn record_native_close(directory: &Path, ready: &Ready) -> Result<(), String> {
    let root = directory.parent().ok_or("the update editor has no private transaction directory")?;
    let grant: SessionGrant = read_record(&root.join(GRANT_NAME))?;
    grant.record_close(directory, ready)
}

/// The caller holds the exclusive stable source and idle target writer leases.
pub(super) fn retire_superseded_close(root: &Path, user: &str, compatible: impl FnOnce(&Path, &Ready) -> Result<bool, String>) -> Result<(), String> {
    let grant: SessionGrant = read_record(&root.join(GRANT_NAME))?;
    let directory = root.join(&grant.launch_directory);
    grant.validate(&directory, &grant.receiver)?;
    grant.require_durable_grant(&directory)?;
    super::verify_private_directory(&directory, user)?;
    if grant.has_clean_close(&directory)? && compatible(&directory, &grant.receiver)? {
        super::source_checkpoint::Checkpoint::new(&directory, &grant.receiver, &grant.baseline.adoption)?.retire(&directory)?;
        super::admission::move_without_replace(&root.join(GRANT_NAME), &directory.join(RETIRED_NAME))?;
    }
    Ok(())
}

fn checkpoint_payload(input: BufReader<File>, sequence: u64, bytes: usize, digest: String) -> Result<RecoveryPayload, String> {
    if sequence == 0 || !(1..=MAX_SESSION_HANDOFF_BYTES).contains(&bytes) || !lower_hex(&digest) {
        return Err("the current recovery checkpoint metadata is invalid".into());
    }
    Ok(RecoveryPayload { input, bytes, digest })
}

/// Read the selected snapshot for detached copies without adopting the session. The newest
/// self-contained checkpoint carries its own digest. An initial baseline still needs its
/// independent digest from the matching grant. Never fall back to it after a damaged checkpoint.
pub(super) fn detached_checkpoint(root: &Path, directory: &Path) -> Result<Vec<u8>, String> {
    let user = owner_only::current_user_sid().map_err(problem)?;
    super::verify_private_directory(root, &user)?;
    super::verify_private_directory(directory, &user)?;
    let root = root.canonicalize().map_err(problem)?;
    let directory = directory.canonicalize().map_err(problem)?;
    if directory.parent() != Some(root.as_path()) {
        return Err("choose the update's private recovery folder".into());
    }

    let reader = super::writer_handle(&root, false)?;
    match reader.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => return Err("close the updated editor before recovering document copies".into()),
        Err(std::fs::TryLockError::Error(error)) => return Err(problem(error)),
    }
    let mut input = BufReader::new(pinned_regular_file(&directory.join(CURRENT_NAME))?);
    let head: RecoveryHead = read_bootstrap(&mut input)?;
    if head.schema != SCHEMA || !lower_hex(&head.grant_digest) {
        return Err("the current recovery checkpoint metadata is invalid".into());
    }
    match head.location {
        RecoveryLocation::Checkpoint { sequence, bytes, digest } => checkpoint_payload(input, sequence, bytes, digest)?.read(),
        RecoveryLocation::Baseline => {
            let grant: SessionGrant = read_record(&root.join(GRANT_NAME))?;
            if grant.digest()? != head.grant_digest || directory_name(&directory)? != grant.launch_directory {
                return Err("the recovery baseline cannot be verified against its original record".into());
            }
            grant.read_current(&directory)?.1.ok_or_else(|| "the recovery contains no document snapshot".into())
        }
        RecoveryLocation::Closed { .. } => Err("this editing session closed without a pending recovery snapshot".into()),
    }
}

/// The name alone keeps stale source and new receiver startup fenced. A
/// corrupt or partially readable decision cannot re-authorize either writer.
pub(super) fn pending(root: &Path) -> Result<bool, String> {
    path_exists(&root.join(GRANT_NAME))
}

#[cfg(test)]
pub(super) fn fixture_package(root: &Path, ready: &mut Ready) -> RetainedPackage {
    let directory = root.join(".preparing-fixture");
    let user = owner_only::current_user_sid().unwrap();
    owner_only::create_private_dir(&directory, &user).unwrap();
    let archive = directory.join(PACKAGE_NAME);
    let bytes = b"synthetic already verified ZIP fixture";
    std::fs::write(&archive, bytes).unwrap();
    ready.launch.package_sha256 = sha256_file(&archive).unwrap();
    RetainedPackage { directory: ".preparing-fixture".into(), bytes: bytes.len() as u64 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn ready() -> Ready {
        Ready {
            launch: Launch {
                nonce: "12".repeat(32),
                source_pid: 37,
                source_created: 42,
                source_sha256: "34".repeat(32),
                package_sha256: "56".repeat(32),
                target_sha256: "78".repeat(32),
                version: "0.23.2".into(),
                recovery_grant: None,
                recovery_launcher_version: None,
            },
            target_pid: 38,
            target_created: 43,
        }
    }

    fn standby(root: &Path, ready: &Ready) -> PathBuf {
        let directory = root.join(format!(".standby-{}-fixture", &ready.launch.nonce[..32]));
        let user = owner_only::current_user_sid().unwrap();
        owner_only::create_private_dir(&directory, &user).unwrap();
        directory
    }

    fn baseline(directory: &Path, ready: &Ready, package: &RetainedPackage) -> Baseline {
        let adoption = Adoption {
            launch_nonce: ready.launch.nonce.clone(),
            generation: 1,
            envelope_revision: "90".repeat(32),
            replay_revision: "9a".repeat(32),
            operations: 2,
        };
        Baseline::publish(directory, ready, adoption, package.clone(), b"synthetic recovery bytes").unwrap()
    }

    #[test]
    fn only_the_exact_durable_decision_authorizes_the_receiver() {
        let root = tempfile::tempdir().unwrap();
        let mut ready = ready();
        let package = fixture_package(root.path(), &mut ready);
        let directory = standby(root.path(), &ready);
        let baseline = baseline(&directory, &ready, &package);
        let grant = SessionGrant::prepare(&directory, &ready, baseline.clone(), package).unwrap();
        assert!(!pending(root.path()).unwrap());
        assert!(SessionGrant::authorize(&directory, &ready, &baseline).is_err());
        assert!(matches!(grant.publish(&directory, &ready), Ok(Publication::Published)));
        assert!(pending(root.path()).unwrap());
        assert!(require_uncommitted(root.path()).is_err());
        assert!(super::super::admission::SourceRecovery::load(root.path()).is_err());

        let mut other = ready.clone();
        other.target_created += 1;
        assert!(SessionGrant::authorize(&directory, &other, &baseline).is_err());
        let mut other_generation = baseline.clone();
        other_generation.adoption.generation += 1;
        assert!(SessionGrant::authorize(&directory, &ready, &other_generation).is_err());
        assert!(SessionGrant::authorize(&directory, &ready, &baseline).is_ok());
        assert!(grant.publish(&directory, &ready).is_err());

        std::fs::write(directory.join(BASELINE_NAME), b"different recovery bytes").unwrap();
        assert!(SessionGrant::authorize(&directory, &ready, &baseline).is_err());
        assert!(require_uncommitted(root.path()).is_err());
    }

    #[test]
    fn retirement_can_verify_the_exact_live_target_without_an_activation_reply() {
        use std::process::{Command, Stdio};
        use std::time::{Duration, Instant};

        const FIXTURE: &str = "PHOTOCRAFT_TEST_ACTIVATION_TARGET";
        if let Some(directory) = std::env::var_os(FIXTURE) {
            let directory = PathBuf::from(directory);
            let root = directory.parent().unwrap();
            let _writer = super::super::acquire_target_writer(root).unwrap();
            let mut input = std::io::stdin().lock();
            let mut signal = String::new();
            if input.read_line(&mut signal).unwrap() == 0 {
                return;
            }
            let grant: SessionGrant = read_record(&root.join(GRANT_NAME)).unwrap();
            assert_eq!(grant.receiver.target_pid, std::process::id());
            grant.record_activation(&directory, &grant.receiver).unwrap();
            assert_eq!(grant.advance_current(&directory, 0, b"later target edit").unwrap(), 1);
            signal.clear();
            let _ = input.read_line(&mut signal);
            return;
        }

        let root = tempfile::tempdir().unwrap();
        let mut ready = ready();
        let package = fixture_package(root.path(), &mut ready);
        let directory = standby(root.path(), &ready);
        let image = directory.join(format!("{}.exe", photocraft_ui_egui::UPDATE_APP.id));
        std::fs::copy(std::env::current_exe().unwrap(), &image).unwrap();
        ready.launch.target_sha256 = sha256_file(&image).unwrap();
        let mut child = Command::new(&image)
            .args(["--exact", "update_launch::session_adoption::tests::retirement_can_verify_the_exact_live_target_without_an_activation_reply"])
            .env(FIXTURE, &directory)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let mut signal = child.stdin.take().unwrap();
        ready.target_pid = child.id();
        let target = winsafe::HPROCESS::OpenProcess(winsafe::co::PROCESS::QUERY_LIMITED_INFORMATION, false, child.id()).unwrap();
        ready.target_created = super::super::creation_time(&target).unwrap();

        let baseline = baseline(&directory, &ready, &package);
        let grant = SessionGrant::prepare(&directory, &ready, baseline, package).unwrap();
        assert!(matches!(grant.publish(&directory, &ready), Ok(Publication::Published)));
        assert!(grant.live_activation(&directory).unwrap().is_none(), "publication alone cannot close the source");
        let mut wrong = ready.clone();
        wrong.target_created += 1;
        assert!(grant.record_activation(&directory, &wrong).is_err());
        assert!(grant.active_receipt(&directory).unwrap().is_none());

        signal.write_all(b"activate\n").unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        while !path_exists(&directory.join(ACTIVATION_NAME)).unwrap() {
            assert!(child.try_wait().unwrap().is_none() && Instant::now() < deadline, "the target never recorded activation");
            std::thread::sleep(Duration::from_millis(10));
        }
        let activation = grant.live_activation(&directory).unwrap().unwrap();
        let pipe_activation = ActiveSessionTarget::from_ready(&ready, root.path()).unwrap();
        assert!(ActiveSessionTarget::from_ready(&wrong, root.path()).is_err());
        assert!(activation.is_running().unwrap() && pipe_activation.is_running().unwrap());
        drop(signal);
        assert!(child.wait().unwrap().success());
        assert!(grant.active_receipt(&directory).unwrap().is_some());
        assert!(!activation.is_running().unwrap() && !pipe_activation.is_running().unwrap(), "the previous acknowledgement cannot retire A");
        assert!(grant.live_activation(&directory).unwrap().is_none(), "a stopped receiver is not a live activation");
        assert_eq!(grant.read_current(&directory).unwrap(), (1, Some(b"later target edit".to_vec())));
    }

    #[test]
    fn committed_target_recovery_advances_without_falling_back_to_the_baseline() {
        let root = tempfile::tempdir().unwrap();
        let mut ready = ready();
        let package = fixture_package(root.path(), &mut ready);
        let directory = standby(root.path(), &ready);
        let baseline = baseline(&directory, &ready, &package);
        let grant = SessionGrant::prepare(&directory, &ready, baseline.clone(), package).unwrap();
        assert_eq!(grant.read_current(&directory).unwrap(), (0, Some(b"synthetic recovery bytes".to_vec())));
        assert!(grant.advance_current(&directory, 0, b"later target state").is_err());
        assert!(matches!(grant.publish(&directory, &ready), Ok(Publication::Published)));
        assert_eq!(grant.advance_current(&directory, 0, b"later target state").unwrap(), 1);
        assert_eq!(grant.advance_current(&directory, 0, b"later target state").unwrap(), 1);
        assert!(grant.advance_current(&directory, 0, b"stale state").is_err());
        assert_eq!(grant.read_current(&directory).unwrap(), (1, Some(b"later target state".to_vec())));
        let mut restart = ready.launch.clone();
        restart.nonce = "a1".repeat(32);
        restart.source_pid += 2;
        restart.source_created += 10;
        assert!(SessionGrant::recover(&directory, &restart).is_err());
        assert!(grant.recovery_launch(restart.nonce.clone(), restart.source_pid, restart.source_created, "a2".repeat(32), None).is_err());
        restart = grant.recovery_launch(restart.nonce, restart.source_pid, restart.source_created, restart.source_sha256, None).unwrap();
        let mut original_nonce = restart.clone();
        original_nonce.nonce = ready.launch.nonce.clone();
        assert!(SessionGrant::recover(&directory, &original_nonce).is_err());
        let current = SessionGrant::recover(&directory, &restart).unwrap();
        assert_eq!(current.sequence, 1);
        assert_eq!(current.adoption_revision, baseline.adoption.envelope_revision);
        assert_eq!(current.checkpoint.as_deref(), Some(b"later target state".as_slice()));

        assert_installed_editors_recover_current(&directory, &ready, &grant, &restart, &current);

        let mut wrong_editor = restart.clone();
        wrong_editor.target_sha256 = "a2".repeat(32);
        assert!(SessionGrant::recover(&directory, &wrong_editor).is_err());
        let archive = root.path().join(&grant.package.directory).join(PACKAGE_NAME);
        let original = std::fs::read(&archive).unwrap();
        std::fs::write(&archive, vec![0; original.len()]).unwrap();
        assert!(SessionGrant::recover(&directory, &restart).err().unwrap().contains("retained update package differs"));
        std::fs::write(&archive, &original[..original.len() - 1]).unwrap();
        assert!(SessionGrant::recover(&directory, &restart).err().unwrap().contains("retained update package differs"));
        std::fs::write(&archive, original).unwrap();
        // The older baseline cannot become current even when the latest record fails.
        std::fs::write(directory.join(CURRENT_NAME), b"corrupt current record").unwrap();
        assert!(grant.read_current(&directory).is_err());
        assert!(SessionGrant::recover(&directory, &restart).is_err());
        assert!(grant.advance_current(&directory, 1, b"cannot skip corrupt state").is_err());
        assert_eq!(baseline.payload(&directory).unwrap().read().unwrap(), b"synthetic recovery bytes");
        assert!(require_uncommitted(root.path()).is_err());
    }

    fn assert_installed_editors_recover_current(directory: &Path, ready: &Ready, grant: &SessionGrant, restart: &Launch, current: &SessionRecovery) {
        // The normal installation may now be the exact target image. It
        // can recover the later checkpoint even after the old app is gone.
        let installed = grant.recovery_launch("a3".repeat(32), restart.source_pid, restart.source_created, ready.launch.target_sha256.clone(), None).unwrap();
        let installed_recovery = SessionGrant::recover(directory, &installed).unwrap();
        assert_eq!(installed_recovery.sequence, current.sequence);
        assert_eq!(installed_recovery.checkpoint, current.checkpoint);
        let original_frame = String::from_utf8(bootstrap_frame(&installed).unwrap()).unwrap();
        assert!(!original_frame.contains("recovery_launcher_version"));

        // A later installation can only broker recovery for the exact B
        // stored in this grant. The OS signature is verified before bootstrap.
        let newer = grant.recovery_launch("a4".repeat(32), restart.source_pid, restart.source_created, "a2".repeat(32), Some("0.23.3".into())).unwrap();
        let frame = bootstrap_frame(&newer).unwrap();
        let newer: Launch = read_bootstrap(&mut frame.as_slice()).unwrap();
        assert_eq!(newer.target_sha256, ready.launch.target_sha256);
        assert_eq!(newer.package_sha256, ready.launch.package_sha256);
        let recovered = SessionGrant::recover(directory, &newer).unwrap();
        assert_eq!(recovered.sequence, current.sequence);
        assert_eq!(recovered.checkpoint, current.checkpoint);

        for version in [None, Some("0.23.1".into()), Some("0.23.2".into()), Some("0.23.3-rc.1".into())] {
            let mut invalid = newer.clone();
            invalid.recovery_launcher_version = version;
            assert!(SessionGrant::recover(directory, &invalid).is_err());
        }
        let mut wrong_target = newer;
        wrong_target.target_sha256 = wrong_target.source_sha256.clone();
        assert!(SessionGrant::recover(directory, &wrong_target).is_err());
    }

    #[test]
    fn maximum_recovery_checkpoint_preserves_exact_retry_and_refuses_corrupt_input() {
        use std::io::{Seek, SeekFrom};

        let root = tempfile::tempdir().unwrap();
        let mut ready = ready();
        let package = fixture_package(root.path(), &mut ready);
        let directory = standby(root.path(), &ready);
        let baseline = baseline(&directory, &ready, &package);
        let grant = SessionGrant::prepare(&directory, &ready, baseline, package).unwrap();
        let _writer = super::super::acquire_target_writer(root.path()).unwrap();
        assert!(matches!(grant.publish(&directory, &ready), Ok(Publication::Published)));

        let mut bytes = vec![0x5a; MAX_SESSION_HANDOFF_BYTES];
        assert_eq!(grant.advance_current(&directory, 0, &bytes).unwrap(), 1);
        assert_eq!(grant.advance_current(&directory, 0, &bytes).unwrap(), 1);
        *bytes.last_mut().unwrap() = 0x91;
        assert!(grant.advance_current(&directory, 0, &bytes).unwrap_err().contains("stale"));
        drop(bytes);
        let (sequence, restored) = grant.read_current(&directory).unwrap();
        assert_eq!(sequence, 1);
        let restored = restored.unwrap();
        assert_eq!(restored.len(), MAX_SESSION_HANDOFF_BYTES);
        assert!(restored.iter().all(|&byte| byte == 0x5a));
        drop(restored);

        let current = directory.join(CURRENT_NAME);
        let mut file = std::fs::OpenOptions::new().write(true).open(&current).unwrap();
        let original_len = file.metadata().unwrap().len();
        file.seek(SeekFrom::End(0)).unwrap();
        file.write_all(b"x").unwrap();
        drop(file);
        assert!(grant.advance_current(&directory, 1, b"new state").unwrap_err().contains("corrupt"));
        assert_eq!(current.metadata().unwrap().len(), original_len + 1);

        let mut file = std::fs::OpenOptions::new().write(true).open(&current).unwrap();
        file.set_len(original_len).unwrap();
        file.seek(SeekFrom::End(-1)).unwrap();
        file.write_all(b"x").unwrap();
        drop(file);
        assert!(grant.record_close(&directory, &ready).unwrap_err().contains("corrupt"));
        assert_eq!(current.metadata().unwrap().len(), original_len);
    }

    #[test]
    fn clean_close_skips_old_tabs_and_the_next_editor_can_checkpoint_again() {
        let root = tempfile::tempdir().unwrap();
        let mut ready = ready();
        let package = fixture_package(root.path(), &mut ready);
        let directory = standby(root.path(), &ready);
        let baseline = baseline(&directory, &ready, &package);
        let grant = SessionGrant::prepare(&directory, &ready, baseline, package).unwrap();
        let _writer = super::super::acquire_target_writer(root.path()).unwrap();
        assert!(record_native_close(&directory, &ready).is_err());
        assert!(matches!(grant.publish(&directory, &ready), Ok(Publication::Published)));
        assert_eq!(grant.advance_current(&directory, 0, b"previously open fixture").unwrap(), 1);

        let mut other = ready.clone();
        other.target_created += 1;
        assert!(record_native_close(&directory, &other).is_err());
        record_native_close(&directory, &ready).unwrap();
        record_native_close(&directory, &ready).unwrap();
        let launch = grant.recovery_launch("a1".repeat(32), 49, 51, ready.launch.source_sha256.clone(), None).unwrap();
        let closed = SessionGrant::recover(&directory, &launch).unwrap();
        assert_eq!(closed.sequence, 2);
        assert_eq!(closed.checkpoint, None);
        assert!(grant.advance_current(&directory, 1, b"stale file").is_err());
        assert_eq!(grant.advance_current(&directory, closed.sequence, b"newly opened fixture").unwrap(), 3);
        assert_eq!(SessionGrant::recover(&directory, &launch).unwrap().checkpoint.as_deref(), Some(b"newly opened fixture".as_slice()));

        let user = owner_only::current_user_sid().unwrap();
        retire_superseded_close(root.path(), &user, |_, _| panic!("an interrupted checkpoint must stay with the exact target")).unwrap();
        assert!(pending(root.path()).unwrap());
        let reopened = Ready { launch, target_pid: 88, target_created: 90 };
        record_native_close(&directory, &reopened).unwrap();
        retire_superseded_close(root.path(), &user, |_, _| Ok(false)).unwrap();
        assert!(pending(root.path()).unwrap());
        retire_superseded_close(root.path(), &user, |target, original| {
            assert_eq!(target, directory);
            assert!(original == &ready);
            Ok(true)
        })
        .unwrap();
        assert!(!pending(root.path()).unwrap());
        let retired: SessionGrant = read_record(&directory.join(RETIRED_NAME)).unwrap();
        assert_eq!(retired.digest().unwrap(), grant.digest().unwrap());
        assert_eq!(retired.read_current(&directory).unwrap(), (4, None));
    }

    #[test]
    fn detached_checkpoint_recovers_current_bytes_without_the_grant_or_a_stale_fallback() {
        let scratch = tempfile::tempdir().unwrap();
        let user = owner_only::current_user_sid().unwrap();
        let root = scratch.path().join("private");
        owner_only::create_private_dir(&root, &user).unwrap();
        let directory = root.join("recovery");
        owner_only::create_private_dir(&directory, &user).unwrap();
        let writer = super::super::writer_handle(&root, true).unwrap();
        let decision = root.join(GRANT_NAME);
        std::fs::write(&decision, b"unreadable decision").unwrap();
        std::fs::write(directory.join(BASELINE_NAME), b"old baseline").unwrap();

        let payload = b"current checkpoint";
        let head = RecoveryHead {
            schema: SCHEMA,
            grant_digest: "b".repeat(64),
            location: RecoveryLocation::Checkpoint {
                sequence: 1,
                bytes: payload.len(),
                digest: blake3::hash(payload).to_hex().to_string(),
            },
        };
        let mut bytes = bootstrap_frame(&head).unwrap();
        bytes.extend_from_slice(payload);
        let current = directory.join(CURRENT_NAME);
        std::fs::write(&current, &bytes).unwrap();

        writer.try_lock().unwrap();
        assert!(detached_checkpoint(&root, &directory).is_err());
        drop(writer);
        assert_eq!(detached_checkpoint(&root, &directory).unwrap(), payload);
        assert_eq!(std::fs::read(&decision).unwrap(), b"unreadable decision");
        assert_eq!(std::fs::read(&current).unwrap(), bytes);
        let outside = scratch.path().join("outside");
        owner_only::create_private_dir(&outside, &user).unwrap();
        assert!(detached_checkpoint(&root, &outside).is_err());

        bytes.pop();
        std::fs::write(current, bytes).unwrap();
        assert!(detached_checkpoint(&root, &directory).is_err());
        assert_eq!(std::fs::read(directory.join(BASELINE_NAME)).unwrap(), b"old baseline");
    }

    #[test]
    fn occupied_legacy_grant_and_corrupt_session_grant_keep_startup_fenced() {
        let root = tempfile::tempdir().unwrap();
        let mut ready = ready();
        let package = fixture_package(root.path(), &mut ready);
        let directory = standby(root.path(), &ready);
        let baseline = baseline(&directory, &ready, &package);
        let grant = SessionGrant::prepare(&directory, &ready, baseline.clone(), package).unwrap();
        std::fs::write(root.path().join(super::super::admission::GRANT_NAME), b"legacy grant").unwrap();
        assert!(grant.publish(&directory, &ready).is_err());

        std::fs::write(root.path().join(GRANT_NAME), b"unreadable decision").unwrap();
        assert!(super::super::admission::SourceRecovery::pending(root.path()).unwrap());
        assert!(super::super::admission::SourceRecovery::load(root.path()).is_err());
        assert!(SessionGrant::authorize(&directory, &ready, &baseline).is_err());
    }
}

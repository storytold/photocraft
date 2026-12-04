//! Chronological completed operations, deliberately separate from Actions journal.
//! The trace admits a small pure-command slice; unknown/nested/IO work invalidates the
//! recording without interrupting the user's original operation in A.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Checkpoint, ObservationCache, bad};
use crate::jobs::{JobId, JobOutcome, Started};
use crate::{EngineError, Result, Session};

// Version 2 ignores the saved brush copy and default-only raster tiles in replay.
const VERSION: u32 = 2;
const RECOVERY_VERSION: u32 = 1;
const MAX_OPERATIONS: usize = 100_000;
const MAX_TRANSFER_BYTES: usize = 128 * 1024 * 1024;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum AutomaticRecording {
    #[default]
    Off,
    AwaitingBaseline,
    BaselineAttempted,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Operation {
    command: String,
    params: Value,
    document: photocraft_doc::DocId,
    before: String,
    after: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recording {
    baseline: Checkpoint,
    operations: Vec<Operation>,
    #[serde(skip)]
    pending: Option<Operation>,
    #[serde(skip)]
    depth: usize,
    #[serde(skip)]
    job: Option<JobId>,
    #[serde(skip)]
    observations: ObservationCache,
    unknown: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RecoverySnapshot<T> {
    version: u32,
    state: Checkpoint,
    recording: Option<T>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transfer {
    version: u32,
    source: String,
    target: String,
    revision: String,
    baseline: Checkpoint,
    operations: Vec<Operation>,
    continuation: Checkpoint,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ReplayStatus {
    UnchangedUnderChecks,
    Changed,
    Unknown,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplayReport {
    pub status: ReplayStatus,
    pub completed_operations: usize,
    pub reason: Option<String>,
    pub revision: String,
}

// This is the v1 supported operation/side-effect boundary, NOT a tool dependency
// map or behavioral proof. Every admitted call is still reexecuted and observed.
fn supported(id: &str, params: &Value) -> bool {
    match id {
        "paint.stroke" | "paint.pencil" => params.get("seed").is_some_and(Value::is_u64),
        "paint.bucket" | "select.lasso" | "edit.transform" | "layer.select" | "tools.setBrush" | "tools.setColors" | "edit.undo" | "edit.redo"
        | "edit.stepBackward" | "edit.stepForward" | "select.deselect" => true,
        _ => false,
    }
}

fn inspection(id: &str) -> bool {
    matches!(id, "command.list" | "document.inspect" | "session.list" | "jobs.list")
}

impl Session {
    /// A trusted desktop host can collect a trace before it has any update peer.
    pub fn enable_automatic_handoff_recording(&mut self) {
        if self.automatic_handoff_recording == AutomaticRecording::Off {
            self.automatic_handoff_recording = AutomaticRecording::AwaitingBaseline;
        }
    }

    /// Adopt the current chronology when a trusted peer arrives. Only a fresh
    /// baseline that has never failed admission may start recording here.
    pub fn use_handoff_recording(&mut self) -> Result<()> {
        if let Some(recording) = &self.handoff_recording {
            return match &recording.unknown {
                Some(reason) => Err(bad(format!("unknown trace: {reason}"))),
                None => Ok(()),
            };
        }
        if self.automatic_handoff_recording == AutomaticRecording::BaselineAttempted {
            return Err(bad("the first editing boundary could not be recorded"));
        }
        if self.automatic_handoff_recording == AutomaticRecording::AwaitingBaseline {
            self.automatic_handoff_recording = AutomaticRecording::BaselineAttempted;
        }
        self.begin_handoff_recording()
    }

    /// Dropping a peer does not discard the chronology from a still-live editor.
    pub fn release_handoff_recording(&mut self) {
        if self.automatic_handoff_recording == AutomaticRecording::Off {
            self.stop_handoff_recording();
        }
    }

    pub(crate) fn reset_automatic_recording_at_empty(&mut self) {
        if self.documents().is_empty() && self.automatic_handoff_recording != AutomaticRecording::Off {
            self.handoff_recording = None;
            self.automatic_handoff_recording = AutomaticRecording::AwaitingBaseline;
        }
    }

    /// Whether the finite recorder can still qualify this session. Unknown
    /// recordings never justify transfer and stop adding capture overhead.
    pub fn handoff_recording_active(&self) -> bool {
        self.handoff_recording.as_ref().is_some_and(|recording| recording.unknown.is_none())
    }

    pub fn handoff_needs_stroke_seed(&self) -> bool {
        self.handoff_recording_active() || (self.handoff_recording.is_none() && self.automatic_handoff_recording == AutomaticRecording::AwaitingBaseline)
    }

    /// Completed observations in the currently qualifying recording.
    pub fn handoff_recorded_operations(&self) -> Option<usize> {
        self.handoff_recording.as_ref().filter(|recording| recording.unknown.is_none()).map(|recording| recording.operations.len())
    }

    /// Opt-in prototype recording starts at a complete known baseline. No
    /// historical journal/snapshots are guessed into executable operations.
    pub fn begin_handoff_recording(&mut self) -> Result<()> {
        if self.handoff_recording.is_some() {
            return Err(bad("recording already active"));
        }
        if self.documents().iter().any(|state| state.revision != 1 || state.history.past_len() != 0 || state.history.can_redo()) {
            return Err(bad("recording needs a fresh created/imported baseline; prior live editing was not recorded"));
        }
        let baseline = self.handoff_checkpoint()?;
        self.handoff_recording =
            Some(Recording { baseline, operations: Vec::new(), pending: None, depth: 0, job: None, observations: Default::default(), unknown: None });
        Ok(())
    }

    pub fn stop_handoff_recording(&mut self) {
        self.handoff_recording = None;
    }

    pub(crate) fn handoff_before_operation(&mut self, id: &str, params: &Value) -> bool {
        // These existing inspection endpoints do not count as editing actions.
        // Any unrecorded semantic mutation is still caught by before/final state
        // reconciliation; recording mode admits no asynchronous background work.
        if inspection(id) {
            return false;
        }
        if self.automatic_handoff_recording == AutomaticRecording::AwaitingBaseline && self.handoff_recording.is_none() && !self.documents().is_empty() {
            if !supported(id, params) {
                self.automatic_handoff_recording = AutomaticRecording::BaselineAttempted;
                return false;
            }
            // A live renderer may already have offered the exact pixels for
            // this command. Keep that offer local to dispatch.
            let live_offer = self.live_commit.take();
            let _ = self.use_handoff_recording();
            self.live_commit = live_offer;
        }
        let Some(recording) = self.handoff_recording.as_mut() else { return false };
        recording.depth += 1;
        if recording.unknown.is_some() {
            return true;
        }
        if recording.depth != 1 {
            recording.unknown.get_or_insert_with(|| "nested or overlapping operations are unsupported in the handoff trace".into());
            return true;
        }
        if !supported(id, params) || recording.operations.len() >= MAX_OPERATIONS {
            recording.unknown.get_or_insert_with(|| format!("unsupported/unseeded/oversize recorded operation: {id}"));
            return true;
        }
        // The native offered pixels are an optimization of the seeded stroke,
        // not transferable session meaning. Preserve the offer for A's actual
        // dispatch, then compare that real result with B's separately rendered
        // command. Any discrepancy refuses the handoff.
        let live_offer = self.live_commit.take();
        let result = self.recorded_observation();
        self.live_commit = live_offer;
        let document = self.active().map(|state| state.doc.id);
        if let Some(recording) = self.handoff_recording.as_mut() {
            match (result, document) {
                (Ok(before), Some(document)) => {
                    recording.pending = Some(Operation { command: id.into(), params: params.clone(), document, before, after: String::new() })
                }
                (Err(error), _) => {
                    recording.unknown.get_or_insert_with(|| error.to_string());
                }
                _ => {
                    recording.unknown.get_or_insert_with(|| "operation has no document".into());
                }
            }
        }
        true
    }

    pub(crate) fn handoff_after_operation(&mut self, recorded: bool, error: Option<&dyn std::fmt::Display>) {
        if !recorded {
            return;
        }
        let Some(recording) = self.handoff_recording.as_mut() else { return };
        recording.depth = recording.depth.saturating_sub(1);
        if recording.depth != 0 {
            return;
        }
        if let Some(error) = error {
            recording.unknown.get_or_insert_with(|| format!("recorded call failed: {error}"));
        }
        if recording.unknown.is_some() {
            recording.pending = None;
            return;
        }
        let observed = self.recorded_observation();
        if let Some(recording) = self.handoff_recording.as_mut() {
            match (observed, recording.pending.take()) {
                (Ok(after), Some(mut operation)) => {
                    operation.after = after;
                    recording.operations.push(operation);
                }
                (Err(error), _) => {
                    recording.unknown.get_or_insert_with(|| error.to_string());
                }
                _ => {
                    recording.unknown.get_or_insert_with(|| "missing operation admission".into());
                }
            }
        }
    }

    pub(crate) fn handoff_after_start(&mut self, recorded: bool, started: &Result<Started>) {
        if recorded
            && let Ok(Started::Job(id)) = started
            && let Some(recording) = &mut self.handoff_recording
            && recording.depth == 1
            && recording.pending.is_some()
            && recording.unknown.is_none()
        {
            recording.job = Some(*id);
            return;
        }
        self.handoff_after_operation(recorded, started.as_ref().err().map(|error| error as &dyn std::fmt::Display));
    }

    pub(crate) fn handoff_finish_job(&mut self, id: JobId, outcome: &JobOutcome) {
        if self.handoff_recording.as_ref().and_then(|recording| recording.job) != Some(id) {
            return;
        }
        if let Some(recording) = &mut self.handoff_recording {
            recording.job = None;
        }
        let cancelled = EngineError::Cancelled;
        let error: Option<&dyn std::fmt::Display> = match outcome {
            JobOutcome::Done(_) => None,
            JobOutcome::Cancelled => Some(&cancelled),
            JobOutcome::Failed(reason) => Some(reason),
        };
        self.handoff_after_operation(true, error);
    }

    fn recorded_observation(&mut self) -> Result<String> {
        let recording = self.handoff_recording.as_mut().ok_or_else(|| bad("no active recording for observation"))?;
        let mut observations = std::mem::take(&mut recording.observations);
        let observed = self.cached_handoff_observation(&mut observations);
        if let Some(recording) = self.handoff_recording.as_mut() {
            recording.observations = observations;
        }
        observed
    }

    /// Bind source/target identities supplied by the trusted desktop coordinator.
    /// The core does not authenticate an arbitrary executable from these strings.
    pub fn export_handoff_transfer(&self, source: String, target: String) -> Result<Vec<u8>> {
        let recording = self.handoff_recording.as_ref().ok_or_else(|| bad("no complete operation recording"))?;
        if recording.depth != 0 || recording.pending.is_some() {
            return Err(bad("operation is still pending"));
        }
        if let Some(reason) = &recording.unknown {
            return Err(bad(format!("unknown trace: {reason}")));
        }
        let continuation = self.handoff_checkpoint()?;
        let expected =
            recording.operations.last().map(|operation| operation.after.clone()).map(Ok).unwrap_or_else(|| recording.baseline.observation_digest())?;
        if continuation.observation_digest()? != expected {
            return Err(bad("unrecorded session changes; reconcile before activation"));
        }
        let revision = blake3::hash(&continuation.encode()?).to_hex().to_string();
        let transfer = Transfer {
            version: VERSION,
            source,
            target,
            revision,
            baseline: recording.baseline.clone(),
            operations: recording.operations.clone(),
            continuation,
        };
        let bytes = serde_json::to_vec(&transfer).map_err(bad)?;
        if bytes.len() > MAX_TRANSFER_BYTES {
            return Err(bad("trace/transfer exceeds byte bound"));
        }
        Ok(bytes)
    }

    /// Capture recovery state from the current owner. Unlike a migration this
    /// also retains an unknown recording, so recovery cannot erase the reason
    /// a later build must refuse that chronology.
    pub fn export_handoff_recovery(&self) -> Result<Vec<u8>> {
        let recording = self.handoff_recording.as_ref();
        if recording.is_some_and(|recording| recording.depth != 0 || recording.pending.is_some()) {
            return Err(bad("recovery requires a completed operation boundary"));
        }
        let snapshot = RecoverySnapshot { version: RECOVERY_VERSION, state: self.handoff_checkpoint()?, recording };
        let bytes = serde_json::to_vec(&snapshot).map_err(bad)?;
        if bytes.len() > MAX_TRANSFER_BYTES {
            return Err(bad("recovery snapshot exceeds byte bound"));
        }
        Ok(bytes)
    }

    /// Restore the same owner's validated native state. The desktop coordinator
    /// must bind the bytes to the exact build and authorize the current writer.
    pub fn import_handoff_recovery(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_TRANSFER_BYTES {
            return Err(bad("recovery snapshot exceeds byte bound"));
        }
        let snapshot: RecoverySnapshot<Recording> = serde_json::from_slice(bytes).map_err(bad)?;
        if snapshot.version != RECOVERY_VERSION {
            return Err(bad("unsupported recovery snapshot"));
        }
        snapshot.state.validate_shape()?;
        if let Some(recording) = &snapshot.recording {
            recording.baseline.validate_shape()?;
            if recording.operations.len() > MAX_OPERATIONS || recording.operations.iter().any(|op| !supported(&op.command, &op.params)) {
                return Err(bad("invalid recovery recording"));
            }
        }
        let mut session = snapshot.state.restore()?;
        session.handoff_recording = snapshot.recording;
        Ok(session)
    }
}

impl Transfer {
    pub fn decode(bytes: &[u8], expected_source: &str, expected_target: &str) -> Result<Self> {
        if bytes.len() > MAX_TRANSFER_BYTES {
            return Err(bad("transfer exceeds byte bound"));
        }
        let transfer: Self = serde_json::from_slice(bytes).map_err(bad)?;
        if transfer.version != VERSION
            || transfer.source != expected_source
            || transfer.target != expected_target
            || transfer.operations.len() > MAX_OPERATIONS
            || blake3::hash(&transfer.continuation.encode()?).to_hex().as_str() != transfer.revision
        {
            return Err(bad("transfer identity/version/revision mismatch"));
        }
        // Validate both schemas before executing any candidate operation.
        Checkpoint::decode(&transfer.baseline.encode()?)?;
        Checkpoint::decode(&transfer.continuation.encode()?)?;
        Ok(transfer)
    }

    pub fn revision(&self) -> &str {
        &self.revision
    }

    /// Reexecute actual engine operations on disposable state, not A's recorded
    /// output. The continuation checkpoint is NOT edited by this rehearsal.
    pub fn verify(&self, mut cancelled: impl FnMut() -> bool) -> Result<ReplayReport> {
        let mut replay = self.baseline.restore()?;
        let mut observations = ObservationCache::default();
        let mut report = ReplayReport { status: ReplayStatus::UnchangedUnderChecks, completed_operations: 0, reason: None, revision: self.revision.clone() };
        for operation in &self.operations {
            if cancelled() {
                report.status = ReplayStatus::Cancelled;
                report.reason = Some("cancelled before activation".into());
                return Ok(report);
            }
            if !supported(&operation.command, &operation.params) {
                report.status = ReplayStatus::Unknown;
                report.reason = Some("unsupported or unseeded trace operation".into());
                return Ok(report);
            }
            let index =
                replay.documents().iter().position(|state| state.doc.id == operation.document).ok_or_else(|| bad("trace references missing document"))?;
            replay.set_active(index);
            if replay.cached_handoff_observation(&mut observations)? != operation.before {
                report.status = ReplayStatus::Unknown;
                report.reason = Some("unreplayed input/state context differs".into());
                return Ok(report);
            }
            if let Err(error) = replay.execute(&operation.command, operation.params.clone()) {
                report.status = ReplayStatus::Changed;
                report.reason = Some(error.to_string());
                return Ok(report);
            }
            if replay.cached_handoff_observation(&mut observations)? != operation.after {
                report.status = ReplayStatus::Changed;
                report.reason = Some(format!("observation differs after {}", operation.command));
                return Ok(report);
            }
            report.completed_operations += 1;
        }
        if cancelled() {
            report.status = ReplayStatus::Cancelled;
            report.reason = Some("cancelled before activation".into());
        } else if replay.handoff_checkpoint()?.observation_digest()? != self.continuation.observation_digest()? {
            report.status = ReplayStatus::Changed;
            report.reason = Some("replay does not match final continuation revision".into());
        }
        Ok(report)
    }

    /// A prepared session still has NO document-writer lease. Caller commits only
    /// while A is frozen at this exact revision and required UI checks also pass.
    pub fn prepare(&self, cancelled: impl FnMut() -> bool) -> Result<(Session, ReplayReport)> {
        let report = self.verify(cancelled)?;
        if report.status != ReplayStatus::UnchangedUnderChecks {
            return Err(bad(format!("candidate retained in A: {:?}: {:?}", report.status, report.reason)));
        }
        Ok((self.restore_source_checkpoint()?, report))
    }

    /// Reinstall the source's own recorded continuation after a precommit
    /// restart. Only a checked source owner may use this local recovery path.
    /// Compatibility/adoption in a target always requires `prepare`.
    pub fn restore_source_checkpoint(&self) -> Result<Session> {
        let mut prepared = self.continuation.restore()?;
        // Continue the verified chronology in B instead of silently starting a
        // new baseline at a history tip and omitting earlier used operations.
        prepared.handoff_recording = Some(Recording {
            baseline: self.baseline.clone(),
            operations: self.operations.clone(),
            pending: None,
            depth: 0,
            job: None,
            observations: Default::default(),
            unknown: None,
        });
        Ok(prepared)
    }
}

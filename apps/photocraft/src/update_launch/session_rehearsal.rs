//! Optional read-only session rehearsal on the authenticated startup pipe.
//! Requests name one immutable file in the owner-only standby directory.

use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use photocraft_engine::handoff::{ReplayReport, ReplayStatus};
use photocraft_ui_egui::{MAX_SESSION_HANDOFF_BYTES, PhotocraftApp, PreparedSessionHandoff, prepare_session_handoff};
use serde::{Deserialize, Serialize};

use super::admission::{Publication, publish_bytes_once};
use super::session_adoption::Adoption;
use super::{Ready, bootstrap_frame, lower_hex, pinned_regular_file, problem, read_bootstrap};

const REHEARSAL: u8 = b'R';
const MAX_REFUSAL_CHARACTERS: usize = 200;
pub(super) const MAX_GENERATIONS: u64 = 64;
pub(super) const REPLAY_LIMIT: Duration = Duration::from_secs(45);

#[derive(Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Request {
    launch_nonce: String,
    generation: u64,
    revision: String,
    bytes: usize,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    launch_nonce: String,
    generation: u64,
    revision: String,
    outcome: Outcome,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, tag = "status", rename_all = "snake_case")]
enum Outcome {
    Rehearsed {
        replay: ReplayReport,
    },
    Refused {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
}

pub(super) enum Reply {
    Prepared(Rehearsed),
    Refused(Option<String>),
}

/// The complete source capture and its expected count of actual replay operations.
pub(super) struct Checkpoint {
    request: Request,
    bytes: Vec<u8>,
    operations: usize,
}

impl Checkpoint {
    pub(super) fn capture(app: &PhotocraftApp, ready: &Ready, generation: u64) -> Result<Self, String> {
        let bytes = app.export_handoff_checkpoint(&ready.launch.source_sha256, &ready.launch.target_sha256)?;
        let operations = app.session.handoff_recorded_operations().ok_or("the session recording is no longer complete")?;
        Self::from_bytes(ready, generation, bytes, operations)
    }

    fn from_bytes(ready: &Ready, generation: u64, bytes: Vec<u8>, operations: usize) -> Result<Self, String> {
        let request = Request { launch_nonce: ready.launch.nonce.clone(), generation, revision: blake3::hash(&bytes).to_hex().to_string(), bytes: bytes.len() };
        request.verify(ready, generation)?;
        Ok(Self { request, bytes, operations })
    }
}

/// A matching receipt is evidence of rehearsal on the pinned target only.
#[derive(Debug, PartialEq)]
pub(super) struct Rehearsed {
    request: Request,
    replay: ReplayReport,
}

impl Rehearsed {
    pub(super) fn adoption(&self) -> Adoption {
        Adoption {
            launch_nonce: self.request.launch_nonce.clone(),
            generation: self.request.generation,
            envelope_revision: self.request.revision.clone(),
            replay_revision: self.replay.revision.clone(),
            operations: self.replay.completed_operations,
        }
    }

    /// Invoke at the source editor boundary before it freezes input and commits.
    /// A late UI-only change matters even when the recorded operation count is unchanged.
    pub(super) fn freeze_source(&self, ready: &Ready, generation: u64, app: &mut PhotocraftApp) -> Result<bool, String> {
        self.request.verify(ready, generation)?;
        app.freeze_handoff_source(&ready.launch.source_sha256, &ready.launch.target_sha256, &self.request.revision, self.replay.completed_operations)
    }
}

/// Publish the immutable generation before announcing it. The caller owns the
/// launcher and uses its actual child handle to bound this blocking exchange.
pub(super) fn send(
    ready: &Ready,
    generation: u64,
    directory: &Path,
    checkpoint: Checkpoint,
    input: &mut impl BufRead,
    output: &mut impl Write,
) -> Result<Reply, String> {
    let Checkpoint { request, bytes, operations } = checkpoint;
    request.verify(ready, generation)?;
    let mut frame = vec![REHEARSAL];
    frame.extend(bootstrap_frame(&request)?);
    match publish_bytes_once(&request.path(directory), &bytes)? {
        Publication::Published => {}
        Publication::Indeterminate(error) => return Err(error),
    }
    output.write_all(&frame).and_then(|()| output.flush()).map_err(problem)?;
    let reply: Receipt = read_bootstrap(input)?;
    if reply.launch_nonce != request.launch_nonce || reply.generation != request.generation || reply.revision != request.revision {
        return Err("the rehearsal reply does not match the published checkpoint".into());
    }
    match reply.outcome {
        Outcome::Refused { reason } => {
            let reason =
                reason.filter(|reason| !reason.trim().is_empty() && reason.chars().count() <= MAX_REFUSAL_CHARACTERS && !reason.chars().any(char::is_control));
            Ok(Reply::Refused(reason))
        }
        Outcome::Rehearsed { replay }
            if replay.status == ReplayStatus::UnchangedUnderChecks
                && replay.completed_operations == operations
                && replay.reason.is_none()
                && lower_hex(&replay.revision) =>
        {
            Ok(Reply::Prepared(Rehearsed { request, replay }))
        }
        Outcome::Rehearsed { .. } => Err("the rehearsal reply does not attest the complete operation recording".into()),
    }
}

pub(super) fn checkpoint_path(directory: &Path, generation: u64) -> PathBuf {
    directory.join(format!("session-rehearsal-{generation:016x}.json"))
}

impl Request {
    fn path(&self, directory: &Path) -> PathBuf {
        checkpoint_path(directory, self.generation)
    }

    fn verify(&self, ready: &Ready, expected_generation: u64) -> Result<(), String> {
        if self.launch_nonce != ready.launch.nonce
            || self.generation != expected_generation
            || !(1..=MAX_GENERATIONS).contains(&self.generation)
            || !lower_hex(&self.revision)
            || !(1..=MAX_SESSION_HANDOFF_BYTES).contains(&self.bytes)
        {
            return Err("the rehearsal request differs from the admitted update or exceeds its bounds".into());
        }
        Ok(())
    }

    fn read_payload(&self, directory: &Path) -> Result<Vec<u8>, String> {
        let file = pinned_regular_file(&self.path(directory))?;
        if file.metadata().map_err(problem)?.len() != self.bytes as u64 {
            return Err("the rehearsal checkpoint has the wrong size".into());
        }
        let mut bytes = Vec::with_capacity(self.bytes);
        file.take(self.bytes as u64 + 1).read_to_end(&mut bytes).map_err(problem)?;
        if bytes.len() != self.bytes || blake3::hash(&bytes).to_hex().as_str() != self.revision {
            return Err("the rehearsal checkpoint differs from the admitted revision".into());
        }
        Ok(bytes)
    }
}

pub(super) struct Candidate {
    pub(super) adoption: Adoption,
    pub(super) prepared: PreparedSessionHandoff,
}

/// Handle rehearsal generations before the regular file offer. The first byte
/// of that existing JSON frame is left unread for its original receiver.
pub(super) fn receive(
    ready: &Ready,
    directory: &Path,
    reports_refusals: bool,
    input: &mut impl BufRead,
    output: &mut impl Write,
) -> Result<Option<Candidate>, String> {
    let mut expected_generation = 1;
    let mut prepared = None;
    while input.fill_buf().map_err(problem)?.first() == Some(&REHEARSAL) {
        input.consume(1);
        let request: Request = read_bootstrap(input)?;
        request.verify(ready, expected_generation)?;
        expected_generation += 1;
        // A new attempt supersedes the preceding candidate, even if it refuses.
        drop(prepared.take());
        let deadline = Instant::now() + REPLAY_LIMIT;
        let rehearsed: Result<PreparedSessionHandoff, String> = (|| {
            let bytes = request.read_payload(directory)?;
            let candidate = prepare_session_handoff(&bytes, &ready.launch.source_sha256, &ready.launch.target_sha256, || Instant::now() >= deadline)?;
            if candidate.verification().envelope_revision != request.revision || Instant::now() >= deadline {
                return Err("the session verification did not finish for this exact checkpoint within the reply window".into());
            }
            Ok(candidate)
        })();
        let outcome = match rehearsed {
            Ok(candidate) => {
                let replay = candidate.verification().replay.clone();
                let adoption = Adoption {
                    launch_nonce: request.launch_nonce.clone(),
                    generation: request.generation,
                    envelope_revision: request.revision.clone(),
                    replay_revision: replay.revision.clone(),
                    operations: replay.completed_operations,
                };
                prepared = Some(Candidate { adoption, prepared: candidate });
                Outcome::Rehearsed { replay }
            }
            Err(reason) => {
                log::warn!("PhotoCraft session rehearsal refused: {reason}");
                // Old sources still get their original reason-free frame.
                let reason =
                    reports_refusals.then(|| reason.trim().chars().take(MAX_REFUSAL_CHARACTERS).map(|ch| if ch.is_control() { ' ' } else { ch }).collect());
                Outcome::Refused { reason }
            }
        };
        let receipt = Receipt { launch_nonce: request.launch_nonce, generation: request.generation, revision: request.revision, outcome };
        output.write_all(&bootstrap_frame(&receipt)?).and_then(|()| output.flush()).map_err(problem)?;
    }
    Ok(prepared)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update_launch::Launch;
    use std::io::{BufReader, Cursor, pipe};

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

    #[test]
    fn a_regular_offer_is_left_for_the_original_reader() {
        let original = b"{\"path\":\"file.pcraft\"}\n";
        let mut input = Cursor::new(original);
        let mut output = Vec::new();
        assert!(receive(&ready(), Path::new("."), false, &mut input, &mut output).unwrap().is_none());
        assert_eq!(input.position(), 0);
        assert!(output.is_empty());
    }

    #[test]
    fn skips_and_replayed_generations_are_rejected_before_reading_payloads() {
        let ready = ready();
        let request = Request { launch_nonce: ready.launch.nonce.clone(), generation: 2, revision: "90".repeat(32), bytes: 1 };
        assert!(request.verify(&ready, 1).is_err());
        assert!(request.verify(&ready, 2).is_ok());
        assert!(request.verify(&ready, 3).is_err());
    }

    #[test]
    fn published_generation_is_immutable_and_a_refusal_grants_nothing() {
        let ready = ready();
        let directory = tempfile::tempdir().unwrap();
        let checkpoint = Checkpoint::from_bytes(&ready, 1, b"first generation".to_vec(), 1).unwrap();
        let published = checkpoint.request.path(directory.path());
        let reason = "the updated editor refused the initial checkpoint".to_owned();
        let reply = Receipt {
            launch_nonce: ready.launch.nonce.clone(),
            generation: 1,
            revision: checkpoint.request.revision.clone(),
            outcome: Outcome::Refused { reason: Some(reason.clone()) },
        };
        let mut output = Vec::new();
        let received = send(&ready, 1, directory.path(), checkpoint, &mut Cursor::new(bootstrap_frame(&reply).unwrap()), &mut output).unwrap();
        assert!(matches!(received, Reply::Refused(Some(received)) if received == reason));
        assert_eq!(output.first(), Some(&REHEARSAL));

        let other = Checkpoint::from_bytes(&ready, 1, b"replacement".to_vec(), 1).unwrap();
        output.clear();
        assert!(send(&ready, 1, directory.path(), other, &mut Cursor::new(Vec::new()), &mut output).is_err());
        assert!(output.is_empty());
        assert_eq!(std::fs::read(published).unwrap(), b"first generation");
    }

    #[test]
    fn source_rejects_an_unbound_or_incomplete_reply() {
        for (stale_generation, operations) in [(true, 2), (false, 1)] {
            let ready = ready();
            let directory = tempfile::tempdir().unwrap();
            let checkpoint = Checkpoint::from_bytes(&ready, 1, b"the source generation".to_vec(), 2).unwrap();
            let reply = Receipt {
                launch_nonce: ready.launch.nonce.clone(),
                generation: if stale_generation { 2 } else { 1 },
                revision: checkpoint.request.revision.clone(),
                outcome: Outcome::Rehearsed {
                    replay: ReplayReport {
                        status: ReplayStatus::UnchangedUnderChecks,
                        completed_operations: operations,
                        reason: None,
                        revision: "42".repeat(32),
                    },
                },
            };
            let mut input = Cursor::new(bootstrap_frame(&reply).unwrap());
            assert!(send(&ready, 1, directory.path(), checkpoint, &mut input, &mut Vec::new()).is_err());
        }
    }

    #[test]
    fn actual_editor_replays_over_the_paired_exchange_and_a_late_ui_edit_invalidates_it() {
        use serde_json::json;
        let ready = ready();
        let fixture = tempfile::tempdir().unwrap();
        let mut harness = egui_kittest::Harness::builder().with_size(egui::vec2(1280.0, 800.0)).build_eframe(|cc| {
            let mut session = photocraft_engine::Session::new();
            session.execute("file.new", json!({"name":"Rehearsal fixture","width":16,"height":16,"background":"transparent"})).unwrap();
            PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
            PhotocraftApp::with_context(cc.egui_ctx.clone(), session, Default::default())
        });
        harness.run_steps(4);
        let app = harness.state_mut();
        app.session.enable_automatic_handoff_recording();
        app.session.execute("paint.bucket", json!({"x":2,"y":2,"color":"#a04340","antiAlias":false})).unwrap();
        app.session.execute("edit.undo", json!({})).unwrap();
        let checkpoint = Checkpoint::capture(app, &ready, 1).unwrap();

        let (target_read, mut source_write) = pipe().unwrap();
        let (source_read, mut target_write) = pipe().unwrap();
        let target_ready = ready.clone();
        let target_folder = fixture.path().to_path_buf();
        let target = std::thread::spawn(move || receive(&target_ready, &target_folder, true, &mut BufReader::new(target_read), &mut target_write));
        let receipt = send(&ready, 1, fixture.path(), checkpoint, &mut BufReader::new(source_read), &mut source_write).unwrap();
        drop(source_write);
        let prepared = target.join().unwrap().unwrap().expect("the target must retain the prepared session");
        let Reply::Prepared(receipt) = receipt else { panic!("actual bucket and undo replay must match") };
        assert_eq!(receipt.replay.completed_operations, 2);
        assert_eq!(prepared.prepared.verification().replay, receipt.replay);
        assert_eq!(prepared.prepared.verification().envelope_revision, receipt.request.revision);
        let old_zoom = app.ui.views[0].zoom;
        app.ui.views[0].zoom *= 2.0;
        assert!(!receipt.freeze_source(&ready, 1, app).unwrap());
        app.ui.views[0].zoom = old_zoom;

        assert!(receipt.freeze_source(&ready, 1, app).unwrap());
        assert!(app.run("edit.redo", json!({})).is_err());
        assert!(app.cancel_handoff_source_before_publication(&receipt.request.revision));
        app.session.execute("edit.redo", json!({})).unwrap();
        assert!(!receipt.freeze_source(&ready, 1, app).unwrap());
    }

    #[test]
    fn paired_editing_session_persists_the_target_baseline_before_one_writer_is_decided() {
        use crate::update_launch::{acquire_target_writer, session_adoption};
        use photocraft_ui_egui::Services;
        use photocraft_ui_egui::update_file_ownership::UpdateFileOwnership;
        use serde_json::json;
        use std::sync::mpsc;

        let mut ready = ready();
        let fixture = tempfile::tempdir().unwrap();
        let package = session_adoption::fixture_package(fixture.path(), &mut ready);
        let directory = fixture.path().join(format!(".standby-{}-fixture", &ready.launch.nonce[..32]));
        std::fs::create_dir(&directory).unwrap();
        let mut harness = egui_kittest::Harness::builder().with_size(egui::vec2(1280.0, 800.0)).build_eframe(|cc| {
            let mut session = photocraft_engine::Session::new();
            session.execute("file.new", json!({"name":"Transfer fixture","width":16,"height":16,"background":"transparent"})).unwrap();
            PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
            PhotocraftApp::with_context(cc.egui_ctx.clone(), session, Services::default())
        });
        harness.run_steps(4);
        let source = harness.state_mut();
        source.session.enable_automatic_handoff_recording();
        source.session.execute("paint.bucket", json!({"x":2,"y":2,"color":"#a04340","antiAlias":false})).unwrap();
        source.session.execute("edit.undo", json!({})).unwrap();

        let (target_read, mut source_write) = pipe().unwrap();
        let (source_read, mut target_write) = pipe().unwrap();
        let mut source_read = BufReader::new(source_read);
        let target_ready = ready.clone();
        let target_folder = directory.clone();
        let target_root = fixture.path().to_path_buf();
        let target = std::thread::spawn(move || {
            let _writer = acquire_target_writer(&target_root).unwrap();
            let owner = UpdateFileOwnership::new(&target_folder).unwrap();
            let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
            let (_file_sender, offers) = mpsc::sync_channel(1);
            app.wait_for_explicit_update(owner, offers).unwrap();

            let mut target_read = BufReader::new(target_read);
            let candidate = receive(&target_ready, &target_folder, true, &mut target_read, &mut target_write).unwrap();
            let baseline =
                session_adoption::receive_stage(&target_folder, &target_ready, candidate, &mut target_read, &mut target_write, |prepared, adoption| {
                    app.stage_prepared_session_handoff(prepared, &adoption.verification())?;
                    app.export_staged_session_recovery(&target_ready.launch.target_sha256)
                })
                .unwrap()
                .unwrap();
            let grant = session_adoption::receive_commit(&target_folder, &target_ready, &baseline, &mut target_read, &mut target_write).unwrap();
            assert!(app.session.active().unwrap().history.can_redo());
            assert!(app.run("edit.redo", json!({})).is_err(), "the verified grant alone is not an activation command");
            session_adoption::receive_activation(&grant, &mut target_read, &mut target_write, || {
                assert!(app.staged_session_handoff_revision().is_some());
                Ok(())
            })
            .unwrap();
        });

        let checkpoint = Checkpoint::capture(source, &ready, 1).unwrap();
        let Reply::Prepared(receipt) = send(&ready, 1, &directory, checkpoint, &mut source_read, &mut source_write).unwrap() else {
            panic!("the target must prepare the recorded session");
        };
        assert!(receipt.freeze_source(&ready, 1, source).unwrap());
        let adoption = receipt.adoption();
        let grant = session_adoption::request_stage(&directory, &ready, &adoption, package, &mut source_read, &mut source_write).unwrap();
        assert!(!session_adoption::pending(fixture.path()).unwrap());
        assert!(source.run("edit.redo", json!({})).is_err());

        source.begin_handoff_source_publication(&adoption.envelope_revision).unwrap();
        assert!(matches!(grant.publish(&directory, &ready), Ok(Publication::Published)));
        session_adoption::confirm_commit(&grant, &mut source_read, &mut source_write).unwrap();
        session_adoption::request_activation(&grant, &mut source_read, &mut source_write).unwrap();
        assert!(!source.cancel_handoff_source_before_publication(&adoption.envelope_revision));
        target.join().unwrap();
        assert!(session_adoption::pending(fixture.path()).unwrap());

        let (sequence, recovered) = grant.read_current(&directory).unwrap();
        assert_eq!(sequence, 0);
        let owner = UpdateFileOwnership::new(&directory).unwrap();
        let (_file_sender, offers) = mpsc::sync_channel(1);
        let mut restarted = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
        restarted.wait_for_explicit_update(owner, offers).unwrap();
        restarted.restore_staged_session_recovery(&recovered.unwrap(), &ready.launch.target_sha256, &adoption.envelope_revision).unwrap();
        assert!(restarted.session.active().unwrap().history.can_redo());
        assert!(restarted.run("edit.redo", json!({})).is_err());
    }

    #[test]
    fn mismatched_revision_refuses_without_consuming_the_next_offer() {
        let ready = ready();
        let folder = tempfile::tempdir().unwrap();
        let bytes = b"synthetic checkpoint";
        let request = Request { launch_nonce: ready.launch.nonce.clone(), generation: 1, revision: "90".repeat(32), bytes: bytes.len() };
        std::fs::write(request.path(folder.path()), bytes).unwrap();
        let mut input = vec![REHEARSAL];
        input.extend(bootstrap_frame(&request).unwrap());
        let request_end = input.len() as u64;
        input.extend(b"{}\n");
        for reports_refusals in [false, true] {
            let mut input = Cursor::new(input.as_slice());
            let mut output = Vec::new();
            assert!(receive(&ready, folder.path(), reports_refusals, &mut input, &mut output).unwrap().is_none());
            assert_eq!(input.position(), request_end);
            let response: serde_json::Value = serde_json::from_slice(&output).unwrap();
            assert_eq!(response["outcome"]["status"], "refused");
            assert_eq!(response["revision"], request.revision);
            assert_eq!(
                response["outcome"].get("reason").and_then(serde_json::Value::as_str),
                reports_refusals.then_some("the rehearsal checkpoint differs from the admitted revision")
            );
        }
    }
}

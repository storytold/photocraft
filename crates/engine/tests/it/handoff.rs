//! Bounded replay and refusal cases through PhotoCraft's installed engine commands.

use photocraft_engine::handoff::{ReplayStatus, Transfer};
use photocraft_engine::{CoreSession, EngineError, Result, Session};
use serde_json::{Value, json};

const SOURCE: &str = "native-fixture-source-a";
const TARGET: &str = "native-fixture-candidate-b";
const COMMAND_COUNT: usize = 20;

fn fail(message: impl std::fmt::Display) -> EngineError {
    EngineError::Other(format!("native handoff fixture: {message}"))
}

fn require(condition: bool, message: &str) -> Result<()> {
    if condition { Ok(()) } else { Err(fail(message)) }
}

struct NativeBaseline {
    session: Session,
    bottom: photocraft_doc::LayerId,
    top: photocraft_doc::LayerId,
}

/// Preparation happens in a separate scratch session. Only its saved native document is
/// admitted into the fresh measured session: no preparation journal/history is reclassified
/// as recorded tool work, and no purge/clear operation hides unrecorded live history.
fn native_baseline() -> Result<NativeBaseline> {
    let mut preparation = Session::new();
    preparation.execute("file.new", json!({"name":"Synthetic handoff fixture","width":64,"height":48,"depth":8,"mode":"rgb","background":"transparent"}))?;
    preparation.execute("paint.bucket", json!({"x":0,"y":0,"color":"#203040","antiAlias":false}))?;
    preparation.execute("layer.new.layer", json!({"name":"Synthetic upper raster"}))?;
    preparation.execute("paint.stroke", json!({"points":[[10,14],[24,16],[38,20]],"size":12,"color":"#805030","seed":4001}))?;
    let prepared = preparation.active().ok_or_else(|| fail("missing prepared native input"))?;
    let bytes = photocraft_format::save_to_bytes(&prepared.doc, &Default::default()).map_err(fail)?;
    let options = photocraft_format::LoadOptions { preserve_ids: true, ..Default::default() };
    let document = photocraft_format::load_from_bytes_with(&bytes, &options).map_err(fail)?;
    require(&document == prepared.doc.as_ref(), "synthetic native input did not reopen losslessly")?;
    let mut session = Session::new();
    session.add_document(document, None);
    let state = session.active().ok_or_else(|| fail("native input was not admitted"))?;
    let top = state
        .doc
        .layers
        .iter()
        .find(|layer| layer.name == "Synthetic upper raster")
        .map(|layer| layer.id)
        .ok_or_else(|| fail("missing admitted upper raster layer"))?;
    let bottom = state.doc.layers.iter().find(|layer| layer.id != top).map(|layer| layer.id).ok_or_else(|| fail("missing admitted lower raster layer"))?;
    require(state.active_layer == Some(top), "native input did not target its top raster layer")?;
    require(!state.history.can_undo() && !state.history.can_redo() && session.journal.is_empty(), "native input retained preparation history")?;
    Ok(NativeBaseline { session, bottom, top })
}

/// Layers and their IDs exist before recording. Replay performs no layer allocation.
fn recorded_fixture() -> Result<Session> {
    let NativeBaseline { mut session, bottom, top, .. } = native_baseline()?;
    session.begin_handoff_recording()?;
    // These are twenty completed engine commands. Pointer points are samples within a stroke,
    // never separate actions. The five tool behaviours are Brush, Bucket, Lasso, Transform,
    // and Eraser (the native erase option on paint.stroke).
    let commands = [
        ("tools.setBrush", json!({"size":9,"hardness":0.8,"smoothing":{"amount":0.0}})),
        ("tools.setColors", json!({"foreground":"#cc6030","background":"#e0d0c0"})),
        ("paint.stroke", json!({"points":[[8,10,0.5],[17,13,0.8],[30,18,1.0]],"seed":5001})),
        ("layer.select", json!({"layer":bottom.0})),
        ("paint.bucket", json!({"x":2,"y":2,"color":"#304050","antiAlias":false})),
        ("layer.select", json!({"layer":top.0})),
        ("select.lasso", json!({"points":[[6,6],[39,7],[42,28],[6,29]],"antiAlias":false})),
        ("edit.transform", json!({"matrix":[1,0,0,1,2,1],"interpolation":"nearest"})),
        ("select.deselect", json!({})),
        ("tools.setBrush", json!({"size":5,"opacity":0.65})),
        ("paint.stroke", json!({"points":[[14,13],[23,18],[32,20]],"erase":true,"seed":5002})),
        ("tools.setColors", json!({"foreground":"#4080b0"})),
        ("paint.stroke", json!({"points":[[16,30],[28,32],[43,34]],"erase":false,"seed":5003})),
        ("edit.undo", json!({})),
        ("edit.redo", json!({})),
        ("edit.undo", json!({})),
        // This committed edit abandons the preceding stroke's redo branch.
        ("paint.bucket", json!({"x":58,"y":40,"color":"#508040","antiAlias":false})),
        ("select.lasso", json!({"points":[[10,8],[46,8],[46,36],[10,36]],"antiAlias":false})),
        ("select.deselect", json!({})),
        // Leave a live redo cursor at export, rather than only testing a history tip.
        ("edit.undo", json!({})),
    ];
    require(commands.len() == COMMAND_COUNT, "fixture command count differs")?;
    for (command, params) in commands {
        session.execute(command, params).map_err(|error| fail(format!("{command}: {error}")))?;
    }
    require(session.active().is_some_and(|state| state.history.can_redo()), "fixture did not retain its redo branch")?;
    Ok(session)
}

/// Compare semantic native documents and the full session fields without depending on ZIP
/// generator/compression bytes. This reads A without running additional recorded commands.
fn session_snapshot(session: &CoreSession) -> Result<Value> {
    let mut value: Value = serde_json::from_slice(&session.export_handoff()?).map_err(fail)?;
    let documents = value.get_mut("documents").and_then(Value::as_array_mut).ok_or_else(|| fail("missing native document table"))?;
    for document in documents {
        *document = document.get("semantic").cloned().ok_or_else(|| fail("missing native semantic hash"))?;
    }
    Ok(value)
}

/// Run only after recording stopped or on isolated B. No save/open command is admitted into
/// the replay trace. Native .pcraft bytes are saved and reopened in memory with IDs preserved.
fn native_roundtrip(session: &CoreSession) -> Result<usize> {
    let state = session.active().ok_or_else(|| fail("no active document for native roundtrip"))?;
    let bytes = photocraft_format::save_to_bytes(&state.doc, &Default::default()).map_err(fail)?;
    let options = photocraft_format::LoadOptions { preserve_ids: true, ..Default::default() };
    let reopened = photocraft_format::load_from_bytes_with(&bytes, &options).map_err(fail)?;
    require(&reopened == state.doc.as_ref(), "native save/reopen changed document state or pixels")?;
    Ok(bytes.len())
}

/// Record and replay a completed five-tool editing sequence on isolated engine state.
fn run_probe() -> Result<Value> {
    let mut original = recorded_fixture()?;
    let before = session_snapshot(&original)?;
    let transfer_bytes = original.export_handoff_transfer(SOURCE.into(), TARGET.into())?;
    original.stop_handoff_recording();
    let transfer = Transfer::decode(&transfer_bytes, SOURCE, TARGET)?;
    // prepare performs the real disposable replay once, then restores the continuation.
    let (candidate, report) = transfer.prepare(|| false)?;
    require(report.status == ReplayStatus::UnchangedUnderChecks, &format!("replay returned {:?}: {:?}", report.status, report.reason))?;
    require(report.completed_operations == COMMAND_COUNT, "replay did not execute all committed commands")?;
    require(session_snapshot(&original)? == before, "verification changed original A")?;
    require(session_snapshot(&candidate)? == before, "prepared continuation differs from original session")?;
    let original_native_bytes = native_roundtrip(&original)?;
    let candidate_native_bytes = native_roundtrip(&candidate)?;
    Ok(json!({
        "evidence":"native engine same-build fixture; not shipped desktop activation",
        "baseline":"fresh session opened from original synthetic native document input; empty history and journal",
        "tools":["Brush","Eraser","Lasso","Transform","Paint Bucket"],
        "completed_commands":report.completed_operations,
        "pointer_samples_are_commands":false,
        "status":report.status,
        "original_unchanged":true,
        "continuation_matches":true,
        "redo_cursor_preserved":candidate.active().is_some_and(|state| state.history.can_redo()),
        "native_save_reopen":{"original_bytes":original_native_bytes,"candidate_bytes":candidate_native_bytes,"lossless":true},
        "transfer_bytes":transfer_bytes.len()
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nonfresh_live_history_is_refused_as_a_known_baseline() {
        let mut session = Session::new();
        session.execute("file.new", json!({"width":8,"height":8})).unwrap();
        session.execute("paint.stroke", json!({"points":[[2,2],[5,5]],"size":3,"seed":8101})).unwrap();
        assert!(session.active().unwrap().history.can_undo());
        let before = session_snapshot(&session).unwrap();
        assert!(session.begin_handoff_recording().is_err());
        assert_eq!(session_snapshot(&session).unwrap(), before);
    }

    #[test]
    fn first_five_tools_replay_and_native_roundtrip_are_unchanged() {
        let report = run_probe().unwrap();
        assert_eq!(report["status"], "unchangedUnderChecks");
        assert_eq!(report["completed_commands"], COMMAND_COUNT);
        assert_eq!(report["native_save_reopen"]["lossless"], true);
    }

    #[test]
    fn prepared_receiver_keeps_original_chronology_for_its_next_handoff() {
        let mut original = recorded_fixture().unwrap();
        let original_before = session_snapshot(&original).unwrap();
        let first = original.export_handoff_transfer(SOURCE.into(), TARGET.into()).unwrap();
        original.stop_handoff_recording();
        let transfer = Transfer::decode(&first, SOURCE, TARGET).unwrap();
        let (prepared, first_report) = transfer.prepare(|| false).unwrap();
        assert_eq!(first_report.completed_operations, COMMAND_COUNT);
        let mut receiver = Session::new();
        receiver.install_prepared_handoff(prepared).unwrap();
        receiver.execute("paint.stroke", json!({"points":[[18,14],[27,18]],"size":4,"color":"#7020a0","seed":8201})).unwrap();
        let receiver_before = session_snapshot(&receiver).unwrap();
        let third_identity = "native-fixture-candidate-c";
        let second = receiver.export_handoff_transfer(TARGET.into(), third_identity.into()).unwrap();
        receiver.stop_handoff_recording();
        let second = Transfer::decode(&second, TARGET, third_identity).unwrap();
        let (third, second_report) = second.prepare(|| false).unwrap();
        assert_eq!(second_report.status, ReplayStatus::UnchangedUnderChecks);
        assert_eq!(
            second_report.completed_operations,
            COMMAND_COUNT + 1,
            "B must retain the original twenty operations, not create a new history-tip baseline"
        );
        assert_eq!(session_snapshot(&third).unwrap(), receiver_before);
        assert_eq!(session_snapshot(&receiver).unwrap(), receiver_before);
        assert_eq!(session_snapshot(&original).unwrap(), original_before);
    }

    #[test]
    fn whole_session_restore_keeps_redo_cursor_and_accepts_a_new_branch() {
        let mut original = recorded_fixture().unwrap();
        let checkpoint = original.export_handoff().unwrap();
        original.stop_handoff_recording();
        let mut restored = CoreSession::import_handoff(&checkpoint).unwrap();
        assert_eq!(session_snapshot(&restored).unwrap(), session_snapshot(&original).unwrap());
        assert!(restored.active().unwrap().history.can_redo());
        assert_eq!(restored.active().unwrap().history.past_len(), original.active().unwrap().history.past_len());
        assert_eq!(restored.active().unwrap().history.redo_labels().collect::<Vec<_>>(), original.active().unwrap().history.redo_labels().collect::<Vec<_>>());
        for session in [&mut *original, &mut restored] {
            session.execute("edit.redo", json!({})).unwrap();
        }
        assert_eq!(original.active().unwrap().doc, restored.active().unwrap().doc);
        assert!(!restored.active().unwrap().history.can_redo());
        for session in [&mut *original, &mut restored] {
            session.execute("edit.undo", json!({})).unwrap();
            session.execute("paint.stroke", json!({"points":[[20,15],[25,18]],"color":"#a02080","seed":7001})).unwrap();
        }
        assert!(!restored.active().unwrap().history.can_redo(), "a new edit must discard the abandoned redo branch");
        assert_eq!(session_snapshot(&restored).unwrap(), session_snapshot(&original).unwrap());
        native_roundtrip(&restored).unwrap();
    }

    #[test]
    fn altered_expected_observation_cannot_activate_and_original_is_retained() {
        let mut original = recorded_fixture().unwrap();
        let before = session_snapshot(&original).unwrap();
        let bytes = original.export_handoff_transfer(SOURCE.into(), TARGET.into()).unwrap();
        original.stop_handoff_recording();
        let mut packet: Value = serde_json::from_slice(&bytes).unwrap();
        // Faithful mismatch injection changes only an expected observation in the private
        // fixture packet; no executable, production operation, or original document is altered.
        packet["operations"][2]["after"] = json!("0000000000000000000000000000000000000000000000000000000000000000");
        let altered = serde_json::to_vec(&packet).unwrap();
        let transfer = Transfer::decode(&altered, SOURCE, TARGET).unwrap();
        let report = transfer.verify(|| false).unwrap();
        assert_eq!(report.status, ReplayStatus::Changed);
        assert!(report.completed_operations < COMMAND_COUNT);
        assert!(transfer.prepare(|| false).is_err());
        assert_eq!(session_snapshot(&original).unwrap(), before);
    }

    #[test]
    fn cancellation_identity_and_import_failure_keep_original_untouched() {
        let mut original = recorded_fixture().unwrap();
        let before = session_snapshot(&original).unwrap();
        let bytes = original.export_handoff_transfer(SOURCE.into(), TARGET.into()).unwrap();
        original.stop_handoff_recording();
        assert!(Transfer::decode(&bytes, "unexpected source", TARGET).is_err());
        let transfer = Transfer::decode(&bytes, SOURCE, TARGET).unwrap();
        let mut polls = 0;
        let report = transfer
            .verify(|| {
                polls += 1;
                polls > 2
            })
            .unwrap();
        assert_eq!(report.status, ReplayStatus::Cancelled);
        assert_eq!(report.completed_operations, 2, "cancel after exercising disposable replay state");
        assert!(transfer.prepare(|| true).is_err());
        let mut checkpoint: Value = serde_json::from_slice(&original.export_handoff().unwrap()).unwrap();
        checkpoint["version"] = json!(u32::MAX);
        let invalid = serde_json::to_vec(&checkpoint).unwrap();
        assert!(CoreSession::import_handoff(&invalid).is_err());
        assert!(original.install_handoff(&invalid).is_err());
        assert_eq!(session_snapshot(&original).unwrap(), before);
    }

    #[test]
    fn unrecorded_tool_mutation_and_unsupported_io_cannot_pass() {
        let mut unrecorded = recorded_fixture().unwrap();
        unrecorded.tools.foreground = [0.2, 0.4, 0.6, 1.0];
        assert!(unrecorded.export_handoff_transfer(SOURCE.into(), TARGET.into()).is_err());

        let mut unsupported = recorded_fixture().unwrap();
        let before = session_snapshot(&unsupported).unwrap();
        // Missing parameters reject before opening a file. Even this failed IO command must
        // invalidate the recording instead of silently omitting an attempted operation.
        assert!(unsupported.execute("file.openAs", json!({})).is_err());
        assert!(unsupported.export_handoff_transfer(SOURCE.into(), TARGET.into()).is_err());
        assert_eq!(session_snapshot(&unsupported).unwrap(), before);
    }
}

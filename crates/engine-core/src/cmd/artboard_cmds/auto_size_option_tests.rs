//! #30865: Auto-size Canvas is a per-document switchable option (on in every new document).
//! When off, creating, editing, moving, duplicating and deleting artboards (and moving loose
//! layers past the canvas edge) leave the canvas size alone. Turning it back on changes nothing
//! until the next artboard edit. Turning it off unticks Shrinkwrap Canvas on Save; turning it on
//! again leaves Shrinkwrap unticked; ticking Shrinkwrap while Auto-size is off ticks Auto-size
//! too. Switching adds no history step.

use photocraft_doc::{LayerId, Size};
use photocraft_geom::Rect;
use serde_json::json;

use super::AUTO_SIZE_CANVAS_COMMAND;
use crate::Session;

fn session(width: u32, height: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": width, "height": height})).unwrap();
    s
}

fn size(s: &Session) -> Size {
    s.active().unwrap().doc.size
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

/// Auto-size Canvas is per-document: on in every new document even after being turned off in
/// another one. Switching either persisted option marks the document dirty without adding a
/// history step, while setting an option to its existing value leaves a clean document clean.
#[test]
fn setting_is_per_document_and_adds_no_history_step() {
    let mut s = session(800, 600);
    {
        let st = s.active_mut().unwrap();
        st.saved_revision = st.revision;
        assert!(st.doc.artboard_auto_size_canvas);
        assert!(st.doc.artboard_shrinkwrap_on_save);
        assert!(!st.is_dirty());
    }
    let before_steps = steps(&s);
    let before_rev = s.active().unwrap().revision;

    // Setting to the already-current value is a no-op: no history step and clean stays clean.
    let noop = s.execute(AUTO_SIZE_CANVAS_COMMAND, json!({"on": true, "shrinkwrapOnSave": true})).unwrap();
    assert_eq!(noop, json!({"autoSizeCanvas": true, "shrinkwrapOnSave": true, "shrinkwrapApplied": false}));
    assert_eq!(steps(&s), before_steps, "no-op adds no history step");
    assert_eq!(s.active().unwrap().revision, before_rev, "no-op does not bump revision");
    assert!(!s.active().unwrap().is_dirty(), "clean document stays clean on no-op");

    // Changing Auto-size Canvas marks the document dirty without adding a history step.
    let out = s.execute(AUTO_SIZE_CANVAS_COMMAND, json!({"on": false})).unwrap();
    assert_eq!(out, json!({"autoSizeCanvas": false, "shrinkwrapOnSave": false, "shrinkwrapApplied": false}));
    assert_eq!(steps(&s), before_steps, "switching adds no history step");
    assert!(s.active().unwrap().revision > before_rev, "switching bumps revision");
    assert!(s.active().unwrap().is_dirty(), "switching marks document dirty");
    assert!(!s.active().unwrap().doc.artboard_auto_size_canvas);

    // Changing Shrinkwrap alone from a clean state also marks the document dirty without adding a
    // history step, and repeating the same value leaves it clean.
    {
        let st = s.active_mut().unwrap();
        st.saved_revision = st.revision;
        assert!(!st.is_dirty());
    }
    let rev_before_sw = s.active().unwrap().revision;
    let sw_on = s.execute(AUTO_SIZE_CANVAS_COMMAND, json!({"shrinkwrapOnSave": true})).unwrap();
    assert_eq!(sw_on, json!({"autoSizeCanvas": true, "shrinkwrapOnSave": true, "shrinkwrapApplied": false}));
    assert_eq!(steps(&s), before_steps, "changing shrinkwrap adds no history step");
    assert!(s.active().unwrap().revision > rev_before_sw, "changing shrinkwrap bumps revision");
    assert!(s.active().unwrap().is_dirty(), "changing shrinkwrap marks document dirty");

    {
        let st = s.active_mut().unwrap();
        st.saved_revision = st.revision;
    }
    let rev_before_sw_off = s.active().unwrap().revision;
    let sw_off = s.execute(AUTO_SIZE_CANVAS_COMMAND, json!({"shrinkwrapOnSave": false})).unwrap();
    assert_eq!(sw_off, json!({"autoSizeCanvas": true, "shrinkwrapOnSave": false, "shrinkwrapApplied": false}));
    assert_eq!(steps(&s), before_steps);
    assert!(s.active().unwrap().revision > rev_before_sw_off);
    assert!(s.active().unwrap().is_dirty());

    {
        let st = s.active_mut().unwrap();
        st.saved_revision = st.revision;
    }
    let rev_before_sw_noop = s.active().unwrap().revision;
    s.execute(AUTO_SIZE_CANVAS_COMMAND, json!({"shrinkwrapOnSave": false})).unwrap();
    assert_eq!(s.active().unwrap().revision, rev_before_sw_noop);
    assert!(!s.active().unwrap().is_dirty(), "unchanged shrinkwrap leaves clean document clean");

    // Leave the first document with both options off before creating a second document.
    s.execute(AUTO_SIZE_CANVAS_COMMAND, json!({"on": false})).unwrap();

    // A new document starts with both options on, while the first document keeps its own state.
    s.execute("file.new", json!({"width": 800, "height": 600})).unwrap();
    assert!(s.active().unwrap().doc.artboard_auto_size_canvas);
    assert!(s.active().unwrap().doc.artboard_shrinkwrap_on_save);
    assert!(!s.documents()[0].doc.artboard_auto_size_canvas);
    assert!(!s.documents()[0].doc.artboard_shrinkwrap_on_save);
}

/// Measured reference cases with Auto-size Canvas off:
/// - 800x600 with artboards at 400..600 and 700..900 stays 800x600, also after the second is
///   widened to 3000, moved past an edge, duplicated, added beside, or deleted.
/// - 2000x600 with an artboard at 100..300 stays 2000 wide.
#[test]
fn off_leaves_canvas_size_alone_across_artboard_edits() {
    let mut s = session(800, 600);
    s.execute(AUTO_SIZE_CANVAS_COMMAND, json!({"on": false})).unwrap();

    let first = s.execute("layer.new.artboard", json!({"rect": [400, 0, 200, 600]})).unwrap()["layer"].as_u64().unwrap();
    assert_eq!(size(&s), Size::new(800, 600));

    let second = s.execute("layer.new.artboard", json!({"rect": [700, 0, 200, 600]})).unwrap()["layer"].as_u64().unwrap();
    assert_eq!(size(&s), Size::new(800, 600), "creating a board past the right edge keeps 800x600");

    // Widen the second artboard to 3000 px wide (reaching x = 3700).
    s.execute("layer.artboard.set", json!({"layer": second, "width": 3000})).unwrap();
    assert_eq!(size(&s), Size::new(800, 600), "widening past the edge keeps 800x600");
    assert_eq!(s.active().unwrap().doc.layer(LayerId(second)).unwrap().artboard().unwrap().rect, Rect::new(700, 0, 3700, 600));

    // Moving past the left/top edge leaves the canvas alone and does not shift the document.
    s.execute("layer.artboard.set", json!({"layer": first, "x": -150, "y": -50})).unwrap();
    assert_eq!(size(&s), Size::new(800, 600), "moving past the origin keeps 800x600");
    assert_eq!(s.active().unwrap().doc.artboard_origin, [0, 0]);

    // Translating an artboard via layer.translate leaves the canvas alone.
    s.execute("layer.select", json!({"layer": first})).unwrap();
    s.execute("layer.translate", json!({"dx": -100, "dy": 0})).unwrap();
    assert_eq!(size(&s), Size::new(800, 600), "translating a board keeps 800x600");

    // Adding an artboard beside (left or right, plain or duplicated) leaves the canvas alone.
    let beside = s.execute("layer.artboard.addBeside", json!({"layer": first, "side": "left"})).unwrap()["layer"].as_u64().unwrap();
    assert_eq!(size(&s), Size::new(800, 600), "addBeside left keeps 800x600");
    let beside_dup = s.execute("layer.artboard.addBeside", json!({"layer": second, "side": "right", "duplicate": true})).unwrap()["layer"].as_u64().unwrap();
    assert_eq!(size(&s), Size::new(800, 600), "addBeside duplicate right keeps 800x600");

    // Duplicating an artboard leaves the canvas alone.
    s.execute("layer.select", json!({"layer": second})).unwrap();
    let dup = s.execute("layer.duplicate", json!({})).unwrap()["layer"].as_u64().unwrap();
    assert_eq!(size(&s), Size::new(800, 600), "duplicating a board keeps 800x600");

    // Deleting artboards leaves the canvas alone.
    for id in [dup, beside_dup, beside] {
        s.execute("layer.delete", json!({"layer": id})).unwrap();
    }
    assert_eq!(size(&s), Size::new(800, 600), "deleting boards keeps 800x600");

    // 2000x600 with an artboard at 100..300 stays 2000 wide.
    let mut wide = session(2000, 600);
    wide.execute(AUTO_SIZE_CANVAS_COMMAND, json!({"on": false})).unwrap();
    wide.execute("layer.new.artboard", json!({"rect": [100, 0, 200, 600]})).unwrap();
    assert_eq!(size(&wide), Size::new(2000, 600));
}

/// Moving a loose pixel layer past the canvas edge in an artboard document leaves the canvas alone
/// while Auto-size Canvas is off.
#[test]
fn off_leaves_canvas_alone_when_moving_loose_layer_outside_artboards() {
    let mut s = session(800, 600);
    s.execute(AUTO_SIZE_CANVAS_COMMAND, json!({"on": false})).unwrap();
    let loose = LayerId(s.execute("layer.new.layer", json!({"name": "Loose"})).unwrap()["layer"].as_u64().unwrap());
    let doc = std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut());
    doc.layer_mut(loose).unwrap().surface_mut().unwrap().fill_rect(Rect::new(300, 100, 400, 200), &[1.0, 0.0, 0.0, 1.0]);
    s.execute("layer.new.artboard", json!({"rect": [0, 0, 200, 200]})).unwrap();
    assert_eq!(s.active().unwrap().doc.artboard_of(loose), None);
    assert_eq!(size(&s), Size::new(800, 600));

    s.execute("layer.translate", json!({"layer": loose.0, "dx": 900, "dy": 0, "nest": false})).unwrap();
    assert_eq!(size(&s), Size::new(800, 600), "moving a loose layer past the edge keeps 800x600 while off");
}

/// Turning Auto-size Canvas back on does not resize the canvas at once; the next artboard edit
/// resizes it to fit the artboards.
#[test]
fn turning_on_again_waits_for_the_next_artboard_edit() {
    let mut s = session(800, 600);
    s.execute(AUTO_SIZE_CANVAS_COMMAND, json!({"on": false})).unwrap();
    let board = s.execute("layer.new.artboard", json!({"rect": [700, 0, 200, 600]})).unwrap()["layer"].as_u64().unwrap();
    assert_eq!(size(&s), Size::new(800, 600));

    // Re-enabling changes nothing immediately.
    let before_steps = steps(&s);
    s.execute(AUTO_SIZE_CANVAS_COMMAND, json!({"on": true})).unwrap();
    assert_eq!(size(&s), Size::new(800, 600), "turning Auto-size Canvas on does not resize at once");
    assert_eq!(steps(&s), before_steps, "turning it back on adds no history step");

    // The next artboard edit grows the canvas to fit, by a whole canvas width.
    s.execute("layer.artboard.set", json!({"layer": board, "width": 300})).unwrap();
    assert_eq!(size(&s), Size::new(1600, 600), "next artboard edit fits the canvas");
}

/// Shrinkwrap Canvas on Save coupling:
/// - Turning Auto-size Canvas off unticks Shrinkwrap.
/// - Turning Auto-size Canvas back on leaves Shrinkwrap unticked.
/// - Ticking Shrinkwrap while Auto-size Canvas is off ticks Auto-size Canvas too.
/// - Contradictory or invalid params are refused without changing the document.
#[test]
fn shrinkwrap_coupling_and_command_validation() {
    let mut s = session(800, 600);
    assert!(s.active().unwrap().doc.artboard_auto_size_canvas);
    assert!(s.active().unwrap().doc.artboard_shrinkwrap_on_save);

    // Toggle off (omitted params): both turn off.
    let out = s.execute(AUTO_SIZE_CANVAS_COMMAND, json!({})).unwrap();
    assert_eq!(out, json!({"autoSizeCanvas": false, "shrinkwrapOnSave": false, "shrinkwrapApplied": false}));

    // Toggle on: Auto-size turns on, Shrinkwrap stays off.
    let out = s.execute(AUTO_SIZE_CANVAS_COMMAND, json!({})).unwrap();
    assert_eq!(out, json!({"autoSizeCanvas": true, "shrinkwrapOnSave": false, "shrinkwrapApplied": false}));

    // Turn off again, then tick Shrinkwrap: both turn on.
    s.execute(AUTO_SIZE_CANVAS_COMMAND, json!({"on": false})).unwrap();
    let out = s.execute(AUTO_SIZE_CANVAS_COMMAND, json!({"shrinkwrapOnSave": true})).unwrap();
    assert_eq!(out, json!({"autoSizeCanvas": true, "shrinkwrapOnSave": true, "shrinkwrapApplied": false}));

    // Unticking Shrinkwrap alone leaves Auto-size Canvas on.
    let out = s.execute(AUTO_SIZE_CANVAS_COMMAND, json!({"shrinkwrapOnSave": false})).unwrap();
    assert_eq!(out, json!({"autoSizeCanvas": true, "shrinkwrapOnSave": false, "shrinkwrapApplied": false}));

    // Contradictory or non-boolean params are refused without mutating state.
    assert!(s.execute(AUTO_SIZE_CANVAS_COMMAND, json!({"on": false, "shrinkwrapOnSave": true})).is_err());
    assert!(s.execute(AUTO_SIZE_CANVAS_COMMAND, json!({"on": "yes"})).is_err());
    assert!(s.execute(AUTO_SIZE_CANVAS_COMMAND, json!({"shrinkwrapOnSave": 1})).is_err());
    assert!(s.active().unwrap().doc.artboard_auto_size_canvas);
    assert!(!s.active().unwrap().doc.artboard_shrinkwrap_on_save);
}

/// Because switching Auto-size Canvas / Shrinkwrap adds no history step, Undo and Redo must
/// preserve both flags rather than reverting them to the snapshot's values.
#[test]
fn undo_and_redo_preserve_non_history_options() {
    let mut s = session(800, 600);
    s.execute("layer.new.artboard", json!({"rect": [0, 0, 200, 200]})).unwrap();
    s.execute(AUTO_SIZE_CANVAS_COMMAND, json!({"on": false})).unwrap();
    assert!(!s.active().unwrap().doc.artboard_auto_size_canvas);
    assert!(!s.active().unwrap().doc.artboard_shrinkwrap_on_save);

    s.execute("edit.undo", json!({})).unwrap();
    assert!(!s.active().unwrap().doc.artboard_auto_size_canvas, "undo preserves Auto-size Canvas");
    assert!(!s.active().unwrap().doc.artboard_shrinkwrap_on_save, "undo preserves Shrinkwrap");

    s.execute("edit.redo", json!({})).unwrap();
    assert!(!s.active().unwrap().doc.artboard_auto_size_canvas, "redo preserves Auto-size Canvas");
    assert!(!s.active().unwrap().doc.artboard_shrinkwrap_on_save, "redo preserves Shrinkwrap");

    // Turning Auto-size back on while Shrinkwrap stays off is also preserved across undo/redo.
    s.execute(AUTO_SIZE_CANVAS_COMMAND, json!({"on": true})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    assert!(s.active().unwrap().doc.artboard_auto_size_canvas);
    assert!(!s.active().unwrap().doc.artboard_shrinkwrap_on_save);
    s.execute("edit.redo", json!({})).unwrap();
    assert!(s.active().unwrap().doc.artboard_auto_size_canvas);
    assert!(!s.active().unwrap().doc.artboard_shrinkwrap_on_save);

    // Options changed between Undo and Redo: the Redo snapshot holds the old values, Redo keeps the live ones.
    s.execute(AUTO_SIZE_CANVAS_COMMAND, json!({"on": false})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    s.execute(AUTO_SIZE_CANVAS_COMMAND, json!({"on": true, "shrinkwrapOnSave": true})).unwrap();
    s.execute("edit.redo", json!({})).unwrap();
    assert!(s.active().unwrap().doc.artboard_auto_size_canvas, "redo keeps the Auto-size Canvas set after Undo");
    assert!(s.active().unwrap().doc.artboard_shrinkwrap_on_save, "redo keeps the Shrinkwrap set after Undo");
}

/// History › New Document starts with the source's current options, not those a retained state held.
#[test]
fn new_document_from_a_state_takes_the_current_options() {
    let mut s = session(400, 300);
    s.execute(AUTO_SIZE_CANVAS_COMMAND, json!({"on": false})).unwrap();
    s.execute("layer.new.layer", json!({"name": "A"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "B"})).unwrap();
    s.execute(AUTO_SIZE_CANVAS_COMMAND, json!({"on": true, "shrinkwrapOnSave": true})).unwrap();
    s.execute("history.newDocument", json!({"state": 1})).unwrap();
    let copy = s.active().unwrap();
    assert!(copy.doc.artboard_auto_size_canvas);
    assert!(copy.doc.artboard_shrinkwrap_on_save);
}

/// Cross-document artboard duplication (`centerOutside: true`) allows copies to land outside
/// the destination's unchanged canvas when Auto-size Canvas is off, and still grows the canvas
/// when Auto-size Canvas is on.
#[test]
fn cross_document_artboard_copy_allows_outside_canvas_when_auto_size_off() {
    let mut s = session(800, 600);
    let board = s.execute("layer.new.artboard", json!({"rect": [300, 100, 200, 150]})).unwrap()["layer"].as_u64().unwrap();

    // Destination 400x300 with Auto-size Canvas off.
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    s.execute(AUTO_SIZE_CANVAS_COMMAND, json!({"on": false})).unwrap();
    let dest = s.active_index().unwrap();

    // Switch back to source and duplicate the artboard into destination with `centerOutside: true`.
    s.set_active(0);
    let res = s
        .execute("layer.copyToDocument", json!({"document": dest, "layers": [board], "centerOutside": true}))
        .expect("copying an artboard outside an unchanged canvas succeeds when Auto-size Canvas is off");
    let copied = LayerId(res["layers"][0].as_u64().unwrap());
    let dest_doc = &s.documents()[dest].doc;
    assert_eq!(dest_doc.size, Size::new(400, 300), "destination canvas stays unchanged");
    let rect = dest_doc.layer(copied).unwrap().artboard().unwrap().rect;
    assert!(!dest_doc.bounds().contains_rect(&rect), "copied artboard lands outside the unchanged canvas");

    // With Auto-size Canvas on, the same copy grows the destination canvas to hold the board.
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    let dest_on = s.active_index().unwrap();
    s.set_active(0);
    let res_on = s.execute("layer.copyToDocument", json!({"document": dest_on, "layers": [board], "centerOutside": true})).unwrap();
    let copied_on = LayerId(res_on["layers"][0].as_u64().unwrap());
    let dest_on_doc = &s.documents()[dest_on].doc;
    let rect_on = dest_on_doc.layer(copied_on).unwrap().artboard().unwrap().rect;
    assert!(dest_on_doc.bounds().contains_rect(&rect_on), "destination canvas grows to contain copied artboard when Auto-size is on");
}

/// Changing Auto-size Canvas while a document job is active is refused so it cannot invalidate
/// the job's document snapshot identity.
#[test]
fn active_document_job_rejects_auto_size_option_and_completes_intact() {
    let mut s = session(200, 200);
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let started = s
        .start_job(
            "test.hold",
            json!({}),
            "Test Hold",
            true,
            move |_ctx| {
                let _ = rx.recv();
                Ok(42u32)
            },
            |_s, v| Ok(json!({"value": v})),
        )
        .unwrap();
    assert!(matches!(started, crate::jobs::Started::Job(_)));

    // Both changing and setting the existing value are refused while the job runs.
    assert!(matches!(s.execute(AUTO_SIZE_CANVAS_COMMAND, json!({"on": false})), Err(crate::EngineError::Disabled(..))));
    assert!(matches!(s.execute(AUTO_SIZE_CANVAS_COMMAND, json!({"on": true})), Err(crate::EngineError::Disabled(..))));

    // Release the job and verify its result is applied rather than discarded.
    tx.send(()).unwrap();
    let mut applied = None;
    for _ in 0..200 {
        for done in s.poll_jobs() {
            applied = Some(done.outcome);
        }
        if applied.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(applied, Some(crate::jobs::JobOutcome::Done(json!({"value": 42}))), "job was not invalidated");

    // Once the job finishes, switching Auto-size Canvas works normally.
    let out = s.execute(AUTO_SIZE_CANVAS_COMMAND, json!({"on": false})).unwrap();
    assert_eq!(out, json!({"autoSizeCanvas": false, "shrinkwrapOnSave": false, "shrinkwrapApplied": false}));
}

/// Both valid and rejected Auto-size Canvas option calls leave a moved floating selection
/// untouched and add no history step.
#[test]
fn floating_selection_survives_valid_and_rejected_option_changes() {
    let mut s = session(100, 100);
    let layer = LayerId(s.execute("layer.new.layer", json!({"name": "Paint"})).unwrap()["layer"].as_u64().unwrap());
    let doc = std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut());
    doc.layer_mut(layer).unwrap().surface_mut().unwrap().fill_rect(Rect::new(10, 10, 30, 30), &[1.0, 0.0, 0.0, 1.0]);
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    s.execute("select.float", json!({"dx": 5, "dy": 5})).unwrap();
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some());
    let steps_before = steps(&s);

    // Rejected call leaves the floating selection intact and adds no history step.
    assert!(s.execute(AUTO_SIZE_CANVAS_COMMAND, json!({"on": "yes"})).is_err());
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "rejected call must not drop floating selection");
    assert_eq!(steps(&s), steps_before);

    // Valid call leaves the floating selection intact and adds no history step.
    s.execute(AUTO_SIZE_CANVAS_COMMAND, json!({"on": false})).unwrap();
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "valid call must not drop floating selection");
    assert_eq!(steps(&s), steps_before);
    assert!(!s.active().unwrap().doc.artboard_auto_size_canvas);
}

/// Snapshot selection and typing-session Undo/Redo preserve the live non-history Auto-size Canvas
/// and Shrinkwrap options; Revert loads them from the file like the rest of the document.
#[test]
fn snapshot_revert_and_typing_session_preserve_non_history_options() {
    // 1. Snapshot selection.
    let mut s = session(400, 300);
    let snap_id = s.execute("history.newSnapshot", json!({"name": "Initial"})).unwrap()["snapshot"].as_u64().unwrap();
    s.execute(AUTO_SIZE_CANVAS_COMMAND, json!({"on": false})).unwrap();
    s.execute("history.selectSnapshot", json!({"snapshot": snap_id})).unwrap();
    assert!(!s.active().unwrap().doc.artboard_auto_size_canvas, "snapshot selection preserves Auto-size Canvas");
    assert!(!s.active().unwrap().doc.artboard_shrinkwrap_on_save, "snapshot selection preserves Shrinkwrap");

    // 2. Revert.
    let saved_bytes = photocraft_format::save_to_bytes(&s.active().unwrap().doc, &photocraft_format::SaveOptions::default()).unwrap();
    s.active_mut().unwrap().path = Some("test.pcraft".into());
    s.execute(AUTO_SIZE_CANVAS_COMMAND, json!({"on": true})).unwrap();
    assert!(s.active().unwrap().doc.artboard_auto_size_canvas);
    assert!(!s.active().unwrap().doc.artboard_shrinkwrap_on_save);
    crate::file_cmds::revert_with(&mut s, &saved_bytes).unwrap();
    assert!(!s.active().unwrap().doc.artboard_auto_size_canvas, "Revert brings back the file's Auto-size Canvas");
    assert!(!s.active().unwrap().doc.artboard_shrinkwrap_on_save, "Revert brings back the file's Shrinkwrap");
    assert!(!s.active().unwrap().is_dirty(), "the reverted document matches the file");

    // 3. Typing-session Undo/Redo.
    let mut ts = session(400, 300);
    let key = "type-auto-size-test";
    let text_layer = ts.execute("type.create", json!({"text": "A", "x": 20, "y": 40, "size": 20, "coalesce": key})).unwrap()["layer"].as_u64().unwrap();
    ts.execute("type.edit", json!({"layer": text_layer, "replace": {"start": 1, "end": 1, "text": "B"}, "coalesce": key})).unwrap();
    ts.execute(AUTO_SIZE_CANVAS_COMMAND, json!({"on": false})).unwrap();
    let back = ts.execute("type.editStep", json!({"session": key, "direction": "back"})).unwrap();
    assert_eq!(back["stepped"], json!(true));
    assert!(!ts.active().unwrap().doc.artboard_auto_size_canvas, "typing-session undo preserves Auto-size Canvas");
    assert!(!ts.active().unwrap().doc.artboard_shrinkwrap_on_save, "typing-session undo preserves Shrinkwrap");
    let fwd = ts.execute("type.editStep", json!({"session": key, "direction": "forward"})).unwrap();
    assert_eq!(fwd["stepped"], json!(true));
    assert!(!ts.active().unwrap().doc.artboard_auto_size_canvas, "typing-session redo preserves Auto-size Canvas");
    assert!(!ts.active().unwrap().doc.artboard_shrinkwrap_on_save, "typing-session redo preserves Shrinkwrap");
}

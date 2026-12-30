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
/// another one, and switching it adds no history step and leaves a clean document clean.
#[test]
fn setting_is_per_document_and_adds_no_history_step() {
    let mut s = session(800, 600);
    {
        let st = s.active_mut().unwrap();
        st.saved_revision = st.revision;
        assert!(st.doc.artboard_auto_size_canvas);
        assert!(st.doc.artboard_shrinkwrap_on_save);
    }
    let before_steps = steps(&s);
    let before_rev = s.active().unwrap().revision;

    let out = s.execute(AUTO_SIZE_CANVAS_COMMAND, json!({"on": false})).unwrap();
    assert_eq!(out, json!({"autoSizeCanvas": false, "shrinkwrapOnSave": false}));
    assert_eq!(steps(&s), before_steps, "switching adds no history step");
    assert_eq!(s.active().unwrap().revision, before_rev, "clean document stays clean");
    assert!(!s.active().unwrap().doc.artboard_auto_size_canvas);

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

    // The next artboard edit resizes the canvas to fit.
    s.execute("layer.artboard.set", json!({"layer": board, "width": 300})).unwrap();
    assert_eq!(size(&s), Size::new(1000, 600), "next artboard edit fits the canvas");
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
    assert_eq!(out, json!({"autoSizeCanvas": false, "shrinkwrapOnSave": false}));

    // Toggle on: Auto-size turns on, Shrinkwrap stays off.
    let out = s.execute(AUTO_SIZE_CANVAS_COMMAND, json!({})).unwrap();
    assert_eq!(out, json!({"autoSizeCanvas": true, "shrinkwrapOnSave": false}));

    // Turn off again, then tick Shrinkwrap: both turn on.
    s.execute(AUTO_SIZE_CANVAS_COMMAND, json!({"on": false})).unwrap();
    let out = s.execute(AUTO_SIZE_CANVAS_COMMAND, json!({"shrinkwrapOnSave": true})).unwrap();
    assert_eq!(out, json!({"autoSizeCanvas": true, "shrinkwrapOnSave": true}));

    // Unticking Shrinkwrap alone leaves Auto-size Canvas on.
    let out = s.execute(AUTO_SIZE_CANVAS_COMMAND, json!({"shrinkwrapOnSave": false})).unwrap();
    assert_eq!(out, json!({"autoSizeCanvas": true, "shrinkwrapOnSave": false}));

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
}

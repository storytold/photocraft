//! On the web build a failed allocation aborts the module and freezes the page. The big
//! operations therefore ask the allocator first (`photocraft_raster::headroom`) and refuse with
//! an error when their estimated need won't fit (#10024). The simulation switch is process-wide,
//! so every test here holds `LOCK` and resets it when it ends.

use std::sync::MutexGuard;

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_engine::{
    Session,
    actions_cmds::{Action, ActionStep, ActionsExt},
};
use photocraft_raster::headroom;
use serde_json::json;

/// Holds the lock and the simulated room; resets the simulation when dropped.
struct Room(#[allow(dead_code)] MutexGuard<'static, ()>);

impl Room {
    fn new(bytes: Option<u64>) -> Room {
        let guard = Room(crate::lock(&crate::PROCESS));
        headroom::simulate_available(bytes);
        guard
    }
    fn set(&self, bytes: Option<u64>) {
        headroom::simulate_available(bytes);
    }
}

impl Drop for Room {
    fn drop(&mut self) {
        headroom::simulate_available(None);
    }
}

const MIB: u64 = 1 << 20;

/// Enough for the reserve and a small operation, far too little for a big one.
const SMALL: u64 = headroom::RESERVE + 4 * MIB;

fn png(dir: &std::path::Path, name: &str, w: u32, h: u32, color: &str) -> String {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": w, "height": h, "background": color})).unwrap();
    let st = s.active().unwrap();
    let bytes = photocraft_io::export(&st.doc, "png", &Default::default()).unwrap().bytes;
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path.to_string_lossy().into_owned()
}

/// What an operation must not change when the gate refuses it.
fn state(s: &Session) -> (u64, usize, usize, (u32, u32)) {
    let st = s.active().unwrap();
    (st.revision, st.history.past_len(), st.doc.layers.len(), (st.doc.size.width, st.doc.size.height))
}

fn new_doc() -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#336699"})).unwrap();
    s
}

#[test]
fn place_that_does_not_fit_fails_and_leaves_the_document_alone() {
    let room = Room::new(None);
    let dir = tempfile::tempdir().unwrap();
    // 2400 x 1800 px: about 4 MP, about 190 MB by the estimate.
    let path = png(dir.path(), "big \u{e9}.png", 2400, 1800, "#ff0000");
    let mut s = new_doc();
    let before = state(&s);
    room.set(Some(SMALL));
    for cmd in ["file.placeEmbedded", "file.placeLinked"] {
        let err = s.execute(cmd, json!({"path": path})).unwrap_err().to_string();
        assert!(err.contains("Not enough memory to place \u{201c}big \u{e9}.png\u{201d}"), "{err}");
        assert!(err.contains("MB"), "names the need: {err}");
        assert!(err.contains("Edit \u{203a} Purge \u{203a} All"), "says what to do: {err}");
        assert_eq!(state(&s), before, "{cmd}");
    }
    room.set(None);
    s.execute("file.placeEmbedded", json!({"path": path})).unwrap();
    assert_eq!(state(&s).2, before.2 + 1);
}

#[test]
fn bitmap_checks_resize_headroom_only_when_pixel_dimensions_change() {
    let room = Room::new(None);
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 24, "height": 12, "mode": "grayscale", "resolution": 72, "background": "white"})).unwrap();
    let before = state(&s);
    room.set(Some(headroom::RESERVE));
    let err = s.execute("image.mode.bitmap", json!({"method": "threshold", "resolution": 300})).unwrap_err().to_string();
    assert!(err.contains("Not enough memory to resize the image to 100 x 50 px"), "{err}");
    assert_eq!(state(&s), before);
    let doc = &s.active().unwrap().doc;
    assert_eq!((doc.mode, doc.resolution_dpi), (ColorMode::Grayscale, 72.0));

    // A different Output that rounds to the same dimensions needs no resize.
    s.execute("image.mode.bitmap", json!({"method": "threshold", "resolution": 73})).unwrap();
    let doc = &s.active().unwrap().doc;
    assert_eq!((doc.size.width, doc.size.height, doc.mode, doc.resolution_dpi), (24, 12, ColorMode::Bitmap, 73.0));
}

#[test]
fn refused_bitmap_resize_keeps_the_pending_move_for_retry() {
    let room = Room::new(None);
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 24, "height": 12, "mode": "grayscale", "resolution": 72, "background": "white"})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    s.execute("select.float", json!({"dx": 3})).unwrap();
    let before = state(&s);
    let original = s.active().unwrap().doc.clone();
    let piece = s.active().unwrap().floating.clone().unwrap();
    assert_eq!(piece.offset, (3, 0));
    let params = json!({"method": "threshold", "resolution": 300});
    room.set(Some(headroom::RESERVE));
    let err = s.execute("image.mode.bitmap", params.clone()).unwrap_err().to_string();
    assert!(err.contains("Not enough memory to resize the image to 100 x 50 px"), "{err}");
    assert_eq!(state(&s), before);
    let st = s.active().unwrap();
    assert_eq!(*st.doc, *original);
    let pending = st.floating.as_ref().unwrap();
    assert_eq!((pending.layer, pending.offset, pending.revision), (piece.layer, piece.offset, piece.revision));
    assert_eq!((pending.moved, &pending.step_name), (piece.moved, &piece.step_name));
    assert!(std::sync::Arc::ptr_eq(&pending.parts, &piece.parts));

    room.set(None);
    let result = s.execute("image.mode.bitmap", params).unwrap();
    assert_eq!(result, json!({"width": 100, "height": 50, "resolution": 300.0}));
    let st = s.active().unwrap();
    assert!(st.floating.is_none());
    assert_eq!(st.doc.mode, ColorMode::Bitmap);
    assert_eq!(st.history.past_len(), before.1 + 2, "Move then Bitmap");
}

#[test]
fn refused_bitmap_resize_in_a_loaded_action_keeps_the_pending_move_for_retry() {
    let room = Room::new(None);
    let gray = json!({"width": 24, "height": 12, "mode": "grayscale", "resolution": 72, "background": "white"});
    let call = json!({"action": "Bitmap Output"});
    let mut record = Session::new();
    record.execute("file.new", gray.clone()).unwrap();
    record.execute("actions.record", json!({"name": "Bitmap Output"})).unwrap();
    record.execute("image.mode.bitmap", json!({"method": "threshold", "resolution": 300})).unwrap();
    record.execute("actions.stop", json!({})).unwrap();
    let saved = record.execute("actions.save", json!({"action": "Bitmap Output", "skipUnsupported": false})).unwrap();
    assert_eq!(saved["skipped"], json!([]));
    let data = saved["data"].as_str().unwrap();

    for single_history in [false, true] {
        room.set(None);
        let mut s = Session::new();
        s.prefs.edit(|prefs| prefs.actions.create_single_history_state = single_history);
        s.execute("file.new", gray.clone()).unwrap();
        let loaded = s.execute("actions.load", json!({"data": data})).unwrap();
        assert_eq!(loaded["unsupported"], json!([]));
        s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
        s.execute("select.float", json!({"dx": 3})).unwrap();
        let before = state(&s);
        let original = s.active().unwrap().doc.clone();
        let floating = s.active().unwrap().floating.clone().unwrap();

        room.set(Some(headroom::RESERVE));
        let refused = s.execute("actions.play", call.clone()).unwrap();
        assert_eq!(refused["ran"], 0, "{refused}");
        assert_eq!(refused["failed"]["id"], "image.mode.bitmap");
        assert!(refused["failed"]["error"].as_str().unwrap().contains("Not enough memory to resize the image to 100 x 50 px"), "{refused}");
        assert_eq!(state(&s), before);
        let st = s.active().unwrap();
        assert_eq!(*st.doc, *original);
        let pending = st.floating.as_ref().unwrap();
        assert_eq!(pending.offset, floating.offset);
        assert!(std::sync::Arc::ptr_eq(&pending.parts, &floating.parts));

        room.set(None);
        let retried = s.execute("actions.play", call.clone()).unwrap();
        assert_eq!(retried["ran"], 1, "{retried}");
        assert!(retried.get("failed").is_none(), "{retried}");
        let st = s.active().unwrap();
        let doc = &st.doc;
        assert!(st.floating.is_none());
        assert_eq!((doc.size.width, doc.size.height, doc.mode, doc.resolution_dpi), (100, 50, ColorMode::Bitmap, 300.0));
        assert_eq!(st.history.past_len(), before.1 + 2, "the separate move still precedes the conversion");
        let label = if single_history { "Action: Bitmap Output" } else { "Bitmap" };
        assert_eq!(st.history.undo_label(), Some(label));
    }
}

fn bitmap_action_set(s: &mut Session) {
    let bitmap = json!({"method": "threshold", "resolution": 300});
    s.actions_mut().list.push(Action::new("Bitmap Output", vec![ActionStep::new("image.mode.bitmap", bitmap.clone())])).unwrap();
    s.actions_mut().list.push(Action::new("Outer", vec![ActionStep::new("actions.play", json!({"action": "Bitmap Output"}))])).unwrap();
    s.actions_mut().list.push(Action::new("Conditional Parent", vec![ActionStep::new("actions.conditional", json!({"if": "always", "then": "Bitmap Output", "else": null}))])).unwrap();
    s.actions_mut()
        .list
        .push(Action::new("Partial", vec![ActionStep::new("layer.new.layer", json!({"name": "kept"})), ActionStep::new("image.mode.bitmap", bitmap.clone())]))
        .unwrap();
    s.actions_mut().list.push(Action::new("Partial Outer", vec![ActionStep::new("actions.play", json!({"action": "Partial"}))])).unwrap();
    s.actions_mut().list.push(Action::new("Partial Conditional", vec![ActionStep::new("actions.conditional", json!({"if": "always", "then": "Partial", "else": null}))])).unwrap();
}

fn floated_gray(single_history: bool) -> Session {
    let mut s = Session::new();
    s.prefs.edit(|prefs| prefs.actions.create_single_history_state = single_history);
    s.execute("file.new", json!({"width": 24, "height": 12, "mode": "grayscale", "resolution": 72, "background": "white"})).unwrap();
    bitmap_action_set(&mut s);
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    s.execute("select.float", json!({"dx": 3})).unwrap();
    s
}

fn assert_float_restored(s: &Session, before: (u64, usize, usize, (u32, u32)), original: &photocraft_engine::doc::Document, floating: &photocraft_engine::float_cmds::Floating) {
    assert_eq!(state(s), before);
    let st = s.active().unwrap();
    assert_eq!(*st.doc, *original);
    let pending = st.floating.as_ref().unwrap();
    assert_eq!(pending.offset, floating.offset);
    assert!(std::sync::Arc::ptr_eq(&pending.parts, &floating.parts));
}

#[test]
fn refused_bitmap_under_nested_play_and_conditional_restores_the_pending_move() {
    let room = Room::new(None);
    for single_history in [false, true] {
        for call in [json!({"action": "Outer"}), json!({"action": "Conditional Parent"}), json!({"if": "always", "then": "Bitmap Output", "else": null})] {
            let id = if call.get("action").is_some() { "actions.play" } else { "actions.conditional" };
            let mut s = floated_gray(single_history);
            let before = state(&s);
            let original = s.active().unwrap().doc.clone();
            let floating = s.active().unwrap().floating.clone().unwrap();
            room.set(Some(headroom::RESERVE));
            let refused = s.execute(id, call.clone()).unwrap();
            assert_eq!(refused["ran"], 0, "{single_history} {id} {call}: {refused}");
            assert!(refused["failed"]["error"].as_str().unwrap().contains("Not enough memory to resize the image to 100 x 50 px"), "{refused}");
            assert_float_restored(&s, before, &original, &floating);
            room.set(None);
            let retried = s.execute(id, call).unwrap();
            assert_eq!(retried["ran"], 1, "{retried}");
            assert!(retried.get("failed").is_none(), "{retried}");
            let st = s.active().unwrap();
            assert!(st.floating.is_none());
            assert_eq!((st.doc.size.width, st.doc.size.height, st.doc.mode, st.doc.resolution_dpi), (100, 50, ColorMode::Bitmap, 300.0));
        }
    }
}

#[test]
fn refused_bitmap_after_a_completed_inner_step_keeps_partial_progress() {
    let room = Room::new(None);
    for call in [json!({"action": "Partial Outer"}), json!({"action": "Partial Conditional"})] {
        let mut s = floated_gray(false);
        let layers_before = s.active().unwrap().doc.layers.len();
        room.set(Some(headroom::RESERVE));
        let refused = s.execute("actions.play", call).unwrap();
        assert_eq!(refused["ran"], 0, "{refused}");
        assert!(refused["failed"].is_object(), "{refused}");
        let st = s.active().unwrap();
        assert!(st.floating.is_none(), "a completed inner step commits the float: {refused}");
        assert_eq!(st.doc.layers.len(), layers_before + 1, "the completed inner step is retained: {refused}");
        assert_eq!(st.doc.mode, ColorMode::Grayscale);
    }
}

fn steps_of(s: &Session, name: &str) -> Vec<ActionStep> {
    s.actions().list.actions().iter().find(|a| a.name == name).unwrap().steps.clone()
}

#[test]
fn refused_then_successful_recorded_play_journals_the_call_once_and_replays() {
    let room = Room::new(None);
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 24, "height": 12, "mode": "grayscale", "resolution": 72, "background": "white"})).unwrap();
    bitmap_action_set(&mut s);
    s.execute("actions.record", json!({"name": "Parent"})).unwrap();
    room.set(Some(headroom::RESERVE));
    let refused = s.execute("actions.play", json!({"action": "Bitmap Output"})).unwrap();
    assert_eq!(refused["ran"], 0, "{refused}");
    s.execute("layer.new.layer", json!({"name": "between"})).unwrap();
    room.set(None);
    let retried = s.execute("actions.play", json!({"action": "Bitmap Output"})).unwrap();
    assert_eq!(retried["ran"], 1, "{retried}");
    s.execute("actions.stop", json!({})).unwrap();
    assert_eq!(
        steps_of(&s, "Parent"),
        vec![ActionStep::new("layer.new.layer", json!({"name": "between"})), ActionStep::new("actions.play", json!({"action": "Bitmap Output"}))],
        "the refused call is omitted, the mark is preserved, and the retry is recorded once"
    );
    // Replaying the parent runs the layer then the conversion once.
    let mut replay = Session::new();
    replay.execute("file.new", json!({"width": 24, "height": 12, "mode": "grayscale", "resolution": 72, "background": "white"})).unwrap();
    bitmap_action_set(&mut replay);
    replay.actions_mut().list.push(Action::new("Parent", steps_of(&s, "Parent"))).unwrap();
    let played = replay.execute("actions.play", json!({"action": "Parent"})).unwrap();
    assert_eq!(played["ran"], 2, "{played}");
    assert!(played.get("failed").is_none(), "{played}");
    assert_eq!(replay.active().unwrap().doc.mode, ColorMode::Bitmap);
}

#[test]
fn refused_then_successful_recorded_conditional_journals_the_call_once() {
    let room = Room::new(None);
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 24, "height": 12, "mode": "grayscale", "resolution": 72, "background": "white"})).unwrap();
    bitmap_action_set(&mut s);
    let conditional = json!({"if": "always", "then": "Bitmap Output", "else": null});
    s.execute("actions.record", json!({"name": "Parent"})).unwrap();
    room.set(Some(headroom::RESERVE));
    let refused = s.execute("actions.conditional", conditional.clone()).unwrap();
    assert_eq!(refused["ran"], 0, "{refused}");
    room.set(None);
    let retried = s.execute("actions.conditional", conditional.clone()).unwrap();
    assert_eq!(retried["ran"], 1, "{retried}");
    s.execute("actions.stop", json!({})).unwrap();
    assert_eq!(steps_of(&s, "Parent"), vec![ActionStep::new("actions.conditional", conditional)]);
}

#[test]
fn direct_conditional_error_keeps_the_preexisting_float_drop() {
    let _room = Room::new(None);
    // Errors that return `Err` before any branch plays: an unknown condition and a branch
    // naming an action that does not exist. Neither is a zero-step Bitmap report, so the
    // pre-existing behaviour stands: the command drops the pending float (one history step)
    // before it refuses, and the Conditional checkpoint must not undo that drop.
    for params in [
        json!({"if": "sometimes", "then": "Bitmap Output", "else": null}),
        json!({"if": "always", "then": "No Such Action", "else": null}),
    ] {
        let mut s = floated_gray(false);
        let before = state(&s);
        assert!(s.execute("actions.conditional", params.clone()).is_err(), "{params}");
        assert!(s.active().unwrap().floating.is_none(), "{params}: the float drop is not undone");
        assert_eq!(state(&s).1, before.1 + 1, "{params}: exactly the one float drop, not a restore");
    }
}

#[test]
fn direct_play_of_a_typed_bitmap_failure_keeps_the_float() {
    let _room = Room::new(None);
    let mut s = floated_gray(false);
    s.actions_mut().list.push(Action::new("Bad Bitmap", vec![ActionStep::new("image.mode.bitmap", json!({"method": "bogus"}))])).unwrap();
    let before = state(&s);
    let original = s.active().unwrap().doc.clone();
    let floating = s.active().unwrap().floating.clone().unwrap();
    let refused = s.execute("actions.play", json!({"action": "Bad Bitmap"})).unwrap();
    assert_eq!(refused["ran"], 0, "{refused}");
    assert_eq!(refused["failed"]["errorCode"], json!("invalid_parameters"), "{refused}");
    assert_float_restored(&s, before, &original, &floating);
}

#[test]
fn recorded_play_of_a_typed_bitmap_failure_still_records() {
    let _room = Room::new(None);
    // Bad arguments: the step fails as `invalid_parameters` before any edit.
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 24, "height": 12, "mode": "grayscale", "resolution": 72, "background": "white"})).unwrap();
    s.actions_mut().list.push(Action::new("Bad Bitmap", vec![ActionStep::new("image.mode.bitmap", json!({"method": "bogus"}))])).unwrap();
    s.execute("actions.record", json!({"name": "Parent"})).unwrap();
    let refused = s.execute("actions.play", json!({"action": "Bad Bitmap"})).unwrap();
    assert_eq!(refused["ran"], 0, "{refused}");
    assert_eq!(refused["failed"]["errorCode"], json!("invalid_parameters"), "{refused}");
    s.execute("actions.stop", json!({})).unwrap();
    assert_eq!(steps_of(&s, "Parent"), vec![ActionStep::new("actions.play", json!({"action": "Bad Bitmap"}))]);
    // Wrong document mode: the step fails as `command_disabled`.
    let mut rgb = Session::new();
    rgb.execute("file.new", json!({"width": 24, "height": 12})).unwrap();
    bitmap_action_set(&mut rgb);
    rgb.execute("actions.record", json!({"name": "Parent"})).unwrap();
    let refused = rgb.execute("actions.play", json!({"action": "Bitmap Output"})).unwrap();
    assert_eq!(refused["ran"], 0, "{refused}");
    assert_eq!(refused["failed"]["errorCode"], json!("command_disabled"), "{refused}");
    rgb.execute("actions.stop", json!({})).unwrap();
    assert_eq!(steps_of(&rgb, "Parent"), vec![ActionStep::new("actions.play", json!({"action": "Bitmap Output"}))]);
}

#[test]
fn successful_and_no_branch_recorded_calls_still_record() {
    let room = Room::new(None);
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 24, "height": 12, "mode": "grayscale", "resolution": 72, "background": "white"})).unwrap();
    bitmap_action_set(&mut s);
    s.execute("actions.record", json!({"name": "Parent"})).unwrap();
    s.execute("actions.play", json!({"action": "Bitmap Output"})).unwrap();
    s.execute("actions.conditional", json!({"if": "never", "then": "Bitmap Output", "else": null})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    assert_eq!(
        steps_of(&s, "Parent"),
        vec![
            ActionStep::new("actions.play", json!({"action": "Bitmap Output"})),
            ActionStep::new("actions.conditional", json!({"if": "never", "then": "Bitmap Output", "else": null}))
        ]
    );
    let _ = room;
}

#[test]
fn image_size_that_does_not_fit_fails_and_leaves_the_document_alone() {
    let room = Room::new(None);
    let mut s = new_doc();
    let before = state(&s);
    room.set(Some(SMALL));
    let err = s.execute("image.imageSize", json!({"width": 12000, "height": 9000})).unwrap_err().to_string();
    assert!(err.contains("Not enough memory to resize the image to 12000 x 9000 px"), "{err}");
    assert_eq!(state(&s), before);
    // Only changing the resolution allocates nothing, so it still goes through.
    s.execute("image.imageSize", json!({"resolution": 150, "resample": "none"})).unwrap();
    room.set(None);
    s.execute("image.imageSize", json!({"width": 800, "height": 600})).unwrap();
    assert_eq!(state(&s).3, (800, 600));
}

/// A smart-object re-render that doesn't fit is refused by name (its own error); the commands
/// that re-render after an edit keep the layer's last appearance instead of failing.
#[test]
fn smart_object_render_that_does_not_fit_is_refused_by_name() {
    let room = Room::new(None);
    let dir = tempfile::tempdir().unwrap();
    let path = png(dir.path(), "src.png", 1500, 1500, "#12ab34");
    let bytes = std::fs::read(&path).unwrap();
    let fmt = PixelFormat::new(ColorMode::Rgb, SampleType::U8, true);
    room.set(Some(SMALL));
    let err = photocraft_engine::smart_cmds::source_image("src.png", &bytes, fmt).unwrap_err().to_string();
    assert!(err.contains("Not enough memory to render the smart object \u{201c}src.png\u{201d}"), "{err}");
    room.set(None);
    assert!(photocraft_engine::smart_cmds::source_image("src.png", &bytes, fmt).is_ok());
}

#[test]
fn layered_psd_is_refused_before_decode_without_changing_the_document() {
    use craft_psd::{Compression, LayerSpec, PixelData, PsdBuilder};

    let room = Room::new(None);
    const SIDE: u32 = 256;
    const LAYERS: usize = 24;
    let pixels = u64::from(SIDE) * u64::from(SIDE);
    let mut builder = PsdBuilder::new(SIDE, SIDE).compression(Compression::Rle);
    for layer in 0..LAYERS {
        // Nonuniform, opaque pixels populate each full-canvas surface while remaining compressible.
        let rgba: Vec<u8> = (0..SIDE * SIDE).flat_map(|i| [((i / SIDE + layer as u32) % 256) as u8, 80, 160, 255]).collect();
        builder.push_layer(LayerSpec::new(format!("layer {layer}"), 0, 0, SIDE, SIDE, PixelData::Rgba8(rgba)));
    }
    let bytes = builder.to_bytes().unwrap();
    let budget = pixels * photocraft_engine::memory_gate::SMART_RENDER_BYTES_PER_PX + bytes.len() as u64;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("layers.psd");
    std::fs::write(&path, &bytes).unwrap();
    let mut s = new_doc();
    let before = state(&s);
    room.set(Some(headroom::RESERVE));
    for cmd in ["file.placeEmbedded", "file.placeLinked"] {
        assert!(s.execute(cmd, json!({"path": path})).unwrap_err().to_string().contains("Not enough memory"));
        assert_eq!(state(&s), before);
    }
    let fmt = PixelFormat::new(ColorMode::Rgb, SampleType::U8, true);
    assert!(photocraft_engine::smart_cmds::source_image("layers.psd", &bytes, fmt).is_err());

    // The layers make the need bigger but bounded, so the error names it.
    let err = s.execute("file.placeEmbedded", json!({"path": path})).unwrap_err().to_string();
    assert!(err.contains("MB"), "{err}");

    // This budget passed the old canvas-only estimate even though the layers retain more.
    room.set(Some(headroom::RESERVE + budget));
    for cmd in ["file.placeEmbedded", "file.placeLinked"] {
        assert!(s.execute(cmd, json!({"path": path})).unwrap_err().to_string().contains("Not enough memory"));
        assert_eq!(state(&s), before);
    }
    assert!(photocraft_engine::smart_cmds::source_image("layers.psd", &bytes, fmt).is_err());
}

#[test]
fn small_flat_psd_still_places_and_renders() {
    let room = Room::new(Some(SMALL));
    // Two-by-two RGB PSD: empty color, resource and layer sections, raw planar pixels.
    let mut bytes = b"8BPS\0\x01\0\0\0\0\0\0\0\x03\0\0\0\x02\0\0\0\x02\0\x08\0\x03".to_vec();
    bytes.extend_from_slice(&[0; 12]);
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&[128; 12]);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("flat.psd");
    std::fs::write(&path, &bytes).unwrap();
    let mut s = new_doc();
    let before = state(&s);
    s.execute("file.placeEmbedded", json!({"path": path})).unwrap();
    assert_eq!(state(&s).2, before.2 + 1);
    let fmt = PixelFormat::new(ColorMode::Rgb, SampleType::U8, true);
    assert!(photocraft_engine::smart_cmds::source_image("flat.psd", &bytes, fmt).is_ok());
    drop(room);
}

/// Every Photoshop file has image resources (resolution, ICC profile, thumbnail); they hold no
/// pixels, so a PSD that has them, flat or with a few layers, still places and renders when the
/// memory is there.
#[test]
fn a_psd_with_image_resources_places_and_renders_when_it_fits() {
    use craft_psd::{LayerSpec, PixelData, PsdBuilder};

    let room = Room::new(Some(headroom::RESERVE + 256 * MIB));
    const SIDE: u32 = 64;
    let rgba = |r: u8| -> Vec<u8> { (0..SIDE * SIDE).flat_map(|_| [r, 80, 160, 255]).collect() };
    let mut flat = PsdBuilder::new(SIDE, SIDE).resolution(72.0);
    flat.composite(PixelData::Rgba8(rgba(10)));
    let mut layered = PsdBuilder::new(SIDE, SIDE).resolution(150.0);
    for (i, r) in [20u8, 30].into_iter().enumerate() {
        layered.push_layer(LayerSpec::new(format!("layer {i}"), 0, 0, SIDE, SIDE, PixelData::Rgba8(rgba(r))));
    }
    let dir = tempfile::tempdir().unwrap();
    let fmt = PixelFormat::new(ColorMode::Rgb, SampleType::U8, true);
    let mut s = new_doc();
    for (name, builder) in [("resources.psd", flat), ("resources-layers.psd", layered)] {
        let bytes = builder.to_bytes().unwrap();
        // No color-mode data for RGB, then a non-empty image resources section.
        assert_ne!(&bytes[30..34], &[0u8; 4][..], "{name} has image resources");
        assert!(photocraft_engine::smart_cmds::source_image(name, &bytes, fmt).is_ok(), "{name}");
        let path = dir.path().join(name);
        std::fs::write(&path, &bytes).unwrap();
        let before = state(&s);
        s.execute("file.placeEmbedded", json!({"path": path})).unwrap();
        assert_eq!(state(&s).2, before.2 + 1, "{name}");
    }
    drop(room);
}

/// A PSD with no safe bound (here 16-bit) is refused whatever the free memory, so the error
/// doesn't suggest freeing some.
#[test]
fn a_psd_without_a_bound_says_to_flatten_it() {
    let room = Room::new(Some(headroom::RESERVE + 1024 * MIB));
    let mut bytes = b"8BPS\0\x01\0\0\0\0\0\0\0\x03\0\0\0\x02\0\0\0\x02\0\x10\0\x03".to_vec();
    bytes.extend_from_slice(&[0; 14]);
    bytes.extend_from_slice(&[128; 24]);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("deep.psd");
    std::fs::write(&path, &bytes).unwrap();
    let mut s = new_doc();
    let before = state(&s);
    let err = s.execute("file.placeEmbedded", json!({"path": path})).unwrap_err().to_string();
    assert!(!err.contains("Purge"), "freeing memory cannot help an unbounded source: {err}");
    assert!(err.contains("flatten"), "{err}");
    assert_eq!(state(&s), before);
    drop(room);
}

#[test]
fn a_smart_object_edit_under_low_memory_keeps_its_appearance() {
    let room = Room::new(None);
    let dir = tempfile::tempdir().unwrap();
    let path = png(dir.path(), "edit.png", 1500, 1500, "#a1b2c3");
    let mut s = new_doc();
    s.execute("file.placeEmbedded", json!({"path": path})).unwrap();
    let before = state(&s);
    room.set(Some(SMALL));
    s.execute("edit.transform", json!({"scaleX": 50, "scaleY": 50})).unwrap();
    assert_eq!(state(&s).2, before.2, "the layer is still there");
}

/// A sparse document holds few pixels, but its flattened copy fills the canvas.
#[test]
fn a_flattened_copy_of_a_sparse_document_is_refused_before_it_is_flattened() {
    let room = Room::new(None);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("copy.pcraft");
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 3000, "height": 3000, "background": "transparent"})).unwrap();
    let before = state(&s);
    let copy = json!({"path": path.to_string_lossy(), "layers": false});
    room.set(Some(SMALL));
    let err = s.execute("file.saveACopy", copy.clone()).unwrap_err().to_string();
    assert!(err.contains("Not enough memory to flatten the copy"), "{err}");
    assert!(!path.exists());
    assert_eq!(state(&s), before);
    room.set(None);
    s.execute("file.saveACopy", copy).unwrap();
    assert!(path.exists());
}

/// A path far past the canvas draws a mask several canvases wide (#29268), and a feather holds three.
#[test]
fn make_selection_that_does_not_fit_leaves_the_selection_and_history() {
    let room = Room::new(None);
    let mut s = new_doc();
    let far = json!({"closed": true, "knots": [[-900, -900], [1300, -900], [1300, 1200], [-900, 1200]]});
    s.execute("path.set", json!({"name": "work", "path": {"subpaths": [far]}})).unwrap();
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    let selected = |s: &Session| s.active().unwrap().doc.selection.as_ref().map(|selection| selection.content_bounds());
    let (before, selection) = (state(&s), selected(&s));
    let room_for_one = headroom::RESERVE + 2200 * 2100 * 5 + MIB;
    for (available, feather, fits) in [(SMALL, 0, false), (room_for_one, 5, false), (room_for_one, 0, true)] {
        room.set(Some(available));
        let made = s.execute("path.toSelection", json!({"feather": feather}));
        assert_eq!(made.is_ok(), fits, "feather {feather}, {available} bytes: {made:?}");
        if let Err(err) = made {
            assert!(err.to_string().contains("Not enough memory to make the selection"), "{err}");
            assert_eq!(state(&s), before);
            assert_eq!(selected(&s), selection, "the selection is kept");
        }
    }
}

/// The moved piece drops before the command runs, so the refusal takes the drop back.
#[test]
fn make_selection_that_does_not_fit_leaves_a_floating_piece_floating() {
    let room = Room::new(None);
    let mut s = new_doc();
    let far = json!({"closed": true, "knots": [[-900, -900], [1300, -900], [1300, 1200], [-900, 1200]]});
    s.execute("path.set", json!({"name": "work", "path": {"subpaths": [far]}})).unwrap();
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    s.execute("select.float", json!({"dx": 3})).unwrap();
    let before = state(&s);
    for id in ["path.toSelection", "path.addToSelection", "path.subtractFromSelection", "path.intersectWithSelection"] {
        room.set(Some(SMALL));
        let err = s.execute(id, json!({})).unwrap_err().to_string();
        assert!(err.contains("Not enough memory to make the selection"), "{id}: {err}");
        assert!(s.active().unwrap().floating.is_some(), "{id}: the piece still floats");
        assert_eq!(state(&s), before, "{id}");
    }
}

/// A path with no pixel on the canvas selects nothing by itself, which needs no mask, so low memory does not refuse it (#29268).
#[test]
fn make_selection_that_selects_nothing_is_not_refused_for_its_mask() {
    let room = Room::new(None);
    let mut s = new_doc();
    let corners = |x0: i32, x1: i32| json!({"closed": true, "knots": [[x0, -900], [x1, -900], [x1, 1100], [x0, 1100]]});
    let selected = |s: &Session| s.active().unwrap().doc.selection.is_some();
    for (x0, x1, off_canvas) in [(500, 2000, true), (-900, 1300, false)] {
        s.execute("path.set", json!({"name": "work", "path": {"subpaths": [corners(x0, x1)]}})).unwrap();
        room.set(Some(SMALL));
        for mode in ["replace", "add", "subtract", "intersect"] {
            let made = s.execute("path.toSelection", json!({"feather": 5, "mode": mode}));
            assert_eq!(made.is_ok(), off_canvas, "{mode}: a path across the canvas is drawn, so refused: {made:?}");
            assert!(!selected(&s), "{mode}");
        }
    }
    // A path off the canvas replaces the selection with nothing.
    s.execute("path.set", json!({"name": "work", "path": {"subpaths": [corners(500, 2000)]}})).unwrap();
    room.set(None);
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    room.set(Some(SMALL));
    let made = s.execute("path.toSelection", json!({"feather": 5})).unwrap();
    assert_eq!(made["selected"], json!(false));
    assert!(!selected(&s));
}

#[test]
fn everything_passes_without_a_simulation() {
    let _room = Room::new(None);
    assert!(photocraft_engine::memory_gate::ensure("do anything", 64 << 30).is_ok());
    assert!(photocraft_engine::memory_gate::ensure_for_save("save", 64 << 30).is_ok());
}

#[test]
fn the_save_wording_leads_with_freeing_memory_and_keeps_the_document() {
    let room = Room::new(Some(SMALL));
    let err = photocraft_engine::memory_gate::ensure_for_save("save \u{201c}a.psd\u{201d}", 900 * MIB).unwrap_err().to_string();
    assert!(err.starts_with("Not enough memory to save \u{201c}a.psd\u{201d} (it needs about 900 MB)."), "{err}");
    assert!(err.contains("Edit \u{203a} Purge \u{203a} All"), "{err}");
    assert!(err.contains("still open"), "{err}");
    drop(room);
}

/// Contract that follows a lasso past the canvas reads a window of several canvases, so it asks
/// the gate first and, refused, leaves the selection and history as they were.
#[test]
fn contract_of_an_enlarged_window_that_does_not_fit_leaves_the_selection_alone() {
    let room = Room::new(None);
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    // A thin strip across the canvas, and a thin one down it: Add keeps the first outside the second.
    s.execute("select.lasso", json!({"points": [[-1000, 100], [1400, 100], [1400, 110], [-1000, 110]]})).unwrap();
    s.execute("select.lasso", json!({"points": [[100, -1000], [110, -1000], [110, 1300], [100, 1300]], "mode": "add"})).unwrap();
    let bounds = |s: &Session| s.active().unwrap().doc.selection.as_ref().unwrap().content_bounds();
    let before = (state(&s), bounds(&s));

    // 75 MiB lies between the old three-mask estimate and the four-mask budget.
    for available in [75, 16] {
        room.set(Some(headroom::RESERVE + available * MIB));
        for radius in [1, 2] {
            let err = s.execute("select.modify.contract", json!({"radius": radius, "applyAtCanvasBounds": true})).unwrap_err().to_string();
            assert!(err.contains("Not enough memory to contract the selection"), "{err}");
            assert_eq!((state(&s), bounds(&s)), before);
        }
    }

    // Unchecked reads the canvas alone, which fits.
    s.execute("select.modify.contract", json!({"radius": 1, "applyAtCanvasBounds": false})).unwrap();
    s.execute("history.undo", json!({})).unwrap();
    assert_eq!(bounds(&s), before.1);

    room.set(Some(headroom::RESERVE + 96 * MIB));
    s.execute("select.modify.contract", json!({"radius": 1, "applyAtCanvasBounds": true})).unwrap();
    assert_ne!(bounds(&s), before.1);
}

/// The drop moves the selection across the canvas edge, where checked Contract needs a larger mask.
#[test]
fn contract_that_does_not_fit_restores_the_floating_selection() {
    let room = Room::new(None);
    let mut s = new_doc();
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    s.execute("select.float", json!({"dx": -15})).unwrap();
    let bounds = |s: &Session| s.active().unwrap().doc.selection.as_ref().unwrap().content_bounds();
    let before = (state(&s), bounds(&s));
    let contract = json!({"radius": 1, "applyAtCanvasBounds": true});

    room.set(Some(headroom::RESERVE));
    let err = s.execute("select.modify.contract", contract.clone()).unwrap_err().to_string();
    assert!(err.contains("Not enough memory to contract the selection"), "{err}");
    assert_eq!((state(&s), bounds(&s)), before);
    assert!(s.active().unwrap().floating.is_some());

    room.set(None);
    s.execute("select.modify.contract", contract).unwrap();
    assert!(s.active().unwrap().floating.is_none());
    assert!(bounds(&s).x0 < 0);
}

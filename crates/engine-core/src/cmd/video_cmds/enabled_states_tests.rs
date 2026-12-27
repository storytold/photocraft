//! #30678: Layer › Video Layers offers a frame command only while it can act on the current frame.

use serde_json::{Value, json};

use super::tests::{paint, tmpdir, write_png};
use crate::Session;

const FRAMES: &str = "layer.videoLayers.";
/// The table's columns, Restore Frame and Restore All Frames apart.
const COLUMNS: [&str; 6] = ["insertBlankFrame", "deleteFrame", "duplicateFrame", "restoreFrame", "restoreAllFrames", "reloadFrame"];
/// Enabled for one video layer, whatever its frames hold.
const ALWAYS: [&str; 2] = ["showAlteredVideo", "rasterize"];
const NOT_PART: [&str; 2] = ["layer.videoLayers.interpretFootage", "layer.rasterize.video"];

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 12})).unwrap();
    s
}

/// A blank video layer of three frames, the first one shown.
fn blank() -> Session {
    let mut s = session();
    s.execute("timeline.create", json!({"duration": 3, "fps": 24})).unwrap();
    s.execute("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap();
    s
}

/// A video layer with the footage of two files, the first one shown.
fn footage(name: &str) -> Session {
    let dir = tmpdir(&format!("states-{name}"));
    for (i, color) in ["#ff0000", "#00ff00"].iter().enumerate() {
        write_png(&format!("{dir}/f{i}.png"), 16, 12, color);
    }
    let mut s = session();
    s.execute("layer.videoLayers.newVideoLayerFromFile", json!({"path": dir})).unwrap();
    s.execute("timeline.setFrame", json!({"frame": 0})).unwrap();
    s
}

/// The enabled ones of `names`; a greyed one gives a reason and refuses the call without a history step.
fn enabled(s: &mut Session, names: &[&'static str]) -> Vec<&'static str> {
    let on = |s: &mut Session, name: &str| {
        let id = format!("{FRAMES}{name}");
        let Some(reason) = s.disabled_reason(&id) else { return true };
        assert!(!reason.is_empty(), "{id}");
        let steps = s.active().unwrap().history.entries();
        assert!(s.execute(&id, json!({})).unwrap_err().to_string().contains(&reason), "{id}");
        assert_eq!(s.active().unwrap().history.entries(), steps, "{id}");
        false
    };
    names.iter().copied().filter(|name| on(s, name)).collect()
}

fn set_frame(s: &mut Session, frame: usize) {
    s.execute("timeline.setFrame", json!({"frame": frame})).unwrap();
}

#[test]
fn a_footage_layer_restores_paint_and_reloads() {
    let mut s = footage("table");
    assert_eq!(enabled(&mut s, &COLUMNS), ["reloadFrame"]);
    paint(&mut s);
    assert_eq!(enabled(&mut s, &COLUMNS), ["restoreFrame", "restoreAllFrames", "reloadFrame"], "at once, before the playhead moves");
    assert_eq!(enabled(&mut s, &ALWAYS), ALWAYS);
    s.execute("layer.videoLayers.restoreFrame", json!({})).unwrap();
    assert_eq!(enabled(&mut s, &COLUMNS), ["reloadFrame"]);
}

#[test]
fn a_blank_layer_takes_frames_and_restores_paint() {
    let mut s = blank();
    assert_eq!(enabled(&mut s, &COLUMNS), ["insertBlankFrame", "deleteFrame"]);
    paint(&mut s);
    assert_eq!(enabled(&mut s, &COLUMNS), COLUMNS[..5]);
    assert_eq!(enabled(&mut s, &ALWAYS), ALWAYS);
    assert!(s.undo());
    assert_eq!(enabled(&mut s, &COLUMNS), ["insertBlankFrame", "deleteFrame"], "undone");
}

#[test]
fn restore_all_frames_follows_paint_on_any_frame() {
    for (mut s, rest) in [(blank(), vec!["insertBlankFrame", "deleteFrame"]), (footage("any"), vec!["reloadFrame"])] {
        paint(&mut s);
        set_frame(&mut s, 1);
        let mut on = enabled(&mut s, &COLUMNS);
        assert!(on.contains(&"restoreAllFrames"), "{on:?}");
        on.retain(|name| *name != "restoreAllFrames");
        assert_eq!(on, rest, "this frame is not painted");
        // The original footage is shown instead of the painted frame.
        s.execute("layer.videoLayers.showAlteredVideo", json!({})).unwrap();
        assert!(enabled(&mut s, &COLUMNS).contains(&"restoreAllFrames"));
        s.execute("layer.videoLayers.restoreAllFrames", json!({})).unwrap();
        assert_eq!(enabled(&mut s, &COLUMNS), rest);
    }
}

#[test]
fn several_selected_layers_grey_the_frame_commands() {
    let mut s = blank();
    paint(&mut s);
    let first: Value = json!(s.active().unwrap().active_layer.unwrap().0);
    s.execute("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap();
    s.execute("layer.select", json!({"layer": first, "mode": "add"})).unwrap();
    assert_eq!(enabled(&mut s, &COLUMNS), [""; 0]);
    assert_eq!(enabled(&mut s, &ALWAYS), [""; 0]);
    assert!(NOT_PART.iter().all(|id| s.is_enabled(id)), "these keep their state");
}

/// Resizing gives the frames and their footage pixels of their own, which are still the same.
#[test]
fn an_edit_of_the_whole_stack_is_no_paint() {
    let mut s = footage("resized");
    s.execute("image.imageSize", json!({"width": 32, "height": 24})).unwrap();
    assert_eq!(enabled(&mut s, &COLUMNS), ["reloadFrame"]);
    paint(&mut s);
    assert_eq!(enabled(&mut s, &COLUMNS), ["restoreFrame", "restoreAllFrames", "reloadFrame"]);
}

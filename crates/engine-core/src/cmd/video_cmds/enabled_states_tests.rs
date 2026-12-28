//! #30678: Layer › Video Layers offers a frame command only while it can act on the current frame.

use photocraft_raster::Surface;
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

#[test]
fn an_erased_frame_is_no_longer_painted() {
    let mut s = blank();
    paint(&mut s);
    s.edit("Erase", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().write_pixel(1, 1, &[0.0; 4]);
        Ok(())
    })
    .unwrap();
    assert_eq!(enabled(&mut s, &COLUMNS), ["insertBlankFrame", "deleteFrame"]);
}

/// The Eraser clears the alpha and leaves the colour the frame was painted in.
#[test]
fn a_frame_erased_with_the_eraser_is_no_longer_painted() {
    let mut s = blank();
    paint(&mut s);
    s.edit("Erase", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().write_pixel(1, 1, &[0.0, 0.0, 1.0, 0.0]);
        Ok(())
    })
    .unwrap();
    assert_eq!(enabled(&mut s, &COLUMNS), ["insertBlankFrame", "deleteFrame"]);
}

/// Past the end of a layer its last frame is the one shown, so Delete Frame removes that one, as Duplicate Frame
/// copies it.
#[test]
fn delete_frame_past_the_last_frame_removes_the_one_shown() {
    let mut s = session();
    s.execute("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap();
    paint(&mut s);
    s.execute("layer.videoLayers.insertBlankFrame", json!({})).unwrap();
    s.execute("timeline.setProps", json!({"duration": 5})).unwrap();
    set_frame(&mut s, 4);
    s.execute("layer.videoLayers.deleteFrame", json!({})).unwrap();
    let st = s.active().unwrap();
    let video = st.doc.layer(st.active_layer.unwrap()).unwrap().video.as_ref().unwrap();
    assert_eq!(video.frames.len(), 1);
    assert!(video.frames[0].has_content(), "the blank frame shown is the one removed");
}

/// Past the end of a layer its last frame is shown and painted, so that is the one the commands act on.
#[test]
fn past_the_last_frame_the_commands_act_on_the_one_shown() {
    let mut s = session();
    s.execute("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap();
    s.execute("timeline.setProps", json!({"duration": 3})).unwrap();
    set_frame(&mut s, 2);
    paint(&mut s);
    let frames = |s: &Session| {
        let st = s.active().unwrap();
        st.doc.layer(st.active_layer.unwrap()).unwrap().video.as_ref().unwrap().frames.clone()
    };
    s.execute("layer.videoLayers.duplicateFrame", json!({})).unwrap();
    assert_eq!(frames(&s).len(), 2);
    assert!(frames(&s)[0] == frames(&s)[1] && frames(&s)[0].has_content());
    s.execute("layer.videoLayers.restoreFrame", json!({})).unwrap();
    assert!(!frames(&s)[1].has_content() && frames(&s)[0].has_content());
}

/// The shown frame and the footage of the first frame of the active video layer.
fn shown_and_footage(s: &Session) -> (Surface, Surface) {
    let st = s.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    (layer.surface().unwrap().clone(), layer.video.as_ref().unwrap().original_frames.as_ref().unwrap()[0].clone())
}

fn float(s: &mut Session, x: i32, dx: i32, copy: bool) {
    s.execute("select.rect", json!({"x": x, "y": 0, "width": 4, "height": 12})).unwrap();
    s.execute("select.float", json!({"dx": dx, "dy": 0, "copy": copy})).unwrap();
}

#[test]
fn floating_channel_edits_count_only_when_they_change_the_video_frame() {
    let mut s = footage("floating-channel");
    s.tools.background = [1.0; 4];
    // The footage is solid red. A copy changes nothing, but the white background fills a cut with green.
    for copy in [true, false] {
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 12})).unwrap();
        s.execute("select.float", json!({"target":{"color":1}, "dx":6, "copy":copy})).unwrap();
        assert_eq!(s.disabled_reason("layer.videoLayers.restoreFrame").is_none(), !copy);
        assert!(crate::float_cmds::floating(s.active().unwrap()).is_some());
        s.execute("select.drop", json!({})).unwrap();
        assert_eq!(s.disabled_reason("layer.videoLayers.restoreFrame").is_none(), !copy);
    }
}

/// Moved pixels float over the frame until they drop: the screen shows it altered.
#[test]
fn floating_pixels_count_as_paint_on_the_current_frame() {
    let mut s = footage("floating");
    float(&mut s, 0, 6, false);
    assert_eq!(enabled(&mut s, &COLUMNS), ["restoreFrame", "restoreAllFrames", "reloadFrame"]);
    s.execute("layer.videoLayers.restoreFrame", json!({})).unwrap();
    let (shown, original) = shown_and_footage(&s);
    assert!(shown.same_pixels(&original));
}

/// The drop can put the frame back to its footage: the refusal then leaves the piece floating and adds no step.
#[test]
fn a_restore_refused_after_the_drop_leaves_the_piece_floating() {
    let mut s = footage("put-back");
    s.edit("Erase", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        (0..4).for_each(|x| (0..12).for_each(|y| surface.write_pixel(x, y, &[0.0; 4])));
        Ok(())
    })
    .unwrap();
    float(&mut s, 6, -6, true);
    let steps = s.active().unwrap().history.entries();
    for (name, reason) in [("restoreFrame", "the current frame is not painted"), ("restoreAllFrames", "no frame is painted")] {
        let error = s.execute(&format!("{FRAMES}{name}"), json!({})).unwrap_err().to_string();
        assert!(error.contains(reason), "{name}: {error}");
        let st = s.active().unwrap();
        assert!(crate::float_cmds::floating(st).is_some(), "{name}");
        assert_eq!(st.history.entries(), steps, "{name}");
        let (shown, original) = shown_and_footage(&s);
        assert!(!shown.same_pixels(&original), "{name}");
    }
}

/// Reload Frame judges paint as the menu does: a transparent part painted and erased again is no paint.
#[test]
fn an_erased_frame_of_transparent_footage_follows_the_file_on_reload() {
    let dir = tmpdir("states-reload-erased");
    let file = format!("{dir}/f.png");
    write_png(&file, 16, 12, "transparent");
    let mut s = session();
    s.execute("layer.videoLayers.newVideoLayerFromFile", json!({"path": file})).unwrap();
    paint(&mut s);
    s.edit("Erase", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().write_pixel(1, 1, &[0.0, 0.0, 1.0, 0.0]);
        Ok(())
    })
    .unwrap();
    write_png(&file, 16, 12, "#00ff00");
    s.execute("layer.videoLayers.reloadFrame", json!({})).unwrap();
    let (shown, original) = shown_and_footage(&s);
    assert!(shown.has_content() && shown.same_pixels(&original));
    assert_eq!(enabled(&mut s, &COLUMNS), ["reloadFrame"]);
}

/// A copy that lands on pixels it equals leaves the frame as it is: dropping it is no paint, so Restore stays greyed.
#[test]
fn floating_pixels_that_change_nothing_are_no_paint() {
    let mut s = footage("same-copy");
    float(&mut s, 0, 6, true);
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some());
    assert_eq!(enabled(&mut s, &COLUMNS), ["reloadFrame"]);
}

/// A reload refused after the drop (the file is gone) leaves the piece floating and adds no step.
#[test]
fn a_reload_refused_after_the_drop_leaves_the_piece_floating() {
    let dir = tmpdir("states-reload-refused");
    let file = format!("{dir}/f.png");
    write_png(&file, 16, 12, "#ff0000");
    let mut s = session();
    s.execute("layer.videoLayers.newVideoLayerFromFile", json!({"path": file})).unwrap();
    float(&mut s, 0, 6, false);
    std::fs::remove_file(&file).unwrap();
    let steps = s.active().unwrap().history.entries();
    assert!(s.execute("layer.videoLayers.reloadFrame", json!({})).is_err());
    let st = s.active().unwrap();
    assert!(crate::float_cmds::floating(st).is_some());
    assert_eq!(st.history.entries(), steps);
}

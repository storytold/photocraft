//! Rasterize › Layer on a video layer does what Rasterize › Video does (#30592).

use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::json;

use crate::{EngineError, Session};

/// A document with a blank video layer (active) holding a red rectangle, and its id.
fn with_video() -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    let id = LayerId(s.execute("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap()["layer"].as_u64().unwrap());
    s.edit("paint", |doc, _| {
        let surf = crate::pixels_mut(doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?)?;
        let red = photocraft_raster::from_rgba(&surf.format(), [1.0, 0.0, 0.0, 1.0]);
        surf.fill_rect(Rect::new(1, 1, 3, 2), &red);
        Ok(())
    })
    .unwrap();
    (s, id)
}

fn layer(s: &Session, id: LayerId) -> photocraft_doc::Layer {
    s.active().unwrap().doc.layer(id).unwrap().clone()
}

fn pixels(s: &Session, id: LayerId) -> Vec<f32> {
    let photocraft_doc::LayerContent::Raster(surf) = layer(s, id).content else { panic!("not a pixel layer") };
    let mut out = Vec::new();
    for y in 0..8 {
        for x in 0..8 {
            out.extend(surf.pixel(x, y));
        }
    }
    out
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.entries().len()
}

#[test]
fn layer_is_enabled_on_a_video_layer() {
    let (s, _) = with_video();
    assert!(s.is_enabled("layer.rasterize.video"));
    assert!(s.is_enabled("layer.rasterize.layer"));
}

#[test]
fn layer_gives_the_pixels_of_rasterize_video_in_one_undoable_step() {
    let (mut by_video, id) = with_video();
    by_video.execute("layer.videoLayers.duplicateFrame", json!({})).unwrap();
    by_video.execute("layer.rasterize.video", json!({})).unwrap();
    let (mut by_layer, id2) = with_video();
    by_layer.execute("layer.videoLayers.duplicateFrame", json!({})).unwrap();
    let frames_before = frame_count(&by_layer, id2).unwrap();
    assert!(frames_before > 1, "a several-frame video layer");
    let before = steps(&by_layer);
    by_layer.execute("layer.rasterize.layer", json!({})).unwrap();
    assert!(layer(&by_layer, id2).video.is_none(), "now a pixel layer");
    assert_eq!(pixels(&by_layer, id2), pixels(&by_video, id));
    assert_eq!(steps(&by_layer), before + 1, "one history state");
    by_layer.execute("edit.undo", json!({})).unwrap();
    assert_eq!(frame_count(&by_layer, id2), Some(frames_before), "Undo restores every frame");
}

fn frame_count(s: &Session, id: LayerId) -> Option<usize> {
    layer(s, id).video.as_ref().map(|v| v.frames.len())
}

/// A video layer with a vector mask next to a pixel layer: the command still rasterizes the mask, as before, and the
/// video layer keeps its frames.
#[test]
fn a_video_layer_with_a_vector_mask_among_several_layers_still_has_its_mask_rasterized() {
    let (mut s, video) = with_video();
    s.execute("layer.vectorMask.revealAll", json!({})).unwrap();
    assert!(layer(&s, video).vector_mask.is_some());
    let frames_before = frame_count(&s, video);
    s.execute("layer.new.layer", json!({})).unwrap();
    let pixel = s.active().unwrap().active_layer.unwrap();
    select(&mut s, &[video, pixel]);
    s.execute("layer.rasterize.layer", json!({})).unwrap();
    let l = layer(&s, video);
    assert!(l.vector_mask.is_none(), "the vector mask is rasterized");
    assert_eq!(frame_count(&s, video), frames_before, "the frames stay");
}

#[test]
fn all_layers_still_leaves_video_layers_alone() {
    let (mut s, id) = with_video();
    s.execute("layer.rasterize.allLayers", json!({})).unwrap();
    assert!(layer(&s, id).video.is_some());
}

/// Selects `ids` (the first replaces the selection, the others are added).
fn select(s: &mut Session, ids: &[LayerId]) {
    for (i, id) in ids.iter().enumerate() {
        s.execute("layer.select", json!({"layer": id.0, "mode": if i == 0 { "replace" } else { "add" }})).unwrap();
    }
    assert_eq!(s.active().unwrap().selected_layers().len(), ids.len());
}

/// Several selected layers with a video layer among them: the video layer is left as it was, as on main. With only a
/// pixel layer next to it there is nothing to rasterize and the command is refused without a history step.
#[test]
fn a_video_layer_among_several_selected_layers_is_left_alone() {
    let (mut s, video) = with_video();
    s.execute("layer.new.layer", json!({})).unwrap();
    let pixel = s.active().unwrap().active_layer.unwrap();
    select(&mut s, &[video, pixel]);
    let before = steps(&s);
    assert!(s.execute("layer.rasterize.layer", json!({})).is_err(), "nothing to rasterize");
    assert!(layer(&s, video).video.is_some(), "the video layer keeps its frames");
    assert_eq!(steps(&s), before, "no history step");
}

/// The same selection with a layer that does have work: only that layer is converted.
#[test]
fn a_video_layer_next_to_a_fill_layer_keeps_its_frames_while_the_fill_is_rasterized() {
    let (mut s, video) = with_video();
    s.execute("layer.newFillLayer.solidColor", json!({"color": "#ff0000"})).unwrap();
    let fill = s.active().unwrap().active_layer.unwrap();
    select(&mut s, &[video, fill]);
    s.execute("layer.rasterize.layer", json!({})).unwrap();
    assert!(layer(&s, video).video.is_some(), "the video layer keeps its frames");
    assert!(matches!(layer(&s, fill).content, photocraft_doc::LayerContent::Raster(_)), "the fill layer is rasterized");
}

/// Moves the clip of video layer `id` to start after the playhead, as a clip dragged right on the Timeline does.
fn start_later(s: &mut Session, id: LayerId) {
    s.edit("move clip", |doc, _| {
        doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?.video.as_mut().ok_or(EngineError::NoLayer(id))?.start = 3;
        crate::video_cmds::sync(doc);
        Ok(())
    })
    .unwrap();
    assert!(!s.is_enabled("layer.rasterize.video"), "Rasterize › Video refuses before the clip starts");
}

/// Before the clip starts there is no frame to keep, so Rasterize › Video refuses; Rasterize › Layer keeps the
/// behaviour it had before it learnt video layers: nothing to rasterize, no history step, the frames stay.
#[test]
fn layer_leaves_a_video_layer_alone_before_its_clip_starts() {
    let (mut s, id) = with_video();
    start_later(&mut s, id);
    let frames_before = frame_count(&s, id);
    let before = steps(&s);
    assert!(s.execute("layer.rasterize.layer", json!({})).is_err(), "nothing to rasterize");
    assert_eq!(frame_count(&s, id), frames_before, "the frames stay");
    assert_eq!(steps(&s), before, "no history step");
}

/// The same with a vector mask: the mask is rasterized, as before, and the frames stay.
#[test]
fn before_its_clip_starts_a_video_layer_only_has_its_vector_mask_rasterized() {
    let (mut s, id) = with_video();
    s.execute("layer.vectorMask.revealAll", json!({})).unwrap();
    start_later(&mut s, id);
    let frames_before = frame_count(&s, id);
    s.execute("layer.rasterize.layer", json!({})).unwrap();
    assert!(layer(&s, id).vector_mask.is_none(), "the vector mask is rasterized");
    assert_eq!(frame_count(&s, id), frames_before, "the frames stay");
}

/// A session gate that runs Rasterize › Layer but refuses Rasterize › Video also stops Rasterize › Layer from dropping
/// a video layer's frames: it is refused before a history step starts.
#[test]
fn a_gate_that_refuses_rasterize_video_keeps_the_frames_of_a_video_layer() {
    let (mut s, id) = with_video();
    s.authorize = Some(|id, _| if id == "layer.rasterize.video" { Err(EngineError::Other("denied".into())) } else { Ok(()) });
    let frames_before = frame_count(&s, id);
    let before = steps(&s);
    let error = s.execute("layer.rasterize.layer", json!({})).unwrap_err().to_string();
    assert!(error.contains("denied"), "{error}");
    assert_eq!(frame_count(&s, id), frames_before, "the frames stay");
    assert_eq!(steps(&s), before, "no history step");
}

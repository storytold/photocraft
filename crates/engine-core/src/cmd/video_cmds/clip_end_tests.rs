//! #27131: past the end of its clip a video layer shows nothing, instead of holding its last frame
//! for the rest of the timeline.

use super::*;
use photocraft_doc::LayerId;
use serde_json::json;

/// Frames of the video layer's clip.
const CLIP: usize = 3;
/// Frames of the timeline the clip sits on, so the last ones are past the clip's end.
const TIMELINE: usize = 5;

/// The colour at the middle of the canvas.
fn middle(surface: &Surface) -> Vec<f32> {
    surface.pixel(4, 3)
}

/// Whether two pixels are the same colour to the eye of an 8-bit file.
fn same(a: &[f32], b: &[f32]) -> bool {
    a.iter().zip(b).take(3).all(|(x, y)| (x - y).abs() < 1.5 / 255.0)
}

/// The middle of the document's composite at the playhead.
fn composite(s: &Session) -> Vec<f32> {
    let doc = &s.active().unwrap().doc;
    middle(&photocraft_compose::flatten_to_surface(doc, doc.pixel_format(), None))
}

fn video(s: &Session, id: LayerId) -> &VideoData {
    s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap()
}

/// What the video layer shows at the playhead.
fn shown(s: &Session, id: LayerId) -> Surface {
    match &s.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Raster(surface) => surface.clone(),
        _ => panic!("a video layer is raster"),
    }
}

fn go_to(s: &mut Session, frame: usize) {
    s.execute("timeline.setFrame", json!({"frame": frame})).unwrap();
}

/// A white Background under a video layer whose clip of [`CLIP`] frames ends before the
/// [`TIMELINE`]-frame timeline does. Every frame of the clip is painted over the whole canvas in
/// its own grey, as the issue's document was. Returns the session with the playhead on frame 0,
/// the video layer, and the composite of the Background alone.
fn short_clip() -> (Session, LayerId, Vec<f32>) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 6, "background": "white"})).unwrap();
    let background = composite(&s);
    s.execute("timeline.create", json!({"duration": CLIP, "fps": 30})).unwrap();
    let id = LayerId(s.execute("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap()["layer"].as_u64().unwrap());
    // A new blank video layer lasts at least five seconds (#30667).
    s.edit("Shorten Clip", |doc, _| {
        doc.layer_mut(id).unwrap().video.as_mut().unwrap().frames.truncate(CLIP);
        Ok(())
    })
    .unwrap();
    for n in 0..CLIP {
        go_to(&mut s, n);
        let grey = 0.2 * (n + 1) as f32;
        s.edit("Paint", |doc, _| {
            if let Some(Layer { content: LayerContent::Raster(r), .. }) = doc.layer_mut(id) {
                r.fill_rect(photocraft_geom::Rect::from_xywh(0, 0, 8, 6), &[grey, grey, grey, 1.0]);
            }
            Ok(())
        })
        .unwrap();
    }
    s.execute("timeline.setProps", json!({"duration": TIMELINE})).unwrap();
    go_to(&mut s, 0);
    assert_eq!(video(&s, id).frames.len(), CLIP, "setup: the clip is shorter than the timeline");
    assert!(video(&s, id).frames.iter().all(|f| !same(&middle(f), &background)), "setup: every frame of the clip covers the Background");
    (s, id, background)
}

#[test]
fn past_the_end_of_its_clip_a_video_layer_adds_nothing_to_the_composite() {
    let (mut s, _, background) = short_clip();
    go_to(&mut s, CLIP - 1);
    assert!(!same(&composite(&s), &background), "the clip's last frame is still shown on its own frame");
    go_to(&mut s, CLIP);
    assert!(same(&composite(&s), &background), "one frame later only the Background is visible");
}

/// `store_layers` runs before every playhead move. From a frame past the end it must not write
/// the empty picture the layer shows there over a frame of the clip.
#[test]
fn coming_back_from_past_the_end_finds_every_frame_of_the_clip_unchanged() {
    let (mut s, id, _) = short_clip();
    let before = video(&s, id).frames.clone();
    go_to(&mut s, CLIP);
    go_to(&mut s, CLIP - 1);
    assert!(video(&s, id).frames == before, "no frame was overwritten");
    assert!(shown(&s, id) == before[CLIP - 1], "the layer shows its last frame again");
}

/// Render Video stores once and shows each frame on a copy of the document. Started with the playhead
/// past the end, it still writes the clip's last frame, and only the Background after it.
#[test]
fn render_video_writes_only_the_background_past_the_end_of_the_clip() {
    let (mut s, _, background) = short_clip();
    go_to(&mut s, TIMELINE - 1);
    let mut rendered = Vec::new();
    render_video_with(
        &s,
        &json!({"format": "png", "range": {"start": CLIP - 1, "end": CLIP}}),
        |_, bytes| {
            let doc = photocraft_io::import("frame.png", bytes).unwrap().document;
            rendered.push(middle(&photocraft_compose::flatten_to_surface(&doc, doc.pixel_format(), None)));
            Ok(())
        },
        |_, _| true,
    )
    .unwrap();
    assert_eq!(rendered.len(), 2, "the clip's last frame and the one after it");
    assert!(!same(&rendered[0], &background), "the clip's last frame is rendered with its picture");
    assert!(same(&rendered[1], &background), "the frame after it is the Background alone");
}

/// Without a timeline there is no playhead to be past the end: the layer shows its first frame,
/// also when the timeline is deleted while the layer shows nothing.
#[test]
fn without_a_timeline_the_layer_shows_its_first_frame() {
    let (mut s, id, _) = short_clip();
    go_to(&mut s, CLIP);
    s.execute("timeline.delete", json!({})).unwrap();
    assert!(shown(&s, id) == video(&s, id).frames[0], "the first frame is back");
}

/// Past the end of the clip no frame could keep an edit of the layer's pixels: it is refused with the reason, before
/// a history step is made, and works again on the clip's last frame.
#[test]
fn pixel_edits_are_refused_past_the_end_of_the_clip_and_work_on_its_last_frame() {
    let edits = [("filter.pixelate.mosaic", json!({"cellSize": 4})), ("image.adjustments.invert", json!({})), ("edit.clear", json!({}))];
    for (id, params) in edits {
        let (mut s, layer, _) = short_clip();
        s.execute("select.all", json!({})).unwrap();
        go_to(&mut s, CLIP);
        let steps = s.active().unwrap().history.past_len();
        let doc = s.active().unwrap().doc.clone();
        let refused = s.execute(id, params.clone()).expect_err(id).to_string();
        assert!(refused.contains(PAST_CLIP_END), "{id}: {refused}");
        assert_eq!(s.active().unwrap().history.past_len(), steps, "{id}: no history step");
        assert!(s.active().unwrap().doc == doc, "{id}: nothing changed");

        go_to(&mut s, CLIP - 1);
        s.execute(id, params).unwrap_or_else(|e| panic!("{id} on the last frame: {e}"));
        assert!(s.active().unwrap().history.past_len() > steps, "{id}: a step on the clip's last frame");
        assert!(!s.active().unwrap().doc.layer(layer).unwrap().surface().unwrap().content_bounds().is_empty() || id == "edit.clear");
    }
}

/// The playhead past the end of the clip, with everything selected.
fn past_the_end() -> (Session, LayerId) {
    let (mut s, layer, _) = short_clip();
    s.execute("select.all", json!({})).unwrap();
    go_to(&mut s, CLIP);
    (s, layer)
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

/// `id` is refused with the reason and leaves the document and its history alone.
fn refuses(s: &mut Session, id: &str, params: Value) {
    let (before, doc) = (steps(s), s.active().unwrap().doc.clone());
    let refused = s.execute(id, params).expect_err(id).to_string();
    assert!(refused.contains(PAST_CLIP_END), "{id}: {refused}");
    assert_eq!(steps(s), before, "{id}: no history step");
    assert!(s.active().unwrap().doc == doc, "{id}: nothing changed");
}

/// Move shifts every frame of the clip, so nothing is lost and it works, for one layer and for several.
#[test]
fn a_move_past_the_end_of_the_clip_moves_every_frame() {
    for several in [false, true] {
        let (mut s, id) = past_the_end();
        if several {
            s.execute("layer.new.layer", json!({})).unwrap();
            let other = s.active().unwrap().active_layer.unwrap().0;
            s.execute("layer.select", json!({"layers": [id.0, other]})).unwrap();
            assert_eq!(s.active().unwrap().selected_layers().len(), 2, "setup: both layers are selected");
        }
        let before = video(&s, id).frames.clone();
        s.execute("layer.translate", json!({"dx": 2, "dy": 0})).unwrap();
        for (moved, was) in video(&s, id).frames.iter().zip(&before) {
            assert_eq!(moved.pixel(1, 3)[3], 0.0, "uncovered by the move");
            assert!(same(&moved.pixel(4, 3), &was.pixel(2, 3)));
        }
        let moved = video(&s, id).frames.clone();
        go_to(&mut s, CLIP - 1);
        assert!(video(&s, id).frames == moved && shown(&s, id) == moved[CLIP - 1], "the clip keeps the move");
    }
}

/// Rasterize would leave an empty layer, and Free Transform would change only a linked mask.
#[test]
fn rasterize_and_transform_are_refused_past_the_end_of_the_clip() {
    let edits =
        [("layer.videoLayers.rasterize", json!({})), ("layer.rasterize.video", json!({})), ("edit.transform", json!({"rect": [0, 0, 8, 6], "scaleX": 50}))];
    for (id, params) in edits {
        let (mut s, layer) = past_the_end();
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        refuses(&mut s, id, params.clone());
        go_to(&mut s, CLIP - 1);
        s.execute(id, params).unwrap_or_else(|e| panic!("{id} on the last frame: {e}"));
        let l = s.active().unwrap().doc.layer(layer).unwrap();
        assert!(!l.surface().unwrap().content_bounds().is_empty(), "{id}: the frame is still shown");
    }
}

#[test]
fn stroke_path_is_refused_past_the_end_of_the_clip() {
    for tool in ["brush", "pencil", "eraser"] {
        let (mut s, _) = past_the_end();
        s.execute("select.deselect", json!({})).unwrap();
        s.execute("path.set", json!({"path": {"subpaths": [{"closed": false, "knots": [[1, 1], [6, 4]]}]}})).unwrap();
        refuses(&mut s, "path.stroke", json!({"tool": tool}));
        go_to(&mut s, CLIP - 1);
        s.execute("path.stroke", json!({"tool": tool})).unwrap_or_else(|e| panic!("{tool} on the last frame: {e}"));
    }
}

/// The mask has no frames: Stroke, like the other edits, still reaches it.
#[test]
fn a_mask_is_stroked_past_the_end_of_the_clip() {
    let (mut s, id) = past_the_end();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    let mask = |s: &Session| s.active().unwrap().doc.layer(id).unwrap().mask.as_ref().unwrap().surface.clone();
    let before = mask(&s);
    s.execute("select.all", json!({})).unwrap();
    s.execute("edit.stroke", json!({"target": "mask", "color": "#000000", "width": 1, "location": "inside"})).unwrap();
    assert!(mask(&s) != before, "the mask was stroked");
    refuses(&mut s, "edit.stroke", json!({"target": "pixels", "color": "#000000"}));
}

/// It cuts photos out of the whole image, whatever the selected layer shows.
#[test]
fn crop_and_straighten_photos_stays_available_past_the_end_of_the_clip() {
    let (s, _) = past_the_end();
    assert!(s.is_enabled("file.automate.cropAndStraightenPhotos"));
}

/// [`past_the_end`] with a floating piece. The layer has no pixels there to float, so it is a piece of its mask.
fn floating_past_the_end() -> Session {
    let (mut s, _) = past_the_end();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("select.all", json!({})).unwrap();
    s.execute("select.float", json!({"dx": 1, "dy": 1, "target": "mask"})).unwrap();
    s
}

/// A refused adjustment leaves a floating selection floating, without a history step.
#[test]
fn a_refused_adjustment_keeps_a_floating_selection_past_the_end_of_the_clip() {
    let mut s = floating_past_the_end();
    assert!(crate::float_cmds::drops_for(&s, "image.adjustments.invert"), "setup: a selection floats");
    for id in ["image.adjustments.invert", "image.autoTone"] {
        refuses(&mut s, id, json!({"target": "pixels"}));
        assert!(crate::float_cmds::drops_for(&s, id), "{id}: it still floats");
    }
}

/// Rasterize and Free Transform likewise.
#[test]
fn a_refused_rasterize_or_transform_keeps_a_floating_selection_past_the_end_of_the_clip() {
    let edits =
        [("layer.videoLayers.rasterize", json!({})), ("layer.rasterize.video", json!({})), ("edit.transform", json!({"rect": [0, 0, 8, 6], "scaleX": 50}))];
    for (id, params) in edits {
        let mut s = floating_past_the_end();
        refuses(&mut s, id, params);
        assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "{id}: it still floats");
    }
    // The presets find no pixels to turn, and say that.
    let mut s = floating_past_the_end();
    let before = steps(&s);
    s.execute("edit.transform.rotate180", json!({"target": "pixels"})).unwrap_err();
    assert_eq!(steps(&s), before, "no history step");
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "it still floats");
}

/// Cut takes a mask, an alpha channel or the Quick Mask by itself: no frame is touched, so it works.
#[test]
fn cut_reaches_a_mask_and_channels_past_the_end_of_the_clip_and_not_the_pixels() {
    let (mut s, id) = past_the_end();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("channel.new", json!({})).unwrap();
    s.execute("layer.select", json!({"layer": id.0})).unwrap();
    s.execute("select.all", json!({})).unwrap();
    let frames = video(&s, id).frames.clone();
    for params in [json!({"target": "mask"}), json!({"target": {"channel": 0}})] {
        s.execute("edit.cut", params.clone()).unwrap_or_else(|e| panic!("{params}: {e}"));
        assert!(video(&s, id).frames == frames, "{params}: no frame was changed");
    }
    s.execute("select.all", json!({})).unwrap();
    refuses(&mut s, "edit.cut", json!({"target": "pixels"}));
}

/// A group is transformed with the layers inside it, so a clip in it that has ended refuses it too.
#[test]
fn transforming_a_group_is_refused_past_the_end_of_a_clip_inside_it() {
    let (mut s, id) = past_the_end();
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("layer.groupLayers", json!({})).unwrap();
    assert_ne!(s.active().unwrap().active_layer, Some(id), "setup: the group is active");
    let transform = json!({"rect": [0, 0, 8, 6], "scaleX": 50});
    refuses(&mut s, "edit.transform", transform.clone());
    go_to(&mut s, CLIP - 1);
    s.execute("edit.transform", transform).unwrap();
}

/// The end counts from where the clip starts (#31263).
#[test]
fn a_clip_that_starts_later_ends_later() {
    let (mut s, id, background) = short_clip();
    s.edit("Move Clip", |doc, _| {
        doc.layer_mut(id).unwrap().video.as_mut().unwrap().start = 1;
        Ok(())
    })
    .unwrap();
    let frames = video(&s, id).frames.clone();
    for (frame, clear) in [(0, true), (1, false), (CLIP, false), (CLIP + 1, true)] {
        go_to(&mut s, frame);
        assert_eq!(same(&composite(&s), &background), clear, "frame {frame}");
    }
    refuses(&mut s, "filter.pixelate.mosaic", json!({"cellSize": 4}));
    go_to(&mut s, CLIP);
    assert!(video(&s, id).frames == frames, "no frame was overwritten");
}

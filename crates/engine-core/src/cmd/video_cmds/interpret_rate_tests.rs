//! Layer › Video Layers › Interpret Footage changes playback, editing, frame commands and
//! Render Video to follow the layer's interpreted frame rate (#27130).

use crate::cmd::color_cmds::ColorExt;
use photocraft_color::PixelFormat;
use photocraft_doc::{LayerId, VideoData, VideoSource};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::{Value, json};

use super::*;

const FRAMES: usize = 30;
const TIMELINE_FRAMES: usize = 150;

/// Colour of footage frame `n` (matching the reference clip: R = n*8, G = 255 - n*8, B = 128).
fn frame_rgb(n: usize) -> [u8; 3] {
    let r = (n * 8) as u8;
    [r, 255 - r, 128]
}

fn solid_surface(rgb: [u8; 3]) -> Surface {
    let mut s = Surface::new(PixelFormat::RGBA8);
    s.fill_rect(Rect::new(0, 0, 8, 6), &[rgb[0] as f32 / 255.0, rgb[1] as f32 / 255.0, rgb[2] as f32 / 255.0, 1.0]);
    s
}

/// 8x6 document with a 30 fps, 5 s (150-frame) timeline and a 30-frame 30 fps video layer.
fn session_with_clip() -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 6})).unwrap();
    s.execute("timeline.create", json!({"duration": TIMELINE_FRAMES, "fps": 30})).unwrap();
    let id = s
        .edit("Add Video Layer", |doc, active| {
            let frames: Vec<Surface> = (0..FRAMES).map(|i| solid_surface(frame_rgb(i))).collect();
            let mut l = Layer::raster("Clip", PixelFormat::RGBA8);
            if let LayerContent::Raster(surf) = &mut l.content {
                *surf = frames[0].clone();
            }
            let mut v = VideoData::new(frames.clone(), 30.0);
            v.original_frames = Some(frames);
            l.video = Some(v);
            let id = crate::layer_place::insert_new(doc, *active, l, crate::layer_place::Place::AutoEditable);
            *active = Some(id);
            sync(doc);
            Ok(id)
        })
        .unwrap();
    (s, id)
}

fn go_to(s: &mut Session, frame: usize) {
    s.execute("timeline.setFrame", json!({"frame": frame})).unwrap();
}

fn shown_rgb(s: &Session, id: LayerId) -> Option<[u8; 3]> {
    let LayerContent::Raster(surf) = &s.active().unwrap().doc.layer(id).unwrap().content else { panic!("not a raster") };
    let px = surf.rgba(3, 3);
    (px[3] > 0.0).then(|| [(px[0] * 255.0).round() as u8, (px[1] * 255.0).round() as u8, (px[2] * 255.0).round() as u8])
}

fn stored_rgb(s: &Session, id: LayerId, footage_idx: usize) -> Option<[u8; 3]> {
    let surf = &s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap().frames[footage_idx];
    let px = surf.rgba(3, 3);
    (px[3] > 0.0).then(|| [(px[0] * 255.0).round() as u8, (px[1] * 255.0).round() as u8, (px[2] * 255.0).round() as u8])
}

fn clip(s: &mut Session) -> Value {
    s.execute("timeline.info", json!({})).unwrap()["timeline"]["tracks"][0]["clip"].clone()
}

fn playhead(s: &Session) -> usize {
    s.active().unwrap().doc.timeline.as_ref().unwrap().current
}

#[test]
fn interpret_footage_at_10_fps_maps_document_frames_and_keeps_clip_length() {
    let (mut s, id) = session_with_clip();

    // At 30 fps (matching the timeline), frames map 1:1.
    for doc_frame in [0, 6, 15, 29] {
        go_to(&mut s, doc_frame);
        assert_eq!(shown_rgb(&s, id), Some(frame_rgb(doc_frame)), "30 fps doc frame {doc_frame}");
    }
    assert_eq!(clip(&mut s), json!({"start": 0, "length": FRAMES}));

    // Interpret at 10 fps while standing on document frame 15: canvas updates immediately.
    go_to(&mut s, 15);
    let history_before = s.active().unwrap().history.past_len();
    s.execute("layer.videoLayers.interpretFootage", json!({"fps": 10})).unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), history_before + 1);
    assert_eq!(s.active().unwrap().history.entries().last().map(String::as_str), Some("Interpret Footage"));
    assert_eq!(shown_rgb(&s, id), Some(frame_rgb(5)), "doc frame 15 updates immediately to footage frame 5");

    // Measured reference mapping: 0 -> 0, 6 -> 2, 15 -> 5, 29 -> 9, and past the 1 s clip keeps the
    // existing past-end fallback to the last footage frame (29).
    for (doc_frame, footage_frame) in [(0, 0), (6, 2), (15, 5), (29, 9), (30, 29), (60, 29)] {
        go_to(&mut s, doc_frame);
        assert_eq!(shown_rgb(&s, id), Some(frame_rgb(footage_frame)), "10 fps doc frame {doc_frame} -> footage {footage_frame}");
    }

    // Clip keeps its 1 s (30-frame) length on the 5 s timeline.
    assert_eq!(clip(&mut s), json!({"start": 0, "length": FRAMES}));
    assert_eq!(s.active().unwrap().doc.timeline.as_ref().unwrap().duration, TIMELINE_FRAMES);

    // Undo restores the 30 fps speed and 1:1 frames; Redo reapplies 10 fps.
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap().fps, 30.0);
    for doc_frame in [0, 6, 15, 29] {
        go_to(&mut s, doc_frame);
        assert_eq!(shown_rgb(&s, id), Some(frame_rgb(doc_frame)), "after undo doc frame {doc_frame}");
    }
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap().fps, 10.0);
    go_to(&mut s, 15);
    assert_eq!(shown_rgb(&s, id), Some(frame_rgb(5)), "after redo doc frame 15");
}

fn paint_white(s: &mut Session, id: LayerId) {
    s.edit("Paint", |doc, _| {
        doc.layer_mut(id).unwrap().content = LayerContent::Raster(solid_surface([255, 255, 255]));
        Ok(())
    })
    .unwrap();
}

#[test]
fn painting_edits_the_shown_footage_frame_and_scrubbing_does_not_copy_it() {
    let (mut s, id) = session_with_clip();
    s.execute("layer.videoLayers.interpretFootage", json!({"fps": 10})).unwrap();

    // Paint on document frame 15 (which shows footage frame 5).
    go_to(&mut s, 15);
    assert_eq!(shown_rgb(&s, id), Some(frame_rgb(5)));
    paint_white(&mut s, id);
    assert_eq!(shown_rgb(&s, id), Some([255, 255, 255]));

    // Moving to document frame 16 (still footage frame 5) shows the paint; adjacent footage frames stay untouched.
    go_to(&mut s, 16);
    assert_eq!(shown_rgb(&s, id), Some([255, 255, 255]), "doc frame 16 shares footage frame 5");
    go_to(&mut s, 18);
    assert_eq!(shown_rgb(&s, id), Some(frame_rgb(6)), "doc frame 18 is untouched footage frame 6");
    go_to(&mut s, 14);
    assert_eq!(shown_rgb(&s, id), Some(frame_rgb(4)), "doc frame 14 is untouched footage frame 4");
    go_to(&mut s, 0);
    assert_eq!(shown_rgb(&s, id), Some(frame_rgb(0)), "doc frame 0 is untouched footage frame 0");

    // Verify stored stack: only footage frame 5 changed; footage frame 15 was never overwritten.
    assert_eq!(stored_rgb(&s, id, 5), Some([255, 255, 255]));
    assert_eq!(stored_rgb(&s, id, 4), Some(frame_rgb(4)));
    assert_eq!(stored_rgb(&s, id, 6), Some(frame_rgb(6)));
    assert_eq!(stored_rgb(&s, id, 15), Some(frame_rgb(15)));

    // Returning to document frame 15 still shows the painted footage frame 5.
    go_to(&mut s, 15);
    assert_eq!(shown_rgb(&s, id), Some([255, 255, 255]));
}

#[test]
fn render_video_writes_the_interpreted_frames_shown_on_canvas() {
    let (mut s, id) = session_with_clip();
    s.execute("layer.videoLayers.interpretFootage", json!({"fps": 10})).unwrap();

    // Paint on document frame 15 (footage frame 5) without moving the playhead before rendering.
    go_to(&mut s, 15);
    paint_white(&mut s, id);

    let dir = std::env::temp_dir().join(format!("pc-interpret-rate-render-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    s.execute("file.export.renderVideo", json!({"dir": dir, "format": "png", "range": {"start": 0, "end": 29}})).unwrap();

    let mut files: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).collect();
    files.sort();
    assert_eq!(files.len(), 30);

    let rendered_rgb = |doc_frame: usize| {
        let doc = photocraft_io::import("frame.png", &std::fs::read(&files[doc_frame]).unwrap()).unwrap().document;
        let LayerContent::Raster(surf) = &doc.layers[0].content else { panic!("not a raster") };
        let px = surf.rgba(3, 3);
        [(px[0] * 255.0).round() as u8, (px[1] * 255.0).round() as u8, (px[2] * 255.0).round() as u8]
    };

    assert_eq!(rendered_rgb(0), frame_rgb(0));
    assert_eq!(rendered_rgb(6), frame_rgb(2));
    assert_eq!(rendered_rgb(15), [255, 255, 255], "rendered frame 15 includes paint on footage frame 5");
    assert_eq!(rendered_rgb(16), [255, 255, 255], "rendered frame 16 also shows footage frame 5");
    assert_eq!(rendered_rgb(18), frame_rgb(6), "rendered frame 18 is untouched footage frame 6");
    assert_eq!(rendered_rgb(29), frame_rgb(9));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn frame_commands_act_on_the_shown_footage_frame_at_interpreted_rate() {
    let (mut s, id) = session_with_clip();
    s.execute("layer.videoLayers.interpretFootage", json!({"fps": 10})).unwrap();

    // Restore Frame at doc frame 15 restores painted footage frame 5, leaving footage frame 15 alone.
    go_to(&mut s, 15);
    paint_white(&mut s, id);
    assert_eq!(shown_rgb(&s, id), Some([255, 255, 255]));
    s.execute("layer.videoLayers.restoreFrame", json!({})).unwrap();
    assert_eq!(shown_rgb(&s, id), Some(frame_rgb(5)), "Restore Frame restores footage frame 5");

    // Blank video layers have no original_frames stack, so non-blank frames are considered painted for Duplicate Frame.
    s.edit("Clear original frames", |doc, _| {
        doc.layer_mut(id).unwrap().video.as_mut().unwrap().original_frames = None;
        Ok(())
    })
    .unwrap();

    // Duplicate Frame at doc frame 15 duplicates footage frame 5 into index 6 and seeks to doc frame 18.
    s.execute("layer.videoLayers.duplicateFrame", json!({})).unwrap();
    assert_eq!(playhead(&s), 18, "seeks to first doc frame showing the duplicated footage frame 6");
    assert_eq!(shown_rgb(&s, id), Some(frame_rgb(5)), "duplicated copy holds footage frame 5's pixels");
    assert_eq!(stored_rgb(&s, id, 6), Some(frame_rgb(5)));
    assert_eq!(stored_rgb(&s, id, 7), Some(frame_rgb(6)));

    // Delete Frame at doc frame 18 removes footage frame 6, bringing original frame 6 back to index 6.
    s.execute("layer.videoLayers.deleteFrame", json!({})).unwrap();
    assert_eq!(shown_rgb(&s, id), Some(frame_rgb(6)));
    assert_eq!(stored_rgb(&s, id, 6), Some(frame_rgb(6)));

    // Insert Blank Frame at doc frame 15 inserts a blank at footage index 6 and seeks to doc frame 18.
    go_to(&mut s, 15);
    s.execute("layer.videoLayers.insertBlankFrame", json!({})).unwrap();
    assert_eq!(playhead(&s), 18, "seeks to first doc frame showing the inserted blank frame 6");
    assert_eq!(shown_rgb(&s, id), None, "inserted frame 6 is blank");
    assert_eq!(stored_rgb(&s, id, 5), Some(frame_rgb(5)));
    assert_eq!(stored_rgb(&s, id, 6), None);
    assert_eq!(stored_rgb(&s, id, 7), Some(frame_rgb(6)));

    // Past the clip end (doc frame 60, showing the last frame), inserting a blank frame appends at
    // the end and seeks to the first document frame where the past-end fallback shows it (offset n).
    let len_before = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap().len();
    go_to(&mut s, 60);
    s.execute("layer.videoLayers.insertBlankFrame", json!({})).unwrap();
    assert_eq!(playhead(&s), len_before + 1, "seeks to first past-end document frame showing the appended frame");
    assert_eq!(shown_rgb(&s, id), None, "appended last frame is blank");
}

#[test]
fn reload_frame_reloads_the_shown_footage_frame_at_interpreted_rate() {
    use photocraft_codecs::web::{GifFrame, encode_gif_animated};

    let path = std::env::temp_dir().join(format!("pc-interpret-rate-reload-{}.gif", std::process::id()));
    let write_seq = |override_frame5: Option<[u8; 3]>| {
        let frames: Vec<GifFrame> = (0..FRAMES)
            .map(|i| {
                let rgb = if i == 5 { override_frame5.unwrap_or_else(|| frame_rgb(i)) } else { frame_rgb(i) };
                GifFrame { indices: vec![0; 48], palette: vec![rgb], transparent: None, delay_cs: 3 }
            })
            .collect();
        std::fs::write(&path, encode_gif_animated(8, 6, &frames, true).unwrap()).unwrap();
    };
    write_seq(None);

    let (mut s, id) = session_with_clip();
    s.edit("Attach file source", |doc, _| {
        let v = doc.layer_mut(id).unwrap().video.as_mut().unwrap();
        v.source = VideoSource::File { path: path.to_string_lossy().into_owned() };
        Ok(())
    })
    .unwrap();
    s.execute("layer.videoLayers.interpretFootage", json!({"fps": 10})).unwrap();

    // Update frame 5 on disk, then Reload Frame at document frame 15 (which shows footage frame 5).
    let fresh = [10, 200, 50];
    write_seq(Some(fresh));
    go_to(&mut s, 15);
    s.execute("layer.videoLayers.reloadFrame", json!({})).unwrap();
    assert_eq!(shown_rgb(&s, id), Some(fresh), "Reload Frame reloaded footage frame 5");
    assert_eq!(stored_rgb(&s, id, 5), Some(fresh));
    assert_eq!(stored_rgb(&s, id, 15), Some(frame_rgb(15)), "footage frame 15 stayed untouched");

    let _ = std::fs::remove_file(&path);
}

#[test]
fn non_zero_clip_start_maps_relative_to_start_at_interpreted_rate() {
    let (mut s, id) = session_with_clip();
    s.edit("Shift start", |doc, _| {
        doc.layer_mut(id).unwrap().video.as_mut().unwrap().start = 10;
        sync(doc);
        Ok(())
    })
    .unwrap();
    s.execute("layer.videoLayers.interpretFootage", json!({"fps": 10})).unwrap();

    go_to(&mut s, 9);
    assert_eq!(shown_rgb(&s, id), None, "before clip start");
    go_to(&mut s, 10);
    assert_eq!(shown_rgb(&s, id), Some(frame_rgb(0)), "clip start -> footage frame 0");
    go_to(&mut s, 25);
    assert_eq!(shown_rgb(&s, id), Some(frame_rgb(5)), "offset 15 -> footage frame 5");
    go_to(&mut s, 39);
    assert_eq!(shown_rgb(&s, id), Some(frame_rgb(9)), "offset 29 -> footage frame 9");
    go_to(&mut s, 40);
    assert_eq!(shown_rgb(&s, id), Some(frame_rgb(29)), "past clip end keeps last footage frame");
}

#[test]
fn imported_video_layer_plays_one_to_one_until_interpret_footage_is_called() {
    use photocraft_codecs::web::{GifFrame, encode_gif_animated};

    let path = std::env::temp_dir().join(format!("pc-interpret-rate-import-{}.gif", std::process::id()));
    let frames: Vec<GifFrame> = (0..FRAMES).map(|i| GifFrame { indices: vec![0; 48], palette: vec![frame_rgb(i)], transparent: None, delay_cs: 10 }).collect();
    std::fs::write(&path, encode_gif_animated(8, 6, &frames, true).unwrap()).unwrap();

    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 6})).unwrap();
    s.execute("timeline.create", json!({"duration": TIMELINE_FRAMES, "fps": 30})).unwrap();
    let id = LayerId(s.execute("layer.videoLayers.newVideoLayerFromFile", json!({"path": path})).unwrap()["layer"].as_u64().unwrap());

    // The GIF's 10 fps rate is stored, but playback stays 1:1 until Interpret Footage is called.
    let v = s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap();
    assert_eq!(v.fps, 10.0);
    assert!(!v.rate_interpreted);
    for doc_frame in [0, 6, 15, 29] {
        go_to(&mut s, doc_frame);
        assert_eq!(shown_rgb(&s, id), Some(frame_rgb(doc_frame)), "imported 10 fps GIF plays 1:1 at doc frame {doc_frame}");
    }

    // Running Interpret Footage activates rate mapping, even when setting the same 10 fps rate.
    go_to(&mut s, 15);
    s.execute("layer.videoLayers.interpretFootage", json!({"fps": 10})).unwrap();
    assert_eq!(shown_rgb(&s, id), Some(frame_rgb(5)));

    // Setting the timeline's rate restores 1:1 playback.
    s.execute("layer.videoLayers.interpretFootage", json!({"fps": 30})).unwrap();
    assert_eq!(shown_rgb(&s, id), Some(frame_rgb(15)));

    let _ = std::fs::remove_file(&path);
}

#[test]
fn older_pcraft_file_preserves_one_to_one_mapping_and_interpreted_rate_round_trips() {
    // Older manifests without `rate_interpreted` default to false (1:1).
    let older = json!({"frames": [], "source": "Blank", "fps": 10.0});
    assert!(!serde_json::from_value::<photocraft_format::manifest::VideoDataM>(older).unwrap().rate_interpreted);

    // Simulate an older .pcraft document: 10 fps clip on a 30 fps timeline at doc frame 15,
    // whose displayed surface holds an edit made to footage frame 15.
    let (mut s, id) = session_with_clip();
    let edited = [250, 10, 200];
    s.edit("Setup legacy doc", |doc, _| {
        let l = doc.layer_mut(id).unwrap();
        let v = l.video.as_mut().unwrap();
        v.fps = 10.0;
        v.rate_interpreted = false;
        l.content = LayerContent::Raster(solid_surface(edited));
        doc.timeline.as_mut().unwrap().current = 15;
        Ok(())
    })
    .unwrap();
    let bytes = photocraft_format::save_to_bytes(&s.active().unwrap().doc, &Default::default()).unwrap();
    let reopened = photocraft_format::load_from_bytes(&bytes).unwrap();
    assert!(!reopened.layer(id).unwrap().video.as_ref().unwrap().rate_interpreted);

    let mut s2 = crate::session();
    s2.open_document(reopened, None);
    // First timeline.setFrame stores displayed content before syncing: must write to frame 15, not frame 5.
    go_to(&mut s2, 0);
    assert_eq!(stored_rgb(&s2, id, 15), Some(edited), "legacy edit stored back to footage frame 15");
    assert_eq!(stored_rgb(&s2, id, 5), Some(frame_rgb(5)), "footage frame 5 must not be overwritten");

    // Once interpreted, saving and reloading preserves the interpreted rate.
    s2.execute("layer.videoLayers.interpretFootage", json!({"fps": 10})).unwrap();
    let bytes2 = photocraft_format::save_to_bytes(&s2.active().unwrap().doc, &Default::default()).unwrap();
    let reopened2 = photocraft_format::load_from_bytes(&bytes2).unwrap();
    assert!(reopened2.layer(id).unwrap().video.as_ref().unwrap().rate_interpreted);
    let mut s3 = crate::session();
    s3.open_document(reopened2, None);
    go_to(&mut s3, 15);
    assert_eq!(shown_rgb(&s3, id), Some(frame_rgb(5)));
}

#[test]
fn rate_above_timeline_fps_stays_one_to_one() {
    assert_eq!(VideoData::footage_frame(1, 60.0, 30.0), 1);
    assert_eq!(VideoData::footage_frame(15, 60.0, 30.0), 15);
    assert_eq!(VideoData::document_offset(1, 60.0, 30.0), 1);
    assert_eq!(VideoData::document_offset(15, 60.0, 30.0), 15);

    let (mut s, id) = session_with_clip();
    s.execute("layer.videoLayers.interpretFootage", json!({"fps": 60})).unwrap();
    for doc_frame in [0, 1, 6, 15, 29] {
        go_to(&mut s, doc_frame);
        assert_eq!(shown_rgb(&s, id), Some(frame_rgb(doc_frame)), "60 fps on 30 fps timeline stays 1:1 at doc frame {doc_frame}");
    }
}

#[test]
fn insert_and_duplicate_refuse_when_target_frame_is_unreachable_at_interpreted_rate() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 6})).unwrap();
    s.execute("timeline.create", json!({"duration": TIMELINE_FRAMES, "fps": 30})).unwrap();
    let id = s
        .edit("Add 10-frame blank video layer", |doc, active| {
            let frames: Vec<Surface> = (0..10).map(|i| solid_surface(frame_rgb(i))).collect();
            let mut l = Layer::raster("Clip", PixelFormat::RGBA8);
            if let LayerContent::Raster(surf) = &mut l.content {
                *surf = frames[0].clone();
            }
            l.video = Some(VideoData::new(frames, 30.0));
            let id = crate::layer_place::insert_new(doc, *active, l, crate::layer_place::Place::AutoEditable);
            *active = Some(id);
            sync(doc);
            Ok(id)
        })
        .unwrap();
    s.execute("layer.videoLayers.interpretFootage", json!({"fps": 10})).unwrap();

    // At document offset 9 of a 10-frame 10 fps clip on a 30 fps timeline, footage frame 3 is shown.
    // Inserting or duplicating would create footage frame 4, whose document offset (12) is past the
    // 11-frame clip and cannot display footage frame 4.
    go_to(&mut s, 9);
    assert_eq!(shown_rgb(&s, id), Some(frame_rgb(3)));
    let history_before = s.active().unwrap().history.past_len();

    for cmd in ["layer.videoLayers.insertBlankFrame", "layer.videoLayers.duplicateFrame"] {
        let err = s.execute(cmd, json!({})).unwrap_err().to_string();
        assert!(err.contains("outside the clip's visible range"), "{cmd}: {err}");
        assert_eq!(s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap().len(), 10, "{cmd} must not grow stack");
        assert_eq!(playhead(&s), 9, "{cmd} must leave playhead unchanged");
        assert_eq!(shown_rgb(&s, id), Some(frame_rgb(3)), "{cmd} must keep frame 3 displayed");
        assert_eq!(s.active().unwrap().history.past_len(), history_before, "{cmd} must not record history");
    }
}

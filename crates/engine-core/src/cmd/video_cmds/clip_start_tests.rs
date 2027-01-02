//! Layer › Video Layers › New Video Layer from File starts the clip at the playhead (#31263).

use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use super::*;

const LEVELS: [u8; 3] = [51, 102, 204];

fn session(duration: usize, playhead: usize) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 6})).unwrap();
    s.execute("timeline.create", json!({"duration": duration, "fps": 30})).unwrap();
    s.execute("timeline.setFrame", json!({"frame": playhead})).unwrap();
    s
}

/// An animated GIF of three grey frames.
fn footage(name: &str) -> String {
    use photocraft_codecs::web::{GifFrame, encode_gif_animated};
    let path = std::env::temp_dir().join(format!("pc-clip-start-{}-{name}.gif", std::process::id()));
    let frame = |level: u8| GifFrame { indices: vec![0; 48], palette: vec![[level; 3]], transparent: None, delay_cs: 10 };
    std::fs::write(&path, encode_gif_animated(8, 6, &LEVELS.map(frame), true).unwrap()).unwrap();
    path.to_string_lossy().into_owned()
}

fn add(s: &mut Session, path: &str) -> LayerId {
    LayerId(s.execute("layer.videoLayers.newVideoLayerFromFile", json!({"path": path})).unwrap()["layer"].as_u64().unwrap())
}

fn go_to(s: &mut Session, frame: usize) {
    s.execute("timeline.setFrame", json!({"frame": frame})).unwrap();
}

/// The grey the layer shows, or nothing where it is transparent.
fn level(s: &Session, id: LayerId) -> Option<u8> {
    let LayerContent::Raster(surface) = &s.active().unwrap().doc.layer(id).unwrap().content else { panic!("not a raster") };
    let pixel = surface.rgba(3, 3);
    (pixel[3] > 0.0).then(|| (pixel[0] * 255.0).round() as u8)
}

fn levels(s: &mut Session, id: LayerId, frames: std::ops::Range<usize>) -> Vec<Option<u8>> {
    frames
        .map(|frame| {
            go_to(s, frame);
            level(s, id)
        })
        .collect()
}

fn clip(s: &mut Session, track: usize) -> Value {
    s.execute("timeline.info", json!({})).unwrap()["timeline"]["tracks"][track]["clip"].clone()
}

fn playhead(s: &Session) -> usize {
    s.active().unwrap().doc.timeline.as_ref().unwrap().current
}

fn duration(s: &Session) -> usize {
    s.active().unwrap().doc.timeline.as_ref().unwrap().duration
}

fn frame_count(s: &Session, id: LayerId) -> usize {
    s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap().len()
}

/// Makes the frames the layer's own, as Insert, Duplicate and Delete Frame need (footage frames are the file's), or gives
/// them back to a file, as they are.
fn set_source(s: &mut Session, id: LayerId, source: photocraft_doc::VideoSource) {
    s.edit("Source", |doc, _| {
        let video = doc.layer_mut(id).unwrap().video.as_mut().unwrap();
        video.original_frames = matches!(source, photocraft_doc::VideoSource::File { .. }).then(|| video.frames.clone());
        video.source = source;
        Ok(())
    })
    .unwrap();
}

#[test]
fn the_clip_starts_at_the_playhead_and_the_timeline_grows_to_its_end() {
    let path = footage("start");
    let mut s = session(5, 4);
    let id = add(&mut s, &path);
    assert_eq!((clip(&mut s, 0), duration(&s)), (json!({"start": 4, "length": 3}), 7));
    assert_eq!(levels(&mut s, id, 2..7), [None, None, Some(51), Some(102), Some(204)]);

    // A second clip, from inside the first one, gets a track of its own.
    go_to(&mut s, 5);
    add(&mut s, &path);
    assert_eq!((clip(&mut s, 0), clip(&mut s, 1)), (json!({"start": 5, "length": 3}), json!({"start": 4, "length": 3})));
    assert_eq!(duration(&s), 8);
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!((clip(&mut s, 0), duration(&s)), (json!({"start": 4, "length": 3}), 7));
}

#[test]
fn a_clip_that_fits_leaves_the_timeline_as_long_as_it_was() {
    let mut s = session(20, 2);
    let id = add(&mut s, &footage("fits"));
    assert_eq!((clip(&mut s, 0), duration(&s)), (json!({"start": 2, "length": 3}), 20));
    // After its end the clip shows nothing (#27131).
    assert_eq!(levels(&mut s, id, 4..6), [Some(204), None]);
}

/// The clip keeps its place, out of reach, until the timeline is long enough again.
#[test]
fn a_timeline_shorter_than_the_start_keeps_the_clip_where_it_is() {
    let mut s = session(5, 4);
    let id = add(&mut s, &footage("shorter"));
    s.execute("timeline.setProps", json!({"duration": 3})).unwrap();
    assert_eq!(clip(&mut s, 0), json!({"start": 4, "length": 1}));
    assert_eq!(levels(&mut s, id, 0..3), [None; 3]);
    s.execute("timeline.setProps", json!({"duration": 7})).unwrap();
    assert_eq!(clip(&mut s, 0), json!({"start": 4, "length": 3}));
}

#[test]
fn without_a_timeline_the_clip_starts_at_the_first_frame() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 6})).unwrap();
    add(&mut s, &footage("no-timeline"));
    assert_eq!((clip(&mut s, 0), duration(&s)), (json!({"start": 0, "length": 3}), 3));

    let mut s = session(5, 4);
    let late = add(&mut s, &footage("no-timeline"));
    go_to(&mut s, 0);
    assert_eq!(level(&s, late), None);
    s.execute("timeline.delete", json!({})).unwrap();
    assert_eq!(level(&s, late), Some(51), "a clip without a timeline shows its first frame");
}

#[test]
fn a_clip_past_the_frame_limit_is_refused_and_changes_nothing() {
    let limit = crate::timeline_cmds::MAX_DURATION;
    let path = footage("limit");
    let mut s = session(limit, limit - 2);
    let states = s.active().unwrap().history.entries().len();
    let error = s.execute("layer.videoLayers.newVideoLayerFromFile", json!({"path": path})).unwrap_err().to_string();
    assert!(error.contains("limited to 1000000 frames"), "{error}");
    let st = s.active().unwrap();
    assert_eq!((st.doc.layers.len(), st.history.entries().len(), duration(&s)), (1, states, limit));
    go_to(&mut s, limit - 3);
    add(&mut s, &path);
    assert_eq!(duration(&s), limit);
}

/// The paint commands are refused there. Any other edit is on no frame: every frame stays, and it goes with the next move.
#[test]
fn paint_before_the_start_changes_no_frame() {
    let mut s = session(5, 3);
    let id = add(&mut s, &footage("paint"));
    go_to(&mut s, 1);
    let grey = level(&s, id);
    s.edit("Paint", |doc, _| {
        let mut painted = Surface::new(photocraft_color::PixelFormat::RGBA8);
        painted.fill_rect(Rect::new(0, 0, 8, 6), &[1.0; 4]);
        doc.layer_mut(id).unwrap().content = LayerContent::Raster(painted);
        Ok(())
    })
    .unwrap();
    assert_eq!((grey, level(&s, id)), (None, Some(255)));
    assert_eq!(levels(&mut s, id, 1..6), [None, None, Some(51), Some(102), Some(204)]);
}

#[test]
fn frame_commands_act_on_the_frame_shown() {
    let path = footage("commands");
    let mut s = session(5, 3);
    let id = add(&mut s, &path);
    set_source(&mut s, id, photocraft_doc::VideoSource::Blank);
    go_to(&mut s, 4);
    s.execute("layer.videoLayers.duplicateFrame", json!({})).unwrap();
    assert_eq!(playhead(&s), 5, "on the copy");
    assert_eq!(levels(&mut s, id, 2..7), [None, Some(51), Some(102), Some(102), Some(204)]);
    go_to(&mut s, 3);
    s.execute("layer.videoLayers.deleteFrame", json!({})).unwrap();
    s.execute("layer.videoLayers.insertBlankFrame", json!({})).unwrap();
    assert_eq!((playhead(&s), level(&s, id)), (4, None), "on the blank frame");
    assert_eq!(levels(&mut s, id, 2..7), [None, Some(102), None, Some(102), Some(204)]);
    go_to(&mut s, 5);
    s.execute("layer.videoLayers.restoreFrame", json!({})).unwrap();
    assert_eq!(levels(&mut s, id, 2..7), [None, Some(102), None, None, Some(204)], "the frame shown is cleared");
    go_to(&mut s, 1);
    for command in ["insertBlankFrame", "duplicateFrame", "deleteFrame", "restoreFrame"] {
        let error = s.execute(&format!("layer.videoLayers.{command}"), json!({})).unwrap_err().to_string();
        assert!(error.contains("has not started"), "{command}: {error}");
    }

    set_source(&mut s, id, photocraft_doc::VideoSource::File { path: path.clone() });
    go_to(&mut s, 4);
    s.execute("layer.videoLayers.reloadFrame", json!({})).unwrap();
    assert_eq!(level(&s, id), Some(102), "the file's second frame");
    go_to(&mut s, 1);
    std::fs::remove_file(path).unwrap();
    let error = s.execute("layer.videoLayers.reloadFrame", json!({})).unwrap_err().to_string();
    assert!(error.contains("has not started"), "reloadFrame: {error}");
    assert_eq!(frame_count(&s, id), 4);
}

/// Rasterize keeps the frame shown: there is none before the start or past the end (#27131).
#[test]
fn rasterize_is_refused_before_the_start() {
    for command in ["layer.videoLayers.rasterize", "layer.rasterize.video"] {
        let mut s = session(9, 3);
        let id = add(&mut s, &footage(command));
        go_to(&mut s, 2);
        let error = s.execute(command, json!({})).unwrap_err().to_string();
        assert!(error.contains(NOT_STARTED), "{command}: {error}");
        assert_eq!(levels(&mut s, id, 2..5), [None, Some(51), Some(102)], "{command}");

        go_to(&mut s, 8);
        let error = s.execute(command, json!({})).unwrap_err().to_string();
        assert!(error.contains(PAST_CLIP_END), "{command}: {error}");
        go_to(&mut s, 5);
        s.execute(command, json!({})).unwrap();
        assert!(s.active().unwrap().doc.layer(id).unwrap().video.is_none(), "{command}");
        assert_eq!(level(&s, id), Some(204), "{command}");
    }
}

/// After the clip's end nothing shows, and the frame commands act on its last frame.
#[test]
fn past_the_end_frame_commands_act_on_the_last_frame() {
    let mut s = session(9, 1);
    let id = add(&mut s, &footage("past-end"));
    set_source(&mut s, id, photocraft_doc::VideoSource::Blank);
    go_to(&mut s, 7);
    s.execute("layer.videoLayers.deleteFrame", json!({})).unwrap();
    assert_eq!(levels(&mut s, id, 0..5), [None, Some(51), Some(102), None, None]);
    s.execute("layer.videoLayers.duplicateFrame", json!({})).unwrap();
    assert_eq!((frame_count(&s, id), duration(&s), playhead(&s)), (3, 9, 3));
}

#[test]
fn render_video_has_the_clip_only_from_its_start() {
    let mut s = session(4, 2);
    add(&mut s, &footage("render"));
    let dir = std::env::temp_dir().join(format!("pc-clip-start-{}-out", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    s.execute("file.export.renderVideo", json!({"dir": dir, "format": "png", "name": "f"})).unwrap();
    let mut files: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|file| file.unwrap().path()).collect();
    files.sort();
    let grey = |path: &std::path::PathBuf| {
        let doc = photocraft_io::import("frame.png", &std::fs::read(path).unwrap()).unwrap().document;
        let LayerContent::Raster(surface) = &doc.layers[0].content else { panic!("not a raster") };
        (surface.rgba(3, 3)[0] * 255.0).round() as u8
    };
    assert_eq!(files.iter().map(grey).collect::<Vec<_>>(), [255, 255, 51, 102, 204]);
}

#[test]
fn the_start_is_saved_and_older_files_start_at_the_first_frame() {
    let mut s = session(5, 4);
    let id = add(&mut s, &footage("save"));
    let doc = &s.active().unwrap().doc;
    let saved = photocraft_format::save_to_bytes(doc, &Default::default()).unwrap();
    let reopened = photocraft_format::load_from_bytes(&saved).unwrap();
    assert_eq!(reopened.layer(id).unwrap().video.as_ref().unwrap().start, 4);
    let older = json!({"frames": [], "source": "Blank", "fps": 30.0});
    assert_eq!(serde_json::from_value::<photocraft_format::manifest::VideoDataM>(older).unwrap().start, 0);
}

/// A new blank layer still spans the timeline from its first frame.
#[test]
fn a_blank_video_layer_starts_at_the_first_frame() {
    let mut s = session(5, 4);
    // Five frames at one frame per second fill the minimum blank clip.
    s.execute("timeline.setProps", json!({"fps": 1, "duration": 5})).unwrap();
    assert_eq!(s.active().unwrap().doc.timeline.as_ref().unwrap().current, 4);
    s.execute("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap();
    assert_eq!(clip(&mut s, 0), json!({"start": 0, "length": 5}));
}

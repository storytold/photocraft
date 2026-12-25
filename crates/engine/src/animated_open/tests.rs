use super::*;
use photocraft_codecs::web::{GifFrame, WebpFrame, encode_gif_animated, encode_webp_animated};
use serde_json::Value;

/// An animated GIF of solid 3×2 frames, each `(colour, delay in centiseconds)`.
fn gif(colours: &[([u8; 3], u16)]) -> Vec<u8> {
    let frames: Vec<GifFrame> = colours.iter().map(|&(c, delay_cs)| GifFrame { indices: vec![0; 6], palette: vec![c], transparent: None, delay_cs }).collect();
    encode_gif_animated(3, 2, &frames, true).unwrap()
}

/// What a default (first-frame) read of `bytes` called `name` gives.
fn read(name: &str, bytes: &[u8]) -> photocraft_io::ImportResult {
    photocraft_io::import(name, bytes).unwrap()
}

/// `read`, turned into a video layer as automation's `video` option does.
fn video(name: &str, bytes: &[u8], path: Option<&str>) -> (Document, Vec<String>) {
    let mut r = read(name, bytes);
    open_as_video(&mut r.document, &mut r.warnings, bytes, path, &Default::default(), &photocraft_raster::Interrupt::NONE).unwrap();
    (r.document, r.warnings)
}

/// The result of a background open (`start_open` or `start_open_for_user`).
fn finished(s: &mut crate::Session, started: crate::jobs::Started) -> Value {
    match started {
        crate::jobs::Started::Done(v) => v,
        crate::jobs::Started::Job(id) => s.wait_job(id).unwrap(),
    }
}

/// The red channel of the top-left pixel `doc` shows.
fn red(doc: &Document) -> f32 {
    let s = photocraft_compose::flatten_to_surface(doc, doc.pixel_format(), None);
    let mut px = vec![[0.0f32; 4]; 1];
    s.read_rgba_into(photocraft_geom::Rect::new(0, 0, 1, 1), &mut px);
    px[0][0]
}

#[test]
fn only_a_frame_animation_reads_a_layer_per_frame() {
    for (choice, read) in [
        (AnimatedOpen::Frames, photocraft_io::AnimationImport::Frames),
        (AnimatedOpen::Video, photocraft_io::AnimationImport::FirstFrame),
        (AnimatedOpen::FirstFrame, photocraft_io::AnimationImport::FirstFrame),
    ] {
        assert_eq!(import_for(choice), read, "{choice:?}");
    }
}

#[test]
fn video_is_one_layer_with_every_frame_on_a_timeline() {
    let (doc, warnings) = video("clip.gif", &gif(&[([255, 0, 0], 5), ([0, 0, 255], 5), ([0, 255, 0], 10)]), Some("/tmp/clip.gif"));
    assert!(doc.frame_animation.is_none());
    assert_eq!(doc.layers.len(), 1);
    assert_eq!(doc.mode, ColorMode::Rgb, "a GIF's first frame reads Indexed; its video isn't");
    assert!(doc.color_table.is_none());
    assert!(warnings.is_empty(), "every frame came: {warnings:?}");
    let l = &doc.layers[0];
    assert_eq!(l.name, "clip");
    let v = l.video.as_ref().unwrap();
    assert_eq!(v.frames.len(), 3);
    assert_eq!(v.source, VideoSource::File { path: "/tmp/clip.gif".into() });
    // The most common delay, 50 ms, sets the rate.
    assert_eq!(v.fps, 20.0);
    let t = doc.timeline.as_ref().unwrap();
    assert_eq!((t.duration, t.fps, t.current), (3, 20.0, 0));
    assert!(red(&doc) > 0.99, "the playhead shows the first frame");
}

/// #6898 review: a video layer reads as footage, so the layer budget of a frame animation (at most
/// `MAX_GIF_LAYER_FRAMES` frames) doesn't cut it short.
#[test]
fn a_video_layer_keeps_the_frames_a_frame_animation_leaves_out() {
    let n = photocraft_io::MAX_GIF_LAYER_FRAMES + 5;
    let frames: Vec<GifFrame> = (0..n).map(|i| GifFrame { indices: vec![0], palette: vec![[(i % 251) as u8, 0, 0]], transparent: None, delay_cs: 5 }).collect();
    let bytes = encode_gif_animated(1, 1, &frames, true).unwrap();
    let (doc, warnings) = video("long.gif", &bytes, None);
    assert_eq!(doc.layers[0].video.as_ref().map(|v| v.frames.len()), Some(n));
    assert!(warnings.is_empty(), "{warnings:?}");
    let opts = photocraft_io::ImportOptions { animation: photocraft_io::AnimationImport::Frames, ..Default::default() };
    let layers = photocraft_io::import_with_options("long.gif", &bytes, &opts).unwrap();
    assert_eq!(layers.document.layers.len(), photocraft_io::MAX_GIF_LAYER_FRAMES);
}

/// Past the footage limit a video layer is refused, as a video layer from a file is, not cut short.
#[test]
fn a_video_layer_past_the_footage_limit_is_refused() {
    let _limit = crate::video_cmds::limits::Scoped::max_footage_bytes(1);
    let bytes = gif(&[([255, 0, 0], 5), ([0, 0, 255], 5)]);
    let mut r = read("a.gif", &bytes);
    let e = open_as_video(&mut r.document, &mut r.warnings, &bytes, None, &Default::default(), &photocraft_raster::Interrupt::NONE).unwrap_err();
    assert!(e.to_string().contains("the footage needs more than"), "{e}");
}

#[test]
fn cancelling_stops_a_video_layers_read() {
    let bytes = gif(&[([255, 0, 0], 5), ([0, 0, 255], 5)]);
    let mut r = read("a.gif", &bytes);
    let yes = || true;
    let e = open_as_video(&mut r.document, &mut r.warnings, &bytes, None, &Default::default(), &photocraft_raster::Interrupt::cancel_only(&yes)).unwrap_err();
    assert!(matches!(e, crate::EngineError::Cancelled), "{e}");
}

#[test]
fn a_still_or_native_document_is_not_made_a_video() {
    let bytes = gif(&[([255, 0, 0], 5)]);
    let (doc, _) = video("still.gif", &bytes, None);
    assert!(doc.layers[0].video.is_none() && doc.timeline.is_none());
    let mut other = read("a.gif", &gif(&[([255, 0, 0], 5), ([0, 0, 255], 5)]));
    open_as_video(&mut other.document, &mut Vec::new(), b"not an animation", None, &Default::default(), &photocraft_raster::Interrupt::NONE).unwrap();
    assert!(other.document.layers[0].video.is_none());
}

#[test]
fn an_animated_webp_becomes_a_video_for_automation() {
    let px = |c: [u8; 4]| c.repeat(6);
    let frames = [WebpFrame { rgba: px([255, 0, 0, 255]), delay_ms: 100 }, WebpFrame { rgba: px([0, 0, 255, 255]), delay_ms: 100 }];
    let bytes = encode_webp_animated(3, 2, &frames, 0).unwrap();
    let (doc, _) = video("a.webp", &bytes, None);
    assert_eq!(doc.layers[0].video.as_ref().map(|v| (v.frames.len(), v.fps)), Some((2, 10.0)));
}

/// #6898 review: a headless open (scripts, the CLI, MCP) of an animated GIF reads its first frame,
/// as before frame animations, and is never held back to ask.
#[test]
fn a_headless_open_takes_the_first_frame() {
    use crate::jobs::OpenSource;
    let bytes = std::sync::Arc::new(gif(&[([255, 0, 0], 5), ([0, 0, 255], 5), ([0, 255, 0], 5)]));
    let mut s = crate::Session::new();
    let started = s.start_open("a.gif", OpenSource::Bytes(bytes)).unwrap();
    let v = finished(&mut s, started);
    assert!(v.get("held").is_none(), "{v}");
    let doc = &s.active().unwrap().doc;
    assert_eq!(doc.layers.len(), 1);
    assert!(doc.frame_animation.is_none() && doc.timeline.is_none());
    assert!(v["warnings"].to_string().contains("only the first of 3 frames"), "{v}");
}

/// File › Open (`start_open_for_user`) opens animated GIFs and WebPs directly as frame animations
/// with one layer per frame, only the first layer visible, and no prompt. Stills stay single-layer.
#[test]
fn file_open_opens_animated_gif_and_webp_directly_as_frames() {
    use crate::jobs::OpenSource;
    let px = |c: [u8; 4]| c.repeat(6);
    let webp_bytes =
        encode_webp_animated(3, 2, &[WebpFrame { rgba: px([255, 0, 0, 255]), delay_ms: 100 }, WebpFrame { rgba: px([0, 0, 255, 255]), delay_ms: 200 }], 0)
            .unwrap();
    let gif_bytes = gif(&[([255, 0, 0], 5), ([0, 0, 255], 10)]);
    for (name, bytes) in [("a.gif", gif_bytes), ("a.webp", webp_bytes)] {
        let mut s = crate::Session::new();
        let started = s.start_open_for_user(name, OpenSource::Bytes(std::sync::Arc::new(bytes))).unwrap();
        let v = finished(&mut s, started);
        assert!(v.get("held").is_none(), "{name}: {v}");
        let doc = &s.active().unwrap().doc;
        assert_eq!(doc.layers.len(), 2, "{name}");
        assert!(doc.layers[0].visible && !doc.layers[1].visible, "{name}: only the first layer starts visible");
        assert_eq!(doc.frame_animation.as_ref().map(|a| a.frames.len()), Some(2), "{name}");
    }

    let still = gif(&[([255, 0, 0], 5)]);
    let mut s = crate::Session::new();
    let started = s.start_open_for_user("still.gif", OpenSource::Bytes(std::sync::Arc::new(still))).unwrap();
    let v = finished(&mut s, started);
    assert!(v.get("held").is_none(), "{v}");
    let doc = &s.active().unwrap().doc;
    assert_eq!(doc.layers.len(), 1);
    assert!(doc.frame_animation.is_none());
}

/// An automation caller's `animation`: the first frame when it doesn't say, frames or a video
/// layer when it asks; never a prompt.
#[test]
fn an_automation_caller_names_the_shape_or_gets_the_first_frame() {
    assert_eq!(requested(None).unwrap(), AnimatedOpen::FirstFrame);
    assert_eq!(requested(Some("firstFrame")).unwrap(), AnimatedOpen::FirstFrame);
    assert_eq!(requested(Some("frames")).unwrap(), AnimatedOpen::Frames);
    assert_eq!(requested(Some("video")).unwrap(), AnimatedOpen::Video);
    for bad in ["ask", "all", ""] {
        assert!(requested(Some(bad)).unwrap_err().to_string().contains("firstFrame, frames or video"), "{bad}");
    }
}

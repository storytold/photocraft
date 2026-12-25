//! How an animated GIF or WebP opens. File › Open opens animated GIFs and WebPs directly as a
//! frame animation (a layer per frame, each with its own delay, via
//! [`photocraft_io::AnimationImport::Frames`]). Headless opens (scripts, the CLI, MCP) read the
//! first frame only by default, unless the caller asks for `frames` or `video` ([`requested`]).

use photocraft_codecs::DecodeWarning;
use photocraft_doc::{ColorMode, Document, Layer, Timeline, VideoData, VideoSource};

use crate::{EngineError, Result};

/// How an automation caller (MCP and RPC `doc.open`, the bridge's `app.open`) opens an animated
/// GIF or WebP: its first frame only (default), a frame animation (a layer per frame), or one
/// video layer on the timeline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AnimatedOpen {
    #[default]
    FirstFrame,
    Frames,
    Video,
}

impl AnimatedOpen {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "firstFrame" => Some(Self::FirstFrame),
            "frames" => Some(Self::Frames),
            "video" => Some(Self::Video),
            _ => None,
        }
    }
}

/// What the import has to read for `choice`: a layer per frame for a frame animation, else the
/// first frame (a video layer reads its frames as footage, [`open_as_video`]).
pub fn import_for(choice: AnimatedOpen) -> photocraft_io::AnimationImport {
    match choice {
        AnimatedOpen::Frames => photocraft_io::AnimationImport::Frames,
        AnimatedOpen::Video | AnimatedOpen::FirstFrame => photocraft_io::AnimationImport::FirstFrame,
    }
}

/// How an automation caller (MCP and RPC `doc.open`, the bridge's `app.open`) asks an animated
/// GIF or WebP to open, from its `animation` parameter: `firstFrame` (also when it doesn't say,
/// as before frame animations), `frames` or `video`.
pub fn requested(param: Option<&str>) -> Result<AnimatedOpen> {
    match param {
        None => Ok(AnimatedOpen::FirstFrame),
        Some(v) => AnimatedOpen::parse(v)
            .ok_or_else(|| EngineError::BadParams { cmd: "doc.open".into(), msg: format!("`animation` is firstFrame, frames or video, not `{v}`") }),
    }
}

/// Whether a read's warnings say the file has frames past the one that was read.
pub fn more_frames(warnings: &[String]) -> bool {
    warnings.iter().any(|w| DecodeWarning::more_frames_in(w).is_some())
}

/// Turns `doc`, the first frame just read from the animated GIF or WebP in `bytes`, into one video
/// layer holding every frame, on a timeline at the rate the delays give, when automation asks for
/// `animation: "video"`. The frames are read as footage is
/// ([`crate::video_cmds::animation_footage`]), so the footage limits apply rather than the layer
/// budget of a frame animation. Anything else (a still image, a native document) is left alone.
/// `path` is the file, for the layer to reload from; `ctl` stops the read between frames.
pub fn open_as_video(
    doc: &mut Document,
    warnings: &mut Vec<String>,
    bytes: &[u8],
    path: Option<&str>,
    opts: &photocraft_io::ImportOptions,
    ctl: &photocraft_raster::Interrupt,
) -> Result<()> {
    let Some(total) = warnings.iter().find_map(|w| DecodeWarning::more_frames_in(w)) else { return Ok(()) };
    if !matches!(photocraft_codecs::detect(bytes), Some(photocraft_codecs::Format::Gif | photocraft_codecs::Format::WebP)) {
        return Ok(());
    }
    // A video layer's frames are full colour, whatever the first frame's palette was.
    doc.mode = ColorMode::Rgb;
    doc.color_table = None;
    let fmt = doc.pixel_format();
    let footage = crate::video_cmds::animation_footage(&doc.name.clone(), bytes, fmt, opts, ctl)?;
    let n = footage.frames.len();
    let fps = footage.fps.unwrap_or(10.0);
    let stem = std::path::Path::new(&doc.name).file_stem().and_then(|s| s.to_str()).unwrap_or("Video").to_string();
    let mut layer = Layer::raster(stem, fmt);
    let mut v = VideoData::new(footage.frames, fps);
    v.original_frames = Some(v.frames.clone());
    if let Some(p) = path {
        v.source = VideoSource::File { path: p.to_string() };
    }
    layer.video = Some(v);
    doc.layers = vec![layer];
    doc.timeline = Some(Timeline::new(n, fps));
    crate::video_cmds::sync(doc);
    warnings.retain(|w| DecodeWarning::more_frames_in(w).is_none());
    if total != u32::try_from(n).ok() {
        warnings.push(format!("the animation is damaged: only {n} of its frames could be read"));
    }
    Ok(())
}

#[cfg(test)]
mod tests;

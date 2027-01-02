//! Window › Timeline. A document-level playhead over a fixed number of frames at a frame rate.
//! Video layers (Layer › Video Layers) show their content for the current frame; this type is the
//! shared clock. Frame-animation and video-timeline modes both reduce to "which frame is current".

use serde::{Deserialize, Serialize};

use photocraft_raster::Surface;

use crate::{Document, Layer, LayerId};

/// Where a video layer's footage came from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub enum VideoSource {
    /// Created blank (Layer › Video Layers › New Blank Video Layer).
    Blank,
    /// Loaded from a file or image sequence.
    File { path: String },
}

/// How a video layer's footage alpha channel is interpreted (Layer › Video Layers › Interpret Footage).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub enum VideoAlpha {
    /// Ignore the alpha channel (displays the same as [`Self::Straight`]).
    Ignore,
    /// Straight / unmatted alpha (default for footage with alpha).
    #[default]
    Straight,
    /// Colour channels were premultiplied against [`VideoData::matte`].
    Premultiplied,
}

/// A video layer's frame stack (Layer › Video Layers). The layer's displayed content surface is a
/// cache of its frame at the playhead ([`VideoData::frame_at`]), which the engine keeps in sync as the playhead moves.
///
/// Frames are full raster surfaces held in memory and saved in native documents. The
/// optional original footage is kept separately from painted frames for comparison/restore.
#[derive(Clone, Debug, craft_ui_macros::PlainData)]
pub struct VideoData {
    pub frames: Vec<Surface>,
    /// Immutable original footage of a file-backed sequence. COW surfaces share unchanged
    /// pixel tiles with edited frames; blank video layers have no original source.
    pub original_frames: Option<Vec<Surface>>,
    pub source: VideoSource,
    pub fps: f32,
    /// Show the altered (painted) frames rather than the original footage.
    pub show_altered: bool,
    /// Timeline frame the clip starts at; the layer shows nothing before it.
    pub start: usize,
    /// How far the layer was moved since the footage came in: the footage's top-left corner in the document. The frames
    /// hold the moved pixels, so this only places footage that replaces them or is reloaded.
    pub moved: (i32, i32),
    /// How the footage's alpha channel is interpreted (Layer › Video Layers › Interpret Footage).
    pub alpha: VideoAlpha,
    /// Matte colour (sRGB 8-bit) used when [`Self::alpha`] is [`VideoAlpha::Premultiplied`].
    pub matte: [u8; 3],
    /// Whether alpha was detected in the footage on import, replacement, or a later frame reload.
    pub has_alpha: bool,
    /// Frames that Interpret Footage found painted when it changed the alpha interpretation. They stay painted
    /// even when their pixels later equal the footage as interpreted then, as pixels alone can't tell the two apart.
    /// Use [`Self::marked_painted`] and [`Self::mark_painted`]; a frame past the end of the list isn't marked.
    pub painted: Vec<bool>,
}

impl VideoData {
    pub fn new(frames: Vec<Surface>, fps: f32) -> Self {
        VideoData {
            frames,
            original_frames: None,
            source: VideoSource::Blank,
            fps,
            show_altered: true,
            start: 0,
            moved: (0, 0),
            alpha: VideoAlpha::Ignore,
            matte: [0, 0, 0],
            has_alpha: false,
            painted: Vec::new(),
        }
    }
    /// Whether Interpret Footage found frame `i` painted and the frame hasn't been restored or reloaded since.
    pub fn marked_painted(&self, i: usize) -> bool {
        self.painted.get(i).copied().unwrap_or(false)
    }
    /// Mark frame `i` as painted, or clear its mark.
    pub fn mark_painted(&mut self, i: usize, painted: bool) {
        if painted {
            if self.painted.len() <= i {
                self.painted.resize(i + 1, false);
            }
            self.painted[i] = true;
        } else if let Some(mark) = self.painted.get_mut(i) {
            *mark = false;
        }
    }
    /// Keep the marks aligned with the frames when a frame is inserted at `i` (`painted`: its own mark).
    pub fn insert_painted_mark(&mut self, i: usize, painted: bool) {
        if i < self.painted.len() {
            self.painted.insert(i, painted);
        } else if painted {
            self.mark_painted(i, true);
        }
    }
    /// Keep the marks aligned with the frames when frame `i` is removed.
    pub fn remove_painted_mark(&mut self, i: usize) {
        if i < self.painted.len() {
            self.painted.remove(i);
        }
    }
    pub fn len(&self) -> usize {
        self.frames.len()
    }
    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }
    /// How far into the clip the playhead is, which can be past its last frame. `None` before the clip starts. Without a
    /// timeline the clip is at its first frame.
    pub fn frame_at(&self, timeline: Option<&Timeline>) -> Option<usize> {
        timeline.map_or(Some(0), |t| t.current.checked_sub(self.start))
    }
}

// Surfaces aren't `PartialEq` (and pixel comparison would be pointless here), so compare the stack
// by shape, not contents — enough for change detection.
impl PartialEq for VideoData {
    fn eq(&self, o: &Self) -> bool {
        self.frames.len() == o.frames.len()
            && self.original_frames.as_ref().map(Vec::len) == o.original_frames.as_ref().map(Vec::len)
            && self.source == o.source
            && self.fps == o.fps
            && self.show_altered == o.show_altered
            && self.start == o.start
            && self.alpha == o.alpha
            && self.matte == o.matte
            && self.has_alpha == o.has_alpha
            && (0..self.frames.len()).all(|i| self.marked_painted(i) == o.marked_painted(i))
            && self.moved == o.moved
    }
}

/// The document timeline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub struct Timeline {
    /// Frames per second.
    pub fps: f32,
    /// Total number of frames (>= 1).
    pub duration: usize,
    /// The playhead (0-based frame index).
    pub current: usize,
    /// Work-area start frame (inclusive).
    #[serde(default)]
    pub work_start: usize,
    /// Work-area end frame (exclusive).
    pub work_end: usize,
}

impl Timeline {
    pub fn new(duration: usize, fps: f32) -> Self {
        let d = duration.max(1);
        Timeline { fps: valid_fps(fps), duration: d, current: 0, work_start: 0, work_end: d }
    }

    /// Keep every index inside `0..duration` and the work area non-empty.
    pub fn clamp(&mut self) {
        self.duration = self.duration.max(1);
        self.fps = valid_fps(self.fps);
        self.current = self.current.min(self.duration - 1);
        self.work_start = self.work_start.min(self.duration - 1);
        self.work_end = self.work_end.clamp(self.work_start + 1, self.duration);
    }

    /// Move the playhead `delta` frames, stopping at the first and last frame. Saturating, so it's
    /// safe on any stored timeline, even one loaded with `duration` 0 or `usize::MAX` (#1009).
    pub fn step(&mut self, delta: i64) {
        let n = usize::try_from(delta.unsigned_abs()).unwrap_or(usize::MAX);
        let moved = if delta < 0 { self.current.saturating_sub(n) } else { self.current.saturating_add(n) };
        self.current = moved.min(self.duration.saturating_sub(1));
    }

    /// Playhead time in seconds.
    pub fn time(&self) -> f32 {
        self.current as f32 / self.fps.max(1e-3)
    }
}

/// One video track of the timeline: a layer and its clip, in frames.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoTrack {
    pub layer: LayerId,
    /// The layer's name, which the track shows.
    pub name: String,
    /// First frame of the layer's clip.
    pub clip_start: usize,
    /// Length of the clip in frames (>= 1).
    pub clip_len: usize,
}

/// The video tracks of `doc`'s timeline, top of the stack first: one per layer except the
/// Background, each with one clip. A video layer's clip has its own start and is as long as its footage, any
/// other layer's spans the whole timeline. Empty without a timeline.
///
/// The list is read from the layer stack rather than kept beside it, so every layer change, Undo
/// included, updates the tracks in the same step: Layer from Background adds one, Background from
/// Layer removes one. Groups get no track of their own; their layers do.
pub fn layer_tracks(doc: &Document) -> Vec<VideoTrack> {
    fn rec(layers: &[Layer], duration: usize, background: Option<LayerId>, out: &mut Vec<VideoTrack>) {
        for l in layers.iter().rev() {
            if let Some(children) = l.children() {
                rec(children, duration, background, out);
            } else if Some(l.id) != background {
                // A clip starts past the end once the timeline was made shorter than its start.
                let start = l.video.as_ref().map_or(0, |v| v.start);
                let room = duration.saturating_sub(start).max(1);
                let clip_len = l.video.as_ref().map_or(duration, |v| v.len().clamp(1, room));
                // A damaged file can store any start: the clip's end stays a frame number.
                let clip_start = start.min(usize::MAX - clip_len);
                out.push(VideoTrack { layer: l.id, name: l.name.clone(), clip_start, clip_len });
            }
        }
    }
    let mut out = Vec::new();
    if let Some(t) = &doc.timeline {
        rec(&doc.layers, t.duration.max(1), doc.background().map(|b| b.id), &mut out);
    }
    out
}

/// A usable frame rate: positive and finite, else the 30 fps default.
fn valid_fps(fps: f32) -> f32 {
    if fps.is_finite() && fps > 0.0 { fps } else { 30.0 }
}

#[cfg(test)]
mod tests {
    use photocraft_color::PixelFormat;

    use super::*;

    #[test]
    fn new_and_clamp() {
        let t = Timeline::new(0, 0.0);
        assert_eq!(t.duration, 1);
        assert_eq!(t.fps, 30.0);
        let mut t = Timeline::new(24, 24.0);
        t.current = 100;
        t.work_end = 999;
        t.clamp();
        assert_eq!(t.current, 23);
        assert_eq!(t.work_end, 24);
        assert!((t.time() - 23.0 / 24.0).abs() < 1e-6);
    }

    /// #1009: stepping never panics or leaves the timeline, whatever was stored.
    #[test]
    fn step_saturates_at_both_ends() {
        let mut t = Timeline::new(3, 24.0);
        t.step(-1);
        assert_eq!(t.current, 0);
        t.step(1);
        t.step(i64::MAX);
        assert_eq!(t.current, 2);
        t.step(i64::MIN);
        assert_eq!(t.current, 0);
        for duration in [0, usize::MAX] {
            let mut t = Timeline { fps: f32::INFINITY, duration, current: usize::MAX, work_start: 0, work_end: 0 };
            t.step(1);
            assert_eq!(t.current, duration.saturating_sub(1));
            t.clamp();
            assert_eq!(t.fps, 30.0);
            assert!(t.current < t.duration);
        }
    }

    #[test]
    fn round_trips() {
        let t = Timeline::new(48, 25.0);
        let j = serde_json::to_string(&t).unwrap();
        assert_eq!(serde_json::from_str::<Timeline>(&j).unwrap(), t);
    }

    /// Whatever start a file stores, the end of the clip can be counted.
    #[test]
    fn the_end_of_a_clip_with_any_stored_start_is_a_frame_number() {
        for (stored, duration, listed) in [(3, 10, 3), (25, 10, 25), (usize::MAX - 1, 10, usize::MAX - 1), (usize::MAX, 10, usize::MAX - 1), (4, usize::MAX, 4)]
        {
            let mut doc = Document::new("video", photocraft_geom::Size::new(4, 4), photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8);
            doc.timeline = Some(Timeline::new(duration, 24.0));
            let mut layer = Layer::raster("clip", PixelFormat::RGBA8);
            layer.video = Some(VideoData { start: stored, ..VideoData::new(vec![Surface::new(PixelFormat::RGBA8)], 24.0) });
            doc.layers.push(layer);
            let track = layer_tracks(&doc).pop().unwrap();
            assert_eq!(track.clip_start, listed);
            assert!(track.clip_start.checked_add(track.clip_len).is_some(), "stored start {stored}");
        }
    }
}

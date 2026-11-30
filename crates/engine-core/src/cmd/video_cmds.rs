//! Layer › Video Layers (and Rasterize › Video). A video layer holds a stack of frames; the
//! layer's displayed raster content is the frame at the timeline playhead, kept in sync by [`sync`]
//! after any edit or navigation. Paint, fills and filters edit that displayed content, so [`store`]
//! writes it back into the playhead's frame before anything re-syncs. Headless and scriptable.
//!
//! An image sequence's unpainted frames stay in their files ([`photocraft_doc::Plate`]): syncing
//! reads the frame at the playhead through the plate's cache ([`plate`]), and storing keeps a frame
//! nobody changed as a reference to its file, so only painted frames are held in memory.

mod plate;

pub(crate) use plate::{check_since as check_plate_reads_since, failure_generation as plate_read_generation, hold_plate_frames};

use photocraft_doc::{Document, Layer, LayerContent, ShownPlateFrame, Timeline, VideoData, VideoFrame};
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

/// Maximum dense RGBA staging pixels in one animated GIF frame. A GIF also keeps the
/// quantised frame and palette while rendering, so the document canvas limit is not enough.
const MAX_GIF_FRAME_PIXELS: u64 = 64 << 20;
/// Largest total an animated GIF render keeps staged before encoding: one index byte per pixel plus
/// a 768-byte palette for every frame, 2 GiB, the least imported footage may keep ([`MIN_FOOTAGE_BYTES`]).
/// The per-frame cap alone lets `frames × pixels` reach terabytes (a 4000 × 4000 canvas over a
/// 1,000,000-frame timeline). 1920 × 1080 holds about 2,145 frames and 4096 × 2160 about 242.
/// This bounds the staged frames only (indices and palettes). It does not bound the encoder's output
/// buffer (LZW data, roughly 1.3-1.5 times the raw size, growing by doubling) or the per-frame
/// transients (RGBA f32, 16 bytes per pixel), so it is not a bound on peak memory.
const MAX_GIF_STAGED_BYTES: u64 = MIN_FOOTAGE_BYTES;
/// The GIF format stores each side as 16 bits.
const MAX_GIF_SIDE: u64 = 65_535;

/// Reject a GIF render whose canvas or frames-times-canvas staging would be unreasonable, before any
/// frame is rendered. All sums are checked in `u64`.
fn check_gif_budget(w: u64, h: u64, frames: u64) -> std::result::Result<(), String> {
    if w > MAX_GIF_SIDE || h > MAX_GIF_SIDE {
        return Err(format!("{w} × {h} is too large to render as an animated GIF (the GIF format allows {MAX_GIF_SIDE} pixels per side)"));
    }
    let pixels = w.checked_mul(h).filter(|p| *p <= MAX_GIF_FRAME_PIXELS);
    let Some(pixels) = pixels else {
        return Err(format!("{w} × {h} is too large to render as an animated GIF (limit {MAX_GIF_FRAME_PIXELS} pixels per frame)"));
    };
    let per_frame = pixels + 768;
    if frames.checked_mul(per_frame).is_none_or(|total| total > MAX_GIF_STAGED_BYTES) {
        return Err(format!(
            "{frames} frames of {w} × {h} are too large to render as an animated GIF (limit {} MiB staged in total); shorten the timeline or reduce the canvas",
            MAX_GIF_STAGED_BYTES >> 20
        ));
    }
    Ok(())
}

/// Set every video layer's displayed content to its frame at the playhead.
pub fn sync(doc: &mut Document) {
    let cur = doc.timeline.as_ref().map_or(0, |t| t.current);
    sync_layers(&mut doc.layers, cur);
    show_spans(doc);
}

// ------------------------------------------------------------------ frame spans

/// The playhead, while the document has a timeline: a [`FrameSpan`] only hides a layer then.
fn span_frame(doc: &Document) -> Option<usize> {
    doc.timeline.as_ref().map(|t| t.current)
}

/// Records each spanned layer's eye from its visibility where the layer is on screen (the
/// timeline off, or the playhead inside its span). Off its frames `visible` is the span's doing,
/// so the eye kept there stands. Call before the playhead or a span changes.
pub(crate) fn store_spans(doc: &mut Document) {
    fn walk(layers: &mut [Layer], cur: Option<usize>) {
        for l in layers {
            if let Some(span) = &mut l.span
                && cur.is_none_or(|f| span.contains(f))
            {
                span.eye = l.visible;
            }
            if let Some(ch) = l.children_mut() {
                walk(ch, cur);
            }
        }
    }
    let cur = span_frame(doc);
    walk(&mut doc.layers, cur);
}

/// Sets each spanned layer's visibility from its eye and whether the playhead is on its frames.
/// Call after the playhead or a span changes (after [`store_spans`]).
pub(crate) fn show_spans(doc: &mut Document) {
    fn walk(layers: &mut [Layer], cur: Option<usize>) {
        for l in layers {
            if let Some(span) = l.span {
                l.visible = span.eye && cur.is_none_or(|f| span.contains(f));
            }
            if let Some(ch) = l.children_mut() {
                walk(ch, cur);
            }
        }
    }
    let cur = span_frame(doc);
    walk(&mut doc.layers, cur);
}

/// After any edit: a spanned layer the edit left visible off its frames (its eye clicked there,
/// Show All Layers) keeps that as its eye and stays hidden until the playhead reaches its frames;
/// on its frames, its visibility is its eye.
pub fn apply_spans(doc: &mut Document) {
    fn walk(layers: &mut [Layer], cur: Option<usize>) {
        for l in layers {
            if let Some(span) = &mut l.span {
                match cur {
                    Some(f) if !span.contains(f) => {
                        if l.visible {
                            span.eye = true;
                        }
                        l.visible = false;
                    }
                    _ => span.eye = l.visible,
                }
            }
            if let Some(ch) = l.children_mut() {
                walk(ch, cur);
            }
        }
    }
    let cur = span_frame(doc);
    walk(&mut doc.layers, cur);
}

fn sync_layers(layers: &mut [Layer], cur: usize) {
    for l in layers.iter_mut() {
        if let Some(v) = &mut l.video
            && let Some(f) = shown_frame(v, cur)
            && let LayerContent::Raster(s) = &mut l.content
        {
            *s = f;
        }
        if let Some(ch) = l.children_mut() {
            sync_layers(ch, cur);
        }
    }
}

/// The pixels `v` shows at frame `cur`, recording in `v` which plate frame they came from (or why
/// it could not be read: the frame then shows empty, and [`VideoData::plate_problem`] says why).
fn shown_frame(v: &mut VideoData, cur: usize) -> Option<Surface> {
    let visible = if v.show_altered { &v.frames } else { v.original_frames.as_ref().unwrap_or(&v.frames) };
    let at = cur.min(visible.len().saturating_sub(1));
    let index = match visible.get(at)? {
        VideoFrame::Pixels(s) => {
            let s = s.clone();
            v.shown = None;
            v.plate_problem = None;
            return Some(s);
        }
        VideoFrame::Plate(i) => *i,
    };
    let Some(plate) = v.plate.clone() else {
        v.shown = None;
        v.plate_problem = Some(format!("frame {}: the layer has lost its plate", at + 1));
        return None;
    };
    let surface = match plate::plate_frame(&plate, index) {
        Ok(s) => {
            v.plate_problem = None;
            s
        }
        Err(why) => {
            v.plate_problem = Some(format!("frame {}: {why}", at + 1));
            Surface::new(plate.format)
        }
    };
    // Recorded even when empty: storing an untouched missing frame keeps it a plate reference.
    v.shown = Some(ShownPlateFrame { index, surface: surface.clone() });
    Some(surface)
}

/// Keep edits made to every video layer's displayed content (paint, fills, filters) by writing it
/// back into its frame at the playhead. Call before moving the playhead or re-syncing.
pub fn store(doc: &mut Document) {
    let cur = doc.timeline.as_ref().map_or(0, |t| t.current);
    store_layers(&mut doc.layers, cur);
    store_spans(doc);
}

fn store_layers(layers: &mut [Layer], cur: usize) {
    for l in layers.iter_mut() {
        if let (Some(v), LayerContent::Raster(s)) = (&mut l.video, &l.content) {
            let at = cur.min(v.frames.len().saturating_sub(1));
            // When showing the original, the layer's displayed surface is a preview,
            // not an edit to write over the altered frame (#3060).
            if (v.show_altered || v.original_frames.is_none())
                && let Some(f) = v.frames.get_mut(at)
            {
                // A plate frame still sharing every tile with what was read stays in its file.
                let untouched = matches!((&*f, &v.shown), (VideoFrame::Plate(i), Some(shown)) if shown.index == *i && s.changed_rect(&shown.surface) == Some(photocraft_geom::Rect::EMPTY));
                if !untouched {
                    *f = VideoFrame::Pixels(s.clone());
                }
            }
        }
        if let Some(ch) = l.children_mut() {
            store_layers(ch, cur);
        }
    }
}

/// The active layer, if it's a video layer.
fn active_video(s: &Session) -> std::result::Result<(), String> {
    let st = s.active().ok_or("no document")?;
    match st.active_layer.and_then(|id| st.doc.layer(id)) {
        Some(l) if l.video.is_some() => Ok(()),
        _ => Err("select a video layer".into()),
    }
}

fn has_doc(s: &Session) -> std::result::Result<(), String> {
    s.active().map(|_| ()).ok_or_else(|| "no document".into())
}

/// Grow the timeline to at least `frames` frames (never shrink it). Only a work area that reached
/// the old end follows the new end; a narrowed one stays where the user put it (#4170).
fn grow_duration(t: &mut Timeline, frames: usize) {
    let old = t.duration;
    t.duration = t.duration.max(frames.max(1));
    if t.work_end >= old {
        t.work_end = t.duration;
    }
    t.clamp();
}

/// Edit the active video layer's [`VideoData`] at the playhead, then re-sync the displayed frame.
fn edit_video(s: &mut Session, label: &str, f: impl FnOnce(&mut VideoData, usize) -> Result<()>) -> Result<Value> {
    let count = s.edit(label, |doc, active| {
        store(doc);
        let cur = doc.timeline.as_ref().map_or(0, |t| t.current);
        let id = active.ok_or(EngineError::NoDocument)?;
        let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
        let v = l.video.as_mut().ok_or_else(|| EngineError::BadParams { cmd: label.into(), msg: "the active layer is not a video layer".into() })?;
        f(v, cur)?;
        let n = v.frames.len();
        if let Some(t) = &mut doc.timeline {
            grow_duration(t, n);
        }
        sync(doc);
        Ok(n)
    })?;
    Ok(json!({"frames": count}))
}

fn blank_of(fmt: photocraft_color::PixelFormat) -> Surface {
    Surface::new(fmt)
}

/// Both the altered and original footage stacks must have room for an added frame.
fn check_frame_growth(frames: usize, original_frames: Option<usize>) -> Result<()> {
    let limit = crate::timeline_cmds::MAX_DURATION;
    if frames.max(original_frames.unwrap_or(0)) >= limit {
        return Err(EngineError::Other(format!("a video layer is limited to {limit} frames")));
    }
    Ok(())
}

fn new_blank(s: &mut Session, _p: &Value) -> Result<Value> {
    let id = s.edit("New Blank Video Layer", |doc, active| {
        store(doc);
        let fmt = doc.pixel_format();
        if doc.timeline.is_none() {
            doc.timeline = Some(Timeline::new(1, 30.0));
        }
        let fps = doc.timeline.as_ref().map_or(30.0, |t| t.fps);
        let n = doc.timeline.as_ref().map_or(1, |t| t.duration).max(1);
        // A loaded timeline's duration bypasses the validation of timeline.create / setProps.
        if n > crate::timeline_cmds::MAX_DURATION {
            return Err(EngineError::Other(format!("the timeline is {n} frames; a video layer is limited to {} frames", crate::timeline_cmds::MAX_DURATION)));
        }
        let frames: Vec<Surface> = (0..n).map(|_| Surface::new(fmt)).collect();
        let name = doc.next_layer_name("Video Layer");
        let mut l = Layer::raster(name, fmt);
        l.video = Some(VideoData::new(frames, fps));
        let id = crate::layer_place::insert_new(doc, *active, l, crate::layer_place::Place::AutoEditable);
        *active = Some(id);
        sync(doc);
        Ok(id)
    })?;
    Ok(json!({"layer": id.0}))
}

fn insert_blank(s: &mut Session, _p: &Value) -> Result<Value> {
    let fmt = s.active().ok_or(EngineError::NoDocument)?.doc.pixel_format();
    edit_video(s, "Insert Blank Frame", move |v, cur| {
        check_frame_growth(v.frames.len(), v.original_frames.as_ref().map(Vec::len))?;
        let at = cur.saturating_add(1).min(v.frames.len());
        v.frames.insert(at, blank_of(fmt).into());
        if let Some(original) = &mut v.original_frames {
            // The stacks stay aligned, but never index past a shorter one.
            original.insert(at.min(original.len()), blank_of(fmt).into());
        }
        Ok(())
    })
}

fn duplicate_frame(s: &mut Session, _p: &Value) -> Result<Value> {
    let fmt = s.active().ok_or(EngineError::NoDocument)?.doc.pixel_format();
    edit_video(s, "Duplicate Frame", move |v, cur| {
        if let Some(f) = v.frames.get(cur) {
            check_frame_growth(v.frames.len(), v.original_frames.as_ref().map(Vec::len))?;
            let f = f.clone();
            if let Some(original) = &mut v.original_frames {
                let orig = original.get(cur).cloned().unwrap_or_else(|| blank_of(f.pixels().map_or(fmt, Surface::format)).into());
                original.insert((cur + 1).min(original.len()), orig);
            }
            v.frames.insert(cur + 1, f);
        }
        Ok(())
    })
}

fn delete_frame(s: &mut Session, _p: &Value) -> Result<Value> {
    edit_video(s, "Delete Frame", |v, cur| {
        if v.frames.len() > 1 && cur < v.frames.len() {
            v.frames.remove(cur);
            if let Some(original) = &mut v.original_frames
                && cur < original.len()
            {
                original.remove(cur);
            }
        }
        Ok(())
    })
}

fn restore_frame(s: &mut Session, _p: &Value) -> Result<Value> {
    let fmt = s.active().ok_or(EngineError::NoDocument)?.doc.pixel_format();
    edit_video(s, "Restore Frame", move |v, cur| {
        let original = v.original_frames.as_ref().and_then(|frames| frames.get(cur)).cloned();
        if let Some(f) = v.frames.get_mut(cur) {
            *f = original.unwrap_or_else(|| blank_of(fmt).into());
        }
        Ok(())
    })
}

fn restore_all(s: &mut Session, _p: &Value) -> Result<Value> {
    let fmt = s.active().ok_or(EngineError::NoDocument)?.doc.pixel_format();
    edit_video(s, "Restore All Frames", move |v, _| {
        for (i, f) in v.frames.iter_mut().enumerate() {
            *f = v.original_frames.as_ref().and_then(|frames| frames.get(i)).cloned().unwrap_or_else(|| blank_of(fmt).into());
        }
        Ok(())
    })
}

fn show_altered(s: &mut Session, _p: &Value) -> Result<Value> {
    edit_video(s, "Show Altered Video", |v, _| {
        v.show_altered = !v.show_altered;
        Ok(())
    })
}

/// Rasterize: drop the frame stack, keeping the current frame as a normal pixel layer.
fn rasterize(s: &mut Session, _p: &Value) -> Result<Value> {
    s.edit("Rasterize Video", |doc, active| {
        let id = active.ok_or(EngineError::NoDocument)?;
        let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
        // The content already shows the current frame (kept in sync); just drop the stack.
        l.video = None;
        Ok(())
    })?;
    Ok(json!({"rasterized": true}))
}

// ------------------------------------------------------------------ file-based footage

/// Frames loaded from a file or an image sequence.
struct Footage {
    frames: Vec<Surface>,
    /// The frame rate the footage itself implies (a single animated GIF's or WebP's delays); `None` for
    /// stills and sequences, which carry none.
    fps: Option<f32>,
    /// Decoder warnings that survived salvaging, e.g. a GIF or WebP truncated mid-animation
    /// (#11113): the frames are real but incomplete, and the caller must disclose that.
    warnings: Vec<String>,
}

/// The frame rate for a GIF's frame delays (milliseconds): that of the most common delay, the
/// first one seen on a tie. GIF has a delay per frame but the timeline one rate. Delays under
/// 20 ms, which includes the 0 and 10 ms many encoders write, are shown at 100 ms, as browsers
/// do, since they would otherwise play at an unintended 50-100 fps.
fn fps_from_delays(delays: &[u32]) -> Option<f32> {
    let clean = |d: u32| if d < 20 { 100 } else { d };
    // Count delays with a map keyed on the cleaned delay, recording first-seen order
    // separately. A linear scan per frame (iter_mut().find) was O(n^2) for a GIF with many
    // distinct delays. order[] preserves the tie-break: the earliest-seen delay wins.
    let mut counts: std::collections::HashMap<u32, usize> = std::collections::HashMap::new();
    let mut order: Vec<u32> = Vec::new();
    for d in delays.iter().copied().map(clean) {
        let n = counts.entry(d).or_insert_with(|| {
            order.push(d);
            0
        });
        *n += 1;
    }
    let best = order.iter().fold(None::<(u32, usize)>, |best, &d| {
        let n = counts[&d];
        match best {
            Some((_, bn)) if bn >= n => best,
            _ => Some((d, n)),
        }
    });
    best.map(|(d, _)| 1000.0 / d as f32)
}

/// `photocraft_io::import_gif_frames` / `import_webp_frames`.
type ImportFrames = fn(
    &str,
    &[u8],
    &mut dyn FnMut(photocraft_doc::Document, u32) -> std::result::Result<(), photocraft_io::IoError>,
) -> std::result::Result<photocraft_io::FramesImport, photocraft_io::IoError>;

/// The least frame storage one footage import may keep (whole tiles, all frames together), and
/// all of it on a build with a 32-bit address space, which holds no more.
const MIN_FOOTAGE_BYTES: u64 = 2 << 30;

/// The footage frame limit this import applies: the memory PhotoCraft may use (Preferences ›
/// Performance › Memory Usage), or a test scope's lowered cap so a regression can reach the
/// refusal without keeping gibibytes of frames.
fn footage_byte_limit() -> u64 {
    #[cfg(test)]
    if let Some(limit) = limits::max_footage_bytes() {
        return limit;
    }
    let ceiling = photocraft_raster::memory::stats().1.process_ceiling_bytes;
    footage_limit_for(ceiling, cfg!(target_pointer_width = "32"))
}

/// Frame storage a footage import may keep when the process may use `ceiling` bytes: all of it,
/// so a long plate opens on a machine with the memory for it (tiles past the tile budget go to
/// the scratch disk), and never less than [`MIN_FOOTAGE_BYTES`]. A build with a 32-bit address
/// space (`small`) keeps that minimum.
fn footage_limit_for(ceiling: u64, small: bool) -> u64 {
    if small { MIN_FOOTAGE_BYTES } else { ceiling.max(MIN_FOOTAGE_BYTES) }
}

/// Import options for footage files. A test scope may lower the PSD/layered-TIFF memory limit,
/// which the user's preferences do not expose, to reach an admission refusal on a small file.
fn footage_import_options(s: &Session) -> photocraft_io::ImportOptions {
    #[cfg(test)]
    if let Some(limit) = limits::psd_max_pixel_bytes() {
        return photocraft_io::ImportOptions { psd_max_pixel_bytes: limit, ..crate::jobs::import_options(s.prefs()) };
    }
    crate::jobs::import_options(s.prefs())
}

/// Per-thread test overrides for the footage import limits. A scope restores the previous values
/// on drop, and the thread-local keeps parallel tests from lowering each other's limits.
#[cfg(test)]
mod limits {
    use std::cell::Cell;

    #[derive(Clone, Copy, Default)]
    struct Overrides {
        psd_max_pixel_bytes: Option<u64>,
        max_footage_bytes: Option<u64>,
        plate_cache_bytes: Option<u64>,
    }

    thread_local! {
        static CURRENT: Cell<Overrides> = const { Cell::new(Overrides { psd_max_pixel_bytes: None, max_footage_bytes: None, plate_cache_bytes: None }) };
    }

    /// Restores the previous overrides when dropped.
    pub(crate) struct Scoped(Overrides);

    impl Scoped {
        /// Lowers the PSD/layered-TIFF memory admission limit for the current thread.
        pub(crate) fn psd_max_pixel_bytes(limit: u64) -> Self {
            Self::set(|o| o.psd_max_pixel_bytes = Some(limit))
        }

        /// Lowers the retained footage-frame limit for the current thread.
        pub(crate) fn max_footage_bytes(limit: u64) -> Self {
            Self::set(|o| o.max_footage_bytes = Some(limit))
        }

        /// Lowers the bytes of decoded frames a plate keeps, for the current thread.
        pub(crate) fn plate_cache_bytes(limit: u64) -> Self {
            Self::set(|o| o.plate_cache_bytes = Some(limit))
        }

        /// Changes one override, keeping the others an enclosing scope set.
        fn set(change: impl FnOnce(&mut Overrides)) -> Self {
            Self(CURRENT.with(|current| {
                let mut next = current.get();
                change(&mut next);
                current.replace(next)
            }))
        }
    }

    impl Drop for Scoped {
        fn drop(&mut self) {
            CURRENT.with(|current| current.set(self.0));
        }
    }

    pub(super) fn psd_max_pixel_bytes() -> Option<u64> {
        CURRENT.with(|current| current.get().psd_max_pixel_bytes)
    }

    pub(super) fn max_footage_bytes() -> Option<u64> {
        CURRENT.with(|current| current.get().max_footage_bytes)
    }

    pub(super) fn plate_cache_bytes() -> Option<u64> {
        CURRENT.with(|current| current.get().plate_cache_bytes)
    }
}

/// The engine error for a failed page of a multi-page TIFF. A memory refusal keeps its typed form,
/// so the UI, control channel and agents still get the required and limit fields they need to
/// offer approval or explain the hard limit; any other failure keeps the page's text.
fn tiff_page_error(display: &std::path::Path, name: &str, page: usize, error: photocraft_io::IoError) -> EngineError {
    match error {
        photocraft_io::IoError::PsdApprovalRequired { .. } | photocraft_io::IoError::PsdImportBudget { .. } => crate::error::io_open_error(name, error),
        error => EngineError::Other(format!("`{}` page {}: {error}", display.display(), page + 1)),
    }
}

/// Load frames from `path`: a single image (1 frame, or every frame of an animated GIF or WebP), or a
/// directory of images (sorted = an image sequence). Each becomes a full raster frame in the
/// document's format.
fn load_frames(path: &str, fmt: photocraft_color::PixelFormat, opts: &photocraft_io::ImportOptions) -> Result<Footage> {
    let p = std::path::Path::new(path);
    let files: Vec<std::path::PathBuf> = if p.is_dir() {
        let mut v: Vec<_> = std::fs::read_dir(p)
            .map_err(|e| EngineError::Other(format!("read dir `{path}`: {e}")))?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|f| is_footage_image(f))
            .collect();
        v.sort();
        v
    } else {
        vec![p.to_path_buf()]
    };
    if files.is_empty() {
        return Err(EngineError::Other(format!("no images in `{path}`")));
    }
    load_frame_files(&files, fmt, opts, None)
}

/// Whether `f` has the extension of an image format a video layer reads frames from.
fn is_footage_image(f: &std::path::Path) -> bool {
    matches!(
        f.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref(),
        Some("png" | "jpg" | "jpeg" | "tif" | "tiff" | "webp" | "bmp" | "gif" | "tga" | "exr" | "pcraft" | "psd")
    )
}

/// Why a frame of canvas size `got` can't join an image sequence whose frames are all `size`;
/// `None` when it can, or when no size is required.
fn frame_size_error(got: photocraft_doc::Size, size: Option<photocraft_doc::Size>) -> Option<String> {
    let want = size.filter(|want| *want != got)?;
    Some(format!("it is {} x {} pixels, and the sequence's frames are {} x {}", got.width, got.height, want.width, want.height))
}

/// Load `files`, in order, as frames of the document's format `fmt` (see [`load_frames`]). With
/// `size` (an image sequence opened as a document), each file is one frame, its first page or
/// animation frame as File › Open reads it, and every frame must have that canvas size.
fn load_frame_files(
    files: &[std::path::PathBuf],
    fmt: photocraft_color::PixelFormat,
    opts: &photocraft_io::ImportOptions,
    size: Option<photocraft_doc::Size>,
) -> Result<Footage> {
    let mut frames: Vec<Surface> = Vec::with_capacity(files.len());
    let mut delays = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    // Each frame stores whole tiles however little it draws, so count the tiles kept so far.
    let mut kept_bytes = 0u64;
    let max_footage_bytes = footage_byte_limit();
    let mut keep = |frames: &mut Vec<Surface>, surface: Surface| -> std::result::Result<(), String> {
        // A frame of fully transparent pixels stores no tiles, so the count needs its own limit.
        if frames.len() >= crate::timeline_cmds::MAX_DURATION {
            return Err(format!("the footage has more than {} frames", crate::timeline_cmds::MAX_DURATION));
        }
        let tile = u64::from(photocraft_geom::TILE_SIZE.unsigned_abs()).pow(2) * surface.format().bytes_per_pixel() as u64;
        kept_bytes = kept_bytes.saturating_add(tile.saturating_mul(surface.tile_count() as u64));
        if kept_bytes > max_footage_bytes {
            return Err(format!(
                "the footage needs more than {} MiB of frames; a higher Memory Usage (Edit › Preferences › Performance) lets more open",
                max_footage_bytes >> 20
            ));
        }
        frames.push(surface);
        Ok(())
    };
    for f in files {
        let bytes = crate::allocation::read_file_within(f, max_footage_bytes).map_err(|e| EngineError::Other(format!("read `{}`: {e}", f.display())))?;
        let name = f.to_string_lossy();
        // A GIF (a still one is its only frame) or an animated WebP brings every frame.
        let animation = match photocraft_formats::detect(&name, &bytes) {
            _ if size.is_some() => None,
            Some(photocraft_formats::Format::Gif) => Some(photocraft_io::import_gif_frames as ImportFrames),
            Some(photocraft_formats::Format::WebP) if photocraft_codecs::webp_is_animated(&bytes) => Some(photocraft_io::import_webp_frames as ImportFrames),
            _ => None,
        };
        if let Some(import) = animation {
            let mut over = None;
            let done = import(&name, &bytes, &mut |doc, delay_ms| {
                if let Some(msg) = frame_size_error(doc.size, size) {
                    over = Some(msg);
                    return Err(photocraft_io::IoError::Cancelled);
                }
                if let Err(msg) = keep(&mut frames, crate::file_cmds::flattened(&doc, fmt)) {
                    over = Some(msg);
                    return Err(photocraft_io::IoError::Cancelled);
                }
                delays.push(delay_ms);
                Ok(())
            });
            if let Some(msg) = over {
                return Err(EngineError::Other(format!("`{}`: {msg}", f.display())));
            }
            let done = done.map_err(|e| EngineError::Other(format!("`{}`: {e}", f.display())))?;
            // A file that decoded with salvage (a truncation warning, #11113) must still be
            // disclosed even though the frames themselves came through.
            for w in done.warnings {
                let w = format!("`{}`: {w}", f.display());
                if !warnings.contains(&w) {
                    warnings.push(w);
                }
            }
            continue;
        }
        // A multi-page TIFF: every full-resolution page of the main chain, in order, as the
        // GIF's frames are (#6379). Thumbnails, reduced-resolution copies and masks are left out.
        if size.is_none() && photocraft_formats::detect(&name, &bytes) == Some(photocraft_formats::Format::Tiff) {
            let (pages, complete) = tiff_pages(&bytes);
            if pages.len() > 1 {
                // A damaged or looping page chain, or one past the 10,000-directory limit, lists
                // only its first pages: refuse it rather than silently import part of the file.
                if !complete {
                    return Err(EngineError::Other(format!(
                        "`{}`: only the first {} pages could be read (its page list is damaged or too long), so not every page would be imported",
                        f.display(),
                        pages.len()
                    )));
                }
                for page in pages {
                    // Same admission policy, caller limit and import settings as any other TIFF
                    // page import: a multi-page TIFF is not a way around the memory budget.
                    let doc = photocraft_io::import_tiff_page_with_options(&name, &bytes, Some(page), opts, &photocraft_raster::Interrupt::NONE)
                        .map_err(|e| tiff_page_error(f, &name, page, e))?
                        .document;
                    if let Some(msg) = frame_size_error(doc.size, size) {
                        return Err(EngineError::Other(format!("`{}`: {msg}", f.display())));
                    }
                    // The page is flattened before admission of the next one, so the retained
                    // frames of every page count against the footage limit, as GIF and WebP
                    // frames do.
                    keep(&mut frames, crate::file_cmds::flattened(&doc, fmt)).map_err(|msg| EngineError::Other(format!("`{}`: {msg}", f.display())))?;
                }
                continue;
            }
        }
        keep(&mut frames, decode_frame(f, &bytes, fmt, opts, size)?).map_err(|msg| EngineError::Other(format!("`{}`: {msg}", f.display())))?;
    }
    // Only a lone GIF or WebP says how fast it plays; a sequence mixing files has no single rate.
    let fps = if files.len() == 1 { fps_from_delays(&delays) } else { None };
    Ok(Footage { frames, fps, warnings })
}

/// One frame from the image file `f` holding `bytes`: its first page or animation frame, as File ›
/// Open reads it, flattened to `fmt`; with `size`, refused unless the canvas is that size. A plate
/// frame read again later goes through here too, so it matches the frame read at open.
fn decode_frame(
    f: &std::path::Path,
    bytes: &[u8],
    fmt: photocraft_color::PixelFormat,
    opts: &photocraft_io::ImportOptions,
    size: Option<photocraft_doc::Size>,
) -> Result<Surface> {
    let name = f.to_string_lossy();
    let mut doc = crate::file_cmds::import_with_options(&name, bytes, opts)?;
    if let Some(msg) = frame_size_error(doc.size, size) {
        return Err(EngineError::Other(format!("`{}`: {msg}", f.display())));
    }
    // A Targa's alpha opens as a channel (as in Photoshop); a frame's alpha is transparency.
    if f.extension().is_some_and(|e| e.eq_ignore_ascii_case("tga")) {
        photocraft_io::tga_alpha_channel_to_transparency(&mut doc);
    }
    crate::file_cmds::flattened_checked(&doc, fmt, "layer.videoLayers.newVideoLayerFromFile")
}

/// [`decode_frame`] of the file at `f`.
fn read_frame(f: &std::path::Path, fmt: photocraft_color::PixelFormat, opts: &photocraft_io::ImportOptions, size: Option<photocraft_doc::Size>) -> Result<Surface> {
    let bytes = crate::allocation::read_file_within(f, footage_byte_limit()).map_err(|e| EngineError::Other(format!("read `{}`: {e}", f.display())))?;
    decode_frame(f, &bytes, fmt, opts, size)
}

fn new_from_file(s: &mut Session, p: &Value) -> Result<Value> {
    let path = p
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| EngineError::BadParams { cmd: "layer.videoLayers.newVideoLayerFromFile".into(), msg: "need `path`".into() })?
        .to_string();
    let fmt = s.active().ok_or(EngineError::NoDocument)?.doc.pixel_format();
    let Footage { frames, fps: footage_fps, warnings } = load_frames(&path, fmt, &footage_import_options(s))?;
    // An explicit `fps` wins, then the rate the footage implies, then 30.
    let fps = crate::timeline_cmds::fps_param("layer.videoLayers.newVideoLayerFromFile", p)?.or(footage_fps).unwrap_or(30.0);
    let n = frames.len();
    let id = s.edit("New Video Layer from File", |doc, active| {
        store(doc);
        if doc.timeline.is_none() {
            doc.timeline = Some(Timeline::new(n, fps));
        } else if let Some(t) = &mut doc.timeline {
            grow_duration(t, n);
        }
        let name = doc.next_layer_name(std::path::Path::new(&path).file_stem().and_then(|s| s.to_str()).unwrap_or("Video"));
        let mut l = Layer::raster(name, fmt);
        let mut v = VideoData::new(frames, fps);
        v.original_frames = Some(v.frames.clone());
        v.source = photocraft_doc::VideoSource::File { path: path.clone() };
        // The first frame is the layer's content before it is placed: an active artboard takes
        // the layer only when its content is on the board, as `frames_to_layers` does.
        if let (Some(first), LayerContent::Raster(surf)) = (v.frames.first().and_then(VideoFrame::pixels), &mut l.content) {
            *surf = first.clone();
        }
        l.video = Some(v);
        let id = crate::layer_place::insert_new(doc, *active, l, crate::layer_place::Place::AutoEditable);
        *active = Some(id);
        sync(doc);
        Ok(id)
    })?;
    Ok(json!({"layer": id.0, "frames": n, "warnings": warnings}))
}

/// The alert File › Open gives for Image Sequence with a file whose name has no number (measured
/// in Photoshop, #14057).
pub const NOT_A_SEQUENCE: &str = "Could not complete the Open command because the file is not part of a numeric sequence.";

/// The most digits a frame number may have: up to 18 always fit a `u64`.
const MAX_FRAME_DIGITS: usize = 18;

/// A file name split around its frame number, the last run of digits before the extension:
/// `shot2_frame001.png` is `shot2_frame`, `001`, `.png`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Numbered<'a> {
    prefix: &'a str,
    digits: &'a str,
    /// What follows the number, the extension included (`.png`, `_v2.tif`).
    suffix: &'a str,
}

impl<'a> Numbered<'a> {
    /// `name` split around its frame number; `None` when the name before the extension has no
    /// digits, or more than [`MAX_FRAME_DIGITS`] in its last run.
    fn parse(name: &'a str) -> Option<Self> {
        // The extension's own digits (`.mp4`, `.jp2`) aren't a frame number.
        let stem_end = match name.rfind('.') {
            Some(i) if i > 0 => i,
            _ => name.len(),
        };
        let stem = name.get(..stem_end)?;
        let end = stem.rfind(|c: char| c.is_ascii_digit())? + 1;
        // Where the digits start: just after the last other character, whatever its byte length.
        let start = stem.get(..end)?.char_indices().rev().find(|(_, c)| !c.is_ascii_digit()).map_or(0, |(i, c)| i + c.len_utf8());
        let digits = name.get(start..end)?;
        (digits.len() <= MAX_FRAME_DIGITS).then_some(Numbered { prefix: name.get(..start)?, digits, suffix: name.get(end..)? })
    }

    /// The frame number (`001` is 1).
    fn number(&self) -> Option<u64> {
        self.digits.parse().ok()
    }

    /// Whether `other` is a frame of the same sequence: the same text around the number, the
    /// extension's letter case aside (`frame002.PNG` beside `frame001.png`).
    fn same_run(&self, other: &Numbered<'_>) -> bool {
        self.prefix == other.prefix && self.suffix.eq_ignore_ascii_case(other.suffix)
    }
}

/// The frames of the numbered run `path` belongs to, in frame order: every file in its folder
/// whose name differs from it only in the number (`frame001.png`, `frame002.png`, ...), the file
/// itself included. A name without a number is [`NOT_A_SEQUENCE`]. A number missing between the
/// first and the last frame, two files with the same number (`frame1.png`, `frame01.png`) or more
/// files than a video layer's frame limit is an error rather than a document with frames out of
/// place.
fn sequence_files(path: &str) -> Result<Vec<std::path::PathBuf>> {
    sequence_files_within(path, crate::timeline_cmds::MAX_DURATION)
}

/// [`sequence_files`] with at most `limit` frames.
fn sequence_files_within(path: &str, limit: usize) -> Result<Vec<std::path::PathBuf>> {
    let p = std::path::Path::new(path);
    let name = p.file_name().and_then(|n| n.to_str()).ok_or_else(|| EngineError::Other(NOT_A_SEQUENCE.into()))?;
    let picked = Numbered::parse(name).filter(|n| n.number().is_some()).ok_or_else(|| EngineError::Other(NOT_A_SEQUENCE.into()))?;
    if !p.is_file() {
        return Err(EngineError::Other(format!("`{path}` is not a file")));
    }
    let dir = p.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(std::path::Path::new("."));
    let mut run: Vec<(u64, std::path::PathBuf)> = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(|e| EngineError::Other(format!("read dir `{}`: {e}", dir.display())))? {
        // An entry that can't be read could be a frame: refuse rather than open a shorter run.
        let entry = entry.map_err(|e| EngineError::Other(format!("read dir `{}`: {e}", dir.display())))?;
        let file = entry.path();
        let number = file.file_name().and_then(|n| n.to_str()).and_then(Numbered::parse).filter(|n| n.same_run(&picked)).and_then(|n| n.number());
        let Some(number) = number else { continue };
        // Follows links, as opening the frame does.
        let meta = std::fs::metadata(&file).map_err(|e| EngineError::Other(format!("`{}`: {e}", file.display())))?;
        if !meta.is_file() {
            continue;
        }
        if run.len() >= limit {
            return Err(EngineError::Other(format!("the sequence has more than {limit} frames")));
        }
        run.push((number, file));
    }
    run.sort();
    for pair in run.windows(2) {
        let [(a, first), (b, second)] = pair else { continue };
        if a == b {
            return Err(EngineError::Other(format!("`{}` and `{}` have the same frame number", first.display(), second.display())));
        }
        if b - a > 1 {
            // Named as the file picked is, with its zero padding.
            let width = picked.digits.len();
            let missing = format!("{}{:0width$}{}", picked.prefix, a + 1, picked.suffix);
            return Err(EngineError::Other(format!("the sequence is missing frame `{missing}`, between `{}` and `{}`", first.display(), second.display())));
        }
    }
    Ok(run.into_iter().map(|(_, f)| f).collect())
}

/// File › Open with Image Sequence ticked (#14057): the numbered run `path` (one of its frames)
/// belongs to opens as a new unsaved document, "Untitled-N" at the frame size, holding the group
/// "Video Group 1" with the video layer "Layer 1", one frame per file in frame order, playing at
/// `fps` (the Frame Rate dialog's, 30 by default). History: "Open" (the document) and "Open" (the
/// video layer), as Photoshop's. Nothing opens when a frame fails to load or the frames differ in
/// size.
fn open_image_sequence(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "file.openImageSequence";
    let path = crate::file_cmds::str_param(p, "path", CMD)?.to_string();
    let fps = crate::timeline_cmds::fps_param(CMD, p)?.unwrap_or(30.0);
    let files = sequence_files(&path)?;
    let first = files.first().ok_or_else(|| EngineError::Other(NOT_A_SEQUENCE.into()))?;
    let opts = footage_import_options(s);
    // The document takes the first frame's size, mode, depth, resolution and profile.
    let bytes = crate::allocation::read_file_within(first, footage_byte_limit()).map_err(|e| EngineError::Other(format!("read `{}`: {e}", first.display())))?;
    let model = crate::file_cmds::import_with_options(&first.to_string_lossy(), &bytes, &opts)?;
    let name = crate::file_cmds::untitled_name("Untitled", |n| s.documents().iter().any(|d| d.doc.name == n) || s.held_open_named(n));
    let mut doc = Document::new(name, model.size, model.mode, model.depth);
    doc.resolution_dpi = model.resolution_dpi;
    doc.icc_profile = model.icc_profile.clone();
    drop(model);
    // A plate of a format read the same way every time stays in its files.
    let (video, warnings) = if plate::streams(photocraft_formats::detect(&first.to_string_lossy(), &bytes)) {
        (VideoData::from_plate(open_plate(&files, doc.pixel_format(), &opts, doc.size)?, fps), Vec::new())
    } else {
        let Footage { frames, warnings, .. } = load_frame_files(&files, doc.pixel_format(), &opts, Some(doc.size))?;
        let mut v = VideoData::new(frames, fps);
        v.original_frames = Some(v.frames.clone());
        (v, warnings)
    };
    drop(bytes);
    let n = video.len();
    let index = s.add_document(doc, None);
    let added = s.edit("Open", |doc, active| {
        let fmt = doc.pixel_format();
        let mut layer = Layer::raster(doc.next_layer_name("Layer"), fmt);
        let mut v = video;
        if let (Some(first), LayerContent::Raster(surf)) = (shown_frame(&mut v, 0), &mut layer.content) {
            *surf = first;
        }
        layer.video = Some(v);
        let id = layer.id;
        let group = Layer::group(doc.next_layer_name("Video Group"), vec![layer]);
        doc.layers.push(group);
        doc.timeline = Some(Timeline::new(n, fps));
        *active = Some(id);
        sync(doc);
        Ok(id)
    });
    let id = match added {
        Ok(id) => id,
        Err(e) => {
            // No empty, half-opened document is left behind.
            s.close(index);
            return Err(e);
        }
    };
    if let Some(st) = s.active_mut() {
        *st.selection_mut() = vec![id];
    }
    Ok(json!({"document": index, "layer": id.0, "frames": n, "fps": fps, "warnings": warnings}))
}

/// The plate of the image sequence `files`. The frames from the first that fit the plate's cache
/// are decoded and kept; every later file has only its header read, which must declare the first
/// file's size. A file whose header can't be read that way (a format without a header probe, or
/// another size) is decoded, so one that doesn't decode or has another canvas size refuses the
/// open as before. A later file that probes right but fails to decode is reported when its frame
/// is shown, and Render Video refuses it.
fn open_plate(
    files: &[std::path::PathBuf],
    fmt: photocraft_color::PixelFormat,
    opts: &photocraft_io::ImportOptions,
    size: photocraft_doc::Size,
) -> Result<std::sync::Arc<photocraft_doc::Plate>> {
    if files.len() > crate::timeline_cmds::MAX_DURATION {
        return Err(EngineError::Other(format!("the footage has more than {} frames", crate::timeline_cmds::MAX_DURATION)));
    }
    let budget = plate_cache_budget();
    let header = files.first().and_then(|f| plate::probe(f));
    let mut listed = Vec::with_capacity(files.len());
    let mut kept = Vec::new();
    let mut kept_bytes = 0u64;
    // Whether the frames kept so far run unbroken from the first and the cache has room left.
    let mut filling = true;
    for f in files {
        listed.push(plate::plate_file(f).map_err(|e| EngineError::Other(format!("read `{}`: {e}", f.display())))?);
        if !filling && header.is_some() && plate::probe(f) == header {
            continue;
        }
        let frame = read_frame(f, fmt, opts, Some(size))?;
        let bytes = photocraft_raster::stored_tiles_bytes(frame.tile_count() as u64, &frame.format());
        if filling && (kept.is_empty() || kept_bytes.saturating_add(bytes) <= budget) {
            kept_bytes = kept_bytes.saturating_add(bytes);
            kept.push(frame);
        } else {
            filling = false;
        }
    }
    let plate = photocraft_doc::Plate::new(listed, fmt, size);
    plate.set_cache_budget(budget);
    for (i, f) in kept.into_iter().enumerate() {
        plate.keep(i, f);
    }
    Ok(std::sync::Arc::new(plate))
}

/// Bytes of decoded frames a plate keeps around the playhead: an eighth of the memory PhotoCraft
/// may use (Preferences › Performance › Memory Usage, the ceiling [`footage_byte_limit`] follows
/// too), read again at every frame read so a changed setting reaches open plates.
fn plate_cache_budget() -> u64 {
    #[cfg(test)]
    if let Some(limit) = limits::plate_cache_bytes() {
        return limit;
    }
    photocraft_raster::memory::stats().1.process_ceiling_bytes / 8
}

fn replace_footage(s: &mut Session, p: &Value) -> Result<Value> {
    let path = p
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| EngineError::BadParams { cmd: "layer.videoLayers.replaceFootage".into(), msg: "need `path`".into() })?
        .to_string();
    let fmt = s.active().ok_or(EngineError::NoDocument)?.doc.pixel_format();
    let Footage { frames, warnings, .. } = load_frames(&path, fmt, &footage_import_options(s))?;
    let mut out = edit_video(s, "Replace Footage", move |v, _| {
        let frames: Vec<VideoFrame> = frames.into_iter().map(VideoFrame::Pixels).collect();
        v.original_frames = Some(frames.clone());
        v.frames = frames;
        v.plate = None;
        v.source = photocraft_doc::VideoSource::File { path: path.clone() };
        Ok(())
    })?;
    if !warnings.is_empty() {
        out["warnings"] = Value::from(warnings);
    }
    Ok(out)
}

fn interpret_footage(s: &mut Session, p: &Value) -> Result<Value> {
    let fps = crate::timeline_cmds::fps_param("layer.videoLayers.interpretFootage", p)?;
    edit_video(s, "Interpret Footage", move |v, _| {
        if let Some(f) = fps {
            v.fps = f;
        }
        Ok(())
    })
}

fn reload_frame(s: &mut Session, _p: &Value) -> Result<Value> {
    // Reload the whole stack from its file source (what a frame reload needs for a sequence).
    let (src, fmt, plate) = {
        let st = s.active().ok_or(EngineError::NoDocument)?;
        let id = st.active_layer.ok_or(EngineError::NoDocument)?;
        let v = st
            .doc
            .layer(id)
            .and_then(|l| l.video.as_ref())
            .ok_or_else(|| EngineError::BadParams { cmd: "layer.videoLayers.reloadFrame".into(), msg: "not a video layer".into() })?;
        (v.source.clone(), st.doc.pixel_format(), v.plate.clone())
    };
    if let Some(plate) = plate {
        return reload_plate(s, &plate);
    }
    let photocraft_doc::VideoSource::File { path } = src else {
        return Err(EngineError::BadParams { cmd: "layer.videoLayers.reloadFrame".into(), msg: "this layer has no file source to reload".into() });
    };
    // The footage path is stored in the document.
    let file = crate::doc_path::resolve(&path).map_err(|why| crate::doc_path::refusal("the footage", &path, why))?;
    let Footage { frames, warnings, .. } = load_frames(&file.to_string_lossy(), fmt, &footage_import_options(s))?;
    let mut out = edit_video(s, "Reload Frame", move |v, _| {
        let frames: Vec<VideoFrame> = frames.into_iter().map(VideoFrame::Pixels).collect();
        v.original_frames = Some(frames.clone());
        v.frames = frames;
        v.plate = None;
        Ok(())
    })?;
    if !warnings.is_empty() {
        out["warnings"] = Value::from(warnings);
    }
    Ok(out)
}

/// Reload Frame on a layer that reads a plate: its files are read again as they are now, and every
/// frame shows them again, painted frames included, as reloading footage does.
fn reload_plate(s: &mut Session, old: &photocraft_doc::Plate) -> Result<Value> {
    let files: Vec<std::path::PathBuf> = old.files.iter().map(|f| std::path::PathBuf::from(&f.path)).collect();
    let plate = open_plate(&files, old.format, &footage_import_options(s), old.size)?;
    edit_video(s, "Reload Frame", move |v, _| {
        let fresh = VideoData::from_plate(plate, v.fps);
        v.frames = fresh.frames;
        v.original_frames = fresh.original_frames;
        v.plate = fresh.plate;
        Ok(())
    })
}

/// The pages of a TIFF that are pages of the document: full-resolution directories of the main
/// chain (not SubIFDs, thumbnails or masks), by index into [`photocraft_codecs::tiff_info`]'s
/// pages, and whether the walk listed every directory. Empty when the file can't be listed.
fn tiff_pages(bytes: &[u8]) -> (Vec<usize>, bool) {
    let Ok(info) = photocraft_codecs::tiff_info(bytes) else { return (Vec::new(), true) };
    let pages = info.pages.iter().enumerate().filter(|(_, p)| p.parent.is_none() && p.kind == photocraft_codecs::TiffPageKind::Page).map(|(i, _)| i).collect();
    (pages, info.complete)
}

/// Import › Video Frames to Layers: load frames from a file/sequence and add each as its own layer.
fn frames_to_layers(s: &mut Session, p: &Value) -> Result<Value> {
    let path = p
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| EngineError::BadParams { cmd: "file.import.videoFramesToLayers".into(), msg: "need `path`".into() })?
        .to_string();
    let fmt = s.active().ok_or(EngineError::NoDocument)?.doc.pixel_format();
    let Footage { frames, warnings, .. } = load_frames(&path, fmt, &footage_import_options(s))?;
    let n = frames.len();
    s.edit("Video Frames to Layers", |doc, active| {
        let mut above = *active;
        let mut place = crate::layer_place::Place::AutoEditable;
        for (i, f) in frames.into_iter().enumerate() {
            let mut l = Layer::raster(format!("Frame {}", i + 1), fmt);
            if let LayerContent::Raster(surf) = &mut l.content {
                *surf = f;
            }
            above = Some(crate::layer_place::insert_new(doc, above, l, place));
            place = crate::layer_place::Place::Above;
        }
        *active = above;
        Ok(())
    })?;
    Ok(json!({"layers": n, "warnings": warnings}))
}

/// The document's name without its extension, as a file name: a native document keeps whatever
/// name its file declares, parent-directory components included, and the frames are written
/// beside the chosen folder, not wherever the name leads.
fn safe_stem(name: &str) -> String {
    let leaf = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let stem = leaf.rsplit_once('.').map_or(leaf, |(a, _)| a).trim();
    if stem.is_empty() || stem.chars().all(|c| c == '.') { "video".to_string() } else { stem.to_string() }
}

/// Export › Render Video: composite the whole document at each timeline frame and write an image
/// sequence (`{dir}/{stem}_NNNN.{format}`). Clean-room; no proprietary codec.
fn render_video(s: &mut Session, p: &Value) -> Result<Value> {
    let dir = p.get("dir").and_then(Value::as_str).ok_or_else(|| EngineError::BadParams { cmd: "file.export.renderVideo".into(), msg: "need `dir`".into() })?;
    std::fs::create_dir_all(dir).map_err(|e| EngineError::Other(format!("mkdir `{dir}`: {e}")))?;
    render_video_with(s, p, |name, bytes| crate::file_cmds::write_file(&format!("{dir}/{name}"), bytes), |_, _| true)
}

/// Render through a caller-owned writer. The writer receives one filename, never an ambient
/// directory. Returning false from progress stops at a frame boundary; the caller owns cleanup.
pub fn render_video_with(
    s: &Session,
    p: &Value,
    mut write: impl FnMut(&str, &[u8]) -> Result<()>,
    mut progress: impl FnMut(usize, usize) -> bool,
) -> Result<Value> {
    let dir = p.get("dir").and_then(Value::as_str).unwrap_or("");
    let format = p.get("format").and_then(Value::as_str).unwrap_or("png");
    let alpha = render_alpha(p)?;
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let mut base = (*st.doc).clone();
    store(&mut base);
    let frames = base.timeline.as_ref().map_or(1, |t| t.duration).max(1);
    // Loaded timelines bypass the duration validation used by timeline.create/setProps.
    if frames > crate::timeline_cmds::MAX_DURATION {
        return Err(EngineError::Other(format!("the timeline is {frames} frames; Render Video is limited to {} frames", crate::timeline_cmds::MAX_DURATION)));
    }
    // Only the GIF delay reads the rate (frames come from the duration); rates under 1 fps are
    // valid timelines, so only an unusable loaded rate falls back to 30.
    let fps = base.timeline.as_ref().map(|t| t.fps).filter(|f| f.is_finite() && *f > 0.0).unwrap_or(30.0);
    let stem = safe_stem(&base.name);
    let fmt = base.pixel_format();
    let bounds = base.bounds();
    let (w, h) = (bounds.width() as usize, bounds.height() as usize);

    let cancelled = || EngineError::Other("render cancelled".into());
    if !progress(0, frames) {
        return Err(cancelled());
    }

    // Animated GIF: one file, every frame quantised to its own palette.
    if format.eq_ignore_ascii_case("gif") {
        // Each frame is staged as f32 RGBA and every encoded frame is kept until the file is written;
        // reject over-budget sizes before an infallible allocation can abort the process.
        check_gif_budget(w as u64, h as u64, frames as u64).map_err(EngineError::Other)?;
        let delay = (100.0 / fps).round().clamp(1.0, 65535.0) as u16;
        let mut gframes = Vec::with_capacity(frames);
        for f in 0..frames {
            let mut doc = base.clone();
            if let Some(t) = &mut doc.timeline {
                t.current = f;
            }
            sync(&mut doc);
            plate_problems(&doc).map_err(|e| EngineError::Other(format!("render frame {f}: {e}")))?;
            let surf = crate::file_cmds::flattened(&doc, fmt);
            let mut px = vec![[0.0f32; 4]; w * h];
            surf.read_rgba_into(bounds, &mut px);
            gframes.push(gif_frame(px, w, delay)?);
            // The final report follows encoding/writing, so total means the output exists.
            if !progress((f + 1).min(frames.saturating_sub(1)), frames) {
                return Err(cancelled());
            }
        }
        let gif = photocraft_codecs::web::encode_gif_animated(w as u32, h as u32, &gframes, true).map_err(|e| EngineError::Other(e.to_string()))?;
        let name = format!("{stem}.gif");
        write(&name, &gif)?;
        if !progress(frames, frames) {
            return Err(cancelled());
        }
        let path = format!("{dir}/{name}");
        return Ok(json!({"frames": frames, "file": path}));
    }

    // Image sequence.
    // PSD / PSB frames would embed the files linked smart objects name: not for a restricted session.
    let opts = photocraft_io::ExportOptions { read_linked_files: s.authorize.is_none(), ..Default::default() };
    // Only a PNG sequence can hold the alpha the option chooses; other formats ignore it. The
    // format is resolved as the encoder resolves it, so ".png" and "PNG" are PNG too.
    let ext = format.rsplit(['.', '/', '\\']).next().unwrap_or(format);
    let png = photocraft_formats::from_extension(ext).and_then(photocraft_formats::Format::raster_codec) == Some(photocraft_codecs::Format::Png);
    let alpha = png.then_some(alpha);
    let mut files = Vec::new();
    for f in 0..frames {
        let mut doc = base.clone();
        if let Some(t) = &mut doc.timeline {
            t.current = f;
        }
        sync(&mut doc);
        plate_problems(&doc).map_err(|e| EngineError::Other(format!("render frame {f}: {e}")))?;
        if let Some(alpha) = alpha {
            // The frame is flattened here, before the export pipeline's scratch check, which then
            // sees only the matted copy: refuse placeholder pixels from a failed read ourselves.
            let guard = crate::artboard_cmds::ScratchGuard::new(&doc)?;
            let matted = matted_frame(&doc, alpha)?;
            guard.check()?;
            doc = matted;
        }
        let path = format!("{stem}_{f:04}.{format}");
        let bytes = photocraft_io::export(&doc, format, &opts).map(|r| r.bytes).map_err(|e| EngineError::Other(format!("render frame {f}: {e}")))?;
        write(&path, &bytes)?;
        files.push(path);
        if !progress(f + 1, frames) {
            return Err(cancelled());
        }
    }
    Ok(json!({"frames": files.len(), "dir": dir}))
}

/// `doc` as it shows timeline frame `frame`: every video layer on that frame and every frame range
/// applied, as Render Video renders it. `doc` itself is unchanged; `Err` when a video layer's
/// frame can't be read from its plate.
pub fn at_frame(doc: &Document, frame: usize) -> std::result::Result<Document, String> {
    let mut at = doc.clone();
    store(&mut at);
    if let Some(t) = &mut at.timeline {
        t.current = frame;
    }
    sync(&mut at);
    plate_problems(&at)?;
    Ok(at)
}

/// `Err` naming the first video layer whose frame at the playhead could not be read from its plate.
pub(crate) fn plate_problems(doc: &Document) -> std::result::Result<(), String> {
    match doc.walk().into_iter().find_map(|(_, _, l)| l.video.as_ref().and_then(|v| v.plate_problem.as_ref()).map(|p| (l, p))) {
        Some((l, p)) => Err(format!("`{}` {p}", l.name)),
        None => Ok(()),
    }
}

/// Render Video's Alpha Channel choice for a sequence frame (#14163).
#[derive(Clone, Copy, Debug, PartialEq)]
enum RenderAlpha {
    /// No alpha in the file: the colours are composited over black, so transparent areas are black.
    None,
    /// The alpha is kept and fully transparent pixels take this colour: white for Straight, the
    /// matte for the premultiplied choices. Partly transparent pixels keep their colour and alpha
    /// (the issue measured only fully transparent ones).
    Kept([f32; 3]),
}

/// `alpha` and `matte` of `file.export.renderVideo`; a wrong type or name is an error.
fn render_alpha(p: &Value) -> Result<RenderAlpha> {
    let bad = |msg: &str| EngineError::BadParams { cmd: "file.export.renderVideo".into(), msg: msg.into() };
    let matte = match p.get("matte") {
        None | Some(Value::Null) => [0.0; 3],
        // `parse_hex` also reads "rrggbb" and "#rrggbbaa"; the matte is "#rrggbb" only.
        Some(Value::String(c)) => crate::commands::parse_hex(c)
            .filter(|_| c.len() == 7 && c.starts_with('#'))
            .map(|c| [c[0], c[1], c[2]])
            .ok_or_else(|| bad("`matte` must be \"#rrggbb\" or [r, g, b] in 0..1"))?,
        Some(Value::Array(a)) if a.len() == 3 => {
            let mut c = [0.0; 3];
            for (slot, v) in c.iter_mut().zip(a) {
                *slot = v.as_f64().filter(|x| (0.0..=1.0).contains(x)).ok_or_else(|| bad("`matte` as an array must hold 3 numbers in 0..1"))? as f32;
            }
            c
        }
        Some(_) => return Err(bad("`matte` must be \"#rrggbb\" or [r, g, b] in 0..1")),
    };
    match p.get("alpha") {
        None | Some(Value::Null) => Ok(RenderAlpha::None),
        Some(Value::String(a)) => match a.as_str() {
            "none" => Ok(RenderAlpha::None),
            "straight" | "premultipliedWhite" => Ok(RenderAlpha::Kept([1.0; 3])),
            "premultipliedBlack" => Ok(RenderAlpha::Kept([0.0; 3])),
            "premultipliedColor" => Ok(RenderAlpha::Kept(matte)),
            _ => Err(bad("`alpha` must be \"none\", \"straight\", \"premultipliedBlack\", \"premultipliedWhite\" or \"premultipliedColor\"")),
        },
        Some(_) => Err(bad("`alpha` must be a string")),
    }
}

/// `doc` as one layer holding its composite with `alpha` applied, at the document's own depth.
/// A frame left fully opaque is written without alpha, as any opaque export is.
fn matted_frame(doc: &Document, alpha: RenderAlpha) -> Result<Document> {
    let fmt = doc.pixel_format();
    let bounds = doc.bounds();
    let mut surf = crate::file_cmds::flattened_checked(doc, fmt, "file.export.renderVideo")?;
    let n = fmt.channels();
    let color = fmt.mode.color_channels();
    let paint = |rgb: [f32; 3]| photocraft_raster::from_rgba(&fmt, [rgb[0], rgb[1], rgb[2], 1.0]);
    let black = paint([0.0; 3]);
    let clear = paint(if let RenderAlpha::Kept(c) = alpha { c } else { [0.0; 3] });
    let mut band = Vec::new();
    // A band of tile rows at a time, so no frame-sized float buffer is held.
    for y in (bounds.y0..bounds.y1).step_by(photocraft_geom::TILE_SIZE as usize) {
        let rows = photocraft_geom::Rect::new(bounds.x0, y, bounds.x1, (y + photocraft_geom::TILE_SIZE).min(bounds.y1));
        surf.read_region_into(rows, &mut band);
        for px in band.chunks_exact_mut(n) {
            let a = px[color].clamp(0.0, 1.0);
            match alpha {
                RenderAlpha::None => {
                    for (c, k) in px[..color].iter_mut().zip(&black) {
                        *c = *c * a + k * (1.0 - a);
                    }
                    px[color] = 1.0;
                }
                RenderAlpha::Kept(_) if a <= 0.0 => px[..color].copy_from_slice(&clear[..color]),
                RenderAlpha::Kept(_) => {}
            }
        }
        surf.write_region(rows, &band);
    }
    let mut out = doc.clone();
    out.layers = vec![Layer::new("Layer 0", LayerContent::Raster(surf))].into();
    Ok(out)
}

/// One animated GIF frame from straight RGBA pixels, as Save for Web's GIF does (#3061): pixels
/// under 50 % opacity get the frame's transparent index, the rest are drawn opaque, and the
/// palette is built from the visible pixels with one entry kept for transparency.
fn gif_frame(mut px: Vec<[f32; 4]>, w: usize, delay_cs: u16) -> Result<photocraft_codecs::web::GifFrame> {
    use photocraft_algo::quantize::{self, Dither, Forced, PaletteKind};
    let transparent = px.iter().any(|p| p[3] < 0.5);
    let visible: Vec<[f32; 4]> = px.iter().filter(|p| p[3] >= 0.5).map(|p| [p[0], p[1], p[2], 1.0]).collect();
    // A fully transparent frame still needs a palette.
    let src = if visible.is_empty() { &px } else { &visible };
    let mut pal = quantize::build_palette(src, PaletteKind::Adaptive, if transparent { 255 } else { 256 }, Forced::None).map_err(EngineError::Other)?;
    let t = transparent.then(|| {
        pal.truncate(255);
        pal.push(pal.first().copied().unwrap_or([0, 0, 0]));
        pal.len() - 1
    });
    let indices = quantize::quantize(&mut px, w, &pal, Dither::None, 1.0, t);
    Ok(photocraft_codecs::web::GifFrame { indices, palette: pal, transparent: t.map(|i| i as u8), delay_cs })
}

macro_rules! spec {
    ($id:expr, $label:expr, $menu:expr, $en:expr, $run:expr) => {
        CommandSpec { id: $id, label: $label, menu: $menu, shortcut: None, params: "{} → {}", enabled: $en, journal: true, run: $run }
    };
}

pub fn specs() -> Vec<CommandSpec> {
    let vl = &["Layer", "Video Layers"] as &[&str];
    vec![
        spec!("layer.videoLayers.newBlankVideoLayer", "New Blank Video Layer", vl, has_doc, |s, p| new_blank(s, p)),
        spec!("layer.videoLayers.insertBlankFrame", "Insert Blank Frame", vl, active_video, |s, p| insert_blank(s, p)),
        spec!("layer.videoLayers.duplicateFrame", "Duplicate Frame", vl, active_video, |s, p| duplicate_frame(s, p)),
        spec!("layer.videoLayers.deleteFrame", "Delete Frame", vl, active_video, |s, p| delete_frame(s, p)),
        spec!("layer.videoLayers.restoreFrame", "Restore Frame", vl, active_video, |s, p| restore_frame(s, p)),
        spec!("layer.videoLayers.restoreAllFrames", "Restore All Frames", vl, active_video, |s, p| restore_all(s, p)),
        spec!("layer.videoLayers.showAlteredVideo", "Show Altered Video", vl, active_video, |s, p| show_altered(s, p)),
        spec!("layer.videoLayers.rasterize", "Rasterize", vl, active_video, |s, p| rasterize(s, p)),
        spec!("layer.rasterize.video", "Video", &["Layer", "Rasterize"], active_video, |s, p| rasterize(s, p)),
        spec!("layer.videoLayers.newVideoLayerFromFile", "New Video Layer from File…", vl, has_doc, |s, p| new_from_file(s, p)),
        spec!("layer.videoLayers.replaceFootage", "Replace Footage…", vl, active_video, |s, p| replace_footage(s, p)),
        spec!("layer.videoLayers.interpretFootage", "Interpret Footage…", vl, active_video, |s, p| interpret_footage(s, p)),
        spec!("layer.videoLayers.reloadFrame", "Reload Frame", vl, active_video, |s, p| reload_frame(s, p)),
        CommandSpec {
            id: "file.openImageSequence",
            label: "Open Image Sequence…",
            menu: &["File"],
            shortcut: None,
            params: r##"{"path":str (one frame of the numbered run, e.g. frame001.png),"fps":number=30 (the Frame Rate dialog's rate, above 0 and at most 1000)}"##,
            enabled: crate::file_cmds::native,
            journal: true,
            run: |s, p| open_image_sequence(s, p),
        },
        spec!("file.import.videoFramesToLayers", "Video Frames to Layers…", &["File", "Import"], has_doc, |s, p| frames_to_layers(s, p)),
        CommandSpec {
            params: r##"{"dir":folder,"format":"png|jpg|psd|tiff|…|gif"="png","alpha":"none|straight|premultipliedBlack|premultipliedWhite|premultipliedColor"="none" (png sequences only; none writes no alpha, transparent areas black),"matte":color=#000000 (premultipliedColor)} → {frames, dir}|{frames, file}"##,
            ..spec!("file.export.renderVideo", "Render Video…", &["File", "Export"], has_doc, |s, p| render_video(s, p))
        },
    ]
}

/// Frame `i` of `v`'s altered stack, read from the plate if it is a plate frame.
#[cfg(test)]
pub(crate) fn frame_pixels(v: &VideoData, i: usize) -> Surface {
    match &v.frames[i] {
        VideoFrame::Pixels(s) => s.clone(),
        VideoFrame::Plate(p) => plate::plate_frame(v.plate.as_ref().expect("a plate frame has a plate"), *p).expect("the plate frame reads"),
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod open_sequence_tests;

#[cfg(test)]
mod plate_tests;

#[cfg(test)]
#[path = "video_cmds/render_video_alpha_tests.rs"]
mod render_video_alpha_tests;

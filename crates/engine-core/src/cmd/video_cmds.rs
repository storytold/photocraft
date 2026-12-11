//! Layer › Video Layers (and Rasterize › Video). A video layer holds a stack of frames; the
//! layer's displayed raster content is the frame at the timeline playhead, kept in sync by [`sync`]
//! after any edit or navigation. Paint, fills and filters edit that displayed content, so [`store`]
//! writes it back into the playhead's frame before anything re-syncs. Headless and scriptable. Frame persistence in `.pcraft` is a
//! follow-up; a saved document keeps the current frame as the layer's content.

use photocraft_doc::{Document, FrameView, Layer, LayerContent, LayerId, Timeline, VideoData};
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

/// Maximum dense RGBA staging pixels in one animated GIF frame. A GIF also keeps the
/// quantised frame and palette while rendering, so the document canvas limit is not enough.
const MAX_GIF_FRAME_PIXELS: u64 = 64 << 20;
/// Largest total an animated GIF render keeps staged before encoding: one index byte per pixel plus
/// a 768-byte palette for every frame, the same 2 GiB bound as imported footage ([`MAX_FOOTAGE_BYTES`]).
/// The per-frame cap alone lets `frames × pixels` reach terabytes (a 4000 × 4000 canvas over a
/// 1,000,000-frame timeline). 1920 × 1080 holds about 2,145 frames and 4096 × 2160 about 242.
/// This bounds the staged frames only (indices and palettes). It does not bound the encoder's output
/// buffer (LZW data, roughly 1.3-1.5 times the raw size, growing by doubling) or the per-frame
/// transients (RGBA f32, 16 bytes per pixel), so it is not a bound on peak memory.
const MAX_GIF_STAGED_BYTES: u64 = MAX_FOOTAGE_BYTES;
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

/// Set every video layer's displayed content to its frame at the playhead: a held frame as it is,
/// a frame of linked movie footage decoded from the file (empty while the file is offline, which
/// `inspect` reports).
pub fn sync(doc: &mut Document) {
    let cur = doc.timeline.as_ref().map_or(0, |t| t.current);
    let fmt = doc.pixel_format();
    // Interactive display: an unreadable frame shows empty rather than failing the edit.
    let _ = sync_layers(&mut doc.layers, cur, fmt, false);
}

/// [`sync`] for output (Render Video): a footage frame that can't be decoded is an error naming
/// the layer and the file, never an empty frame written as if it were the footage.
pub fn sync_for_output(doc: &mut Document) -> Result<()> {
    let cur = doc.timeline.as_ref().map_or(0, |t| t.current);
    let fmt = doc.pixel_format();
    sync_layers(&mut doc.layers, cur, fmt, true)
}

/// Shows each video layer's frame at `cur`. With `strict`, the first footage frame of a visible
/// layer that can't be decoded stops it with that error; otherwise, and on hidden layers and in
/// hidden groups, which output doesn't show, such a frame shows empty.
fn sync_layers(layers: &mut [Layer], cur: usize, fmt: photocraft_color::PixelFormat, strict: bool) -> Result<()> {
    for l in layers.iter_mut() {
        let strict = strict && l.visible;
        if let Some(v) = &mut l.video {
            let shown = match v.view(cur, !v.show_altered) {
                Some(FrameView::Own(f)) => Some((f.clone(), None)),
                Some(FrameView::Footage(n)) => match v.footage.as_ref().map(|f| crate::footage::frame(&f.link, n, fmt)) {
                    Some(Ok(frame)) => {
                        let generation = frame.generation();
                        Some((frame, Some(generation)))
                    }
                    Some(Err(e)) if strict => {
                        let file = v.footage.as_ref().map_or("", |f| f.link.path.as_str());
                        return Err(EngineError::Other(format!("the video layer `{}`, frame {} of `{file}`: {e}", l.name, cur + 1)));
                    }
                    // Offline: shown empty, and remembered as shown, so moving on doesn't paint it.
                    Some(Err(_)) => {
                        let empty = Surface::new(fmt);
                        let generation = empty.generation();
                        Some((empty, Some(generation)))
                    }
                    None => None,
                },
                Some(FrameView::Blank) => Some((Surface::new(fmt), None)),
                None => None,
            };
            if let Some((frame, generation)) = shown
                && let LayerContent::Raster(s) = &mut l.content
            {
                *s = frame;
                v.shown = generation;
            }
        }
        if let Some(ch) = l.children_mut() {
            sync_layers(ch, cur, fmt, strict)?;
        }
    }
    Ok(())
}

/// Run `change`, a whole-canvas edit that changes each linked footage layer's displayed frame and
/// its footage link alike (a canvas turn, a crop): a frame that showed the footage as decoded
/// still does afterwards, so it stays unpainted rather than being stored as the layer's own pixels.
pub(crate) fn keeping_decoded_frames<R>(doc: &mut Document, change: impl FnOnce(&mut Document) -> R) -> R {
    fn decoded(layers: &[Layer], out: &mut Vec<LayerId>) {
        for l in layers {
            if let (Some(v), LayerContent::Raster(s)) = (&l.video, &l.content)
                && v.footage.is_some()
                && v.shown == Some(s.generation())
            {
                out.push(l.id);
            }
            if let Some(ch) = l.children() {
                decoded(ch, out);
            }
        }
    }
    let mut ids = Vec::new();
    decoded(&doc.layers, &mut ids);
    let r = change(doc);
    for id in ids {
        if let Some(l) = doc.layer_mut(id)
            && let (Some(v), LayerContent::Raster(s)) = (&mut l.video, &l.content)
        {
            v.shown = Some(s.generation());
        }
    }
    r
}

/// Keep edits made to every video layer's displayed content (paint, fills, filters) by writing it
/// back into its frame at the playhead. Call before moving the playhead or re-syncing.
pub fn store(doc: &mut Document) {
    let cur = doc.timeline.as_ref().map_or(0, |t| t.current);
    store_layers(&mut doc.layers, cur);
}

fn store_layers(layers: &mut [Layer], cur: usize) {
    for l in layers.iter_mut() {
        if let (Some(v), LayerContent::Raster(s)) = (&mut l.video, &l.content) {
            // When showing the original, the layer's displayed surface is a preview,
            // not an edit to write over the altered frame (#3060).
            if v.show_altered || (v.original_frames.is_none() && v.footage.is_none()) {
                v.store(cur, s);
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

/// Both the altered and original footage stacks must have room for an added frame.
fn check_frame_growth(frames: usize, original_frames: Option<usize>) -> Result<()> {
    let limit = crate::timeline_cmds::MAX_DURATION;
    if frames.max(original_frames.unwrap_or(0)) >= limit {
        return Err(EngineError::Other(format!("a video layer is limited to {limit} frames")));
    }
    Ok(())
}

fn new_blank(s: &mut Session, _p: &Value) -> Result<Value> {
    let id = s.edit("Add Blank Video Layer", |doc, active| {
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
        v.insert_blank(cur.saturating_add(1), fmt);
        Ok(())
    })
}

fn duplicate_frame(s: &mut Session, _p: &Value) -> Result<Value> {
    edit_video(s, "Duplicate Frame", |v, cur| {
        if cur < v.frames.len() {
            check_frame_growth(v.frames.len(), v.original_frames.as_ref().map(Vec::len))?;
            v.duplicate(cur);
        }
        Ok(())
    })
}

fn delete_frame(s: &mut Session, _p: &Value) -> Result<Value> {
    edit_video(s, "Delete Frame", |v, cur| {
        v.remove(cur);
        Ok(())
    })
}

fn restore_frame(s: &mut Session, _p: &Value) -> Result<Value> {
    let fmt = s.active().ok_or(EngineError::NoDocument)?.doc.pixel_format();
    edit_video(s, "Restore Frame", move |v, cur| {
        v.restore(cur, fmt);
        Ok(())
    })
}

fn restore_all(s: &mut Session, _p: &Value) -> Result<Value> {
    let fmt = s.active().ok_or(EngineError::NoDocument)?.doc.pixel_format();
    edit_video(s, "Restore All Frames", move |v, _| {
        for i in 0..v.frames.len() {
            v.restore(i, fmt);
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

/// Frame storage one footage import may keep (whole tiles, all frames together).
const MAX_FOOTAGE_BYTES: u64 = 2 << 30;

/// The footage frame limit this import applies: the production cap, or a test scope's lowered
/// cap so a regression can reach the refusal without keeping gibibytes of frames.
fn footage_byte_limit() -> u64 {
    #[cfg(test)]
    if let Some(limit) = limits::max_footage_bytes() {
        return limit;
    }
    MAX_FOOTAGE_BYTES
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
    }

    thread_local! {
        static CURRENT: Cell<Overrides> = const { Cell::new(Overrides { psd_max_pixel_bytes: None, max_footage_bytes: None }) };
    }

    /// Restores the previous overrides when dropped.
    pub(crate) struct Scoped(Overrides);

    impl Scoped {
        /// Lowers the PSD/layered-TIFF memory admission limit for the current thread.
        pub(crate) fn psd_max_pixel_bytes(limit: u64) -> Self {
            Self::set(Overrides { psd_max_pixel_bytes: Some(limit), ..Default::default() })
        }

        /// Lowers the retained footage-frame limit for the current thread.
        pub(crate) fn max_footage_bytes(limit: u64) -> Self {
            Self::set(Overrides { max_footage_bytes: Some(limit), ..Default::default() })
        }

        fn set(next: Overrides) -> Self {
            Self(CURRENT.with(|current| current.replace(next)))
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
    let is_img = |f: &std::path::Path| {
        matches!(
            f.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref(),
            Some("png" | "jpg" | "jpeg" | "tif" | "tiff" | "webp" | "bmp" | "gif" | "tga" | "exr" | "pcraft" | "psd")
        )
    };
    let files: Vec<std::path::PathBuf> = if p.is_dir() {
        let mut v: Vec<_> = std::fs::read_dir(p)
            .map_err(|e| EngineError::Other(format!("read dir `{path}`: {e}")))?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|f| is_img(f))
            .collect();
        v.sort();
        v
    } else {
        vec![p.to_path_buf()]
    };
    if files.is_empty() {
        return Err(EngineError::Other(format!("no images in `{path}`")));
    }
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
            return Err(format!("the footage needs more than {} MiB of frames", max_footage_bytes >> 20));
        }
        frames.push(surface);
        Ok(())
    };
    for f in &files {
        let bytes = crate::allocation::read_file_within(f, max_footage_bytes).map_err(|e| EngineError::Other(format!("read `{}`: {e}", f.display())))?;
        let name = f.to_string_lossy();
        // A GIF (a still one is its only frame) or an animated WebP brings every frame.
        let animation = match photocraft_formats::detect(&name, &bytes) {
            Some(photocraft_formats::Format::Gif) => Some(photocraft_io::import_gif_frames as ImportFrames),
            Some(photocraft_formats::Format::WebP) if photocraft_codecs::webp_is_animated(&bytes) => Some(photocraft_io::import_webp_frames as ImportFrames),
            _ => None,
        };
        if let Some(import) = animation {
            let mut over = None;
            let done = import(&name, &bytes, &mut |doc, delay_ms| {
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
        if photocraft_formats::detect(&name, &bytes) == Some(photocraft_formats::Format::Tiff) {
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
                    // The page is flattened before admission of the next one, so the retained
                    // frames of every page count against the footage limit, as GIF and WebP
                    // frames do.
                    keep(&mut frames, crate::file_cmds::flattened(&doc, fmt)).map_err(|msg| EngineError::Other(format!("`{}`: {msg}", f.display())))?;
                }
                continue;
            }
        }
        let mut doc = crate::file_cmds::import_with_options(&name, &bytes, opts)?;
        // A Targa's alpha opens as a channel (as in Photoshop); a frame's alpha is transparency.
        if f.extension().is_some_and(|e| e.eq_ignore_ascii_case("tga")) {
            photocraft_io::tga_alpha_channel_to_transparency(&mut doc);
        }
        keep(&mut frames, crate::file_cmds::flattened_checked(&doc, fmt, "layer.videoLayers.newVideoLayerFromFile")?)
            .map_err(|msg| EngineError::Other(format!("`{}`: {msg}", f.display())))?;
    }
    // Only a lone GIF or WebP says how fast it plays; a sequence mixing files has no single rate.
    let fps = if files.len() == 1 { fps_from_delays(&delays) } else { None };
    Ok(Footage { frames, fps, warnings })
}

fn new_from_file(s: &mut Session, p: &Value) -> Result<Value> {
    let path = p
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| EngineError::BadParams { cmd: "layer.videoLayers.newVideoLayerFromFile".into(), msg: "need `path`".into() })?
        .to_string();
    let fmt = s.active().ok_or(EngineError::NoDocument)?.doc.pixel_format();
    if crate::footage::is_movie(&path) {
        return new_movie_layer(s, p, path, fmt);
    }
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
        v.original_frames = Some(v.frames.to_vec());
        v.source = photocraft_doc::VideoSource::File { path: path.clone() };
        // The first frame is the layer's content before it is placed: an active artboard takes
        // the layer only when its content is on the board, as `frames_to_layers` does.
        if let (Some(first), LayerContent::Raster(surf)) = (v.frames.first(), &mut l.content) {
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

/// The movie at `path`, opened: what it holds, or why it can't be read.
fn probe_movie(cmd: &str, path: &str) -> Result<photocraft_doc::FootageLink> {
    // A command naming the file tries it again after an earlier failure.
    crate::footage::retry(path);
    let info = crate::footage::probe(path).map_err(|e| EngineError::BadParams { cmd: cmd.into(), msg: e })?;
    Ok(photocraft_doc::FootageLink::new(path.to_string(), info))
}

/// [`probe_movie`] for a video layer, which holds a frame for each of the movie's frames: a
/// movie longer than a timeline may be is refused. Taking frames out of a movie has no such
/// limit; its range and the 500-layer cap bound it.
fn link_movie(cmd: &str, path: &str) -> Result<photocraft_doc::FootageLink> {
    let link = probe_movie(cmd, path)?;
    if link.info.frames > crate::timeline_cmds::MAX_DURATION {
        return Err(EngineError::Other(format!(
            "`{path}` has {} frames; a video layer is limited to {}",
            link.info.frames,
            crate::timeline_cmds::MAX_DURATION
        )));
    }
    Ok(link)
}

/// New Video Layer from File with a movie: a layer linked to the file, its frames decoded when
/// shown, the timeline grown to its length.
fn new_movie_layer(s: &mut Session, p: &Value, path: String, fmt: photocraft_color::PixelFormat) -> Result<Value> {
    let cmd = "layer.videoLayers.newVideoLayerFromFile";
    let link = link_movie(cmd, &path)?;
    // An explicit `fps` wins over the rate the file gives.
    let fps = crate::timeline_cmds::fps_param(cmd, p)?.unwrap_or(link.info.fps);
    let n = link.info.frames;
    let id = s.edit("New Video Layer from File", |doc, active| {
        store(doc);
        if doc.timeline.is_none() {
            doc.timeline = Some(Timeline::new(n, fps));
        } else if let Some(t) = &mut doc.timeline {
            grow_duration(t, n);
        }
        let name = doc.next_layer_name(std::path::Path::new(&path).file_stem().and_then(|s| s.to_str()).unwrap_or("Video"));
        let mut l = Layer::raster(name, fmt);
        // The first frame is the layer's content before it is placed, as for other footage. It
        // must decode: a movie whose pictures can't be read isn't added as an empty layer, as
        // File › Open refuses it. Later frames show empty when they fail, as when scrubbing.
        let first = crate::footage::frame(&link, 0, fmt).map_err(EngineError::Other)?;
        if let LayerContent::Raster(surf) = &mut l.content {
            *surf = first;
        }
        let mut v = VideoData::from_footage(link, fmt);
        v.fps = fps;
        l.video = Some(v);
        let id = crate::layer_place::insert_new(doc, *active, l, crate::layer_place::Place::AutoEditable);
        *active = Some(id);
        sync(doc);
        Ok(id)
    })?;
    Ok(json!({"layer": id.0, "frames": n, "warnings": []}))
}

fn replace_footage(s: &mut Session, p: &Value) -> Result<Value> {
    let path = p
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| EngineError::BadParams { cmd: "layer.videoLayers.replaceFootage".into(), msg: "need `path`".into() })?
        .to_string();
    let fmt = s.active().ok_or(EngineError::NoDocument)?.doc.pixel_format();
    if crate::footage::is_movie(&path) {
        let link = link_movie("layer.videoLayers.replaceFootage", &path)?;
        return edit_video(s, "Replace Footage", move |v, cur| {
            let mut new = VideoData::from_footage(link.clone(), fmt);
            new.fps = v.fps;
            new.show_altered = v.show_altered;
            // The frame the layer will show must decode before the old footage (and its painted
            // frames) is replaced, as File › Open requires of a movie's first frame.
            if let Some(FrameView::Footage(n)) = new.view(cur, !new.show_altered) {
                crate::footage::frame(&link, n, fmt).map_err(EngineError::Other)?;
            }
            *v = new;
            Ok(())
        });
    }
    let Footage { frames, warnings, .. } = load_frames(&path, fmt, &footage_import_options(s))?;
    let mut out = edit_video(s, "Replace Footage", move |v, _| {
        v.original_frames = Some(frames.clone());
        v.frames = std::sync::Arc::new(frames);
        // The new frames are held: nothing of them is linked footage any more.
        v.footage = None;
        v.shown = None;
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
    let (src, fmt) = {
        let st = s.active().ok_or(EngineError::NoDocument)?;
        let id = st.active_layer.ok_or(EngineError::NoDocument)?;
        let v = st
            .doc
            .layer(id)
            .and_then(|l| l.video.as_ref())
            .ok_or_else(|| EngineError::BadParams { cmd: "layer.videoLayers.reloadFrame".into(), msg: "not a video layer".into() })?;
        if let Some(f) = &v.footage {
            // Linked footage: drop the open file and its decoded frames, so frames are read from
            // the file as it is now. The frame at the playhead is read here, under this session's
            // gate and from the document's folder: a file that is gone or now unreadable is an
            // error before the document changes, not an empty frame.
            let link = f.link.clone();
            let cur = st.doc.timeline.as_ref().map_or(0, |t| t.current);
            let shown = match v.view(cur, !v.show_altered) {
                Some(photocraft_doc::FrameView::Footage(n)) => Some(n),
                _ => None,
            };
            let fmt = st.doc.pixel_format();
            let document = st.path.clone();
            let _authorization = crate::jobs::render_authorization_scope(s.authorize);
            let _document = crate::doc_path::scope(document.as_deref().map(std::path::Path::new));
            crate::footage::forget(&link.path);
            if let Some(n) = shown {
                crate::footage::frame(&link, n, fmt).map_err(EngineError::Other)?;
            }
            return edit_video(s, "Reload Frame", |_, _| Ok(()));
        }
        (v.source.clone(), st.doc.pixel_format())
    };
    let photocraft_doc::VideoSource::File { path } = src else {
        return Err(EngineError::BadParams { cmd: "layer.videoLayers.reloadFrame".into(), msg: "this layer has no file source to reload".into() });
    };
    // The footage path is stored in the document.
    let file = crate::doc_path::resolve(&path).map_err(|why| crate::doc_path::refusal("the footage", &path, why))?;
    let Footage { frames, warnings, .. } = load_frames(&file.to_string_lossy(), fmt, &footage_import_options(s))?;
    let mut out = edit_video(s, "Reload Frame", move |v, _| {
        v.original_frames = Some(frames.clone());
        v.frames = std::sync::Arc::new(frames);
        v.footage = None;
        v.shown = None;
        Ok(())
    })?;
    if !warnings.is_empty() {
        out["warnings"] = Value::from(warnings);
    }
    Ok(out)
}

/// Most layers Video Frames to Layers makes in one import, as in the reference application.
const MAX_FRAME_LAYERS: usize = 500;

/// The frames Video Frames to Layers takes from `total`: `from` to `to` (0-based, inclusive;
/// the whole footage by default), every `every`-th of them (1 = all), at most
/// [`MAX_FRAME_LAYERS`]. The second value says when the cap left frames out.
fn frame_selection(cmd: &str, p: &Value, total: usize) -> Result<(Vec<usize>, Option<String>)> {
    let bad = |msg: String| EngineError::BadParams { cmd: cmd.into(), msg };
    let last = total.checked_sub(1).ok_or_else(|| bad("the footage has no frames".into()))?;
    let index = |key: &str, default: usize| -> Result<usize> {
        match p.get(key).filter(|v| !v.is_null()) {
            None => Ok(default),
            Some(v) => v
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .filter(|n| *n <= last)
                .ok_or_else(|| bad(format!("`{key}` must be a frame number from 0 to {last}, not {v}"))),
        }
    };
    // The dialog's shape: `range: "all"` ignores `from` and `to`, `limit: false` ignores `every`.
    let whole = p.get("range").and_then(Value::as_str) == Some("all");
    let (from, to) = if whole { (0, last) } else { (index("from", 0)?, index("to", last)?) };
    if from > to {
        return Err(bad(format!("`from` ({from}) is after `to` ({to})")));
    }
    let stepped = p.get("limit").and_then(Value::as_bool) != Some(false);
    let every = match p.get("every").filter(|v| !v.is_null() && stepped) {
        None => 1,
        Some(v) => v
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| *n >= 1)
            .ok_or_else(|| bad(format!("`every` must be a whole number of at least 1, not {v}")))?,
    };
    let chosen = (to - from) / every + 1;
    let picked: Vec<usize> = (from..=to).step_by(every).take(MAX_FRAME_LAYERS).collect();
    let note = (chosen > MAX_FRAME_LAYERS).then(|| format!("only the first {MAX_FRAME_LAYERS} of the {chosen} frames chosen were imported"));
    Ok((picked, note))
}

/// The memory a surface's tiles take.
fn surface_bytes(s: &Surface) -> u64 {
    let tile = u64::from(photocraft_geom::TILE_SIZE.unsigned_abs()).pow(2) * s.format().bytes_per_pixel() as u64;
    tile.saturating_mul(s.tile_count() as u64)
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
    let cmd = "file.import.videoFramesToLayers";
    let (frames, warnings): (Vec<Surface>, Vec<String>) = if crate::footage::is_movie(&path) {
        let link = probe_movie(cmd, &path)?;
        let (picked, capped) = frame_selection(cmd, p, link.info.frames)?;
        let mut frames = Vec::with_capacity(picked.len());
        let mut kept = 0u64;
        for n in picked {
            let f = crate::footage::frame(&link, n, fmt).map_err(|e| EngineError::Other(format!("`{path}`: {e}")))?;
            kept = kept.saturating_add(surface_bytes(&f));
            if kept > footage_byte_limit() {
                return Err(EngineError::Other(format!(
                    "`{path}`: the frames need more than {} MiB; pick a shorter range or fewer frames",
                    footage_byte_limit() >> 20
                )));
            }
            frames.push(f);
        }
        (frames, capped.into_iter().collect())
    } else {
        let Footage { frames, warnings, .. } = load_frames(&path, fmt, &footage_import_options(s))?;
        let (picked, capped) = frame_selection(cmd, p, frames.len())?;
        let mut all: Vec<Option<Surface>> = frames.into_iter().map(Some).collect();
        let frames = picked.into_iter().filter_map(|i| all.get_mut(i).and_then(Option::take)).collect();
        (frames, warnings.into_iter().chain(capped).collect())
    };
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
    // Footage paths are document data: their reads are judged by this session's gate.
    let _authorization = crate::jobs::render_authorization_scope(s.authorize);
    let alpha = render_alpha(p)?;
    let st = s.active().ok_or(EngineError::NoDocument)?;
    // Relative footage paths resolve from the document's own folder, as they do while editing.
    let _document = crate::doc_path::scope(st.path.as_deref().map(std::path::Path::new));
    let mut base = (*st.doc).clone();
    store(&mut base);
    let frames = base.timeline.as_ref().map_or(1, |t| t.duration).max(1);
    // Loaded timelines bypass the duration validation used by timeline.create/setProps. Checked
    // first: the footage check below visits every frame.
    if frames > crate::timeline_cmds::MAX_DURATION {
        return Err(EngineError::Other(format!("the timeline is {frames} frames; Render Video is limited to {} frames", crate::timeline_cmds::MAX_DURATION)));
    }
    // A frame of footage that can't be decoded would render empty: refuse rather than write it.
    check_footage(&base.layers, 0..frames)?;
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
            sync_for_output(&mut doc)?;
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
        sync_for_output(&mut doc)?;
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

/// Refuse when a video layer (inside groups too) links footage that can't be read, naming the file
/// and why.
/// Only visible layers are checked: a hidden layer, or one in a hidden group, adds nothing to the
/// output, so its footage needn't be readable. Only the playhead positions in `visited` are
/// rendered, so only the frames shown at those need the file.
pub(crate) fn check_footage(layers: &[Layer], visited: std::ops::Range<usize>) -> Result<()> {
    for l in layers.iter().filter(|l| l.visible) {
        if let Some(v) = &l.video
            && let Some(f) = &v.footage
        {
            // Only frames the output reads need the file: painted ones are the layer's own.
            let needed = v.footage_frames_shown_at(visited.clone());
            if needed > 0 {
                crate::footage::status(&f.link, needed).map_err(|e| EngineError::Other(format!("the video layer `{}`: {e}", l.name)))?;
            }
        }
        if let Some(ch) = l.children() {
            check_footage(ch, visited.clone())?;
        }
    }
    Ok(())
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
        CommandSpec {
            params: r#"{"fps":number? (omitted or null keeps the current frame rate)} → {frames}"#,
            ..spec!("layer.videoLayers.interpretFootage", "Interpret Footage…", vl, active_video, |s, p| interpret_footage(s, p))
        },
        spec!("layer.videoLayers.reloadFrame", "Reload Frame", vl, active_video, |s, p| reload_frame(s, p)),
        spec!("file.import.videoFramesToLayers", "Video Frames to Layers…", &["File", "Import"], has_doc, |s, p| frames_to_layers(s, p)),
        CommandSpec {
            params: r##"{"dir":folder,"format":"png|jpg|psd|tiff|…|gif"="png","alpha":"none|straight|premultipliedBlack|premultipliedWhite|premultipliedColor"="none" (png sequences only; none writes no alpha, transparent areas black),"matte":color=#000000 (premultipliedColor)} → {frames, dir}|{frames, file}"##,
            ..spec!("file.export.renderVideo", "Render Video…", &["File", "Export"], has_doc, |s, p| render_video(s, p))
        },
    ]
}

#[cfg(test)]
mod footage_tests;
#[cfg(test)]
mod movie_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "video_cmds/render_video_alpha_tests.rs"]
mod render_video_alpha_tests;

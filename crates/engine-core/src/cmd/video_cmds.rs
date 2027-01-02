//! Layer › Video Layers (and Rasterize › Video). A video layer holds a stack of frames; the
//! layer's displayed raster content is the frame at the timeline playhead, kept in sync by [`sync`]
//! after any edit or navigation. Paint, fills and filters edit that displayed content, so [`store`]
//! writes it back into the playhead's frame before anything re-syncs. Headless and scriptable. Frame persistence in `.pcraft` is a
//! follow-up; a saved document keeps the current frame as the layer's content.

use photocraft_color::ColorMode;
use photocraft_doc::video::VideoAlpha;
use photocraft_doc::{Document, Layer, LayerContent, Timeline, VideoData};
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

/// Set every video layer's displayed content to its frame at the playhead: nothing before its clip starts, and its last
/// frame after the end.
pub fn sync(doc: &mut Document) {
    let timeline = doc.timeline.clone();
    // The tone is read from the tag only when a layer's footage is shown demultiplied.
    let tone = if any_premultiplied(&doc.layers) { footage_tone(doc) } else { Tone::default() };
    sync_layers(&mut doc.layers, timeline.as_ref(), &tone);
}

/// Whether any video layer of the tree reads its footage as `Premultiplied`.
fn any_premultiplied(layers: &[Layer]) -> bool {
    layers.iter().any(|l| l.video.as_ref().is_some_and(|v| v.alpha == VideoAlpha::Premultiplied) || l.children().is_some_and(any_premultiplied))
}

/// A blank video layer has no footage, so hiding its altered video leaves nothing to show (#30675).
/// A footage layer saved without its original frames keeps showing the painted ones.
fn hides_everything(v: &VideoData) -> bool {
    !v.show_altered && v.original_frames.is_none() && v.source == photocraft_doc::VideoSource::Blank
}

/// The tone curve a 32-bit document's colour channels are encoded through to compare them with a Premultiplied matte.
/// It is the curve the depth change used when it decoded the channels to linear light (and encodes them again when it
/// narrows), so the demultiplied picture looks the same at every depth. The default is the document's default transfer
/// (sRGB, or gamma 1.732 for a gray mode), which an untagged document and an sRGB one use. Only 32-bit frames read it.
#[derive(Clone, Debug, Default)]
pub(crate) struct Tone {
    curve: Option<std::sync::Arc<craft_cms::Curve>>,
    /// Tells the tones apart in a cache key; 0 for the default.
    id: u64,
}

/// The two tones a change of the document's pixels visits its video frames with: the frames were demultiplied through
/// `built`, so they are judged painted or not by it; the unpainted ones are rebuilt through `after`, the tone the
/// document has once the change is made, as the checks that follow judge them. Most changes leave the tone as it is.
#[derive(Clone, Debug, Default)]
pub(crate) struct Tones {
    pub built: Tone,
    pub after: Tone,
}

impl Tones {
    /// A change that leaves the tone as it is.
    pub(crate) fn same(tone: Tone) -> Self {
        Tones { built: tone.clone(), after: tone }
    }

    /// A change that moves the frames from the tone of one document to that of another.
    pub(crate) fn moving(built: Tone, after: Tone) -> Self {
        Tones { built, after }
    }

    /// Whether the tone changes: 32-bit frames that follow their footage are then rebuilt even if no pixel moved.
    pub(crate) fn differ(&self) -> bool {
        self.built.id != self.after.id
    }
}

/// A curve as the demultiplication applies it.
enum Encoding<'a> {
    Transfer(photocraft_compose::adjust::Transfer),
    Curve(&'a craft_cms::Curve),
}

impl Encoding<'_> {
    fn encode(&self, linear: f32) -> f32 {
        match self {
            Encoding::Transfer(t) => t.encode(linear),
            Encoding::Curve(c) => c.eval_inverse(linear.max(0.0)),
        }
    }

    fn decode(&self, encoded: f32) -> f32 {
        match self {
            Encoding::Transfer(t) => t.decode(encoded),
            Encoding::Curve(c) => c.eval(encoded.max(0.0)),
        }
    }
}

/// The tone of a document of `mode` tagged `icc` (for Grayscale, the gray the channels were in before they were widened).
/// `integer` says the tag is an 8 or 16 bit document's, whose colours become the linear variant of the profile when it
/// widens (`image_cmds::plan_depth_crossing`); a 32-bit document's tag is that linear variant already. Only profiles a
/// depth change decodes through a curve the document keeps the colours of have their own tone: the others take the
/// default, as the depth change does for an untagged document or one converted to linear sRGB.
fn tone_of(mode: ColorMode, icc: Option<&[u8]>, integer: bool) -> Tone {
    use craft_cms::{Builtin, ColorSpace, Curve, Profile};
    use std::hash::{Hash, Hasher};
    type Key = (bool, bool, u64);
    thread_local! {
        static TONES: std::cell::RefCell<Vec<(Key, Tone)>> = std::cell::RefCell::default();
    }
    const KEPT: usize = 8;
    let gray = match mode {
        ColorMode::Rgb => false,
        ColorMode::Grayscale => true,
        _ => return Tone::default(),
    };
    let Some(icc) = icc else { return Tone::default() };
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    icc.hash(&mut hasher);
    let key: Key = (gray, integer && !gray, hasher.finish());
    if let Some(tone) = TONES.with_borrow(|tones| tones.iter().find(|(k, _)| *k == key).map(|(_, t)| t.clone())) {
        return tone;
    }
    let curve: Option<Curve> = if gray {
        Profile::parse(icc)
            .ok()
            .filter(|p| p.color_space == ColorSpace::Gray && !p.same_colors(Builtin::DotGain20Compat.profile()))
            .and_then(|p| p.gray_trc)
            .filter(|c| !c.is_identity())
    } else {
        let linear = if integer {
            Profile::parse(icc).ok().filter(|p| p.color_space == ColorSpace::Rgb && p.is_matrix_shaper()).map(|mut p| {
                p.trc = Some([Curve::Identity, Curve::Identity, Curve::Identity]);
                p.to_bytes()
            })
        } else {
            Some(std::sync::Arc::new(icc.to_vec()))
        };
        linear.and_then(|bytes| crate::image_cmds::encoded_colour_profile(Some(bytes.as_slice()))).filter(|p| !p.same_colors(Builtin::Srgb.profile())).and_then(
            |p| match p.trc {
                Some([r, g, b]) if r == g && g == b => Some(r),
                _ => None,
            },
        )
    };
    let tone = match curve {
        Some(curve) => {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            format!("{curve:?}").hash(&mut hasher);
            Tone { id: hasher.finish() | 1, curve: Some(std::sync::Arc::new(curve)) }
        }
        None => Tone::default(),
    };
    TONES.with_borrow_mut(|tones| {
        if tones.len() >= KEPT {
            tones.remove(0);
        }
        tones.push((key, tone.clone()));
    });
    tone
}

/// The tone of `doc`'s 32-bit frames; the default for any other depth, which reads none.
pub(crate) fn footage_tone(doc: &Document) -> Tone {
    if doc.depth != photocraft_color::SampleType::F32 {
        return Tone::default();
    }
    match doc.mode {
        ColorMode::Grayscale => {
            let own = doc.gray_before_linear.as_ref().filter(|record| Some(&record.linear) == doc.icc_profile.as_ref()).map(|record| record.own.as_slice());
            tone_of(doc.mode, own, false)
        }
        mode => tone_of(mode, doc.icc_profile.as_deref().map(Vec::as_slice), false),
    }
}

/// The tone of `doc`'s 32-bit frames once a colour conversion has tagged it `icc` in `mode`: the conversion ends the
/// record of the gray a widened Grayscale document came from, so only an RGB tag has a tone of its own.
pub(crate) fn tone_after_conversion(doc: &Document, mode: ColorMode, icc: &[u8]) -> Tone {
    if doc.depth == photocraft_color::SampleType::F32 && mode == ColorMode::Rgb { tone_of(mode, Some(icc), false) } else { Tone::default() }
}

/// The tone `doc`'s frames take when its depth changes to 32 bits: that of the document it becomes, read before the
/// change retags it. A document that is 32-bit already keeps its own.
pub(crate) fn tone_for_depth_change(doc: &Document) -> Tone {
    if doc.depth == photocraft_color::SampleType::F32 { footage_tone(doc) } else { tone_of(doc.mode, doc.icc_profile.as_deref().map(Vec::as_slice), true) }
}

/// Apply alpha interpretation to a raw footage frame: `Premultiplied` removes `matte` from
/// semi-transparent pixels (`(c - matte * (1 - a)) / a`, clamped to `0..=1`); `Straight` and
/// `Ignore` return the raw footage unchanged (COW clone). Every depth is demultiplied, so a depth change keeps the
/// picture: the matte is an sRGB colour, so it is compared with the colour channels as they are encoded. A 32-bit
/// document holds linear light, which is encoded through the document's `tone` for the demultiplication and
/// decoded again. RGB and gray-like modes use their own channels, with the matte converted to the mode (`from_rgba`);
/// CMYK and Lab go through RGB. Multichannel has no colour to matte, so it keeps its frame as it is.
fn interpret_frame(raw: &Surface, alpha: photocraft_doc::video::VideoAlpha, matte: [u8; 3], tone: &Tone) -> Surface {
    use photocraft_compose::adjust::Transfer;
    if alpha != photocraft_doc::video::VideoAlpha::Premultiplied {
        return raw.clone();
    }
    let fmt = raw.format();
    let n = fmt.channels();
    let color = fmt.mode.color_channels();
    // CMYK and Lab: the conversion to RGB and back stands in for the mode's own channels.
    let via_rgb = matches!(fmt.mode, ColorMode::Cmyk | ColorMode::Lab);
    let native = matches!(fmt.mode, ColorMode::Rgb | ColorMode::Indexed | ColorMode::Grayscale | ColorMode::Bitmap | ColorMode::Duotone);
    if !fmt.alpha || !(native || via_rgb) || color == 0 || n <= color {
        return raw.clone();
    }
    let matte_rgb = [f32::from(matte[0]) / 255.0, f32::from(matte[1]) / 255.0, f32::from(matte[2]) / 255.0];
    let matte_ch = photocraft_raster::from_rgba(&fmt, [matte_rgb[0], matte_rgb[1], matte_rgb[2], 1.0]);
    let tone = (fmt.sample == photocraft_color::SampleType::F32)
        .then(|| tone.curve.as_deref().map_or_else(|| Encoding::Transfer(Transfer::for_document(fmt.mode, photocraft_color::SampleType::U8)), Encoding::Curve));
    let mut out = raw.clone();
    let mut buf = Vec::new();
    for (coord, _) in raw.tiles() {
        let rect = coord.rect();
        raw.read_region_into(rect, &mut buf);
        let mut changed = false;
        for px in buf.chunks_exact_mut(n) {
            let a = px[color];
            if a > 0.0 && a < 1.0 {
                let inv_a = 1.0 - a;
                if via_rgb {
                    let [r, g, b, _] = photocraft_raster::to_rgba(&fmt, px);
                    let mut rgb = [r, g, b];
                    for (c, &m) in rgb.iter_mut().zip(&matte_rgb) {
                        *c = ((*c - m * inv_a) / a).clamp(0.0, 1.0);
                    }
                    photocraft_raster::from_rgba_into(&fmt, [rgb[0], rgb[1], rgb[2], a], px);
                } else {
                    for (c, &m) in px[..color].iter_mut().zip(&matte_ch) {
                        let encoded = tone.as_ref().map_or(*c, |t| t.encode(*c));
                        let plain = ((encoded - m * inv_a) / a).clamp(0.0, 1.0);
                        *c = tone.as_ref().map_or(plain, |t| t.decode(plain));
                    }
                }
                changed = true;
            }
        }
        if changed {
            out.write_region(rect, &buf);
        }
    }
    out
}

/// The raw footage frame as shown with its alpha interpretation. `sync_layers` runs on every playhead move,
/// so the demultiplied frames of `Premultiplied` footage are kept per raw frame generation, matte and tone:
/// stepping back to a frame shows the same surface instead of demultiplying it again. Nothing is kept
/// while a tile is unreadable or when a read failed or recovered meanwhile, as the pixels may be placeholders.
fn interpreted_for_display(raw: &Surface, alpha: VideoAlpha, matte: [u8; 3], tone: &Tone) -> Surface {
    use photocraft_raster::spill;
    const KEPT: usize = 8;
    type Shown = (u64, [u8; 3], u64, Surface);
    thread_local! {
        static SHOWN: std::cell::RefCell<std::collections::VecDeque<Shown>> = std::cell::RefCell::default();
    }
    if alpha != VideoAlpha::Premultiplied {
        return raw.clone();
    }
    let generation = raw.generation();
    if !spill::any_failed()
        && let Some(kept) =
            SHOWN.with_borrow(|shown| shown.iter().find(|(g, m, t, _)| *g == generation && *m == matte && *t == tone.id).map(|(.., s)| s.clone()))
    {
        return kept;
    }
    let reads = spill::read_error_generation();
    let out = interpret_frame(raw, alpha, matte, tone);
    if !spill::any_failed() && spill::check_since(reads).is_ok() {
        SHOWN.with_borrow_mut(|shown| {
            if shown.len() >= KEPT {
                shown.pop_front();
            }
            shown.push_back((generation, matte, tone.id, out.clone()));
        });
    }
    out
}

fn sync_layers(layers: &mut [Layer], timeline: Option<&Timeline>, tone: &Tone) {
    for l in layers.iter_mut() {
        let frame = l.video.as_ref().and_then(|v| {
            if hides_everything(v) {
                return v.frames.first().map(|f| blank_of(f.format()));
            }
            let showing_original = !v.show_altered && v.original_frames.is_some();
            let visible = if showing_original { v.original_frames.as_ref()? } else { &v.frames };
            let last = visible.last()?;
            Some(v.frame_at(timeline).map_or_else(
                || blank_of(last.format()),
                |at| {
                    let surface = visible.get(at).unwrap_or(last);
                    if showing_original { interpreted_for_display(surface, v.alpha, v.matte, tone) } else { surface.clone() }
                },
            ))
        });
        if let Some(f) = frame
            && let LayerContent::Raster(s) = &mut l.content
        {
            *s = f;
        }
        if let Some(ch) = l.children_mut() {
            sync_layers(ch, timeline, tone);
        }
    }
}

/// Keep edits made to every video layer's displayed content (paint, fills, filters) by writing it
/// back into its frame at the playhead. Before the clip starts there is none, so such an edit isn't kept. Call before
/// moving the playhead or re-syncing.
pub fn store(doc: &mut Document) {
    let timeline = doc.timeline.clone();
    store_layers(&mut doc.layers, timeline.as_ref());
}

fn store_layers(layers: &mut [Layer], timeline: Option<&Timeline>) {
    for l in layers.iter_mut() {
        if let (Some(v), LayerContent::Raster(s)) = (&mut l.video, &l.content)
            && let Some(at) = v.frame_at(timeline)
        {
            let at = at.min(v.frames.len().saturating_sub(1));
            // When showing the original, the layer's displayed surface is a preview,
            // not an edit to write over the altered frame (#3060).
            if (v.show_altered || (v.original_frames.is_none() && !hides_everything(v)))
                && let Some(f) = v.frames.get_mut(at)
            {
                *f = s.clone();
            }
        }
        if let Some(ch) = l.children_mut() {
            store_layers(ch, timeline);
        }
    }
}

/// Why painting is refused before a clip starts: no frame would keep it, so the next move of the playhead would drop it.
pub const NOT_STARTED: &str = "the video layer's clip has not started at the playhead";

/// [`NOT_STARTED`] when command `id` would paint or fill the pixels of a video layer whose clip starts later.
pub fn paint_refusal(s: &Session, id: &str, params: &Value) -> Option<&'static str> {
    use crate::channel_cmds::{Target, inject_target, target_of};
    if !paints_frame(id, params) {
        return None;
    }
    let injected = inject_target(s, id, params.clone());
    // A command that ignores its target paints the layer's pixels whatever the target says. Edit › Stroke edits a
    // mask only when it names one (a layer mask or a filter mask); an alpha channel or the Quick Mask leave it on the layer.
    let edits_layer = match target_of(&injected) {
        Target::Pixels => true,
        Target::Mask | Target::FilterMask => id != "edit.stroke" && crate::hidden_target::ignores_target(id),
        Target::Alpha(_) | Target::QuickMask => crate::hidden_target::ignores_target(id),
    };
    if !edits_layer {
        return None;
    }
    let doc = &s.active()?.doc;
    let video = doc.layer(crate::commands::layer_param(s, params).ok()?)?.video.as_ref()?;
    video.frame_at(doc.timeline.as_ref()).is_none().then_some(NOT_STARTED)
}

/// Whether `id` puts new pixels on its target layer. The other filters and the adjustments leave a blank frame blank.
fn paints_frame(id: &str, params: &Value) -> bool {
    let paints = id.starts_with("paint.") && crate::channel_cmds::follows_target(id);
    let fills = id.starts_with("edit.fill")
        || matches!(id, "edit.stroke" | "edit.contentAwareFill" | "edit.deleteAndFillSelection" | "image.applyImage")
        || matches!(id, "path.fill" | "path.stroke" | "shape.paint");
    let renders = matches!(id, "filter.render.clouds" | "filter.render.differenceClouds" | "filter.render.fibers")
        || matches!(id, "filter.render.flame" | "filter.render.pictureFrame" | "filter.render.tree" | crate::vp_cmds::VP);
    (paints || fills || renders) && !paints_new_layer(id, params)
}

/// Whether the options of `id` send its pixels to a layer of their own, which leaves the target as it was.
fn paints_new_layer(id: &str, params: &Value) -> bool {
    match id {
        "paint.outlineFill" | "paint.remove" | "filter.render.flame" | "filter.render.pictureFrame" | "filter.render.tree" | crate::vp_cmds::VP => {
            params.get("newLayer").and_then(Value::as_bool) == Some(true)
        }
        "edit.contentAwareFill" => params.get("output").and_then(Value::as_str) == Some("new"),
        _ => false,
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

/// Replace Footage, Hide Altered Video and Rasterize need one selected layer, a video layer.
fn one_video(s: &Session) -> std::result::Result<(), String> {
    if s.active().is_some_and(|st| st.selected_layers().len() > 1) {
        return Err("select only one video layer".into());
    }
    active_video(s)
}

/// The one selected video layer's stack, for the entries that depend on its frames (#30678).
fn one_stack(s: &Session) -> std::result::Result<Stack<'_>, String> {
    one_video(s)?;
    let st = s.active().ok_or("no document")?;
    let layer = st.active_layer.and_then(|id| st.doc.layer(id)).ok_or("select a video layer")?;
    let video = layer.video.as_ref().ok_or("select a video layer")?;
    // As in `store`: the layer's content is the frame at the playhead, with paint that is not in the stack yet.
    // The frame the playhead is at in the clip; before the clip starts the commands refuse, so the first one stands in.
    let at = video.frame_at(st.doc.timeline.as_ref());
    // Before the clip starts the layer shows no frame of it, so the content is not one: the stack's frames are read.
    let shown = match &layer.content {
        LayerContent::Raster(content) if at.is_some() && (video.show_altered || video.original_frames.is_none()) => Some(content),
        _ => None,
    };
    // Selected pixels moved over that frame float until they drop, so the content does not hold them yet: the frame is
    // judged as the drop leaves it (see `Stack::dropped`). A piece back where it was cut or a mask's leaves the frame as
    // it is, as does a drop while the original is shown.
    let floating = shown.and_then(|_| crate::float_cmds::floating(st)).filter(|f| f.layer == layer.id && f.offset != (0, 0) && !f.parts.is_mask());
    let tone = if video.alpha == VideoAlpha::Premultiplied { footage_tone(&st.doc) } else { Tone::default() };
    Ok(Stack { video, tone, shown, floating, started: at.is_some(), at: at.unwrap_or(0).min(video.frames.len().saturating_sub(1)) })
}

struct Stack<'a> {
    video: &'a VideoData,
    /// The tone the layer's 32-bit footage is demultiplied through.
    tone: Tone,
    /// The frame at the playhead as the layer shows it; `None` while it shows the original footage.
    shown: Option<&'a Surface>,
    /// The piece floating over the frame shown that would change it as it drops.
    floating: Option<&'a crate::float_cmds::Floating>,
    /// The index of the frame at the playhead.
    at: usize,
    /// Whether the clip has started at the playhead; if not, `at` is the first frame.
    started: bool,
}

impl Stack<'_> {
    fn is_footage(&self) -> bool {
        matches!(self.video.source, photocraft_doc::VideoSource::File { .. })
    }

    /// The frame shown as it is once the piece floating over it drops: only the piece's surface is placed, not the
    /// document, and only when a painted-state check asks. `None` for no piece, a blank one or one that can't be placed.
    fn dropped(&self) -> Option<Surface> {
        let f = self.floating.filter(|f| !is_blank(f.parts.selected_pixels()))?;
        f.parts.placed(f.offset.0, f.offset.1).ok()
    }

    /// Whether Restore Frame would change frame `i`: it differs from the interpreted footage (for the frame shown,
    /// once the piece floating over it drops), or it is not blank in a layer without footage.
    fn painted(&self, i: usize) -> bool {
        let dropped = if i == self.at { self.dropped() } else { None };
        let at = if i == self.at { dropped.as_ref().or(self.shown) } else { None };
        let Some(frame) = at.or_else(|| self.video.frames.get(i)) else { return false };
        match &self.video.original_frames {
            Some(footage) => footage.get(i).map_or_else(|| !is_blank(frame), |original| painted_frame(self.video, i, frame, original, &self.tone)),
            // A file layer saved before footage frames were stored: nothing says what its frames were.
            None => self.is_footage() || !is_blank(frame),
        }
    }
}

/// Whether a frame shows nothing, also one that was painted and erased again: the Eraser clears the alpha and leaves
/// the colour, so a pixel counts by its alpha, not by its stored bytes.
fn is_blank(frame: &Surface) -> bool {
    frame.tile_count() == 0 || !kept_answer((frame.generation(), 0, None), || !frame.covered_bounds().is_empty())
}

/// Whether the frame shows different pixels from the interpreted footage. Key the comparison on the
/// raw original so a menu check can reuse the answer before demultiplying any pixels.
fn differs_from_footage(frame: &Surface, original: &Surface, alpha: VideoAlpha, matte: [u8; 3], tone: &Tone) -> bool {
    let frame_gen = frame.generation();
    let original_gen = original.generation();
    let matte = (alpha == VideoAlpha::Premultiplied).then_some((matte, tone.id));
    if matte.is_none() && frame_gen == original_gen {
        return false;
    }
    kept_answer((frame_gen, original_gen, matte), || match matte {
        Some((matte, _)) => !frame.same_pixels(&interpret_frame(original, alpha, matte, tone)),
        None => !frame.same_pixels(original),
    })
}

/// Whether frame `i` of `v` is painted: Interpret Footage marked it painted, or it differs from the interpreted footage.
fn painted_frame(v: &VideoData, i: usize, frame: &Surface, original: &Surface, tone: &Tone) -> bool {
    v.marked_painted(i) || differs_from_footage(frame, original, v.alpha, v.matte, tone)
}

/// Apply `f` to every stored frame of a video layer, the painted ones and the original footage. A change of pixels that
/// treats each surface by itself (depth, colour profile, resampling with noise) can leave a frame that showed its
/// footage a few levels off the interpretation of the changed footage, so it would count as painted. Such a frame follows
/// its changed original again, as it does when the interpretation changes. Painted frames keep what `f` made of them.
/// `content` is the generation of the layer's displayed surface, a copy of the frame at the playhead: the result is that
/// frame as it is now when it was one of those, so the layer's content can follow it and `store` does not bring the
/// separately changed pixels back. The frames are judged with the tone they were built with and rebuilt with the one the
/// document has once the change is made (`tones`), as the checks that follow judge them. When the tone itself changes (layers
/// landing in a document whose 32-bit gray is another), the unpainted 32-bit frames are rebuilt though no pixel moved.
pub(crate) fn visit_frames(v: &mut VideoData, content: Option<u64>, tones: &Tones, f: &mut dyn FnMut(&mut Surface, bool)) -> Option<Surface> {
    let Some(originals) = &v.original_frames else {
        v.frames.iter_mut().for_each(|frame| f(frame, false));
        return None;
    };
    let painted: Vec<bool> =
        v.frames.iter().zip(originals).enumerate().map(|(i, (frame, original))| painted_frame(v, i, frame, original, &tones.built)).collect();
    let before: Vec<u64> = originals.iter().map(Surface::generation).collect();
    for (i, &kept) in painted.iter().enumerate() {
        v.mark_painted(i, kept);
    }
    let shown = content.and_then(|generation| v.frames.iter().position(|frame| frame.generation() == generation));
    for frame in v.frames.iter_mut().chain(v.original_frames.iter_mut().flatten()) {
        f(frame, false);
    }
    let (alpha, matte) = (v.alpha, v.matte);
    let originals = v.original_frames.as_ref()?;
    let mut follows = None;
    for (i, ((frame, original), &kept)) in v.frames.iter_mut().zip(originals).zip(&painted).enumerate() {
        let moved = before.get(i).is_some_and(|&generation| generation != original.generation());
        let retoned = tones.differ() && alpha == VideoAlpha::Premultiplied && original.format().sample == photocraft_color::SampleType::F32;
        if !kept && (moved || retoned) {
            *frame = interpret_frame(original, alpha, matte, &tones.after);
            if shown == Some(i) {
                follows = Some(frame.clone());
            }
        }
    }
    follows
}

/// The frame and original generations (0 for no original), and the matte and tone only for Premultiplied.
/// Straight and Ignore compare against the same raw pixels.
type PixelCheck = (u64, u64, Option<([u8; 3], u64)>);

/// Keep answers to frequent menu checks. An edit of the whole stack can make separate copies of
/// frames that used to share tiles. Unreadable tiles read as zeros until they recover.
fn kept_answer(key: PixelCheck, ask: impl FnOnce() -> bool) -> bool {
    use photocraft_raster::spill;
    const KEPT: usize = 1 << 14;
    thread_local! {
        static ANSWERS: std::cell::RefCell<std::collections::HashMap<PixelCheck, bool>> = std::cell::RefCell::default();
    }
    if !spill::any_failed()
        && let Some(answer) = ANSWERS.with_borrow(|answers| answers.get(&key).copied())
    {
        return answer;
    }
    let reads = spill::read_error_generation();
    let answer = ask();
    if !spill::any_failed() && spill::check_since(reads).is_ok() {
        ANSWERS.with_borrow_mut(|answers| {
            if answers.len() >= KEPT {
                answers.clear();
            }
            answers.insert(key, answer);
        });
    }
    answer
}

/// The commands that read the frames' pixels to refuse, which a floating piece can change as it drops (Reload Frame
/// may find a tile it can't read). When one is refused after the drop, `dispatch` puts the piece back.
pub(crate) const PIXEL_CHECKED_IDS: [&str; 4] =
    ["layer.videoLayers.duplicateFrame", "layer.videoLayers.restoreFrame", "layer.videoLayers.restoreAllFrames", "layer.videoLayers.reloadFrame"];

/// Insert Blank Frame and Delete Frame: not on footage, whose frames are the file's.
fn change_frames_enabled(s: &Session) -> std::result::Result<(), String> {
    if one_stack(s)?.is_footage() { Err("the frames of this layer come from its footage".into()) } else { Ok(()) }
}

fn duplicate_frame_enabled(s: &Session) -> std::result::Result<(), String> {
    change_frames_enabled(s)?;
    let stack = one_stack(s)?;
    if !stack.started {
        return Err(NOT_STARTED.into());
    }
    if stack.painted(stack.at) { Ok(()) } else { Err("the current frame is not painted".into()) }
}

fn restore_frame_enabled(s: &Session) -> std::result::Result<(), String> {
    let stack = one_stack(s)?;
    if !stack.started {
        return Err(NOT_STARTED.into());
    }
    if stack.painted(stack.at) { Ok(()) } else { Err("the current frame is not painted".into()) }
}

/// Whether the active video layer has paint on more than one frame.
pub fn several_frames_painted(s: &Session) -> bool {
    one_stack(s).is_ok_and(|stack| (0..stack.video.frames.len()).filter(|i| stack.painted(*i)).nth(1).is_some())
}

fn restore_all_enabled(s: &Session) -> std::result::Result<(), String> {
    let stack = one_stack(s)?;
    if (0..stack.video.frames.len()).any(|i| stack.painted(i)) { Ok(()) } else { Err("no frame is painted".into()) }
}

fn reload_frame_enabled(s: &Session) -> std::result::Result<(), String> {
    if one_stack(s)?.is_footage() { Ok(()) } else { Err("this layer has no file source to reload".into()) }
}

/// Rasterize keeps the frame at the playhead, so the active video layer's clip must have started there.
fn rasterize_enabled(s: &Session) -> std::result::Result<(), String> {
    active_video(s)?;
    let shown = s.active().and_then(|st| st.doc.layer(st.active_layer?)?.video.as_ref()?.frame_at(st.doc.timeline.as_ref()));
    shown.map(|_| ()).ok_or_else(|| NOT_STARTED.into())
}

/// Layer › Video Layers › Rasterize: also only with one video layer selected.
fn rasterize_one_enabled(s: &Session) -> std::result::Result<(), String> {
    one_video(s)?;
    rasterize_enabled(s)
}

/// Indexed Color and Bitmap documents can't hold video layers (#30672, #31255).
fn takes_video_layers(s: &Session, command: &str) -> std::result::Result<(), String> {
    match s.active().ok_or("no document")?.doc.mode {
        ColorMode::Indexed => Err(format!("{command} is unavailable in Indexed Color mode")),
        ColorMode::Bitmap => Err(format!("{command} is unavailable in Bitmap mode")),
        _ => Ok(()),
    }
}

fn blank_video_enabled(s: &Session) -> std::result::Result<(), String> {
    takes_video_layers(s, "New Blank Video Layer")
}

fn video_from_file_enabled(s: &Session) -> std::result::Result<(), String> {
    takes_video_layers(s, "New Video Layer from File")
}

/// Render Video needs a layer other than the Background, in any mode and depth (#18258).
fn render_video_enabled(s: &Session) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document")?;
    if d.doc.layers.iter().any(|l| !d.doc.is_background(l.id)) { Ok(()) } else { Err(crate::layer_menu_cmds::GLOBAL_LIGHT_BACKGROUND_ONLY.into()) }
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

/// Grow the timeline so that a clip of `frames` frames from `start` fits. Refused past the timeline's frame limit when
/// the clip's end moves past `was_end`, where it ended before the edit (0 for a new clip). An edit that does not push the
/// end out, such as Delete Frame on a stored clip that already ends past the limit, is never refused, so it can be repaired.
fn make_room_for_clip(t: &mut Timeline, start: usize, frames: usize, was_end: usize) -> Result<()> {
    let end = start.saturating_add(frames);
    let limit = crate::timeline_cmds::MAX_DURATION;
    if end > was_end && end > limit.max(t.duration) {
        return Err(EngineError::Other(format!("the clip would end at frame {end}, and a timeline is limited to {limit} frames")));
    }
    grow_duration(t, end);
    Ok(())
}

/// The frame `v` shows at `at` frames into its clip, as [`sync`] picks it. Refused where the clip has not started.
fn shown_frame(v: &VideoData, at: Option<usize>) -> Result<usize> {
    let at = at.ok_or_else(|| EngineError::Other(NOT_STARTED.into()))?;
    Ok(at.min(v.frames.len().saturating_sub(1)))
}

/// Edit the [`shown_frame`] of the active video layer.
fn edit_frame(s: &mut Session, label: &str, f: impl FnOnce(&mut VideoData, usize) -> Result<()>) -> Result<Value> {
    edit_frame_and_seek(s, label, |v, shown| f(v, shown).map(|()| None))
}

/// [`edit_frame`] that can select the frame of the clip it inserted.
fn edit_frame_and_seek(s: &mut Session, label: &str, f: impl FnOnce(&mut VideoData, usize) -> Result<Option<usize>>) -> Result<Value> {
    edit_video_and_seek(s, label, |v, at| {
        let shown = shown_frame(v, at)?;
        f(v, shown)
    })
}

/// Edit the active video layer's [`VideoData`], then re-sync the displayed frame.
fn edit_video(s: &mut Session, label: &str, f: impl FnOnce(&mut VideoData) -> Result<()>) -> Result<Value> {
    edit_video_and_seek(s, label, |v, _| f(v).map(|()| None))
}

/// `f` also gets the frame of the clip at the playhead, `None` before the clip starts, and can select the one it
/// inserted. Move before syncing so the next stroke reaches the new frame and one undo restores both the stack and the
/// playhead.
fn edit_video_and_seek(s: &mut Session, label: &str, f: impl FnOnce(&mut VideoData, Option<usize>) -> Result<Option<usize>>) -> Result<Value> {
    let count = s.edit(label, |doc, active| {
        store(doc);
        let timeline = doc.timeline.clone();
        let id = active.ok_or(EngineError::NoDocument)?;
        let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
        let v = l.video.as_mut().ok_or_else(|| EngineError::BadParams { cmd: label.into(), msg: "the active layer is not a video layer".into() })?;
        let at = v.frame_at(timeline.as_ref());
        let was_end = v.start.saturating_add(v.frames.len());
        let seek = f(v, at)?;
        let (start, n) = (v.start, v.frames.len());
        if let Some(t) = &mut doc.timeline {
            if let Some(frame) = seek {
                t.current = start.saturating_add(frame);
            }
            make_room_for_clip(t, start, n, was_end)?;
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

/// The rate of the timeline New Blank Video Layer makes: 29.97 fps in a 1920 x 1080 px document,
/// as measured in the reference application (#30668). Other sizes are not measured and keep 30 fps.
fn new_timeline_fps(width: u32, height: u32) -> f32 {
    if (width, height) == (1920, 1080) { 29.97 } else { 30.0 }
}

/// Beside an active group the new layer goes above it, not inside it (#30671). An active artboard
/// or any other layer keeps the place of a layer that is edited right away.
fn place_beside_group(doc: &Document, active: Option<photocraft_doc::LayerId>) -> crate::layer_place::Place {
    let on_group = active.and_then(|id| doc.layer(id)).is_some_and(|layer| layer.children().is_some() && layer.artboard().is_none());
    if on_group { crate::layer_place::Place::AboveNew } else { crate::layer_place::Place::AutoEditable }
}

fn new_blank(s: &mut Session, _p: &Value) -> Result<Value> {
    let id = s.edit("Add Blank Video Layer", |doc, active| {
        store(doc);
        let fmt = doc.pixel_format();
        let t = doc.timeline.get_or_insert_with(|| Timeline::new(1, new_timeline_fps(doc.size.width, doc.size.height)));
        // Use the timeline's own rate for five seconds of blank footage. A longer timeline stays intact.
        t.clamp();
        let fps = t.fps;
        let five_seconds = (5.0 * f64::from(fps)).round() as usize;
        let n = t.duration.max(five_seconds);
        // A loaded timeline's duration bypasses the validation of timeline.create / setProps.
        if n > crate::timeline_cmds::MAX_DURATION {
            return Err(EngineError::Other(format!("the new video layer would exceed the limit of {} frames", crate::timeline_cmds::MAX_DURATION)));
        }
        grow_duration(t, n);
        let frames: Vec<Surface> = (0..n).map(|_| Surface::new(fmt)).collect();
        let name = doc.next_layer_name("Video Layer");
        let mut l = Layer::raster(name, fmt);
        l.video = Some(VideoData::new(frames, fps));
        let place = place_beside_group(doc, *active);
        let id = crate::layer_place::insert_new(doc, *active, l, place);
        *active = Some(id);
        sync(doc);
        Ok(id)
    })?;
    Ok(json!({"layer": id.0}))
}

fn insert_blank(s: &mut Session, _p: &Value) -> Result<Value> {
    let fmt = s.active().ok_or(EngineError::NoDocument)?.doc.pixel_format();
    edit_frame_and_seek(s, "Insert Blank Frame", move |v, cur| {
        check_frame_growth(v.frames.len(), v.original_frames.as_ref().map(Vec::len))?;
        let at = cur.saturating_add(1).min(v.frames.len());
        v.frames.insert(at, blank_of(fmt));
        v.insert_painted_mark(at, false);
        if let Some(original) = &mut v.original_frames {
            // The stacks stay aligned, but never index past a shorter one.
            original.insert(at.min(original.len()), blank_of(fmt));
        }
        Ok(Some(at))
    })
}

fn duplicate_frame(s: &mut Session, _p: &Value) -> Result<Value> {
    edit_frame_and_seek(s, "Duplicate Frame", |v, cur| {
        if let Some(f) = v.frames.get(cur) {
            check_frame_growth(v.frames.len(), v.original_frames.as_ref().map(Vec::len))?;
            let f = f.clone();
            let painted = v.marked_painted(cur);
            if let Some(original) = &mut v.original_frames {
                let orig = original.get(cur).cloned().unwrap_or_else(|| blank_of(f.format()));
                original.insert((cur + 1).min(original.len()), orig);
            }
            v.frames.insert(cur + 1, f);
            v.insert_painted_mark(cur + 1, painted);
            return Ok(Some(cur + 1));
        }
        Ok(None)
    })
}

fn delete_frame(s: &mut Session, _p: &Value) -> Result<Value> {
    edit_frame(s, "Delete Frame", |v, cur| {
        if v.frames.len() > 1 {
            v.frames.remove(cur);
            v.remove_painted_mark(cur);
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
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let (fmt, tone) = (doc.pixel_format(), footage_tone(doc));
    edit_frame(s, "Restore Frame", move |v, cur| {
        let restored = v.original_frames.as_ref().and_then(|frames| frames.get(cur)).map(|raw| interpret_frame(raw, v.alpha, v.matte, &tone));
        if let Some(f) = v.frames.get_mut(cur) {
            *f = restored.unwrap_or_else(|| blank_of(fmt));
        }
        v.mark_painted(cur, false);
        Ok(())
    })
}

fn restore_all(s: &mut Session, _p: &Value) -> Result<Value> {
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let (fmt, tone) = (doc.pixel_format(), footage_tone(doc));
    edit_video(s, "Restore All Frames", move |v| {
        let (alpha, matte) = (v.alpha, v.matte);
        for (i, f) in v.frames.iter_mut().enumerate() {
            *f = v
                .original_frames
                .as_ref()
                .and_then(|frames| frames.get(i))
                .map(|raw| interpret_frame(raw, alpha, matte, &tone))
                .unwrap_or_else(|| blank_of(fmt));
        }
        v.painted.clear();
        Ok(())
    })
}

/// Show Altered Video: `show` true or false sets the state, as a recorded Show / Hide Altered
/// Video step does; omitted or `null`, the menu item toggles. Any other `show` is refused.
fn show_altered(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "layer.videoLayers.showAlteredVideo";
    let show = match p.get("show") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_bool().ok_or_else(|| EngineError::BadParams { cmd: CMD.into(), msg: "\"show\" must be true or false".into() })?),
    };
    // The history state is named after what the step does (#30676).
    let video = s.active().and_then(|st| st.active_layer.and_then(|id| st.doc.layer(id))).and_then(|l| l.video.as_ref());
    let shown = video.is_some_and(|v| v.show_altered);
    let label = if show.unwrap_or(!shown) { "Show Altered Video" } else { "Hide Altered Video" };
    edit_video(s, label, move |v| {
        v.show_altered = show.unwrap_or(!v.show_altered);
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
    /// A single still file, excluding GIF and WebP which the video commands also accept as one frame.
    standalone_still: bool,
    /// The frame rate the footage itself implies (a single animated GIF's or WebP's delays); `None` for
    /// stills and sequences, which carry none.
    fps: Option<f32>,
    /// Whether `fps` comes from timing the file really states: any animation of several frames, or a
    /// single frame whose delay is at least 20 ms. A lone still GIF with a 0 or 10 ms delay has `fps`
    /// of 10 only from the browser-style fallback, so Replace Footage keeps the layer's rate for it.
    fps_stated: bool,
    /// Decoder warnings that survived salvaging, e.g. a GIF or WebP truncated mid-animation
    /// (#11113): the frames are real but incomplete, and the caller must disclose that.
    warnings: Vec<String>,
    /// Whether the source carries footage alpha. GIF and animated WebP frames count only
    /// when their composited pixels include transparency.
    has_alpha: bool,
    /// The largest canvas of the files and frames read, transparent edges included: the size of the document Video
    /// Frames to Layers opens (#26742).
    size: photocraft_doc::Size,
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

/// Whether the flattened `frame` of an imported `doc` has a pixel that is not fully opaque. A
/// Background does not make the result opaque: it can be hidden or have a reduced opacity.
fn shows_transparency(doc: &Document, frame: &Surface, fmt: photocraft_color::PixelFormat) -> bool {
    fmt.alpha && !photocraft_io::opaque_surface(frame, doc.bounds())
}

/// Load frames from `path`: a single image (1 frame, or every frame of an animated GIF or WebP), or a
/// directory of images (sorted = an image sequence). Each becomes a full raster frame in the
/// document's format.
fn load_frames(path: &str, fmt: photocraft_color::PixelFormat, opts: &photocraft_io::ImportOptions) -> Result<Footage> {
    let p = std::path::Path::new(path);
    let is_img = |f: &std::path::Path| {
        matches!(
            f.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref(),
            Some("png" | "jpg" | "jpeg" | "tif" | "tiff" | "webp" | "bmp" | "gif" | "tga" | "exr" | "hdr" | "pcraft" | "psd")
        )
    };
    let folder = p.is_dir();
    let files: Vec<std::path::PathBuf> = if folder {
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
    let mut standalone_still = false;
    let mut has_alpha = false;
    let mut frames: Vec<Surface> = Vec::with_capacity(files.len());
    let mut delays = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    // Each frame stores whole tiles however little it draws, so count the tiles kept so far.
    let mut kept_bytes = 0u64;
    let max_footage_bytes = footage_byte_limit();
    let mut size = photocraft_doc::Size::new(0, 0);
    let mut keep = |frames: &mut Vec<Surface>, surface: Surface, canvas: photocraft_doc::Size| -> std::result::Result<(), String> {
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
        size = photocraft_doc::Size::new(size.width.max(canvas.width), size.height.max(canvas.height));
        Ok(())
    };
    for f in &files {
        let bytes = crate::allocation::read_file_within(f, max_footage_bytes).map_err(|e| EngineError::Other(format!("read `{}`: {e}", f.display())))?;
        let name = f.to_string_lossy();
        // A GIF (a still one is its only frame) or an animated WebP brings every frame.
        let format = photocraft_formats::detect(&name, &bytes);
        let animation = match format {
            Some(photocraft_formats::Format::Gif) => Some(photocraft_io::import_gif_frames as ImportFrames),
            Some(photocraft_formats::Format::WebP) if photocraft_codecs::webp_is_animated(&bytes) => Some(photocraft_io::import_webp_frames as ImportFrames),
            _ => None,
        };
        if let Some(import) = animation {
            let mut over = None;
            let done = import(&name, &bytes, &mut |doc, delay_ms| {
                use photocraft_raster::spill;
                let reads = spill::read_error_generation();
                let frame = crate::file_cmds::flattened(&doc, fmt);
                // The decoder can supply RGBA even when every pixel is opaque.
                has_alpha = has_alpha || shows_transparency(&doc, &frame, fmt);
                spill::check_since(reads).and_then(|()| doc.scratch_health()).and_then(|()| frame.scratch_health()).map_err(photocraft_io::IoError::Read)?;
                if let Err(msg) = keep(&mut frames, frame, doc.size) {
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
        if format == Some(photocraft_formats::Format::Tiff) {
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
                    let frame = crate::file_cmds::flattened(&doc, fmt);
                    has_alpha = has_alpha || doc.background().is_none() || shows_transparency(&doc, &frame, fmt);
                    keep(&mut frames, frame, doc.size).map_err(|msg| EngineError::Other(format!("`{}`: {msg}", f.display())))?;
                }
                continue;
            }
        }
        let mut doc = crate::file_cmds::import_with_options(&name, &bytes, opts)?;
        // The extension can misidentify a different still as WebP. An animated PNG
        // retains the loader's existing first-frame import.
        standalone_still = !folder
            && match photocraft_codecs::detect(&bytes) {
                Some(photocraft_codecs::Format::WebP) => false,
                Some(photocraft_codecs::Format::Png) => doc.file_encoding.source_images.is_none_or(|n| n <= 1),
                _ => true,
            };
        // A Targa's alpha opens as a channel (as in Photoshop); a frame's alpha is transparency.
        if f.extension().is_some_and(|e| e.eq_ignore_ascii_case("tga")) {
            photocraft_io::tga_alpha_channel_to_transparency(&mut doc);
        }
        let frame = crate::file_cmds::flattened_checked(&doc, fmt, "layer.videoLayers.newVideoLayerFromFile")?;
        has_alpha = has_alpha || doc.background().is_none() || shows_transparency(&doc, &frame, fmt);
        keep(&mut frames, frame, doc.size).map_err(|msg| EngineError::Other(format!("`{}`: {msg}", f.display())))?;
    }
    // Only a lone GIF or WebP says how fast it plays; a sequence mixing files has no single rate.
    let fps = if files.len() == 1 { fps_from_delays(&delays) } else { None };
    let fps_stated = fps.is_some() && (delays.len() > 1 || delays.iter().any(|&d| d >= 20));
    Ok(Footage { frames, standalone_still, fps, fps_stated, warnings, has_alpha, size })
}

/// Shared with the picker so the alert can translate the same reason returned to scripts.
pub const NOT_A_SERIES: &str = "This still image is not part of a numbered series.";

fn numbered(path: &str) -> bool {
    std::path::Path::new(path).file_stem().is_some_and(|stem| stem.as_encoded_bytes().iter().any(u8::is_ascii_digit))
}

fn new_layer_footage(s: &Session, path: &str, fmt: photocraft_color::PixelFormat) -> Result<Footage> {
    let footage = load_frames(path, fmt, &footage_import_options(s))?;
    if footage.standalone_still && !numbered(path) {
        return Err(EngineError::BadParams { cmd: "layer.videoLayers.newVideoLayerFromFile".into(), msg: NOT_A_SERIES.into() });
    }
    Ok(footage)
}

/// Check an unnumbered file picked while an unfinished edit is open. The command
/// still checks its own read since a file can change after the picker returns.
pub fn check_picked_series(s: &Session, path: &str, fmt: photocraft_color::PixelFormat) -> Result<()> {
    if !numbered(path) {
        new_layer_footage(s, path, fmt)?;
    }
    Ok(())
}

fn new_from_file(s: &mut Session, p: &Value) -> Result<Value> {
    let path = p
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| EngineError::BadParams { cmd: "layer.videoLayers.newVideoLayerFromFile".into(), msg: "need `path`".into() })?
        .to_string();
    let fmt = s.active().ok_or(EngineError::NoDocument)?.doc.pixel_format();
    let Footage { frames, fps: footage_fps, warnings, has_alpha, .. } = new_layer_footage(s, &path, fmt)?;
    // An explicit `fps` wins, then the rate the footage implies, then 30.
    let fps = crate::timeline_cmds::fps_param("layer.videoLayers.newVideoLayerFromFile", p)?.or(footage_fps).unwrap_or(30.0);
    let n = frames.len();
    let id = s.edit("Add Video Layer", |doc, active| {
        store(doc);
        let start = doc.timeline.as_ref().map_or(0, |t| t.current);
        if doc.timeline.is_none() {
            doc.timeline = Some(Timeline::new(n, fps));
        } else if let Some(t) = &mut doc.timeline {
            make_room_for_clip(t, start, n, 0)?;
        }
        let name = doc.next_layer_suggestion();
        let mut l = Layer::raster(name, fmt);
        let mut v = VideoData::new(frames, fps);
        v.start = start;
        v.has_alpha = has_alpha;
        v.alpha = if has_alpha { photocraft_doc::video::VideoAlpha::Straight } else { photocraft_doc::video::VideoAlpha::Ignore };
        v.original_frames = Some(v.frames.clone());
        v.source = photocraft_doc::VideoSource::File { path: path.clone() };
        // The first frame is the layer's content before it is placed: an active artboard takes
        // the layer only when its content is on the board.
        if let (Some(first), LayerContent::Raster(surf)) = (v.frames.first(), &mut l.content) {
            *surf = first.clone();
        }
        l.video = Some(v);
        let place = place_beside(doc, *active);
        let id = crate::layer_place::insert_new(doc, *active, l, place);
        *active = Some(id);
        sync(doc);
        Ok(id)
    })?;
    Ok(json!({"layer": id.0, "frames": n, "warnings": warnings}))
}

/// Beside an active group the new layer goes above it, not inside it (#31253). An active artboard
/// or any other layer keeps the place of a layer that is edited right away.
fn place_beside(doc: &Document, active: Option<photocraft_doc::LayerId>) -> crate::layer_place::Place {
    let on_group = active.and_then(|id| doc.layer(id)).is_some_and(|layer| layer.children().is_some() && layer.artboard().is_none());
    if on_group { crate::layer_place::Place::AboveNew } else { crate::layer_place::Place::AutoEditable }
}

/// Moves imported frames by `by`. A frame that reached into one tile can reach into four then, so the limit of the import
/// ([`MAX_FOOTAGE_BYTES`]) counts again; and no pixel may land where a saved document could not hold it.
fn move_footage(frames: &mut [Surface], by: (i32, i32)) -> Result<()> {
    if by == (0, 0) {
        return Ok(());
    }
    let margin = photocraft_geom::TILE_SIZE;
    // The saved format holds tiles -8388608 ..= 8388606 on each axis: both edges of a tile's rectangle fit in i32.
    let tile = i64::from(margin);
    let fits = |lo: i32, hi: i32, d: i32| {
        let (first, last) = ((i64::from(lo) + i64::from(d)).div_euclid(tile), (i64::from(hi) + i64::from(d) - 1).div_euclid(tile));
        let range = i64::from(i32::MIN) / tile..=(i64::from(i32::MAX) + 1) / tile - 2;
        range.contains(&first) && range.contains(&last)
    };
    let limit = footage_byte_limit();
    let mut kept = 0u64;
    for frame in frames {
        let b = photocraft_compose::bounds::content_bounds(frame);
        if !b.is_empty() && !(fits(b.x0, b.x1, by.0) && fits(b.y0, b.y1, by.1)) {
            return Err(EngineError::Other("the layer is too far from the canvas for this footage".into()));
        }
        *frame = crate::layer_multi_cmds::shift_surface(frame, by.0, by.1);
        let tile = u64::from(margin.unsigned_abs()).pow(2) * frame.format().bytes_per_pixel() as u64;
        kept = kept.saturating_add(tile.saturating_mul(frame.tile_count() as u64));
        if kept > limit {
            return Err(EngineError::Other(format!("the footage needs more than {} MiB of frames where the layer is", limit >> 20)));
        }
    }
    Ok(())
}

fn replace_footage(s: &mut Session, p: &Value) -> Result<Value> {
    let path = p
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| EngineError::BadParams { cmd: "layer.videoLayers.replaceFootage".into(), msg: "need `path`".into() })?
        .to_string();
    let fmt = s.active().ok_or(EngineError::NoDocument)?.doc.pixel_format();
    let Footage { mut frames, warnings, fps, fps_stated, has_alpha, .. } = load_frames(&path, fmt, &footage_import_options(s))?;
    // Only timing the file states replaces the layer's rate; an untimed still keeps it.
    let fps = fps.filter(|_| fps_stated);
    let mut out = edit_video(s, "Replace Footage", move |v| {
        if let Some(rate) = fps {
            v.fps = rate;
        }
        v.has_alpha = has_alpha;
        v.alpha = if has_alpha { photocraft_doc::video::VideoAlpha::Straight } else { photocraft_doc::video::VideoAlpha::Ignore };
        v.matte = [0, 0, 0];
        // Footage takes the place of the footage before it (#31784). On a blank video layer it lands at the origin.
        if matches!(v.source, photocraft_doc::VideoSource::File { .. }) {
            move_footage(&mut frames, v.moved)?;
        } else {
            v.moved = (0, 0);
        }
        v.original_frames = Some(frames.clone());
        v.frames = frames;
        v.painted.clear();
        v.source = photocraft_doc::VideoSource::File { path: path.clone() };
        Ok(())
    })?;
    if !warnings.is_empty() {
        out["warnings"] = Value::from(warnings);
    }
    Ok(out)
}

fn interpret_alpha_param(p: &Value) -> Result<Option<photocraft_doc::video::VideoAlpha>> {
    use photocraft_doc::video::VideoAlpha;
    let bad = |msg: &str| EngineError::BadParams { cmd: "layer.videoLayers.interpretFootage".into(), msg: msg.into() };
    match p.get("alpha") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => match s.as_str() {
            "ignore" => Ok(Some(VideoAlpha::Ignore)),
            "straight" => Ok(Some(VideoAlpha::Straight)),
            "premultiplied" => Ok(Some(VideoAlpha::Premultiplied)),
            _ => Err(bad("`alpha` must be \"ignore\", \"straight\" or \"premultiplied\"")),
        },
        Some(_) => Err(bad("`alpha` must be \"ignore\", \"straight\" or \"premultiplied\"")),
    }
}

fn interpret_matte_param(p: &Value) -> Result<Option<[u8; 3]>> {
    let bad = |msg: &str| EngineError::BadParams { cmd: "layer.videoLayers.interpretFootage".into(), msg: msg.into() };
    let to_u8 = |c: [f32; 3]| {
        [(c[0] * 255.0).round().clamp(0.0, 255.0) as u8, (c[1] * 255.0).round().clamp(0.0, 255.0) as u8, (c[2] * 255.0).round().clamp(0.0, 255.0) as u8]
    };
    match p.get("matte") {
        None | Some(Value::Null) => Ok(None),
        // `parse_hex` also reads "rrggbb" and "#rrggbbaa"; the matte is "#rrggbb" only, as in Render Video.
        Some(Value::String(c)) => crate::commands::parse_hex(c)
            .filter(|_| c.len() == 7 && c.starts_with('#'))
            .map(|c| Some(to_u8([c[0], c[1], c[2]])))
            .ok_or_else(|| bad("`matte` must be \"#rrggbb\" or [r, g, b] in 0..1")),
        Some(Value::Array(a)) if a.len() == 3 => {
            let mut c = [0.0f32; 3];
            for (slot, v) in c.iter_mut().zip(a) {
                *slot = v.as_f64().filter(|x| x.is_finite() && (0.0..=1.0).contains(x)).ok_or_else(|| bad("`matte` as an array must hold 3 numbers in 0..1"))?
                    as f32;
            }
            Ok(Some(to_u8(c)))
        }
        Some(_) => Err(bad("`matte` must be \"#rrggbb\" or [r, g, b] in 0..1")),
    }
}

/// The `check_params` hook: a wrong `fps`, `alpha` or `matte` of Interpret Footage is refused before a floating selection
/// drops, so a refused command leaves it floating and adds no History step. The command checks them again when it runs.
pub(crate) fn check_params(_: &Session, id: &str, p: &Value) -> Result<()> {
    if id != INTERPRET_FOOTAGE {
        return Ok(());
    }
    crate::timeline_cmds::fps_param(id, p)?;
    interpret_alpha_param(p)?;
    interpret_matte_param(p)?;
    Ok(())
}

const INTERPRET_FOOTAGE: &str = "layer.videoLayers.interpretFootage";

fn interpret_footage(s: &mut Session, p: &Value) -> Result<Value> {
    let fps = crate::timeline_cmds::fps_param(INTERPRET_FOOTAGE, p)?;
    let alpha = interpret_alpha_param(p)?;
    let matte = interpret_matte_param(p)?;
    let tone = footage_tone(&s.active().ok_or(EngineError::NoDocument)?.doc);
    edit_video(s, "Interpret Footage", move |v| {
        if let Some(f) = fps {
            v.fps = f;
        }
        let old_alpha = v.alpha;
        let old_matte = v.matte;
        let new_alpha = alpha.unwrap_or(old_alpha);
        let new_matte = matte.unwrap_or(old_matte);
        if (old_alpha, old_matte) != (new_alpha, new_matte) {
            if let Some(originals) = &v.original_frames {
                // Painted frames are marked, so they stay painted when a later interpretation of the footage happens to
                // match their pixels; the others follow the new interpretation.
                let painted: Vec<bool> =
                    v.frames.iter().zip(originals).enumerate().map(|(i, (frame, original))| painted_frame(v, i, frame, original, &tone)).collect();
                for ((frame, original), &kept) in v.frames.iter_mut().zip(originals).zip(&painted) {
                    if !kept {
                        *frame = interpret_frame(original, new_alpha, new_matte, &tone);
                    }
                }
                for (i, kept) in painted.into_iter().enumerate() {
                    v.mark_painted(i, kept);
                }
            }
            v.alpha = new_alpha;
            v.matte = new_matte;
        }
        Ok(())
    })
}

/// Layer › Video Layers › Reload Frame: re-read the frame at the playhead from the layer's file
/// source, after the footage changed on disk. As in Photoshop, only that frame is reloaded: its
/// footage becomes the file's frame, and so does the frame shown unless it was painted on (only
/// Restore Frame and Restore All Frames discard paint). On a layer saved before footage frames
/// were stored, the frame shown stays, as it may be painted, but it is not marked as painted, so a later
/// reload judges it by its pixels against its footage. Every other frame keeps its footage and
/// its edits. The file's frame lands where the layer was moved to. Alpha in the reloaded source enables alpha
/// interpretation and preserves the current alpha setting and matte. A file that no longer reaches the
/// frame, or footage that [`move_footage`] refuses there, is an error and changes nothing.
fn reload_frame(s: &mut Session, _p: &Value) -> Result<Value> {
    let (src, fmt, tone) = {
        let st = s.active().ok_or(EngineError::NoDocument)?;
        let id = st.active_layer.ok_or(EngineError::NoDocument)?;
        let v = st
            .doc
            .layer(id)
            .and_then(|l| l.video.as_ref())
            .ok_or_else(|| EngineError::BadParams { cmd: "layer.videoLayers.reloadFrame".into(), msg: "not a video layer".into() })?;
        shown_frame(v, v.frame_at(st.doc.timeline.as_ref()))?;
        (v.source.clone(), st.doc.pixel_format(), footage_tone(&st.doc))
    };
    let photocraft_doc::VideoSource::File { path } = src else {
        return Err(EngineError::BadParams { cmd: "layer.videoLayers.reloadFrame".into(), msg: "this layer has no file source to reload".into() });
    };
    // The footage path is stored in the document.
    let file = crate::doc_path::resolve(&path).map_err(|why| crate::doc_path::refusal("the footage", &path, why))?;
    let Footage { mut frames, warnings, has_alpha, .. } = load_frames(&file.to_string_lossy(), fmt, &footage_import_options(s))?;
    let mut out = edit_frame(s, "Reload Frame", move |v, at| {
        if at >= frames.len() {
            return Err(EngineError::BadParams {
                cmd: "layer.videoLayers.reloadFrame".into(),
                msg: format!("the footage now has {} frames, so it has no frame {} to reload", frames.len(), at + 1),
            });
        }
        // A layer saved before footage frames were stored has no footage stack, and what it shows
        // may be painted. Its footage is the file's frames, not its painted ones, so Restore Frame
        // can still discard paint on the other frames. Nothing says what its frame at the
        // playhead was before, so that one may be painted: it stays as shown, and Restore Frame
        // brings the new footage.
        let (alpha, matte) = (v.alpha, v.matte);
        let legacy = v.original_frames.is_none();
        let n = v.frames.len();
        // The file's frames go where the layer was moved to, as with Replace Footage (#31784). Only those kept are moved.
        let kept = if legacy { 0..n.min(frames.len()) } else { at..at + 1 };
        move_footage(&mut frames[kept], v.moved)?;
        let marked = v.marked_painted(at);
        let original = v.original_frames.get_or_insert_with(|| (0..n).map(|i| frames.get(i).cloned().unwrap_or_else(|| blank_of(fmt))).collect());
        let fresh = frames.swap_remove(at);
        // Paint on the frame stays: the shown frame follows the file only while it is still the
        // interpreted footage. Restore Frame and Show Altered Video off then show the new file frame.
        let unpainted = !legacy
            && !marked
            && original.get(at).is_none_or(|footage| v.frames.get(at).is_some_and(|frame| !differs_from_footage(frame, footage, alpha, matte, &tone)));
        if let Some(footage) = original.get_mut(at) {
            *footage = fresh.clone();
        }
        if unpainted {
            if let Some(shown) = v.frames.get_mut(at) {
                *shown = interpret_frame(&fresh, alpha, matte, &tone);
            }
        } else if !legacy {
            // A legacy frame is kept as shown but not marked: nothing says it was painted, so a later reload judges it by its pixels.
            v.mark_painted(at, true);
        }
        // Other frames can still carry alpha after reloading from an opaque source.
        v.has_alpha |= has_alpha;
        Ok(())
    })?;
    if !warnings.is_empty() {
        out["warnings"] = Value::from(warnings);
    }
    Ok(out)
}

/// The pages of a TIFF that are pages of the document: full-resolution directories of the main
/// chain (not SubIFDs, thumbnails or masks), by index into [`photocraft_codecs::tiff_info`]'s
/// pages, and whether the walk listed every directory. Empty when the file can't be listed.
fn tiff_pages(bytes: &[u8]) -> (Vec<usize>, bool) {
    let Ok(info) = photocraft_codecs::tiff_info(bytes) else { return (Vec::new(), true) };
    let pages = info.pages.iter().enumerate().filter(|(_, p)| p.parent.is_none() && p.kind == photocraft_codecs::TiffPageKind::Page).map(|(i, _)| i).collect();
    (pages, info.complete)
}

/// The most layers one Video Frames to Layers import makes (#26747): the reference application
/// warns above this many frames and imports no more.
const FRAMES_TO_LAYERS_LIMIT: usize = 500;

/// Import › Video Frames to Layers: load frames from a file or sequence into a new document, one layer per frame, as
/// the reference application does (#26742). The document takes File › New's next untitled name, the footage's size,
/// RGB 8 bits and 72 ppi, with no Background; the frames are Layer 1 (the first, at the bottom) to Layer N, and
/// Layer 1 is active. An open document is left alone, and none needs to be open. Footage that can't be read, holds
/// no frames or gives a canvas past the render limit opens nothing.
///
/// Footage with more than [`FRAMES_TO_LAYERS_LIMIT`] frames imports its first [`FRAMES_TO_LAYERS_LIMIT`]; the result
/// then carries `limited` and a `note` that says so, next to `frames`, the number the footage has. With
/// `askOverLimit` such footage opens nothing and the result is `overLimit` with no layers, so a caller can ask before
/// it runs the capped import (#26747).
fn frames_to_layers(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "file.import.videoFramesToLayers";
    let path = p.get("path").and_then(Value::as_str).ok_or_else(|| EngineError::BadParams { cmd: CMD.into(), msg: "need `path`".into() })?.to_string();
    let ask = match p.get("askOverLimit") {
        None => false,
        Some(Value::Bool(ask)) => *ask,
        Some(_) => return Err(EngineError::BadParams { cmd: CMD.into(), msg: "`askOverLimit` must be true or false".into() }),
    };
    let fmt = Document::pixel_format_for(ColorMode::Rgb, photocraft_color::SampleType::U8);
    let Footage { mut frames, warnings, size, .. } = load_frames(&path, fmt, &footage_import_options(s))?;
    // A file can decode without an error and still hold no frame (a GIF with no image in it).
    if frames.is_empty() {
        return Err(EngineError::Other(format!("`{path}` holds no frames")));
    }
    let found = frames.len();
    let limit = FRAMES_TO_LAYERS_LIMIT;
    if found > limit && ask {
        return Ok(json!({"layers": 0, "frames": found, "limit": limit, "overLimit": true, "warnings": warnings}));
    }
    frames.truncate(limit);
    let name = crate::file_cmds::untitled_name("Untitled", |n| s.documents().iter().any(|d| d.doc.name == n) || s.held_open_named(n));
    let mut doc = Document::new(name, photocraft_doc::Size::new(size.width.max(1), size.height.max(1)), ColorMode::Rgb, photocraft_color::SampleType::U8);
    let n = frames.len();
    for (i, f) in frames.into_iter().enumerate() {
        doc.layers.push(Layer::new(format!("Layer {}", i + 1), LayerContent::Raster(f)));
    }
    // The canvas is the widest and the tallest frame, so it can pass the render limit when no frame does.
    crate::file_cmds::check_flattenable(&doc, CMD)?;
    let first = doc.layers.first().map(|l| l.id);
    let document = s.add_unsaved_document(doc);
    if let Some(st) = s.active_mut() {
        st.set_active_layer(first);
        *st.selection_mut() = first.into_iter().collect();
        // A range selection starts from Layer 1 too.
        st.layer_anchor = first;
        // The document as opened has Layer 1 active: its Open state and first snapshot bring that back, not the top
        // layer a new document starts on. The snapshot is named "Open" like the state, as measured, not after the
        // document.
        let target = st.layer_target();
        st.history.set_current_layers(target.clone());
        for snapshot in st.snapshots_mut() {
            snapshot.layers = target.clone();
            snapshot.name = "Open".into();
        }
    }
    let mut out = json!({"document": document, "layers": n, "frames": found, "warnings": warnings});
    if found > limit {
        out["limited"] = Value::Bool(true);
        out["limit"] = Value::from(limit);
        out["note"] = Value::from(format!("the footage has {found} frames; only the first {limit} were imported as layers"));
    }
    Ok(out)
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
    let duration = base.timeline.as_ref().map_or(1, |t| t.duration).max(1);
    // Loaded timelines bypass the duration validation used by timeline.create/setProps.
    if duration > crate::timeline_cmds::MAX_DURATION {
        return Err(EngineError::Other(format!("the timeline is {duration} frames; Render Video is limited to {} frames", crate::timeline_cmds::MAX_DURATION)));
    }
    let range = render_range(p, base.timeline.as_ref())?;
    // Every rendered frame, in order; `frames` counts them.
    let frames = range.end() - range.start() + 1;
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

    // The format is resolved as the encoder resolves it, so ".gif" and "GIF" are GIF and ".png"
    // and "PNG" are PNG too.
    let ext = format.rsplit(['.', '/', '\\']).next().unwrap_or(format);
    let codec = photocraft_formats::from_extension(ext).and_then(photocraft_formats::Format::raster_codec);

    // Animated GIF: one file, every frame quantised to its own palette.
    if codec == Some(photocraft_codecs::Format::Gif) {
        // Each frame is staged as f32 RGBA and every encoded frame is kept until the file is written;
        // reject over-budget sizes before an infallible allocation can abort the process.
        check_gif_budget(w as u64, h as u64, frames as u64).map_err(EngineError::Other)?;
        let delay = (100.0 / fps).round().clamp(1.0, 65535.0) as u16;
        let mut gframes = Vec::with_capacity(frames);
        for (i, f) in range.clone().enumerate() {
            let mut doc = base.clone();
            if let Some(t) = &mut doc.timeline {
                t.current = f;
            }
            sync(&mut doc);
            // The frames never reach the export pipeline's scratch check: refuse the placeholder
            // pixels of a failed read before they are encoded as real ones.
            let guard = crate::artboard_cmds::ScratchGuard::new(&doc)?;
            let surf = crate::file_cmds::flattened(&doc, fmt);
            let mut px = vec![[0.0f32; 4]; w * h];
            surf.read_rgba_into(bounds, &mut px);
            guard.check()?;
            gframes.push(gif_frame(px, w, delay)?);
            // The final report follows encoding/writing, so total means the output exists.
            if !progress((i + 1).min(frames.saturating_sub(1)), frames) {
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
    // Only a PNG sequence can hold the alpha the option chooses; other formats ignore it.
    // A PSD frame is flattened too, as the format would keep every layer, but keeps the document's
    // transparency. PSB frames and multichannel documents (inks, not layers) are left as they are.
    let flat_psd = ext.eq_ignore_ascii_case("psd") && base.mode != photocraft_doc::ColorMode::Multichannel;
    let alpha = if codec == Some(photocraft_codecs::Format::Png) { Some(alpha) } else { flat_psd.then_some(RenderAlpha::Kept([1.0; 3])) };
    let mut files = Vec::new();
    for (i, f) in range.enumerate() {
        let mut doc = base.clone();
        if let Some(t) = &mut doc.timeline {
            t.current = f;
        }
        sync(&mut doc);
        if let Some(alpha) = alpha {
            // The frame is flattened here, before the export pipeline's scratch check, which then
            // sees only the matted copy: refuse placeholder pixels from a failed read ourselves.
            let guard = crate::artboard_cmds::ScratchGuard::new(&doc)?;
            let matted = matted_frame(&doc, alpha)?;
            guard.check()?;
            doc = matted;
        }
        // Files are numbered from the first rendered frame, whatever frame the range starts at.
        let path = format!("{stem}_{i:04}.{format}");
        let bytes = photocraft_io::export(&doc, format, &opts).map(|r| r.bytes).map_err(|e| EngineError::Other(format!("render frame {f}: {e}")))?;
        write(&path, &bytes)?;
        files.push(path);
        if !progress(i + 1, frames) {
            return Err(cancelled());
        }
    }
    Ok(json!({"frames": files.len(), "dir": dir}))
}

/// The timeline frames Render Video writes, first to last, from its `range` param: `"all"` (or no
/// `range`) for every frame, `"workArea"` for the timeline's work area, or `{"start": N, "end": M}`
/// for frames N to M, both included. A document without a timeline has one frame, 0.
fn render_range(p: &Value, timeline: Option<&Timeline>) -> Result<std::ops::RangeInclusive<usize>> {
    let bad = |msg: String| EngineError::BadParams { cmd: "file.export.renderVideo".into(), msg };
    let last = timeline.map_or(1, |t| t.duration).max(1) - 1;
    match p.get("range") {
        None | Some(Value::Null) => Ok(0..=last),
        Some(Value::String(s)) if s == "all" => Ok(0..=last),
        Some(Value::String(s)) if s == "workArea" => {
            let mut t = timeline.cloned().ok_or_else(|| bad("`workArea` needs a timeline: the document has one frame".into()))?;
            // A loaded work area may be out of step with the duration.
            t.clamp();
            Ok(t.work_start..=t.work_end - 1)
        }
        Some(Value::Object(o)) => {
            if let Some(key) = o.keys().find(|k| !matches!(k.as_str(), "start" | "end")) {
                return Err(bad(format!("`range` takes `start` and `end`, not `{key}`")));
            }
            let frame = |key: &str| -> Result<usize> {
                o.get(key)
                    .and_then(Value::as_u64)
                    .and_then(|n| usize::try_from(n).ok())
                    .filter(|n| *n <= last)
                    .ok_or_else(|| bad(format!("`{key}`: An integer between 0 and {last} is required.")))
            };
            let (start, end) = (frame("start")?, frame("end")?);
            if end < start {
                return Err(bad("The range of frames is incorrect.".into()));
            }
            Ok(start..=end)
        }
        Some(v) => Err(bad(format!("`range` must be \"all\", \"workArea\" or {{\"start\": N, \"end\": M}}, not {v}"))),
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
        spec!("layer.videoLayers.newBlankVideoLayer", "New Blank Video Layer", vl, blank_video_enabled, |s, p| new_blank(s, p)),
        spec!("layer.videoLayers.insertBlankFrame", "Insert Blank Frame", vl, change_frames_enabled, |s, p| insert_blank(s, p)),
        spec!("layer.videoLayers.duplicateFrame", "Duplicate Frame", vl, duplicate_frame_enabled, |s, p| duplicate_frame(s, p)),
        spec!("layer.videoLayers.deleteFrame", "Delete Frame", vl, change_frames_enabled, |s, p| delete_frame(s, p)),
        spec!("layer.videoLayers.restoreFrame", "Restore Frame", vl, restore_frame_enabled, |s, p| restore_frame(s, p)),
        spec!("layer.videoLayers.restoreAllFrames", "Restore All Frames", vl, restore_all_enabled, |s, p| restore_all(s, p)),
        CommandSpec {
            params: "{\"show\":bool|null? (omitted or null: toggle; other values are refused)} → {}",
            ..spec!("layer.videoLayers.showAlteredVideo", "Show Altered Video", vl, one_video, |s, p| show_altered(s, p))
        },
        spec!("layer.videoLayers.rasterize", "Rasterize", vl, rasterize_one_enabled, |s, p| rasterize(s, p)),
        spec!("layer.rasterize.video", "Video", &["Layer", "Rasterize"], rasterize_enabled, |s, p| rasterize(s, p)),
        spec!("layer.videoLayers.newVideoLayerFromFile", "New Video Layer from File…", vl, video_from_file_enabled, |s, p| new_from_file(s, p)),
        CommandSpec {
            params: r#"{"path":file} → {frames, warnings?}"#,
            ..spec!("layer.videoLayers.replaceFootage", "Replace Footage…", vl, one_video, |s, p| replace_footage(s, p))
        },
        CommandSpec {
            params: r##"{"fps":number? (omitted or null keeps the current frame rate),"alpha":"ignore|straight|premultiplied"? (omitted or null keeps the current setting),"matte":color? ("#rrggbb" or [r,g,b] in 0..1; omitted or null keeps the current matte)} → {frames}"##,
            ..spec!("layer.videoLayers.interpretFootage", "Interpret Footage…", vl, active_video, |s, p| interpret_footage(s, p))
        },
        spec!("layer.videoLayers.reloadFrame", "Reload Frame", vl, reload_frame_enabled, |s, p| reload_frame(s, p)),
        CommandSpec {
            params: r#"{"path":str (media file or image sequence folder),"askOverLimit":bool=false (footage over 500 frames: change nothing and return overLimit, so the caller can ask first)} → {document, layers, frames, warnings, limited?, limit?, note?}|{layers:0, frames, limit, overLimit:true, warnings}. Opens a new document. At most the first 500 frames become layers; limited and note say when frames were left out."#,
            ..spec!("file.import.videoFramesToLayers", "Video Frames to Layers…", &["File", "Import"], |_| Ok(()), |s, p| frames_to_layers(s, p))
        },
        CommandSpec {
            params: r##"{"dir":folder,"format":"png|jpg|psd|tiff|…|gif"="png","alpha":"none|straight|premultipliedBlack|premultipliedWhite|premultipliedColor"="none" (png sequences only; none writes no alpha, transparent areas black),"matte":color=#000000 (premultipliedColor),"range":"all|workArea"="all" (or an object with start and end frames, both included)} → {frames, dir}|{frames, file}"##,
            ..spec!("file.export.renderVideo", "Render Video…", &["File", "Export"], render_video_enabled, |s, p| render_video(s, p))
        },
    ]
}

#[cfg(test)]
mod blank_group_tests;
#[cfg(test)]
mod blank_length_tests;
#[cfg(test)]
mod blank_modes_tests;
#[cfg(test)]
mod blank_rate_tests;
#[cfg(test)]
mod enabled_states_tests;
#[cfg(test)]
mod frames_to_layers_new_doc_tests;
#[cfg(test)]
mod hide_altered_blank_tests;
#[cfg(test)]
mod new_from_file_name_tests;
#[cfg(test)]
mod new_from_file_still_tests;
#[cfg(test)]
mod render_video_range_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod new_from_file_group_tests;

#[cfg(test)]
#[path = "video_cmds/render_video_alpha_tests.rs"]
mod render_video_alpha_tests;

#[cfg(test)]
mod new_from_file_modes_tests;

#[cfg(test)]
#[path = "video_cmds/render_video_enabled_tests.rs"]
mod render_video_enabled_tests;

#[cfg(test)]
#[path = "video_cmds/clip_start_tests.rs"]
mod clip_start_tests;

#[cfg(test)]
mod replace_footage_enabled_tests;

#[cfg(test)]
mod replace_footage_position_tests;

#[cfg(test)]
#[path = "video_cmds/render_video_flat_psd_tests.rs"]
mod render_video_flat_psd_tests;

#[cfg(test)]
#[path = "video_cmds/interpret_alpha_tests.rs"]
mod interpret_alpha_tests;

#[cfg(test)]
#[path = "video_cmds/frames_to_layers_limit_tests.rs"]
mod frames_to_layers_limit_tests;

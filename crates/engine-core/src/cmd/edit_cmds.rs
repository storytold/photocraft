//! Everyday Photoshop commands: clipboard (Cut/Copy/Copy Merged/Paste/Paste in Place), Layer via
//! Copy/Cut, Merge Visible, Auto Tone/Contrast/Color, Toggle Last State and Transform Again.

use photocraft_color::{ColorMode, PixelFormat};
use photocraft_doc::adjust::LevelsChannel;
use photocraft_doc::{Adjustment, DocId, Document, Layer, LayerContent, LayerId};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

/// The paste commands' `"target"` param (for `concat!` into their params docs).
macro_rules! paste_target {
    () => {
        r#""target":"pixels"|"mask"|"quickMask"|{"channel":i}=Channels panel target (not pixels: the luminosity pasted into that mask or channel; Paste and Paste in Place add layers copied whole as layers unless the mask is shown or named here)"#
    };
}
pub(crate) use paste_target;

pub use crate::state::Clip;

/// A clipboard of `bytes`, an SVG: the bounded original and its raster mirror.
pub fn clip_from_svg(bytes: &[u8]) -> Result<Clip> {
    super::vector_clipboard::from_svg(bytes)
}

/// Whether Paste with `as` (pixels, path, shape or smart) can paste into the active document now:
/// a layered document with its layer composite targeted (no layer mask, Quick Mask or channel), no
/// background job on it, and no lock on the group the new layer would go into. Where it can't,
/// Edit › Paste keeps its ordinary route, which pastes the bitmap into the targeted mask or channel,
/// or as an editable layer past a locked group (#11158).
pub fn explicit_paste_target(s: &Session) -> bool {
    super::vector_clipboard::validate_target(s).is_ok() && super::vector_clipboard::layer_target(s).is_ok()
}

/// Why Paste with `as` = `mode` would be refused now, or `Ok`: what [`explicit_paste_target`] checks
/// for the mode itself (a locked group refuses every mode but Path). For a dialog to judge its
/// choice before it closes.
pub fn explicit_paste_refusal(s: &Session, mode: &str) -> Result<()> {
    let Some(mode) = super::vector_clipboard::mode(&json!({ "as": mode }))? else { return Ok(()) };
    super::vector_clipboard::validate_target(s)?;
    if mode != super::vector_clipboard::Mode::Path {
        super::vector_clipboard::layer_target(s)?;
    }
    Ok(())
}

/// Photoshop's layer-based copy (CC 2018 on): with no selection, Copy takes the active layer
/// whole, whatever its kind: a smart object (#2428), a type or shape layer, a group with its
/// whole subtree (#2670), a fill or adjustment layer (#2344) or a pixel layer (#29629), so Paste
/// recreates it instead of its pixels. Several selected layers are [`multi_copy_ids`].
fn takes_whole(d: &crate::DocState, id: LayerId) -> bool {
    d.doc.selection.is_none() && d.selected_layers().len() <= 1 && crate::layer_copy_cmds::layered(d.doc.mode) && d.doc.layer(id).is_some()
}

/// Whether `clip` is one pixel layer taken whole ([`takes_whole`]). Its pixels are the clip's own,
/// so it is placed as copied pixels are (#29629). Paste Into / Outside refuse it where they would
/// paste it as a layer (#29692).
fn whole_pixel_layer(clip: &Clip) -> bool {
    matches!(clip.layers.as_deref().map(|copies| copies.layers.as_slice()), Some([only]) if matches!(only.content, LayerContent::Raster(_)))
}

/// Whether `clip` holds whole layers that are placed as layers are, not as copied pixels: every
/// whole-layer clip but one pixel layer ([`whole_pixel_layer`]). It does not look at the document
/// pasted into and refuses nothing; [`crate::extra_cmds::paste_into_ready`] has the refusal of
/// Paste Into and Paste Outside.
pub(crate) fn placed_as_layers(clip: &Clip) -> bool {
    clip.layers.is_some() && !whole_pixel_layer(clip)
}

/// A scratch document in the source's colour, to hold copied layers.
fn scratch_doc(doc: &Document) -> Document {
    let mut copies = Document::new("", doc.size, doc.mode, doc.depth);
    copies.icc_profile = doc.icc_profile.clone();
    // A widened Grayscale source's colours are still in its gray from before (#29778).
    copies.gray_before_linear.clone_from(&doc.gray_before_linear);
    copies.resolution_dpi = doc.resolution_dpi;
    copies.patterns = doc.patterns.clone();
    copies.text_styles = doc.text_styles.clone();
    copies
}

/// Scope linked records to the copied layer tree: a PSD block can also hold files belonging
/// to unselected or hidden layers, which must not follow this copy into a native save.
pub(crate) fn copy_linked_sources(source: &Document, copies: &mut Document) -> Result<()> {
    fn collect<'a>(layers: &'a [Layer], depth: usize, paths: &mut std::collections::HashSet<&'a str>) -> Result<()> {
        if depth > photocraft_doc::MAX_GROUP_DEPTH {
            return Err(EngineError::Other("can't copy linked smart objects from layers nested too deeply".into()));
        }
        for layer in layers {
            if let LayerContent::Smart(sm) = &layer.content
                && let photocraft_doc::SmartSource::Linked { path } = &sm.source
            {
                paths.try_reserve(1).map_err(|_| EngineError::Other("not enough memory to copy smart-object source IDs".into()))?;
                paths.insert(path);
            }
            if let Some(children) = layer.children().filter(|children| !children.is_empty()) {
                collect(children, depth + 1, paths)?;
            }
        }
        Ok(())
    }
    let mut paths = std::collections::HashSet::new();
    collect(&copies.layers, 0, &mut paths)?;
    if paths.is_empty() {
        return Ok(());
    }
    for (signature, key, data) in &source.metadata.psd_global_blocks {
        if !matches!(key, b"lnk2" | b"lnk3" | b"lnkD" | b"lnkE") {
            continue;
        }
        let selected = photocraft_io::linked::select_items(data, &|uuid, _| paths.contains(uuid))
            .map_err(|e| EngineError::Other(format!("Could not copy smart-object contents: {e}")))?;
        let selected = selected.map(std::sync::Arc::new).unwrap_or_else(|| data.clone());
        if !selected.is_empty() {
            copies.metadata.psd_global_blocks.try_reserve(1).map_err(|_| EngineError::Other("not enough memory to copy smart-object source records".into()))?;
            copies.metadata.psd_global_blocks.push((*signature, *key, selected));
        }
    }
    Ok(())
}

/// The layer Copy takes whole ([`takes_whole`]): a scratch document in the source's colour
/// holding it. The Background becomes a normal, unlocked layer that keeps its name (#29629).
fn whole_layer(d: &crate::DocState, id: LayerId) -> Option<Box<Document>> {
    let mut l = copied_layer(&d.doc, id, &[id]).filter(|_| takes_whole(d, id))?;
    if d.doc.is_background(id) {
        l.locks = Default::default();
    }
    let mut copies = scratch_doc(&d.doc);
    copies.layers.push(l);
    // A group taken out of an artboard keeps the frame its effects have there (#26256).
    copies.mark_from_artboard(&d.doc, [id]);
    Some(Box::new(copies))
}

/// Layer `id` as Copy takes it with `ids`. It keeps its clipping mask only when its base is copied
/// too: pasted without it, it would clip to whatever it lands on, so Photoshop releases it (#9736).
fn copied_layer(doc: &Document, id: LayerId, ids: &[LayerId]) -> Option<Layer> {
    let mut l = doc.layer(id)?.clone();
    l.clipped &= crate::clip_group::base_of(doc, id).is_some_and(|base| ids.contains(&base));
    Some(l)
}

/// The layers Copy takes when several are selected and nothing is selected in the pixels
/// (Photoshop, #2478): the selected layers that no selected group already carries, bottom-to-top.
/// Empty otherwise, and for a single layer ([`takes_whole`] decides that case).
fn multi_copy_ids(d: &crate::DocState) -> Vec<LayerId> {
    if d.doc.selection.is_some() || !crate::layer_copy_cmds::layered(d.doc.mode) {
        return Vec::new();
    }
    let selected = d.selected_layers();
    if selected.len() < 2 {
        return Vec::new();
    }
    crate::layer_multi_cmds::top_level(&d.doc, selected)
}

/// Whether Copy takes layers whole, one ([`takes_whole`]) or several ([`multi_copy_ids`]), not selected pixels.
pub(crate) fn copies_whole_layers(d: &crate::DocState) -> bool {
    !multi_copy_ids(d).is_empty() || d.active_layer.is_some_and(|id| takes_whole(d, id))
}

/// Every selected layer, whole ([`multi_copy_ids`]), in a scratch document: Paste recreates them
/// all, each with its mask, styles and content. The Background becomes an ordinary layer, as in
/// Photoshop's Duplicate Layer.
fn whole_layers(d: &crate::DocState, ids: &[LayerId]) -> Option<Box<Document>> {
    let mut copies = scratch_doc(&d.doc);
    for id in ids {
        let mut l = copied_layer(&d.doc, *id, ids)?;
        if d.doc.is_background(*id) {
            l.name = "Layer 0".into();
            l.locks = Default::default();
        }
        copies.layers.push(l);
    }
    // Groups taken out of an artboard keep the frame their effects have there (#26256).
    copies.mark_from_artboard(&d.doc, ids.iter().copied());
    Some(Box::new(copies))
}

fn has_doc(s: &Session) -> std::result::Result<(), String> {
    s.active().map(|_| ()).ok_or_else(|| "no document open".into())
}

/// New from Clipboard needs only a clipboard: it creates a document.
fn has_clip_only(s: &Session) -> std::result::Result<(), String> {
    clip_ready(s).map(|_| ())
}

/// The session clipboard, for the commands that read it: refused while a Copy job is still
/// replacing it (its clip is then the older one), or when it is empty.
pub(crate) fn clip_ready(s: &Session) -> std::result::Result<&Clip, String> {
    if let Some(why) = s.clipboard_busy() {
        return Err(why);
    }
    s.clipboard.as_ref().ok_or_else(|| "the clipboard is empty".into())
}

fn active_layer(s: &Session) -> std::result::Result<&Layer, String> {
    let d = s.active().ok_or("no document open")?;
    d.active_layer.and_then(|id| d.doc.layer(id)).ok_or_else(|| "no active layer".into())
}

/// Cut and Layer via Cut edit the pixels, so they need a pixel layer.
fn has_pixels(s: &Session) -> std::result::Result<(), String> {
    match active_layer(s)?.content {
        LayerContent::Raster(_) => Ok(()),
        LayerContent::Smart(_) => Err("the smart object is not directly editable".into()),
        _ => Err("the active layer has no pixels".into()),
    }
}

/// Layer › New › Group…, Artboard…, Frame from Layers, Layer Via Copy and Layer Via Cut are
/// disabled in Bitmap, Indexed Color and Multichannel documents (#18163). Duotone was not
/// measured and keeps today's behaviour.
pub(crate) fn layer_new_mode_enabled(s: &Session) -> std::result::Result<(), String> {
    let st = s.active().ok_or("no document open")?;
    match st.doc.mode {
        ColorMode::Bitmap => Err("not available in Bitmap mode".into()),
        ColorMode::Indexed => Err("not available in Indexed Color mode".into()),
        ColorMode::Multichannel => Err("not available in Multichannel mode".into()),
        _ => Ok(()),
    }
}

/// Layer Via Cut is greyed while a group around the active layer has Lock All (#18277) and in
/// Bitmap, Indexed Color and Multichannel documents (#18163). A Lock All on the layer itself and
/// the other lock kinds were not measured: the entry stays enabled and running it is refused.
fn can_layer_via_cut(s: &Session) -> std::result::Result<(), String> {
    layer_new_mode_enabled(s)?;
    has_pixels(s)?;
    let d = s.active().ok_or("no document open")?;
    if d.selected_layers().len() > 1 {
        return Err("select a single layer to use Layer Via Cut".into());
    }
    let path = d.active_layer.and_then(|id| d.doc.path_of(id)).unwrap_or_default();
    let groups = path.split_last().map_or(&[][..], |(_, groups)| groups);
    if d.doc.locks_at(groups).all { Err("the layer is in a locked group".into()) } else { Ok(()) }
}

/// Copy only reads: any layer that shows pixels will do, so a smart object, type or shape layer
/// copies what it shows (Photoshop).
fn has_layer_pixels(s: &Session) -> std::result::Result<(), String> {
    active_layer(s)?.surface().map(|_| ()).ok_or_else(|| "the active layer has no pixels".into())
}

/// Copy: a targeted alpha channel (#2307), a layer with pixels, or one taken whole (a group with
/// no selection, #2670).
fn can_copy(s: &Session) -> std::result::Result<(), String> {
    if crate::channel_clip::copies_alpha_channel(s) || s.active().is_some_and(|d| !multi_copy_ids(d).is_empty()) {
        return Ok(());
    }
    has_layer_pixels(s).or_else(|e| s.active().and_then(|d| d.active_layer.filter(|id| takes_whole(d, *id))).map(|_| ()).ok_or(e))
}

fn has_clip(s: &Session) -> std::result::Result<(), String> {
    has_doc(s)?;
    clip_ready(s).map(|_| ())
}

fn active_id(s: &Session) -> Result<LayerId> {
    s.active().and_then(|d| d.active_layer).ok_or(EngineError::Other("no active layer".into()))
}

/// The pixels of `src` inside the selection (or all of them), as a straight-alpha surface.
///
/// Built tile by tile (#4516). A source tile that the copy takes whole (inside the canvas, fully
/// selected or no selection, already in the clip's format) is shared copy-on-write, so a plain
/// Copy or Select All, Copy costs a pointer per tile; only the other tiles are read and written,
/// one at a time, instead of the whole area as one `f32` buffer.
fn lift(src: &Surface, sel: Option<&Surface>, canvas: Rect) -> Result<Clip> {
    lift_checked(src, sel, canvas, &|| Ok(()))
}

/// [`lift`], calling `check` before each batch of tiles: a cancelled Copy job stops there
/// instead of converting the rest of a large canvas.
fn lift_checked(src: &Surface, sel: Option<&Surface>, canvas: Rect, check: &dyn Fn() -> Result<()>) -> Result<Clip> {
    let fmt = src.format();
    let with_alpha = PixelFormat::new(fmt.mode, fmt.sample, true);
    let area = match sel {
        Some(m) => m.content_bounds().intersect(&canvas),
        None => src.content_bounds().intersect(&canvas),
    };
    let mut out = Surface::new(with_alpha);
    if area.is_empty() {
        return Ok(Clip {
            svg: None,
            components: None,
            surface: out,
            bounds: Rect::EMPTY,
            layers: None,
            resolution: None,
            source: None,
            board: None,
            canvas: None,
        });
    }
    // Only the selected area is read: converting the whole layer (a 24 MP Background gaining
    // alpha) cost about a second per Layer via Copy (#668).
    let mut shared = Vec::new();
    let mut convert = Vec::new();
    // Compared as stored bytes, not values: a float default of -0.0 equals 0.0 but is stored
    // differently from the clip's own default, so its missing tiles must still be converted.
    let blank_default = fmt.alpha && src.default_bytes().iter().all(|b| *b == 0);
    for tc in area.tiles() {
        let tr = tc.rect().intersect(&area);
        if fmt.alpha
            && tr == tc.rect()
            && let Some(tile) = src.tile(tc)
            && sel.is_none_or(|m| crate::pixel_fill::Mask::of(m, tc).full(tr))
        {
            // Reading and writing it back would give the same bytes.
            shared.push((tc, tile.clone()));
            continue;
        }
        // Nothing to copy where the layer has no tiles and its default pixel is all zero: the
        // clip's own default, so converting would write tiles that `prune` drops again.
        if blank_default && !src.has_tiles_in(tr) {
            continue;
        }
        convert.push(tr);
    }
    // The rest is converted tile by tile in parallel (a layer without alpha, a partial
    // selection: every tile on a gigapixel canvas), a bounded batch at a time so at most a
    // few tiles per thread are held as `f32` at once. Same pixels as converting them in order.
    let n = with_alpha.channels();
    #[cfg(not(target_arch = "wasm32"))]
    let batch = rayon::current_num_threads().max(1) * 4;
    #[cfg(target_arch = "wasm32")]
    let batch = 1;
    for rects in convert.chunks(batch) {
        check()?;
        #[cfg(not(target_arch = "wasm32"))]
        let lifted: Vec<Result<Vec<f32>>> = {
            use rayon::prelude::*;
            rects.par_iter().map(|tr| lift_region(src, sel, *tr, n)).collect()
        };
        #[cfg(target_arch = "wasm32")]
        let lifted: Vec<Result<Vec<f32>>> = rects.iter().map(|tr| lift_region(src, sel, *tr, n)).collect();
        for (tr, px) in rects.iter().zip(lifted) {
            out.try_write_region(*tr, &px?)
                .map_err(|e| EngineError::Other(format!("not enough memory while copying pixels ({e}); the document was not changed")))?;
        }
    }
    out.put_tiles(shared);
    out.prune();
    let bounds = out.content_bounds();
    Ok(Clip { svg: None, components: None, surface: out, bounds, layers: None, resolution: None, source: None, board: None, canvas: None })
}

/// [`lift`] over one rectangle: `src`'s pixels with alpha (`n` channels), the selection
/// multiplied into it.
fn lift_region(src: &Surface, sel: Option<&Surface>, r: Rect, n: usize) -> Result<Vec<f32>> {
    let fmt = src.format();
    let mut px = if fmt.alpha {
        crate::allocation::read_region(src, r, "copying pixels")?
    } else {
        let opaque = crate::allocation::read_region(src, r, "copying pixels")?;
        let k = fmt.channels();
        let len = opaque
            .len()
            .checked_div(k.max(1))
            .and_then(|pixels| pixels.checked_mul(n))
            .ok_or_else(|| EngineError::Other("not enough memory for copying pixels (requested size overflowed); the document was not changed".into()))?;
        let mut v = crate::allocation::filled(len, 0.0, "copying pixels")?;
        let mut at = 0;
        for p in opaque.chunks_exact(k.max(1)) {
            let Some(dst) = v.get_mut(at..at + k.max(1)) else { break };
            dst.copy_from_slice(p);
            at += k.max(1);
            if let Some(alpha) = v.get_mut(at) {
                *alpha = 1.0;
            }
            at += 1;
        }
        v
    };
    if let Some(m) = sel {
        let mask = crate::allocation::read_region(m, r, "applying the selection to copied pixels")?;
        let mk = m.format().channels().max(1);
        for (p, a) in px.chunks_exact_mut(n.max(1)).zip(mask.chunks_exact(mk)) {
            if let Some(alpha) = p.last_mut() {
                *alpha *= a[0];
            }
        }
    }
    Ok(px)
}

/// Merged composite of the visible document as a surface in the document's format.
fn merged_surface(doc: &Document, what: &str) -> Result<Surface> {
    let fmt = doc.pixel_format();
    let fmt = PixelFormat::new(fmt.mode, fmt.sample, true);
    // The composite is a surface the size of the canvas: one past the budget can't be held.
    crate::allocation::check_layer(doc.bounds(), fmt.bytes_per_pixel() as u64, what)?;
    Ok(photocraft_compose::flatten_to_surface(doc, fmt, None))
}

/// What [`copy`] reads its pixels from, captured on the UI thread so the reading can run as a
/// job. Surfaces and documents are copy-on-write: capturing them clones pointers, not pixels.
enum CopySource {
    /// The visible document, flattened (Copy Merged).
    Merged(std::sync::Arc<Document>),
    /// A layer's own pixels.
    Layer(Surface),
    /// What a group, fill or adjustment layer (or several layers) shows, in a scratch document.
    Shown(Box<Document>),
}

/// The artboard a copy lands on, settled once its bounds are known (see [`source_board`]).
enum BoardPick {
    Known(Option<(LayerId, Rect)>),
    /// Copy Merged: the board under the middle of the copied area, from these (id, rect) pairs.
    Under(Vec<(LayerId, Rect)>),
}

/// Copy / Copy Merged: [`plan_copy`] on the UI thread, the pixel reading as a background job.
///
/// Reading the pixels converts every tile that can't be shared, and Copy Merged flattens the
/// whole document: tens of seconds on a large canvas. On the UI thread that froze the window
/// until the Wayland compositor dropped it ("Broken pipe"), closing PhotoCraft. As a job the
/// window keeps drawing; the document is locked meanwhile, and Paste anywhere waits for it
/// ([`Session::clipboard_busy`]), so it can't take the older clip.
///
/// A copy of at most [`INLINE_COPY_PIXELS`] runs on the calling thread instead, as before: it
/// takes well under a second, and input after it (a Paste, File › New's Clipboard preset) sees
/// the new clip at once.
fn copy(s: &mut Session, merged: bool, what: &'static str) -> Result<Value> {
    let (work, pixels) = plan_copy(s, merged, what)?;
    if pixels <= INLINE_COPY_PIXELS {
        let clip = work(&|| Ok(()))?;
        return Ok(install_clip(s, clip));
    }
    crate::jobs::run(
        s,
        if merged { "Copy Merged" } else { "Copy" },
        true,
        move |ctx| {
            ctx.progress(0.0, "Copying pixels");
            work(&|| ctx.check())
        },
        |s, clip| Ok(install_clip(s, clip)),
    )
}

/// [`copy`] on the calling thread, for Cut, which clears the pixels right after. Cut takes a pixel
/// layer's pixels, not the layer, which stays.
fn copy_now(s: &mut Session) -> Result<Value> {
    let mut clip = plan_copy(s, false, "Cut")?.0(&|| Ok(()))?;
    if whole_pixel_layer(&clip) {
        clip.layers = None;
    }
    Ok(install_clip(s, clip))
}

/// The largest copy, in canvas pixels read, that [`copy`] runs on the calling thread: a 4K UHD
/// frame (3840 × 2160 is 8.3 million). Larger copies run as a job.
pub(crate) const INLINE_COPY_PIXELS: u64 = 1 << 23;

/// Where `surf` can differ from blank, in whole tiles: its allocated tiles, or all of `canvas`
/// when its default pixel isn't blank. Reads no pixels, so it is cheap on any canvas.
fn coarse_extent(surf: &Surface, canvas: Rect) -> Rect {
    if surf.default_bytes().iter().all(|b| *b == 0) { surf.tile_bounds().intersect(&canvas) } else { canvas }
}

fn rect_pixels(r: Rect) -> u64 {
    u64::from(r.width()) * u64::from(r.height())
}

fn install_clip(s: &mut Session, clip: Clip) -> Value {
    let b = clip.bounds;
    *s.clipboard = Some(clip);
    json!({"bounds": [b.x0, b.y0, b.width(), b.height()]})
}

/// A raster marquee can include transparent padding around a sprite (#12522).
/// Select All and soft or irregular masks still take the bounds of the copied pixels.
fn marquee_bounds(mask: &Surface, canvas: Rect, pixels: Rect, check: &dyn Fn() -> Result<()>) -> Result<Rect> {
    let area = mask.content_bounds().intersect(&canvas);
    if area == canvas || area == pixels {
        return Ok(pixels);
    }
    for tc in area.tiles() {
        check()?;
        if !crate::pixel_fill::Mask::of(mask, tc).full(tc.rect().intersect(&area)) {
            return Ok(pixels);
        }
    }
    Ok(area)
}

/// The pixel work of a planned copy: given a cancel check, it builds the clip.
trait CopyWork: FnOnce(&dyn Fn() -> Result<()>) -> Result<Clip> + Send + 'static {}
impl<F: FnOnce(&dyn Fn() -> Result<()>) -> Result<Clip> + Send + 'static> CopyWork for F {}

/// Copy's and Cut's refusal of a selection that holds only transparent pixels of the active pixel
/// layer (#29664). The shell shows it as an alert.
pub const EMPTY_AREA_COPY: &str = "Copy found no pixels: the selected area is empty.";
pub const EMPTY_AREA_CUT: &str = "Cut found no pixels: the selected area is empty.";

/// Whether `mask` selects, however faintly, a pixel of `src` that is not fully transparent. A
/// transparent pixel can still store a colour, so the copied clip's bounds don't tell. A layer
/// without alpha has no transparent pixels. A Multichannel layer has an RGB surface, so its callers
/// leave that document mode out.
fn selects_visible_pixel(src: &Surface, mask: &Surface, canvas: Rect, check: &dyn Fn() -> Result<()>) -> Result<bool> {
    let fmt = src.format();
    if !fmt.alpha {
        return Ok(true);
    }
    let area = mask.content_bounds().intersect(&canvas);
    let (n, mask_n) = (fmt.channels().max(1), mask.format().channels().max(1));
    for tc in area.tiles() {
        check()?;
        let tr = tc.rect().intersect(&area);
        if src.default_is_clear() && !src.has_tiles_in(tr) {
            continue;
        }
        let pixels = crate::allocation::read_region(src, tr, "copying pixels")?;
        let cover = crate::allocation::read_region(mask, tr, "copying pixels")?;
        let visible = |(pixel, cover): (&[f32], &[f32])| pixel.last().is_some_and(|a| *a > 0.0) && cover.first().is_some_and(|c| *c > 0.0);
        if pixels.chunks_exact(n).zip(cover.chunks_exact(mask_n)).any(visible) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The refusal Copy or Cut `id` gives for an area that holds only transparent pixels of the active
/// pixel layer, judged before dispatch drops a floating selection: the pixels and selection as they
/// are once the piece is placed ([`crate::float_cmds::displayed`], [`crate::float_cmds::selection_after_drop`]).
/// A refused command leaves the piece floating, with no History step and the selection where it was.
/// Without a floating piece, or for a target other than the layer's pixels (a mask, channel or
/// colour channel), the command's own check decides.
pub(crate) fn empty_area_refusal(s: &Session, id: &str, p: &Value) -> Result<()> {
    let message = match id {
        "edit.copy" => EMPTY_AREA_COPY,
        "edit.cut" => EMPTY_AREA_CUT,
        _ => return Ok(()),
    };
    let Some(st) = s.active() else { return Ok(()) };
    // A Multichannel document's samples are inks: it keeps the command's own check.
    if crate::float_cmds::floating(st).is_none()
        || st.doc.mode == ColorMode::Multichannel
        || crate::commands::is_mask_target(p)
        || crate::channel_cmds::is_channel_target(p)
    {
        return Ok(());
    }
    // A call that names its target (`"pixels"` too) copies it whatever the Channels panel targets; only a
    // call that names none follows the panel.
    if p.get("target").is_none()
        && !matches!(
            st.channel_view.target,
            crate::channel_cmds::ChannelTarget::Composite | crate::channel_cmds::ChannelTarget::LayerMask | crate::channel_cmds::ChannelTarget::VectorMask
        )
    {
        return Ok(());
    }
    if !matches!(crate::color_channels::clip_colors(s, p), Ok(None)) {
        return Ok(());
    }
    let Some(doc) = crate::float_cmds::displayed(st, (0, 0)) else { return Ok(()) };
    let Some(mask) = crate::float_cmds::selection_after_drop(st) else { return Ok(()) };
    let Some(layer) = st.active_layer.and_then(|l| doc.layer(l)) else { return Ok(()) };
    let LayerContent::Raster(_) = &layer.content else { return Ok(()) };
    let Some(surface) = layer.surface() else { return Ok(()) };
    if selects_visible_pixel(surface, &mask, doc.bounds(), &|| Ok(()))? { Ok(()) } else { Err(EngineError::Other(message.into())) }
}

/// Everything [`copy`] needs from the session, checked now; the returned work reads the pixels
/// and builds the clip, on any thread.
/// `check` is called between steps and tile batches; an error (a cancelled job) stops the work.
/// Also returns about how many canvas pixels the work reads: the whole canvas when it flattens
/// the document, else the copied area rounded out to whole tiles.
fn plan_copy(s: &Session, merged: bool, what: &'static str) -> Result<(impl CopyWork, u64)> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let canvas = d.doc.bounds();
    let selection = d.doc.selection.clone();
    let raster = merged || matches!(d.active_layer.and_then(|id| d.doc.layer(id)).map(|l| &l.content), Some(LayerContent::Raster(_)));
    // Copy Merged, a copy without a selection and other kinds of layers keep the general message.
    // A Multichannel document's samples are inks: it keeps that message too.
    let empty_area = (raster && !merged && selection.is_some() && d.doc.mode != ColorMode::Multichannel).then_some(if what == "Cut" {
        EMPTY_AREA_CUT
    } else {
        EMPTY_AREA_COPY
    });
    let (resolution, doc_id) = (d.doc.resolution_dpi, d.doc.id);
    let (source, layers, pick) = if merged {
        let boards = d.doc.artboards().into_iter().map(|(id, _, b)| (id, b.rect)).collect();
        (CopySource::Merged(d.doc.clone()), None, BoardPick::Under(boards))
    } else {
        let id = d.active_layer.ok_or(EngineError::Other("no active layer".into()))?;
        let several = multi_copy_ids(d);
        let mut layers = if several.is_empty() { whole_layer(d, id) } else { whole_layers(d, &several) };
        if let Some(copies) = &mut layers {
            copy_linked_sources(&d.doc, copies)?;
        }
        let source = match (d.doc.layer(id).and_then(Layer::surface).filter(|_| several.is_empty()), &layers) {
            (Some(surf), _) => CopySource::Layer(surf.clone()),
            // A group or fill layer has no pixels of its own: the clipboard pixels are what it
            // shows. Adjustment layers show nothing by themselves, so their clip spans the canvas
            // they apply to: Paste places them as a full-canvas layer, and the UI still mirrors
            // the clip to the OS clipboard (an empty clip would let a stale OS image replace it).
            (None, Some(copies)) => {
                let mut shown = copies.clone();
                for l in &mut shown.layers {
                    l.visible = true;
                }
                CopySource::Shown(shown)
            }
            (None, None) => return Err(EngineError::Other("the active layer has no pixels".into())),
        };
        (source, layers, BoardPick::Known(source_board(d, false, Rect::EMPTY)))
    };
    let pixels = match (&source, &selection) {
        (CopySource::Merged(_) | CopySource::Shown(_), _) => rect_pixels(canvas),
        (CopySource::Layer(_), Some(m)) => rect_pixels(coarse_extent(m, canvas)),
        (CopySource::Layer(surf), None) => rect_pixels(coarse_extent(surf, canvas)),
    };
    let source_canvas = (!d.doc.has_artboards()).then_some(canvas);
    let work = move |check: &dyn Fn() -> Result<()>| {
        let clip = match source {
            CopySource::Merged(doc) => {
                let flat = merged_surface(&doc, what)?;
                check()?;
                lift_checked(&flat, selection.as_ref(), canvas, check)?
            }
            CopySource::Layer(surf) => {
                if let (Some(refusal), Some(mask)) = (empty_area, &selection)
                    && !selects_visible_pixel(&surf, mask, canvas, check)?
                {
                    return Err(EngineError::Other(refusal.into()));
                }
                Clip { components: None, layers, ..lift_checked(&surf, selection.as_ref(), canvas, check)? }
            }
            CopySource::Shown(shown) => {
                let flat = merged_surface(&shown, what)?;
                check()?;
                let clip = lift_checked(&flat, None, canvas, check)?;
                let bounds = if clip.bounds.is_empty() { canvas } else { clip.bounds };
                Clip { components: None, layers, bounds, ..clip }
            }
        };
        if clip.bounds.is_empty() {
            return Err(EngineError::Other("Could not copy: the selected area is empty".into()));
        }
        let board = match pick {
            BoardPick::Known(board) => board,
            BoardPick::Under(boards) => {
                // The same middle a pasted layer is placed by, so a clip leaves and joins boards alike.
                let (cx, cy) = crate::layer_place::centre(clip.bounds);
                boards.into_iter().rev().find(|(_, r)| r.contains(cx, cy))
            }
        };
        let bounds = match &selection {
            Some(mask) if raster => marquee_bounds(mask, canvas, clip.bounds, check)?,
            _ => clip.bounds,
        };
        Ok(Clip { bounds, resolution: Some(resolution), source: Some(doc_id), board, canvas: source_canvas, ..clip })
    };
    Ok((work, pixels))
}

/// The artboard a Copy took its pixels from (#8788): the board the copied layers sit in (the
/// layers Copy actually takes: every selected layer only when it copies them whole,
/// [`multi_copy_ids`], else the active one), or for Copy Merged the board under the middle of the
/// copied area. None outside boards, when the copied layers span several, or when a board itself
/// was copied (a pasted board is placed as a board, not on another one).
fn source_board(d: &crate::DocState, merged: bool, bounds: Rect) -> Option<(LayerId, Rect)> {
    let board = if merged {
        // The same middle a pasted layer is placed by, so a clip leaves and joins boards alike.
        let (cx, cy) = crate::layer_place::centre(bounds);
        d.doc.artboards().into_iter().rev().find(|(_, _, b)| b.rect.contains(cx, cy)).map(|(id, _, _)| id)?
    } else {
        let several = multi_copy_ids(d);
        let ids = if several.is_empty() { vec![d.active_layer?] } else { several };
        let mut boards = ids.iter().map(|id| d.doc.layer(*id).filter(|l| l.artboard().is_none()).and_then(|_| d.doc.artboard_of(*id)));
        let first = boards.next()??;
        if !boards.all(|b| b == Some(first)) {
            return None;
        }
        first
    };
    Some((board, d.doc.layer(board)?.artboard()?.rect))
}

/// Paste into another artboard than the one the pixels were copied from (#8788): they keep
/// their place on the board, moved by the offset between the two boards' origins, as a layer
/// dragged between boards does. Copying a design from one board and pasting it with another
/// board's layer selected puts it at the same spot there, instead of where it was on the first
/// board (outside the second, which hid it) or in the middle of the view. Only within one
/// document, and not for Paste Into / Outside (`"clampToCanvas": false` in a document with
/// artboards), which centre on the selection. `active` is the layer the paste lands beside; the board is its board. Returns the
/// shift and that board, which the pasted layer then joins ([`join_board`]).
pub(crate) fn board_shift(clip: &Clip, doc: &Document, active: Option<LayerId>, p: &Value, new_layer: bool) -> Option<(i32, i32, LayerId)> {
    if p.get("clampToCanvas").and_then(Value::as_bool) == Some(false) || clip.source != Some(doc.id) {
        return None;
    }
    let (from, src) = clip.board?;
    let active = active?;
    let to = doc.artboard_of(active)?;
    if to == from {
        return None;
    }
    // Pasted with a locked board itself selected, the layer goes above the board, not into it
    // (`layer_place`'s rule for layers edited right after they are made), so it keeps its usual
    // place instead of one on a board it isn't on. A layer inside a locked board is placed by its
    // own rules and still lands on the board. A paste into the board's own mask (`new_layer`
    // false) adds no layer and mask edits don't check position locks, so it always takes the
    // board's shift.
    let board = doc.layer(to)?;
    if new_layer && active == to && !takes_pastes(board) {
        return None;
    }
    let dst = board.artboard()?.rect;
    // Boards more than the 32-bit coordinate range apart (#10538 review): the pixels can't be
    // moved that far, so the paste keeps its usual placement (in place for Paste in Place)
    // rather than wrapping around to an unrelated spot.
    Some((dst.x0.checked_sub(src.x0)?, dst.y0.checked_sub(src.y0)?, to))
}

/// Does `board` take a pasted layer into it? Not with a lock that refuses editing it
/// (`layer_place`'s rule for layers edited right after they are made).
fn takes_pastes(board: &Layer) -> bool {
    let k = board.locks;
    !(k.all || k.pixels || k.transparency || k.position)
}

/// Puts pasted layer `id` on `board`, on top of its stack, when placement left it outside. A paste
/// moved onto a board belongs to it even when its middle falls past a smaller board's edge; the
/// board clips what lies beyond, as it clips anything on it (#10538 review). `clipped` is the
/// copy's own clipping flag (the one it had before placement, which set it for the slot it left):
/// on top of the board's stack it keeps it while a layer below can be its base, as a new layer
/// does ([`crate::layer_place::insert_new`]), and drops it on an empty board.
fn join_board(doc: &mut Document, id: LayerId, board: LayerId, clipped: bool) {
    if doc.artboard_of(id) == Some(board) || !doc.layer(board).is_some_and(takes_pastes) {
        return;
    }
    let Some(mut layer) = doc.remove(id) else { return };
    match doc.layer_mut(board).and_then(Layer::children_mut) {
        Some(children) => {
            layer.clipped = clipped && !children.is_empty();
            children.push(layer);
        }
        None => doc.layers.push(layer),
    }
}

/// Copy the targeted layer mask (`"target":"mask"`, #2928) or smart-filter mask
/// (`"target":"filterMask"`): the mask's values as a
/// grayscale clip, inside the selection or the whole canvas — an untouched mask copies at its
/// default value, so a plain Reveal All / Hide All mask transfers too. Paste then writes into
/// another layer's mask (targeted, #1035), in this or another document.
fn copy_mask(s: &mut Session, filter: bool) -> Result<Value> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let canvas = d.doc.bounds();
    let id = d.active_layer.ok_or_else(|| EngineError::Other("no active layer".into()))?;
    let layer = d.doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    let mask = crate::mask_view_cmds::viewed_mask(layer, filter)
        .ok_or_else(|| EngineError::Other(if filter { "the active layer has no filter mask" } else { "the active layer has no layer mask" }.into()))?;
    let sel = d.doc.selection.as_ref();
    let area = sel.map_or(canvas, |m| m.content_bounds().intersect(&canvas));
    if area.is_empty() {
        return Err(EngineError::Other("Could not copy: the selected area is empty".into()));
    }
    let n = mask.surface.format().channels().max(1);
    let values = crate::allocation::read_region(&mask.surface, area, "copying the mask")?;
    let len = values
        .len()
        .checked_div(n)
        .and_then(|pixels| pixels.checked_mul(2))
        .ok_or_else(|| EngineError::Other("not enough memory for copying the mask (requested size overflowed); the document was not changed".into()))?;
    let cover = sel.map(|m| (m.read_region(area), m.format().channels().max(1)));
    let mut px = crate::allocation::filled(len, 0.0, "copying the mask")?;
    for (i, p) in values.chunks_exact(n).enumerate() {
        px[i * 2] = p.first().copied().unwrap_or(0.0);
        px[i * 2 + 1] = cover.as_ref().map_or(1.0, |(m, mk)| m.get(i * mk).copied().unwrap_or(0.0));
    }
    let fmt = PixelFormat::new(ColorMode::Grayscale, mask.surface.format().sample, true);
    let mut surface = Surface::new(fmt);
    surface
        .try_write_region(area, &px)
        .map_err(|e| EngineError::Other(format!("not enough memory while copying the mask ({e}); the document was not changed")))?;
    surface.prune();
    let bounds = surface.content_bounds();
    if bounds.is_empty() {
        return Err(EngineError::Other("Could not copy: the selected area is empty".into()));
    }
    let b = bounds;
    let (resolution, source) = (Some(d.doc.resolution_dpi), Some(d.doc.id));
    *s.clipboard = Some(Clip { svg: None, components: None, surface, bounds: b, layers: None, resolution, source, board: None, canvas: None });
    Ok(json!({"bounds": [b.x0, b.y0, b.width(), b.height()], "target": if filter { "filterMask" } else { "mask" }}))
}

fn clear_selected(doc: &mut Document, id: LayerId, background: [f32; 4]) -> Result<()> {
    let sel = doc.selection.clone();
    let canvas = doc.bounds();
    let area = sel.as_ref().map_or(canvas, |m| m.content_bounds().intersect(&canvas));
    clear_area(doc, id, area, sel.as_ref(), background)
}

/// Clear/Cut fill the selected mask samples with background gray, preserving layer pixels.
pub(crate) fn clear_mask(doc: &mut Document, id: LayerId, background: [f32; 4], params: &Value) -> Result<()> {
    let sel = doc.selection.clone();
    let canvas = doc.bounds();
    let area = sel.as_ref().map_or(canvas, |m| m.content_bounds().intersect(&canvas));
    let mask = crate::commands::paint_surface(doc, id, params)?;
    crate::pixel_fill::fill_color(mask, area, [background[0], background[1], background[2], 1.0], sel.as_ref())
}

/// Cut / Clear on a layer: makes the selected pixels transparent. The Background can't hold
/// transparency, so there the area is filled with the background colour instead (Photoshop).
pub(crate) fn clear_area(doc: &mut Document, id: LayerId, area: Rect, sel: Option<&Surface>, background: [f32; 4]) -> Result<()> {
    doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    let bg = doc.is_background(id);
    let surf = crate::commands::paint_surface(doc, id, &Value::Null)?;
    if bg {
        crate::pixels::try_fill_surface(surf, area, background, sel, true)?;
    } else {
        crate::pixels::try_clear_surface(surf, area, sel)?;
    }
    surf.prune();
    Ok(())
}

/// Edit › Clear: [`clear_area`], except that with a selection a layer with transparency loses
/// each pixel's selection coverage up to all of it, `min(alpha, selection)`, as the Move tool's
/// cut does (#7655). A selection that follows the pixels' own coverage, such as the outline a
/// Move leaves (#7538) or the layer's transparency loaded as a selection, then clears them whole
/// instead of leaving `a·(1 − a)` of every soft edge pixel. Opaque pixels clear as before
/// (`1 − selection` left), and so does the Background, which takes the background colour (#12927).
pub(crate) fn clear_coverage(doc: &mut Document, id: LayerId, area: Rect, sel: Option<&Surface>, background: [f32; 4]) -> Result<()> {
    let Some(sel) = sel.filter(|_| !doc.is_background(id)) else {
        return clear_area(doc, id, area, sel, background);
    };
    doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    let surf = crate::commands::paint_surface(doc, id, &Value::Null)?;
    crate::pixels::try_lift_coverage(surf, area, sel)?;
    surf.prune();
    Ok(())
}

/// Paste as a new layer (or into the targeted mask or channel: [`paste_to_target`]). A new raster layer is centred
/// on the active selection, also when it was copied in this document (#21540), and without a selection on the
/// canvas ([`canvas_centre_offset`]). Explicit placement, an artboard shift and Paste in Place take priority.
fn paste(s: &mut Session, p: &Value, in_place: bool) -> Result<Value> {
    if !in_place && s.active().is_none() {
        return Err(EngineError::NoDocument);
    }
    let mode = super::vector_clipboard::mode(p)?;
    if let Some(mode) = mode {
        let center = super::vector_clipboard::validate(s, p, in_place)?;
        if mode != super::vector_clipboard::Mode::Pixels || s.clipboard.as_ref().is_some_and(|clip| clip.svg.is_some()) {
            return super::vector_clipboard::paste(s, mode, center);
        }
        super::vector_clipboard::layer_target(s)?;
    }
    crate::allocation::checkpoint("pasting pixels")?;
    let clip = s.clipboard.as_ref().cloned().ok_or(EngineError::Other("the clipboard is empty".into()))?;
    let Some(d) = s.active() else {
        // Retain the existing Paste in Place path. Ordinary Paste requires a document.
        return new_from_clipboard(s);
    };
    if mode.is_none() && crate::channel_cmds::target_of(p) != crate::channel_cmds::Target::Pixels {
        return paste_to_target(s, p, in_place, None, "Paste");
    }
    if mode.is_none()
        && let Some(colors) = crate::color_channels::target(s, p)?.filter(|c| c.len() > 1 || p.get("target").is_some() || clip.components.is_some())
    {
        return crate::channel_clip::paste_colors(s, p, colors, in_place, None, "Paste");
    }
    // A targeted colour channel takes the paste instead of a new layer (#2307).
    if mode.is_none()
        && let Some(k) = crate::channel_clip::paste_color_target(s, p)
    {
        return crate::channel_clip::paste(s, p, k, in_place, None, "Paste");
    }
    let canvas = d.doc.bounds();
    let fmt = d.doc.pixel_format();
    let shift = board_shift(&clip, &d.doc, d.active_layer, p, true);
    let board = shift.map(|(_, _, b)| b);
    let selection = if !in_place && !placed_as_layers(&clip) && clip.svg.is_none() {
        d.doc.selection.as_ref().map(Surface::content_bounds).filter(|bounds| !bounds.is_empty())
    } else {
        None
    };
    let (dx, dy) = match shift {
        Some((dx, dy, _)) => (dx, dy),
        None if in_place => in_place_offset(&clip, &d.doc),
        None => canvas_centre_offset(&clip, &d.doc, p).unwrap_or_else(|| {
            let painted = clip.source == Some(d.doc.id);
            paste_offset(&clip, d.doc.id, canvas, p, false, selection, painted)
        }),
    };
    if mode.is_none()
        && let Some(layers) = clip.layers.as_deref().filter(|_| crate::layer_copy_cmds::layered(d.doc.mode))
    {
        return paste_layers(s, layers, dx, dy, board);
    }
    let moved = shifted(&clip.surface, dx, dy);
    let target = PixelFormat::new(fmt.mode, fmt.sample, true);
    let surf = if moved.format() == target { moved } else { moved.convert(target) };
    // Paste in Place names its step after itself, as the reference does (#29685).
    let id = s.edit(if in_place { "Paste in Place" } else { "Paste" }, |doc, active| {
        let mut l = Layer::raster(doc.next_layer_name("Layer"), target);
        *crate::pixels_mut(&mut l)? = surf;
        let id = crate::layer_place::insert_new(doc, *active, l, crate::layer_place::Place::AutoEditable);
        if let Some(b) = board {
            // Pixels pasted as a new layer start unclipped.
            join_board(doc, id, b, false);
        }
        *active = Some(id);
        doc.selection = None;
        Ok(id)
    })?;
    // `edit` reports only where the pasted pixels land as damage, not the whole document (#2901).
    Ok(json!({"layer": id.0, "offset": [dx, dy]}))
}

/// The `lnk` records of `copies` that `dest` doesn't hold yet: what landing copied smart objects
/// there must add so the ones naming a PSD-embedded linked file keep their contents (#3584, #16933).
pub(crate) fn linked_to_land(dest: &Document, copies: &Document, verb: &str) -> Result<Vec<photocraft_doc::PsdGlobalBlock>> {
    use std::collections::{HashMap, HashSet};
    use std::sync::Arc;

    let is_lnk = |k: &[u8; 4]| matches!(k, b"lnk2" | b"lnk3" | b"lnkD" | b"lnkE");
    let source = copies
        .metadata
        .psd_global_blocks
        .iter()
        .filter(|(_, k, data)| is_lnk(k) && !dest.metadata.psd_global_blocks.iter().any(|(_, dk, dd)| dk == k && Arc::ptr_eq(dd, data)));
    let no_memory = || EngineError::Other(format!("not enough memory to {verb} smart-object source records"));
    let mut lengths = HashSet::new();
    // Only equally long raw records can match. In particular, a normal paste has no linked
    // blocks and need not hash any destination file bytes.
    for (_, _, data) in source.clone() {
        for record in photocraft_io::linked::records(data) {
            lengths.try_reserve(1).map_err(|_| no_memory())?;
            lengths.insert(record.len());
        }
    }
    let mut present: HashMap<[u8; 4], HashSet<&[u8]>> = HashMap::new();
    if !lengths.is_empty() {
        for (_, key, data) in dest.metadata.psd_global_blocks.iter().filter(|(_, k, _)| is_lnk(k)) {
            present.try_reserve(1).map_err(|_| no_memory())?;
            let set = present.entry(*key).or_default();
            for record in photocraft_io::linked::records(data).filter(|r| lengths.contains(&r.len())) {
                set.try_reserve(1).map_err(|_| no_memory())?;
                set.insert(record);
            }
        }
    }

    let mut linked = Vec::new();
    for (signature, key, data) in source {
        // Compare complete records, not just IDs: bytes and block key must both match.
        let missing = photocraft_io::linked::select_items(data, &|_, raw| !present.get(key).is_some_and(|set| set.contains(raw)))
            .map_err(|e| EngineError::Other(format!("Could not {verb} smart-object contents: {e}; the document was not changed")))?;
        let missing = missing.map(std::sync::Arc::new).unwrap_or_else(|| data.clone());
        if !missing.is_empty() {
            linked.try_reserve(1).map_err(|_| EngineError::Other(format!("not enough memory to {verb} smart-object source records")))?;
            linked.push((*signature, *key, missing));
        }
    }
    Ok(linked)
}

/// Paste of a whole copied layer ([`whole_layer`]): fresh copies (a group's children too),
/// converted to the document's colour, moved as the pixels would be, above the active layer. A pasted smart object gets its
/// own contents, independent of the copied one (as across documents). Moved onto `board` (see
/// [`board_shift`]), they join it. Only the patterns they use come along, and they keep those tiles without changing
/// what the document's own layers show ([`crate::layer_copy_cmds::bind_copied_patterns`]).
fn paste_layers(s: &mut Session, layers: &Document, dx: i32, dy: i32, board: Option<LayerId>) -> Result<Value> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let mut copies = layers.clone();
    for l in &mut copies.layers {
        *l = l.duplicate();
    }
    // Before the shapes are rendered for this document, which paints them with the patterns bound here.
    crate::layer_copy_cmds::bind_copied_patterns(&mut copies, &d.doc);
    crate::layer_copy_cmds::adapt_copies(s, &mut copies, &d.doc)?;
    crate::layer_copy_cmds::translate_copies(&mut copies, &d.doc, dx, dy);
    let patterns: Vec<_> = copies.patterns.iter().filter(|pat| !d.doc.patterns.iter().any(|q| q.id == pat.id)).cloned().collect();
    // A copied smart object may name a PSD-embedded linked file; land its `lnk` block too (#3584).
    let linked = linked_to_land(&d.doc, &copies, "paste")?;
    let styles = std::mem::take(&mut copies.text_styles);
    // One whole pixel or type layer (the Background too) lands as "Duplicate Layer", as in the reference, with Paste
    // and Paste in Place alike (#29650). A group, several layers and the kinds not measured keep "Paste".
    let label = match copies.layers.as_slice() {
        [only] if matches!(only.content, LayerContent::Raster(_) | LayerContent::Text(_)) => "Duplicate Layer",
        _ => "Paste",
    };
    let (id, pasted) = s.edit(label, |doc, active| {
        crate::layer_copy_cmds::add_landed_patterns(doc, patterns);
        crate::layer_copy_cmds::land_text_styles(doc, styles);
        doc.metadata.psd_global_blocks.extend(linked);
        // The first pasted layer goes where a new layer would; the rest stack above it.
        let mut place = crate::layer_place::Place::AutoEditable;
        let mut pasted = Vec::with_capacity(copies.layers.len());
        for l in copies.layers {
            let clipped = l.clipped;
            let id = crate::layer_place::insert_new(doc, *active, l, place);
            pasted.push((id, clipped));
            *active = Some(id);
            place = crate::layer_place::Place::AboveNew;
        }
        // Bottom to top, so they keep their order on the board.
        if let Some(b) = board {
            for &(id, clipped) in &pasted {
                join_board(doc, id, b, clipped);
            }
        }
        crate::cmd::layer_multi_cmds::check_group_depth(doc, "Paste")?;
        doc.selection = None;
        let id = active.ok_or(EngineError::Other("nothing to paste".into()))?;
        Ok((id, pasted))
    })?;
    if pasted.len() > 1 {
        crate::layer_multi_cmds::reselect(s, pasted.into_iter().map(|(id, _)| id).collect(), Some(id));
    }
    leave_mask_target(s);
    Ok(json!({"layer": id.0, "offset": [dx, dy]}))
}

/// Pasted layers take the edit target off a mask: it belonged to the layer that was active before. A pasted layer
/// with a mask of its own would keep the Channels panel on it, and the next edit would write into that mask (#22344).
fn leave_mask_target(s: &mut Session) {
    use crate::channel_cmds::ChannelTarget;
    if !s.active().is_some_and(|d| matches!(d.channel_view.target, ChannelTarget::LayerMask | ChannelTarget::VectorMask)) {
        return;
    }
    if let Some(d) = s.active_mut() {
        d.channel_view.target = ChannelTarget::Composite;
    }
    s.sync_tools_mask_target();
}

/// [`paste_offset`] for a paste into a channel, a mask or the Quick Mask of `doc`: the painted
/// pixels go onto the centre of the active selection, also when they come from another document
/// (#29308). An explicit `center`, Paste in Place and copied whole layers other than one pixel layer
/// are placed without it.
pub(crate) fn channel_paste_offset(clip: &Clip, doc: &Document, p: &Value, in_place: bool) -> (i32, i32) {
    let selection = if !given(p, "center") && !placed_as_layers(clip) && clip.svg.is_none() {
        doc.selection.as_ref().map(Surface::content_bounds).filter(|bounds| !bounds.is_empty())
    } else {
        None
    };
    paste_offset(clip, doc.id, doc.bounds(), p, in_place, selection, true)
}

/// The move that puts a new layer copied in this document on the middle of the canvas (#29661): its
/// painted pixels, not the larger area they were copied with, an odd remainder going to the left and
/// top. `None` leaves the placement to [`paste_offset`]: with an active selection, a given centre,
/// `keepPosition`, artboards, or content larger than the canvas.
fn canvas_centre_offset(clip: &Clip, doc: &Document, p: &Value) -> Option<(i32, i32)> {
    let keep = p.get("keepPosition").and_then(Value::as_bool) == Some(true);
    if keep || given(p, "center") || given(p, "viewportCenter") || clip.source != Some(doc.id) || doc.has_artboards() {
        return None;
    }
    if doc.selection.as_ref().is_some_and(|m| !m.content_bounds().is_empty()) {
        return None;
    }
    // One layer copied whole counts with what hangs over the canvas edge, which `surface` leaves out.
    // A group, or one of several, counts as it shows.
    let one = clip.layers.as_deref().filter(|_| p.get("as").is_none() && crate::layer_copy_cmds::layered(doc.mode));
    let whole = one.and_then(|copied| match copied.layers.as_slice() {
        [layer] if !layer.is_group() && layer.surface().is_none_or(Surface::default_is_clear) => Some(whole_layer_bounds(layer, copied)),
        _ => None,
    });
    let painted = whole.filter(|b| !b.is_empty()).unwrap_or_else(|| clip.surface.covered_bounds());
    let b = if painted.is_empty() { clip.bounds } else { painted };
    let canvas = doc.bounds();
    if b.width() > canvas.width() || b.height() > canvas.height() {
        return None;
    }
    let shift = |b0: i32, b1: i32, c0: i32, c1: i32| {
        let twice = i64::from(c0) + i64::from(c1) - i64::from(b0) - i64::from(b1);
        i32::try_from(twice.div_euclid(2)).ok()
    };
    Some((shift(b.x0, b.x1, canvas.x0, canvas.x1)?, shift(b.y0, b.y1, canvas.y0, canvas.y1)?))
}

/// Whether `edit.paste` with the parameters `p` (as the engine receives them, the targeted mask or channel
/// included) puts the clipboard as a new layer on the middle of the canvas, which `keepPosition` then
/// prevents. It does not for a paste into a mask or channel, a vector paste, a document with artboards, an
/// active selection, a given centre or content larger than the canvas: the flag changes nothing there, so a
/// caller that records it only when this holds leaves those pastes as plain ones (#29661).
pub fn paste_centres_on_canvas(s: &Session, p: &Value) -> bool {
    let (Some(d), Some(clip)) = (s.active(), s.clipboard.as_ref()) else { return false };
    if !matches!(super::vector_clipboard::mode(p), Ok(None)) || crate::channel_cmds::target_of(p) != crate::channel_cmds::Target::Pixels {
        return false;
    }
    match crate::color_channels::target(s, p) {
        Ok(Some(colors)) if colors.len() > 1 || p.get("target").is_some() || clip.components.is_some() => return false,
        Err(_) => return false,
        _ => {}
    }
    if crate::channel_clip::paste_color_target(s, p).is_some() || board_shift(clip, &d.doc, d.active_layer, p, true).is_some() {
        return false;
    }
    canvas_centre_offset(clip, &d.doc, p).is_some()
}

fn paste_point(p: &Value, key: &str) -> Option<[f64; 2]> {
    let a = p.get(key)?.as_array()?;
    Some([a.first()?.as_f64().unwrap_or(0.0), a.get(1)?.as_f64().unwrap_or(0.0)])
}

/// The centre for both ordinary and explicit pastes when the caller supplied no `center`.
pub(super) fn paste_default_center(canvas: Rect, p: &Value, selection: Option<Rect>) -> [f64; 2] {
    let center = |b: Rect| [mid(b.x0, b.x1), mid(b.y0, b.y1)];
    selection.map(center).or_else(|| paste_point(p, "viewportCenter")).unwrap_or_else(|| center(canvas))
}

/// How far a paste that [`canvas_centre_offset`] does not place moves the clipboard pixels: not at
/// all in place (a mask or channel; layers go through [`in_place_offset`]), or when they lie on the
/// canvas and no placement is given. Otherwise it uses `center` or [`paste_default_center`], then
/// keeps pixels on the canvas as Photoshop keeps them: pixels that fit stay wholly
/// inside, larger ones start at the canvas's top-left corner (#6759). `"clampToCanvas": false`
/// skips that, for Paste Into / Outside a selection with a mask or channel targeted, around an
/// explicit `center` or in a document with artboards.
///
/// With a `selection` the paste is centred on it; `painted` then measures the clip by its painted
/// pixels instead of the whole copied area.
fn paste_offset(clip: &Clip, doc: DocId, canvas: Rect, p: &Value, in_place: bool, selection: Option<Rect>, painted: bool) -> (i32, i32) {
    let home = clip.source == Some(doc);
    let unplaced = !given(p, "center") && !given(p, "viewportCenter") && selection.is_none();
    if in_place || (home && clip.bounds.intersect(&canvas) == clip.bounds && unplaced) {
        return (0, 0);
    }
    let [cx, cy] = paste_point(p, "center").unwrap_or_else(|| paste_default_center(canvas, p, selection));
    // A selection in the source document centres the painted pixels (#21540),
    // even when the clipboard image includes a transparent border.
    let clamp = p.get("clampToCanvas").and_then(Value::as_bool) != Some(false);
    let mut b = clip.bounds;
    if painted && selection.is_some() {
        b = clip.surface.covered_bounds();
    } else if clamp && clip.source.is_some() && !placed_as_layers(clip) && (b.width() > canvas.width() || b.height() > canvas.height()) {
        // Aligning an oversized marquee to the canvas origin can hide all the ink.
        // Keep the cell alignment on each axis where the padding fits.
        let pixels = clip.surface.content_bounds();
        if !pixels.is_empty() {
            if b.width() > canvas.width() {
                (b.x0, b.x1) = (pixels.x0, pixels.x1);
            }
            if b.height() > canvas.height() {
                (b.y0, b.y1) = (pixels.y0, pixels.y1);
            }
        }
    }
    let (dx, dy) = ((cx - mid(b.x0, b.x1)).round(), (cy - mid(b.y0, b.y1)).round());
    if !clamp || b.is_empty() {
        return (dx as i32, dy as i32);
    }
    (clamp_shift(dx, b.x0, b.x1, canvas.x0, canvas.x1), clamp_shift(dy, b.y0, b.y1, canvas.y0, canvas.y1))
}

/// Whether the parameters `p` set `key`; null counts as left out.
fn given(p: &Value, key: &str) -> bool {
    p.get(key).is_some_and(|v| !v.is_null())
}

/// How far Paste in Place moves copied pixels or a copied layer: into a document of another size,
/// the middle keeps its fraction of the canvas width and height (#29679), without a move back onto
/// the canvas. Not at all in the document they were copied in, where the documents also differ in
/// resolution or have artboards, or for several layers.
fn in_place_offset(clip: &Clip, doc: &Document) -> (i32, i32) {
    let to = doc.bounds();
    let elsewhere = clip.source.is_some_and(|source| source != doc.id);
    // A PNG stores whole pixels per metre, so its 72 ppi reads as 72.009.
    let same_scale = clip.resolution.is_some_and(|ppi| (ppi - doc.resolution_dpi).abs() < 0.05) && !doc.has_artboards();
    let one = clip.layers.as_ref().is_none_or(|copied| copied.layers.len() == 1);
    let Some(from) = clip.canvas.filter(|from| *from != to && elsewhere && same_scale && one) else { return (0, 0) };
    // The painted pixels count, not the empty border of the selection they were copied with. Around
    // them the copy keeps the colour of clear pixels, which does not count either. A layer copied
    // whole (`takes_whole`) is pasted with what lies beyond the canvas, which `surface` leaves out,
    // and for a shape its cache too; a group counts with the layers it holds, measured the same
    // way, as its own surface is the composite cut at the canvas. Only modes with layers take it
    // whole.
    let whole = clip
        .layers
        .as_deref()
        .filter(|_| crate::layer_copy_cmds::layered(doc.mode))
        .and_then(|copied| copied.layers.first().map(|layer| whole_layer_bounds(layer, copied)));
    let b = whole.filter(|b| !b.is_empty()).unwrap_or_else(|| clip.surface.covered_bounds());
    if b.is_empty() {
        return (0, 0);
    }
    (scaled_shift(b.x0, b.x1, from.width(), to.width()), scaled_shift(b.y0, b.y1, from.height(), to.height()))
}

/// The painted bounds of a layer copied whole, with what lies beyond the canvas: a shape from its
/// path, stroke and feather ([`crate::damage::shape_pixel_bounds`]; its cache ends at the canvas),
/// a group from what its visible layers show (see below), a frame from its own edges, any other
/// layer from its surface, and one without pixels (a fill, an adjustment) from what its pixel or vector mask shows.
/// Empty when nothing is found, and then the clipboard pixels are measured. A shape that shows
/// everywhere has no extent of its own: alone it leaves the measure to the clipboard pixels, in a
/// group it counts with its cache.
///
/// A group is measured by what it shows, as its own surface (the composite) would be, but with the
/// parts beyond the canvas: each visible layer in it is limited to where its enabled layer mask
/// and vector mask show anything ([`mask_limit`]), a clipped layer to its clipping base, and the
/// union to the group's own masks. A fill layer in a group shows the canvas, so it counts by its
/// mask within the canvas; an adjustment layer shows nothing of its own.
fn whole_layer_bounds(layer: &Layer, copied: &Document) -> Rect {
    fn bounds(layer: &Layer, copied: &Document, in_group: bool) -> Rect {
        if let Some(frame) = &layer.frame {
            return frame.bounds();
        }
        let canvas = copied.bounds();
        let content = match &layer.content {
            LayerContent::Shape(shape) => crate::damage::shape_pixel_bounds(shape, copied, copied.depth)
                .or_else(|| in_group.then(|| layer.surface().map(Surface::covered_bounds)).flatten())
                .unwrap_or(Rect::EMPTY),
            LayerContent::Group(group) => {
                // Bottom to top: a clipped layer shows only within the base below it, the nearest
                // layer that is not clipped. Over a hidden base it shows nothing.
                let mut base: Option<Rect> = None;
                let mut all = Rect::EMPTY;
                for child in &group.children {
                    let own = if child.visible { bounds(child, copied, true) } else { Rect::EMPTY };
                    let shown = match base.filter(|_| child.clipped) {
                        Some(base) => own.intersect(&base),
                        None => own,
                    };
                    if !child.clipped {
                        // An adjustment layer shows nothing itself, but what clips to it shows
                        // wherever its mask lets the adjustment through.
                        base = Some(match (&child.content, child.visible) {
                            (_, false) => Rect::EMPTY,
                            (LayerContent::Adjustment(_), true) => limited(canvas, mask_limit(child)),
                            _ => own,
                        });
                    }
                    all = all.union(&shown);
                }
                all
            }
            // A fill shows the canvas; alone, only its mask tells where it went.
            LayerContent::Fill(_) if in_group => canvas,
            _ => layer.surface().map_or(Rect::EMPTY, Surface::covered_bounds),
        };
        if in_group || layer.is_group() {
            return limited(content, mask_limit(layer));
        }
        // A layer without pixels (a fill, an adjustment) has the extent of its masks, a pixel mask
        // or a vector mask; masks that show everywhere give it none.
        if content.is_empty() { mask_limit(layer).unwrap_or(content) } else { content }
    }
    bounds(layer, copied, false)
}

/// `bounds` cut to `limit`, when there is one.
fn limited(bounds: Rect, limit: Option<Rect>) -> Rect {
    limit.map_or(bounds, |limit| bounds.intersect(&limit))
}

/// Where a layer's enabled masks can show anything, with their feather: the area of a pixel mask
/// that hides what it was not painted on (at full density; below that it hides nothing completely)
/// and of a vector mask that hides everything far from its path. None when neither limits the
/// layer.
fn mask_limit(layer: &Layer) -> Option<Rect> {
    let pixel = layer
        .mask
        .as_ref()
        .filter(|mask| mask.enabled && mask.density >= 1.0 && mask.surface.default_pixel().iter().all(|&v| v == 0.0))
        .map(|mask| photocraft_vector::feather::grow(mask.surface.content_bounds(), photocraft_compose::masks::feather_sigma(mask.feather)));
    let vector = layer.vector_mask.as_ref().filter(|mask| mask.enabled && mask.density >= 1.0).filter(|mask| {
        let far = Rect::from_xywh(-1_000_000, -1_000_000, 1, 1);
        photocraft_vector::CompiledVectorMask::new(mask).render_sequential(far).first().is_some_and(|&v| v <= 0.0)
    });
    let vector = vector.map(|mask| photocraft_vector::feather::path_area(&mask.path, photocraft_compose::masks::feather_sigma(mask.feather)));
    match (pixel, vector) {
        (Some(a), Some(b)) => Some(a.intersect(&b)),
        (a, b) => a.or(b),
    }
}

/// [`in_place_offset`] of the span `b0..b1` along one axis; the new edge's fraction is cut off
/// towards zero, as the reference application does.
fn scaled_shift(b0: i32, b1: i32, from: u32, to: u32) -> i32 {
    let half = (f64::from(b1) - f64::from(b0)) / 2.0;
    let edge = mid(b0, b1) * f64::from(to) / f64::from(from.max(1)) - half;
    (edge as i32).saturating_sub(b0)
}

/// The midpoint of `a..b`, each edge converted before adding so extreme coordinates can't overflow.
fn mid(a: i32, b: i32) -> f64 {
    (f64::from(a) + f64::from(b)) / 2.0
}

/// Shift `d` of the span `b0..b1` along one axis, changed as little as needed to keep the span
/// inside `c0..c1` when it fits; a span longer than the canvas starts at `c0`.
fn clamp_shift(d: f64, b0: i32, b1: i32, c0: i32, c1: i32) -> i32 {
    let (b0, b1, c0, c1) = (i64::from(b0), i64::from(b1), i64::from(c0), i64::from(c1));
    // `as` saturates a NaN or out-of-range shift, then the clamp brings it into range.
    let start = if b1 - b0 <= c1 - c0 { b0.saturating_add(d as i64).clamp(c0, c1 - (b1 - b0)) } else { c0 };
    i32::try_from(start - b0).unwrap_or(if start > b0 { i32::MAX } else { i32::MIN })
}

pub(crate) fn shifted(surface: &Surface, dx: i32, dy: i32) -> Surface {
    if dx == 0 && dy == 0 { surface.clone() } else { photocraft_algo::resample::translate_surface(surface, dx, dy) }
}

/// Paste into the targeted layer mask, alpha channel or Quick Mask (`"target"`) instead of as a
/// new layer (Photoshop, #1035): the pasted pixels' luminosity, placed as a paste places them
/// (into a mask on another artboard too), over what was there. Their transparency, and `limit` (Paste Into / Outside), let it show
/// through. An active selection centres the paste ([`channel_paste_offset`]). The pasted pixels end up selected (#29072). One history step.
pub(crate) fn paste_to_target(s: &mut Session, p: &Value, in_place: bool, limit: Option<&Surface>, label: &str) -> Result<Value> {
    crate::allocation::checkpoint("pasting pixels")?;
    let clip = s.clipboard.as_ref().cloned().ok_or(EngineError::Other("the clipboard is empty".into()))?;
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let canvas = d.doc.bounds();
    let layer = d.active_layer;
    // Into a layer's mask on another board of this document, the pixels keep their place on the
    // board, as a layer paste beside the same layer does ([`board_shift`]). An alpha channel or
    // the Quick Mask covers the whole document, on no board, so the active layer's board doesn't
    // move what goes into it.
    let shift = if crate::channel_cmds::is_channel_target(p) { None } else { board_shift(&clip, &d.doc, layer, p, false) };
    let shift = shift.map(|(dx, dy, _)| (dx, dy));
    let (dx, dy) = shift.unwrap_or_else(|| channel_paste_offset(&clip, &d.doc, p, in_place));
    let src = shifted(&clip.surface, dx, dy);
    let area = src.content_bounds().intersect(&canvas);
    let pasted = crate::channel_clip::pasted_selection(&src, area)?;
    s.edit(label, |doc, _| {
        // A spot channel stores ink: the paste goes over its tone, then back to ink (#5787).
        let spot = crate::channel_cmds::is_spot_target(doc, p);
        let (surf, _) = crate::channel_cmds::target_surface(doc, layer, p)?;
        if spot {
            crate::channel_cmds::invert_region(surf, area)?;
        }
        crate::pixel_fill::composite_over(surf, &src, area, limit)?;
        if spot {
            crate::channel_cmds::invert_region(surf, area)?;
        }
        surf.prune();
        doc.selection = pasted;
        Ok(())
    })?;
    Ok(json!({"target": p.get("target"), "offset": [dx, dy]}))
}

/// A new document the size of the clipboard image, holding it as its one layer, in the pixel
/// format it was copied in (#368).
fn new_from_clipboard(s: &mut Session) -> Result<Value> {
    let clip = s.clipboard.as_ref().cloned().ok_or(EngineError::Other("the clipboard is empty".into()))?;
    let b = clip.bounds;
    let (w, h) = (b.width(), b.height());
    if w == 0 || h == 0 {
        return Err(EngineError::Other("the clipboard image has no size".into()));
    }
    let (Some(dx), Some(dy)) = (b.x0.checked_neg(), b.y0.checked_neg()) else {
        return Err(EngineError::Other("the clipboard origin is outside the coordinate range for a new document".into()));
    };
    let fmt = clip.surface.format();
    let target = PixelFormat::new(fmt.mode, fmt.sample, true);
    let moved = if dx == 0 && dy == 0 { clip.surface } else { photocraft_algo::resample::translate_surface(&clip.surface, dx, dy) };
    let mut doc = Document::new("Untitled", photocraft_geom::Size::new(w, h), fmt.mode, fmt.sample);
    if let Some(r) = clip.resolution.filter(|r| r.is_finite() && *r > 0.0) {
        doc.resolution_dpi = r;
    }
    let mut l = Layer::raster(doc.next_layer_name("Layer"), target);
    *crate::pixels_mut(&mut l)? = if moved.format() == target { moved } else { moved.convert(target) };
    doc.layers.push(l);
    doc.metadata.xmp = Some(crate::file_cmds::starting_xmp(&doc).into());
    let i = s.add_document(doc, None);
    // Clipboard content has never been saved; closing this tab must ask before discarding it.
    if let Some(st) = s.active_mut() {
        st.saved_revision = 0;
    }
    Ok(json!({"document": i, "width": w, "height": h}))
}

/// `pixels` asks for the active layer's selected pixels, as used by Free Transform on a copy.
fn layer_via(s: &mut Session, cut: bool, pixels: bool) -> Result<Value> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let id = active_id(s)?;
    let has_sel = d.doc.selection.is_some();
    let several = !cut && d.selected_layers().len() > 1;
    let group = d.doc.layer(id).is_some_and(|l| l.is_group() && l.artboard().is_none() && l.frame.is_none());
    let label = if cut {
        "Layer Via Cut"
    } else if several || group {
        "Duplicate Layer"
    } else {
        "Layer Via Copy"
    };
    // Keep the previous pixel path for mixed group selections, frames and artboards (#30549).
    let same_kind = |&key| d.doc.layer(key).is_some_and(|l| l.is_group() == group && l.artboard().is_none() && l.frame.is_none());
    if several && (!has_sel || (!pixels && d.selected_layers().iter().all(same_kind))) {
        return crate::layer_multi_cmds::duplicate_selected(s, true, label);
    }
    // One shape layer with a selection: the whole shape is copied, still editable, and the selection stays.
    let whole_shape = has_sel && !cut && !several && !pixels && d.doc.layer(id).is_some_and(|l| matches!(l.content, LayerContent::Shape(_)));
    if !cut && (!has_sel || whole_shape || (group && !several && !pixels)) {
        let label = if whole_shape { "Shape Layer Via Copy" } else { label };
        let nid = s.edit(label, |doc, active| {
            let src = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
            let mut dup = src.duplicate();
            dup.name = doc.copy_name(&src.name);
            dup.locks = Default::default();
            let nid = doc.insert_above(Some(id), dup);
            // A lone copy joins its original's link group, as in the reference application (#11217).
            crate::layer_multi_cmds::relink_copies(doc, &[nid])?;
            *active = Some(nid);
            Ok(nid)
        })?;
        return Ok(json!({"layer": nid.0}));
    }
    // Copying a selection checks only the layer's own Lock All, not a parent group's lock.
    if !cut && d.doc.layer(id).is_some_and(|layer| layer.locks.all) {
        crate::commands::check_all_unlocked(&d.doc, id)?;
    }
    let surf = d.doc.layer(id).and_then(Layer::surface).ok_or(EngineError::Other("the active layer has no pixels".into()))?;
    let clip = lift(surf, d.doc.selection.as_ref(), d.doc.bounds())?;
    if clip.bounds.is_empty() {
        return Err(EngineError::Other("Could not complete the command: the selected area is empty".into()));
    }
    let bg = s.tools.background;
    let nid = s.edit(label, |doc, active| {
        if cut {
            clear_selected(doc, id, bg)?;
        }
        let source = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
        let mut l = Layer::raster(doc.next_layer_name("Layer"), clip.surface.format());
        if has_sel {
            l.opacity = source.opacity;
            l.blend = source.blend;
        }
        if !cut {
            l.effects = source.effects.clone();
        }
        *crate::pixels_mut(&mut l)? = clip.surface;
        let nid = crate::layer_place::insert_new(doc, Some(id), l, crate::layer_place::Place::Above);
        *active = Some(nid);
        // Photoshop deselects: a following Free Transform moves the whole new layer (#1096).
        doc.selection = None;
        Ok(nid)
    })?;
    Ok(json!({"layer": nid.0}))
}

fn merge_visible(s: &mut Session) -> Result<Value> {
    let selected = crate::layer_multi_cmds::selected(s);
    let edit = move |doc: &mut Document, active: &mut Option<LayerId>, _: &crate::jobs::JobCtx| {
        let visible: Vec<usize> = doc.layers.iter().enumerate().filter(|(_, l)| l.visible).map(|(i, _)| i).collect();
        // With hidden siblings and a single visible non-group layer, record the step
        // without flattening the remaining layer or replacing its identity (#30583).
        if let [only] = visible.as_slice()
            && doc.layers.len() > 1
            && !doc.layers[*only].is_group()
        {
            return Ok(());
        }
        if visible.len() < 2 && !visible.iter().any(|i| doc.layers[*i].is_group()) {
            return Err(EngineError::Other("there are not enough visible layers to merge".into()));
        }
        let lowest = visible[0];
        let base = doc.layers[lowest].clone();
        let is_background = lowest == 0 && doc.is_background(base.id);
        let mut position = lowest;
        let mut name = base.name.clone();
        if !is_background {
            let top = *visible.last().ok_or_else(|| EngineError::Other("no visible layers".into()))?;
            let shown = active.and_then(|id| doc.path_of(id)).filter(|path| doc.shown_at(path));
            if active.is_none() || (shown.is_some() && selected.len() > 1 && selected.contains(&doc.layers[top].id)) {
                position = top;
                name = doc.layers[top].name.clone();
            } else if selected.len() <= 1
                && let Some(path) = shown
                && let (Some(&root), Some(layer)) = (path.first(), doc.layer_at(&path))
            {
                // A child contributes its name, but the result replaces its root group.
                position = root;
                name = layer.name.clone();
            }
        }
        // Composite of visible layers only (hidden ones stay where they are).
        let mut solo = doc.clone();
        solo.layers.retain(|l| l.visible);
        let fmt = doc.pixel_format();
        let fmt = if is_background { fmt } else { PixelFormat::new(fmt.mode, fmt.sample, true) };
        let mut merged = Layer::raster(name, fmt);
        merged.locks = base.locks;
        // When the visible stack becomes a single Background, its history source is the original Background.
        if is_background && visible.len() == doc.layers.len() {
            merged.id = base.id;
        }
        *crate::pixels_mut(&mut merged)? = crate::pixels::composite_layers(&solo, fmt, is_background.then_some([1.0, 1.0, 1.0]))?;
        let mid = merged.id;
        let mut out = Vec::with_capacity(doc.layers.len());
        for (i, l) in doc.layers.drain(..).enumerate() {
            if i == position {
                out.push(merged.clone());
            } else if !l.visible {
                out.push(l);
            }
        }
        doc.layers = out.into();
        *active = Some(mid);
        Ok(())
    };
    crate::jobs::edit_job(s, "Merge Visible", edit, |()| Value::Null)
}

/// Histogram of a pixel layer (8-bit bins per channel: R, G, B) inside the selection.
fn histograms(surf: &Surface, area: Rect) -> [[u64; 256]; 3] {
    let mut h = [[0u64; 256]; 3];
    let step = ((area.width() as u64 * area.height() as u64) / 4_000_000).max(1) as usize; // sample big images
    let mut row = vec![[0u8; 4]; area.width() as usize];
    for y in (area.y0..area.y1).step_by(step.isqrt().max(1)) {
        surf.read_rgba8_into(Rect::new(area.x0, y, area.x1, y + 1), &mut row);
        for p in row.iter().step_by(step.isqrt().max(1)) {
            if p[3] == 0 {
                continue;
            }
            for c in 0..3 {
                h[c][p[c] as usize] += 1;
            }
        }
    }
    h
}

/// Histogram of colour component `k` of a pixel layer, as tone, counted as [`histograms`] counts.
fn component_histogram(surf: &Surface, k: usize, area: Rect) -> Result<[u64; 256]> {
    let fmt = surf.format();
    let n = fmt.channels();
    let mut h = [0u64; 256];
    let step = (((area.width() as u64 * area.height() as u64) / 4_000_000).max(1) as usize).isqrt().max(1);
    for y in (area.y0..area.y1).step_by(step) {
        let row = crate::allocation::read_region(surf, Rect::new(area.x0, y, area.x1, y + 1), "measuring a channel")?;
        for p in row.chunks_exact(n).step_by(step) {
            if fmt.alpha && p.last().is_some_and(|a| *a <= 0.0) {
                continue;
            }
            let v = p.get(k).copied().unwrap_or(0.0).clamp(0.0, 1.0);
            // CMYK stores ink; the adjustment works on tone.
            let tone = if fmt.mode == ColorMode::Cmyk { 1.0 - v } else { v };
            if let Some(bin) = h.get_mut((tone * 255.0).round() as usize) {
                *bin += 1;
            }
        }
    }
    Ok(h)
}

/// Whether a histogram has samples in two bins or more.
fn several_bins(h: &[u64; 256]) -> bool {
    h.iter().filter(|count| **count > 0).take(2).count() == 2
}

/// Black and white points with `clip` (fraction) clipped at each end.
pub(crate) fn clip_points(h: &[u64; 256], clip: f64) -> (f32, f32) {
    let total: u64 = h.iter().sum();
    if total == 0 {
        return (0.0, 1.0);
    }
    let lim = (total as f64 * clip) as u64;
    let (mut acc, mut lo) = (0u64, 0usize);
    while lo < 254 && acc + h[lo] <= lim {
        acc += h[lo];
        lo += 1;
    }
    let (mut acc, mut hi) = (0u64, 255usize);
    while hi > lo + 1 && acc + h[hi] <= lim {
        acc += h[hi];
        hi -= 1;
    }
    (lo as f32 / 255.0, hi as f32 / 255.0)
}

fn median(h: &[u64; 256]) -> f32 {
    let total: u64 = h.iter().sum();
    let mut acc = 0;
    for (i, v) in h.iter().enumerate() {
        acc += v;
        if acc * 2 >= total {
            return i as f32 / 255.0;
        }
    }
    0.5
}

/// Fraction of the pixels the Auto items leave out at each end.
const AUTO_CLIP: f64 = 0.001;

/// Image › Auto Color's id.
const AUTO_COLOR: &str = "image.autoColor";

fn auto_layer_enabled(s: &Session) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    if d.doc.mode == ColorMode::Bitmap {
        return Err("not available in Bitmap mode".into());
    }
    if d.selected_layers().len() > 1 {
        return Err("select one layer for an automatic adjustment".into());
    }
    has_auto_pixels(s)?;
    let layer = active_layer(s)?;
    if !layer.visible {
        return Err("the active layer is hidden".into());
    }
    if layer.locks.all || layer.locks.pixels {
        return Err("the active layer's pixels are locked".into());
    }
    Ok(())
}

/// Image › Auto Color balances colour casts, so it also needs an RGB document: it is greyed in CMYK, Lab, Grayscale,
/// Indexed Color and Multichannel (#30440). Duotone was not measured and stays as it was.
fn auto_color_enabled(s: &Session) -> std::result::Result<(), String> {
    use ColorMode::{Cmyk, Grayscale, Indexed, Lab, Multichannel};
    if s.active().is_some_and(|d| matches!(d.doc.mode, Cmyk | Lab | Grayscale | Indexed | Multichannel)) {
        return Err("Auto Color needs an RGB document".into());
    }
    auto_layer_enabled(s)
}

/// Image › Auto Tone, Auto Contrast and Auto Color.
pub(crate) fn is_auto_item(id: &str) -> bool {
    matches!(id, "image.autoTone" | "image.autoContrast" | AUTO_COLOR)
}

/// The colour channels `p` (or the Channels panel) limits an Auto item to. All of them are the composite: `None`.
fn auto_colors(s: &Session, p: &Value) -> Result<Option<crate::color_channels::ColorChannels>> {
    let count = s.active().map_or(0, |st| crate::channel_cmds::color_count(&st.doc));
    Ok(crate::color_channels::target(s, p)?.filter(|c| c.len() < count))
}

/// The precondition of an Auto item whose call `p` (its target filled in from the Channels panel) aims at a mask or a
/// channel (#30420): Auto Color needs the composite, the others only that the channel exists, whatever the active
/// layer is, or that the active layer is a pixel layer with a mask: the reference application greys them on an adjustment,
/// type or group layer. `None` for the composite, for colour channels and for other commands: the command's own check applies.
pub(crate) fn auto_target_enabled(s: &Session, id: &str, p: &Value) -> Option<std::result::Result<(), String>> {
    use crate::channel_cmds::Target;
    if !is_auto_item(id) {
        return None;
    }
    let target = crate::channel_cmds::target_of(p);
    if id == AUTO_COLOR && (target != Target::Pixels || matches!(auto_colors(s, p), Ok(Some(_)))) {
        return Some(Err("Auto Color needs the composite channel".into()));
    }
    // Find Dark & Light Colors and Snap Neutral Midtones compare whole colours; one channel has none (#28043, #28044).
    let dark_light = id == "image.autoTone" && p.get("algorithm").and_then(Value::as_str) == Some("darkLight");
    if dark_light && (target != Target::Pixels || matches!(auto_colors(s, p), Ok(Some(_)))) {
        return Some(Err("Find Dark & Light Colors needs the composite channel".into()));
    }
    let snap_neutral = id == "image.autoTone" && p.get("snapNeutralMidtones").and_then(Value::as_bool) == Some(true);
    if snap_neutral && (target != Target::Pixels || matches!(auto_colors(s, p), Ok(Some(_)))) {
        return Some(Err("Snap Neutral Midtones needs the composite channel".into()));
    }
    let st = s.active()?;
    let (exists, why) = match target {
        Target::Pixels => return None,
        Target::Mask => {
            if let Err(why) = has_pixels(s) {
                return Some(Err(why));
            }
            (active_layer(s).is_ok_and(|l| l.mask.is_some()), "the active layer has no layer mask")
        }
        Target::FilterMask => (false, "not available while a filter mask is targeted"),
        Target::Alpha(i) => (i < st.doc.channels.len(), "the targeted channel doesn't exist"),
        Target::QuickMask => (st.doc.quick_mask.is_some(), "not in Quick Mask mode"),
    };
    Some(if exists { Ok(()) } else { Err(why.into()) })
}

/// Levels that stretch `ends` to `(out_black, out_white)` in every channel.
fn stretch((in_black, in_white): (f32, f32), (out_black, out_white): (f32, f32)) -> Adjustment {
    let master = LevelsChannel { in_black, in_white, out_black, out_white, ..Default::default() };
    Adjustment::Levels { master, per_channel: Default::default(), space: Default::default(), black: LevelsChannel::default() }
}

/// Auto Tone and Auto Contrast on the mask or channel `p` targets: its own ends are stretched, and nothing else changes.
fn auto_adjust_gray(s: &mut Session, label: &str, p: &Value) -> Result<Value> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let surf = crate::channel_cmds::read_target_surface(&d.doc, d.active_layer, p)?;
    let [gray, ..] = histograms(surf, auto_area(&d.doc));
    crate::cmd::destructive_adjust(s, label, stretch(clip_points(&gray, AUTO_CLIP), (0.0, 1.0)), p, Vec::new(), None)
}

/// Auto Tone and Auto Contrast on some colour channels of layer `id`: Auto Tone stretches each of them to its own ends,
/// Auto Contrast all of them to their common ends. The other channels neither count nor change.
fn auto_adjust_colors(s: &mut Session, label: &str, kind: &str, id: LayerId, colors: crate::color_channels::ColorChannels) -> Result<Value> {
    s.edit(label, |doc, _| {
        let (bounds, area, sel) = (doc.bounds(), auto_area(doc), doc.selection.clone());
        let icc = crate::adjust_cmds::tone_profile(doc).cloned();
        let surf = crate::commands::paint_surface(doc, id, &Value::Null)?;
        let mut planes = Vec::new();
        let mut all = [0u64; 256];
        for k in colors.indices() {
            let h = component_histogram(surf, k, area)?;
            all.iter_mut().zip(&h).for_each(|(a, v)| *a += v);
            planes.push((k, h));
        }
        let extent = bounds.union(&surf.content_bounds());
        for (k, own) in &planes {
            let ends = clip_points(if kind == "contrast" { &all } else { own }, AUTO_CLIP);
            let one = crate::color_channels::ColorChannels::from_indices([*k], k + 1)?;
            crate::color_channels::adjust(surf, one, &stretch(ends, (0.0, 1.0)), sel.as_ref(), extent, icc.as_ref())?;
        }
        Ok(Value::Null)
    })
}

/// Where the Auto items leave the darkest and the lightest tone of a CMYK ink, as measured (#30434): Auto Tone at 99 and 1 %
/// ink, Auto Contrast at 99.2 and 0 %.
const INK_TONE_ENDS: (f32, f32) = (0.01, 0.99);
const INK_CONTRAST_ENDS: (f32, f32) = (0.008, 1.0);

/// The histograms of the four inks on the canvas, and of the opaque content past it.
type InkHistograms = ([[u64; 256]; 4], [[u64; 256]; 4]);

/// Counts `times` pixels of the inks `px` in the histograms `inks`, as tone.
fn count_inks(inks: &mut [[u64; 256]; 4], px: &[f32], times: u64) {
    for (tones, ink) in inks.iter_mut().zip(px) {
        if let Some(count) = tones.get_mut(((1.0 - ink.clamp(0.0, 1.0)) * 255.0).round() as usize) {
            *count += times;
        }
    }
}

/// The histogram, as tone, of each stored ink of layer `id` on the canvas, where Auto Tone and Auto Contrast stretch the inks
/// themselves (#30434): on a pixel layer in an 8-bit CMYK document without a selection, opaque all over the canvas and with
/// no half transparent pixel past it. `None` for the other cases: they were not measured and keep the stretch of the RGB values.
/// Every pixel counts, as in [`ink_statistics`]. The second histograms count the opaque pixels of the layer's content past
/// the canvas, which the stretch reaches too: they only bound where the ends may go, they don't set them.
fn measured_inks(doc: &Document, id: LayerId) -> Result<Option<InkHistograms>> {
    let Some(LayerContent::Raster(surf)) = doc.layer(id).map(|l| &l.content) else { return Ok(None) };
    let format = surf.format();
    if format.mode != ColorMode::Cmyk || format.sample != photocraft_color::SampleType::U8 || doc.selection.is_some() {
        return Ok(None);
    }
    let read = |area: Rect| crate::allocation::read_region(surf, area, "measuring the inks");
    let opacity = |px: &[f32]| if format.alpha { px.last().copied().unwrap_or(1.0) } else { 1.0 };
    let canvas = doc.bounds();
    let mut inks = [[0u64; 256]; 4];
    for y in canvas.y0..canvas.y1 {
        for px in read(Rect::new(canvas.x0, y, canvas.x1, y + 1))?.chunks_exact(format.channels()) {
            if opacity(px) < 1.0 {
                return Ok(None);
            }
            count_inks(&mut inks, px, 1);
        }
    }
    // The adjustment covers the canvas and the layer's content, so an opaque pixel of the content past the canvas gets
    // the same stretch and shows when it is revealed: its tones bound the ends the stretch may take.
    let extent = canvas.union(&surf.content_bounds());
    let mut beyond = [[0u64; 256]; 4];
    // Where no tile is stored the pixels are the default one, which can be paper, as on the background of an imported file.
    let past_canvas = |area: Rect| area.intersect(&extent).size().area() - area.intersect(&canvas).size().area();
    let untiled = past_canvas(extent) - surf.tiles().map(|(tile, _)| past_canvas(tile.rect())).sum::<u64>();
    let paper = surf.default_pixel();
    if untiled > 0 && opacity(&paper) >= 1.0 {
        count_inks(&mut beyond, &paper, untiled);
    }
    for tile in surf.tiles().map(|(tile, _)| tile.rect()).filter(|area| !canvas.contains_rect(area)) {
        if read(tile)?.chunks_exact(format.channels()).any(|px| opacity(px) > 0.0 && opacity(px) < 1.0) {
            return Ok(None);
        }
        let area = tile.intersect(&extent);
        if area.is_empty() {
            continue;
        }
        let width = area.width() as usize;
        for (i, px) in read(area)?.chunks_exact(format.channels()).enumerate() {
            let (x, y) = (area.x0 + (i % width) as i32, area.y0 + (i / width) as i32);
            if canvas.contains(x, y) || opacity(px) < 1.0 {
                continue;
            }
            count_inks(&mut beyond, px, 1);
        }
    }
    Ok(Some((inks, beyond)))
}

/// The darkest and the lightest tone a histogram has samples of; `None` without two different ones.
fn outermost_tones(h: &[u64; 256]) -> Option<(f32, f32)> {
    let darkest = h.iter().position(|count| *count > 0)?;
    let lightest = h.iter().rposition(|count| *count > 0)?;
    (darkest < lightest).then_some((darkest as f32 / 255.0, lightest as f32 / 255.0))
}

/// Auto Tone and Auto Contrast on the stored inks of layer `id`, counted in `inks` ([`measured_inks`]): Auto Tone stretches
/// cyan, magenta and yellow each from its own ends and leaves black alone, Auto Contrast all four from their common ends. As
/// in Multichannel, Auto Tone leaves a flat ink alone and Auto Contrast moves it with the others, unless every ink is flat. An
/// ink that goes further than where its ends would be put keeps that, on the canvas and in the opaque content past it: paper
/// stays white.
fn auto_adjust_inks(s: &mut Session, label: &str, kind: &str, id: LayerId, (inks, beyond): InkHistograms) -> Result<Value> {
    let sum = |hists: &[[u64; 256]]| {
        let mut all = [0u64; 256];
        hists.iter().for_each(|ink| all.iter_mut().zip(ink).for_each(|(a, v)| *a += v));
        all
    };
    let (all, all_beyond) = (sum(&inks), sum(&beyond));
    let with = |canvas: &[u64; 256], past: &[u64; 256]| sum(&[*canvas, *past]);
    let (goal, stretched) = match kind {
        "contrast" if inks.iter().any(several_bins) => (INK_CONTRAST_ENDS, vec![(&all, with(&all, &all_beyond)); 4]),
        "contrast" => (INK_CONTRAST_ENDS, Vec::new()),
        _ => (INK_TONE_ENDS, (0..3).map(|k| (&inks[k], with(&inks[k], &beyond[k]))).collect()),
    };
    s.edit(label, |doc, _| {
        let bounds = doc.bounds();
        let surf = crate::commands::paint_surface(doc, id, &Value::Null)?;
        let extent = bounds.union(&surf.content_bounds());
        for (k, (ink, reach)) in stretched.into_iter().enumerate() {
            if outermost_tones(ink).is_none() {
                continue;
            }
            let Some((darkest, lightest)) = outermost_tones(&reach) else { continue };
            let one = crate::color_channels::ColorChannels::from_indices([k], k + 1)?;
            let levels = stretch(clip_points(ink, AUTO_CLIP), (goal.0.min(darkest), goal.1.max(lightest)));
            crate::color_channels::adjust(surf, one, &levels, None, extent, None)?;
        }
        Ok(Value::Null)
    })
}

/// Where the Auto items take their statistics: the selection's bounds, else the canvas.
fn auto_area(doc: &Document) -> Rect {
    doc.selection.as_ref().map_or(doc.bounds(), |m| m.content_bounds()).intersect(&doc.bounds())
}

/// The smallest and largest of a set of samples, reversed while the set is empty.
type Span = (f32, f32);

/// The [`Span`] of no samples.
const NO_SPAN: Span = (f32::INFINITY, f32::NEG_INFINITY);

/// The span covering all of `spans`.
fn covering(spans: &[Span]) -> Span {
    spans.iter().fold(NO_SPAN, |(low, high), (own_low, own_high)| (low.min(*own_low), high.max(*own_high)))
}

/// The histogram of a grayscale ink over `area` in 8-bit bins, and each bin's span of finite samples at the ink's own depth.
/// Every pixel counts: sampling can miss all the variation of a fine pattern.
fn ink_statistics(surface: &Surface, area: Rect) -> Result<([u64; 256], [Span; 256])> {
    let mut h = [0u64; 256];
    let mut spans = [NO_SPAN; 256];
    for y in area.y0..area.y1 {
        let row = crate::allocation::read_region(surface, Rect::new(area.x0, y, area.x1, y + 1), "measuring an ink")?;
        for value in row.chunks_exact(surface.channels()).filter_map(|px| px.first()) {
            let bin = (value.clamp(0.0, 1.0) * 255.0).round() as usize;
            if let (Some(count), Some(span)) = (h.get_mut(bin), spans.get_mut(bin)) {
                *count += 1;
                if value.is_finite() {
                    *span = covering(&[*span, (*value, *value)]);
                }
            }
        }
    }
    Ok((h, spans))
}

/// The samples Auto Tone and Auto Contrast take to black and white in an ink: the outermost ones in the bins from the
/// histogram's black point to its white point, at the ink's own depth, since a bin's position can't stand for a deeper
/// sample. Where those bins hold one value only, it goes to the end its bin is at and the other point stays where the
/// histogram put it, apart from what was clipped.
fn ink_ends(histogram: &[u64; 256], spans: &[Span; 256]) -> Span {
    let (black, white) = clip_points(histogram, AUTO_CLIP);
    let bin = |point: f32| (point * 255.0).round() as usize;
    let kept = spans.get(bin(black)..=bin(white)).unwrap_or_default();
    let (low, high) = covering(kept);
    if low < high {
        return (low, high);
    }
    let low = kept.first().map(|span| span.0).filter(|v| v.is_finite()).unwrap_or(black);
    let high = kept.last().map(|span| span.1).filter(|v| v.is_finite()).unwrap_or(white);
    (low, high)
}

/// Auto adjustments can change an embedded object's rendered pixels without editing its source.
fn has_auto_pixels(s: &Session) -> std::result::Result<(), String> {
    let layer = active_layer(s)?;
    let d = s.active().ok_or("no document open")?;
    if let LayerContent::Smart(sm) = &layer.content
        && photocraft_io::linked::is_embedded(&d.doc.metadata, &sm.source)
        && sm.smart_filters.is_empty()
        && sm.cache.is_some()
    {
        if !d.doc.path_of(layer.id).is_some_and(|path| d.doc.shown_at(&path)) {
            return Err("the smart object is hidden".into());
        }
        return crate::cmd::check_pixels_unlocked(&d.doc, layer.id).map_err(|e| e.to_string());
    }
    has_pixels(s)
}

/// Image › Auto Tone / Auto Contrast / Auto Color (0.1% clipping, Photoshop's defaults), on the target of `p`.
fn auto_adjust(s: &mut Session, kind: &str, p: &Value) -> Result<Value> {
    let label = match kind {
        "contrast" => "Auto Contrast",
        "color" => "Auto Color",
        _ => "Auto Tone",
    };
    let d = s.active().ok_or(EngineError::NoDocument)?;
    if kind != "color" && d.doc.is_multichannel_inks_only() {
        use crate::channel_cmds::Target;
        let target = crate::channel_cmds::target_of(p);
        let area = auto_area(&d.doc);
        let colors = crate::color_channels::ink_target(s, p)?;
        let generation = photocraft_raster::spill::read_error_generation();
        let mut planes = Vec::new();
        let mut combined = [0u64; 256];
        let mut combined_spans = [NO_SPAN; 256];
        let mut ink = 0;
        for (index, channel) in d.doc.channels.iter().enumerate() {
            if channel.spot.is_none() {
                continue;
            }
            let selected = match target {
                Target::Pixels => colors.is_none_or(|c| c.indices().any(|i| i == ink)),
                Target::Alpha(i) => i == index,
                _ => false,
            };
            ink += 1;
            if !selected {
                continue;
            }
            let (gray, spans) = ink_statistics(&channel.surface, area)?;
            combined.iter_mut().zip(gray).for_each(|(a, count)| *a += count);
            combined_spans.iter_mut().zip(spans).for_each(|(all, own)| *all = covering(&[*all, own]));
            // A deeper ink may have distinct values in a single bin: its own samples decide.
            let (low, high) = covering(&spans);
            let varies = several_bins(&gray) || low < high;
            planes.push((index, gray, spans, varies));
        }
        let any_varies = planes.iter().any(|(.., varies)| *varies);
        let mut changed = Vec::new();
        for (index, gray, spans, varies) in planes {
            let channel = &d.doc.channels[index];
            // Auto Tone leaves a flat ink alone. Auto Contrast moves it with the others, which keeps their relation,
            // unless every ink is flat.
            let (histogram, spans, stretches) = if kind == "contrast" { (&combined, &combined_spans, any_varies) } else { (&gray, &spans, varies) };
            if !stretches {
                continue;
            }
            let (low, high) = ink_ends(histogram, spans);
            if (low, high) == (0.0, 1.0) {
                continue;
            }
            let mut adjusted = channel.surface.clone();
            // As Levels does, integer depths clip and 32 bit doesn't. The samples themselves are mapped: the Levels
            // table blends the ends of a narrow range.
            let float = adjusted.format().sample == photocraft_color::SampleType::F32;
            crate::pixels::map_mask(&mut adjusted, d.doc.selection.as_ref(), |v| {
                let mapped = (v - low) / (high - low);
                if float { mapped } else { mapped.clamp(0.0, 1.0) }
            })
            .map_err(EngineError::Other)?;
            if adjusted != channel.surface {
                changed.push((index, adjusted));
            }
        }
        // Unreadable scratch pixels read as blank ones, which look flat: refuse them before reporting success.
        photocraft_raster::spill::check_since(generation).and_then(|()| d.doc.scratch_health()).map_err(EngineError::Other)?;
        if target == Target::Pixels || matches!(target, Target::Alpha(i) if d.doc.channels.get(i).is_some_and(|c| c.spot.is_some())) {
            if changed.is_empty() {
                return Ok(Value::Null);
            }
            return s.edit(label, |doc, _| {
                for (index, surface) in changed {
                    doc.channels[index].surface = surface;
                }
                Ok(Value::Null)
            });
        }
    }
    if crate::channel_cmds::target_of(p) != crate::channel_cmds::Target::Pixels {
        return auto_adjust_gray(s, label, p);
    }
    let id = active_id(s)?;
    if let Some(colors) = auto_colors(s, p)? {
        return auto_adjust_colors(s, label, kind, id, colors);
    }
    let d = s.active().ok_or(EngineError::NoDocument)?;
    if matches!(kind, "tone" | "contrast")
        && let Some(inks) = measured_inks(&d.doc, id)?
    {
        return auto_adjust_inks(s, label, kind, id, inks);
    }
    let surf = d.doc.layer(id).and_then(Layer::surface).ok_or(EngineError::Other("the active layer has no pixels".into()))?;
    let snap_neutral = p.get("snapNeutralMidtones").and_then(Value::as_bool).unwrap_or(false);
    let area = auto_area(&d.doc);
    // Find Dark & Light Colors and 8/16-bit Auto Color count their own (#28043, #30432).
    let f32_color = kind == "color" && surf.format().sample == photocraft_color::SampleType::F32;
    let h = if kind == "darkLight" || (kind == "color" && !f32_color) { [[0u64; 256]; 3] } else { histograms(surf, area) };
    let clip = AUTO_CLIP;
    let mut per = [LevelsChannel::default(), LevelsChannel::default(), LevelsChannel::default()];
    match kind {
        "contrast" => {
            // Same points for all channels (preserves colour), from the combined histogram.
            let mut all = [0u64; 256];
            for c in &h {
                for (a, v) in all.iter_mut().zip(c) {
                    *a += v;
                }
            }
            let (lo, hi) = clip_points(&all, clip);
            for p in &mut per {
                (p.in_black, p.in_white) = (lo, hi);
            }
        }
        "darkLight" => {
            use photocraft_algo::tone::auto_levels::{Kind, analyze_with_snap};
            let rows = analyze_with_snap(surf, area, Kind::DarkLight, snap_neutral, &photocraft_raster::Interrupt::NONE)
                .map_err(|e| EngineError::Other(e.to_string()))?;
            for (p, [black, white, gamma]) in per.iter_mut().zip(rows) {
                (p.in_black, p.in_white, p.gamma) = (black, white, gamma);
            }
        }
        "color" if !f32_color => {
            use photocraft_algo::tone::auto_levels::auto_color;
            let rows = auto_color(surf, auto_area(&d.doc), &photocraft_raster::Interrupt::NONE).map_err(|e| EngineError::Other(e.to_string()))?;
            for (p, [black, white, gamma]) in per.iter_mut().zip(rows) {
                (p.in_black, p.in_white, p.gamma) = (black, white, gamma);
            }
        }
        "color" => {
            // 32 bit was not measured (#30432): keep the previous per-channel median-gamma rule.
            for (p, channel) in per.iter_mut().zip(&h) {
                (p.in_black, p.in_white) = clip_points(channel, clip);
            }
            let meds = [median(&h[0]), median(&h[1]), median(&h[2])];
            let target = meds.iter().sum::<f32>() / 3.0;
            for (p, med) in per.iter_mut().zip(meds) {
                let t = ((med - p.in_black) / (p.in_white - p.in_black).max(1e-3)).clamp(0.02, 0.98);
                let want = ((target - p.in_black) / (p.in_white - p.in_black).max(1e-3)).clamp(0.02, 0.98);
                // out = t^(1/g) = want  →  g = ln t / ln want
                p.gamma = (t.ln() / want.ln()).clamp(0.1, 9.99);
            }
        }
        _ => {
            for (p, channel) in per.iter_mut().zip(&h) {
                (p.in_black, p.in_white) = clip_points(channel, clip);
            }
            if kind == "tone" && snap_neutral {
                let ends = per.each_ref().map(|p| (p.in_black, p.in_white));
                let gammas = photocraft_algo::tone::auto_levels::snap_neutral_midtones(surf, area, ends, &photocraft_raster::Interrupt::NONE)
                    .map_err(|e| EngineError::Other(e.to_string()))?;
                for (p, gamma) in per.iter_mut().zip(gammas) {
                    p.gamma = gamma;
                }
            }
        }
    }
    let adj = Adjustment::Levels { master: LevelsChannel::default(), per_channel: per, space: Default::default(), black: LevelsChannel::default() };
    s.edit(label, |doc, _| {
        let sel = doc.selection.clone();
        let mode = doc.mode;
        let surf = if matches!(doc.layer(id).map(|l| &l.content), Some(LayerContent::Smart(_))) {
            crate::cmd::check_pixels_unlocked(doc, id)?;
            let layer = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
            let LayerContent::Smart(sm) = &mut layer.content else { return Err(EngineError::NoLayer(id)) };
            sm.cache.as_mut().ok_or_else(|| EngineError::Other("the active layer has no pixels".into()))?
        } else {
            crate::commands::paint_surface(doc, id, &Value::Null)?
        };
        crate::pixels::adjust_surface(surf, &adj, sel.as_ref(), mode).map_err(EngineError::Other)?;
        Ok(())
    })?;
    Ok(Value::Null)
}

/// The [`auto_adjust`] kind of the algorithm `p` names for Image › Auto Tone: `perChannel`, its own, or `darkLight`,
/// Find Dark & Light Colors (#28043), which the reference application greys in CMYK documents. It compares whole
/// colours, so a Multichannel image made only of inks refuses it too. Also validates `snapNeutralMidtones` (#28044)
/// and runs before a floating selection is dropped (`Session::admit`), so a refusal leaves the float in place.
pub(crate) fn auto_tone_kind(s: &Session, p: &Value) -> Result<&'static str> {
    let bad = || EngineError::BadParams { cmd: "image.autoTone".into(), msg: "`algorithm` is \"perChannel\" or \"darkLight\"".into() };
    let snap_neutral = match p.get("snapNeutralMidtones") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(v)) => *v,
        Some(_) => return Err(EngineError::BadParams { cmd: "image.autoTone".into(), msg: "`snapNeutralMidtones` must be true or false".into() }),
    };
    let kind = match p.get("algorithm") {
        None | Some(Value::Null) => "tone",
        Some(v) => match v.as_str().ok_or_else(bad)? {
            "perChannel" => "tone",
            "darkLight" if s.active().is_some_and(|d| d.doc.mode == ColorMode::Cmyk) => {
                return Err(EngineError::Other("Find Dark & Light Colors is not available in CMYK documents".into()));
            }
            "darkLight" if s.active().is_some_and(|d| d.doc.is_multichannel_inks_only()) => {
                return Err(EngineError::Other("Find Dark & Light Colors is not available in a Multichannel document made only of inks".into()));
            }
            "darkLight" => "darkLight",
            _ => return Err(bad()),
        },
    };
    if snap_neutral {
        if s.active().is_some_and(|d| d.doc.mode == ColorMode::Cmyk) {
            return Err(EngineError::Other("Snap Neutral Midtones is not available in CMYK documents".into()));
        }
        if s.active().is_some_and(|d| d.doc.is_multichannel_inks_only()) {
            return Err(EngineError::Other("Snap Neutral Midtones is not available in a Multichannel document made only of inks".into()));
        }
    }
    Ok(kind)
}

fn auto_tone(s: &mut Session, p: &Value) -> Result<Value> {
    let kind = auto_tone_kind(s, p)?;
    auto_adjust(s, kind, p)
}

/// Toggle Last State waits for a new step after Edit › Undo or Redo (#29663). With Use Legacy Undo Shortcuts it is the
/// run's ⌘Z and only needs a document.
fn can_toggle_last_state(s: &Session) -> std::result::Result<(), String> {
    let st = s.active().ok_or("no document open")?;
    if st.history.undo_or_redo_last() && !s.prefs().legacy_undo_keys { Err("no new step since the last Undo or Redo".into()) } else { Ok(()) }
}

fn toggle_last_state(s: &mut Session) -> Result<Value> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    // A run started with Use Legacy Undo Shortcuts gives ⌘Z this command: it toggles one step,
    // or a run of Step Backward / Step Forward moves as one state change (#18435).
    if s.prefs().legacy_undo_keys {
        return Ok(json!(s.legacy_toggle()));
    }
    let redo = st.history.can_redo();
    Ok(json!(if redo { s.step_forward() } else { s.step_back() }))
}

/// The Edit menu's first entry in a run started with Use Legacy Undo Shortcuts, which runs
/// `edit.toggleLastState` on ⌘Z (#18435): `Undo <step>` after a step, `Redo <step>` after ⌘Z
/// took it back, `Undo State Change` after a run of Step Backward / Step Forward moves and
/// `Redo State Change` after ⌘Z took that run back. Plain `Undo` with nothing to toggle.
pub fn legacy_toggle_label(s: &Session) -> String {
    use photocraft_ops::LegacyToggle;
    let Some(history) = s.active().map(|st| &st.history) else { return "Undo".into() };
    let named = |verb: &str, step: Option<&str>| step.map_or_else(|| verb.to_string(), |step| format!("{verb} {step}"));
    match history.legacy_toggle() {
        LegacyToggle::UndoClear => named("Undo", history.undo_label()),
        LegacyToggle::Hold => named("Undo", history.undo_label().or_else(|| history.can_undo().then(|| history.current_label()))),
        LegacyToggle::Restore => named("Redo", history.held_label()),
        LegacyToggle::Revert { .. } => "Undo State Change".into(),
        LegacyToggle::Resume { .. } => "Redo State Change".into(),
        LegacyToggle::Redo => named("Redo", history.redo_label()),
        LegacyToggle::Nothing => "Undo".into(),
    }
}

/// Edit › Transform › Again: replay the last `edit.transform` on the selected layers (#6501). Unlike
/// the box it takes the Background along, as a normal layer (#28318).
fn transform_again(s: &mut Session) -> Result<Value> {
    let ids = s.active().map(crate::transform_cmds::selection_targets).unwrap_or_default();
    let mut p = transform_again_params(s, &ids, true)?;
    p["withBackground"] = json!(true);
    p["stepName"] = json!(crate::transform_cmds::TRANSFORM_AGAIN);
    repeat_transform(s, p)
}

/// Runs the `edit.transform` with `p` for Again. After a Rotate or Flip it is noted as one too, so it
/// keeps to the same documents.
fn repeat_transform(s: &mut Session, p: Value) -> Result<Value> {
    // The canvas the point belongs to, even when the document was resized since.
    let canvas = last_transform(s)?.preset.map(|preset| preset.canvas);
    let place = next_transform_place(s);
    let r = s.execute("edit.transform", p)?;
    if let Some(canvas) = canvas
        && let Some((command, params)) = s.journal.last().filter(|(id, _)| id == "edit.transform").cloned()
    {
        note_preset_transform(s, place, command, params, canvas);
    }
    Ok(r)
}

/// Transform Again on a copy (⌥⇧⌘T, no menu item): duplicates the active layer and repeats the
/// last transform on the copy, as one history step, so pressing it again steps and repeats
/// (#352). The transform is worked out before anything changes, so a refusal leaves no copy.
fn transform_again_copy(s: &mut Session) -> Result<Value> {
    let id = active_id(s)?;
    let p = transform_again_params(s, &[id], false)?;
    let journal = s.journal.len();
    // The steps are recorded (Again on a Copy is not replayable itself): with one layer selected,
    // "duplicate the current layer" plays back on any document, a layer id only on this one.
    let dup = if crate::layer_multi_cmds::multi(s, &Value::Null) { json!({"layer": id.0}) } else { json!({}) };
    s.execute("layer.duplicate", dup)?;
    match repeat_transform(s, p) {
        Ok(r) => {
            let st = s.active_mut().ok_or(EngineError::NoDocument)?;
            st.history.purge_last();
            st.history.set_current_label("Transform Again");
            Ok(r)
        }
        Err(e) => {
            // The copy (e.g. of a layer whose position is locked) couldn't be transformed: take
            // it back, leaving nothing to redo and no Duplicate step to record.
            s.rollback();
            s.journal.truncate(journal);
            Err(e)
        }
    }
}

/// The `edit.transform` that each Rotate or Flip of layers ran (#29730), and each Again after one, the
/// oldest first. The commands journal their own id alone, so Again finds the matrix here.
#[derive(Default)]
struct PresetTransforms(Vec<Preset>);

struct Preset {
    /// Which of the transforms in the journal it is, counted from the first. Other entries can leave
    /// the journal from before it, as Undo Typing takes one out.
    place: usize,
    command: String,
    params: Value,
    /// The opening of the document it ran in (a stored id can be shared by other files), and the canvas
    /// its point was worked out on.
    doc: crate::DocInstance,
    canvas: Rect,
}

/// The entries of the journal that Free Transform, its presets and the like left.
fn transforms(s: &Session) -> impl DoubleEndedIterator<Item = &(String, Value)> {
    s.journal.iter().filter(|(id, _)| id.starts_with("edit.transform"))
}

/// Which of the transforms in the journal the one that starts now will be. What was noted for entries
/// taken back out of the journal, as a batch does with its steps, is dropped, so it can't pass for
/// this one.
pub(crate) fn next_transform_place(s: &mut Session) -> usize {
    let place = transforms(s).count();
    s.edit_state.percent_scales.retain(|(at, _)| *at < place);
    s.slot_or_default_mut::<PresetTransforms>().0.retain(|preset| preset.place < place);
    place
}

/// Remembers the `edit.transform` with `params` that the Rotate or Flip `command` ran on layers of the
/// active document, for Again. `place` is its [`next_transform_place`], from before it ran anything.
pub(crate) fn remember_preset_transform(s: &mut Session, place: usize, command: String, params: Value) {
    let Some(canvas) = s.active().map(|d| d.doc.bounds()) else { return };
    note_preset_transform(s, place, command, params, canvas);
}

fn note_preset_transform(s: &mut Session, place: usize, command: String, params: Value, canvas: Rect) {
    let Some(doc) = s.active().and_then(|d| s.instance_of(d.doc.id)) else { return };
    s.slot_or_default_mut::<PresetTransforms>().0.push(Preset { place, command, params, doc, canvas });
}

/// Every `edit.transform` calls this just before it is journaled, with its matrix when it is a scale
/// given in percent, for Transform Again (#28319).
pub(crate) fn remember_percent_scale(s: &mut Session, matrix: Option<[f64; 6]>) {
    let place = next_transform_place(s);
    s.edit_state.percent_scales.extend(matrix.map(|matrix| (place, matrix)));
}

/// The transform that Again repeats.
struct LastTransform<'a> {
    params: &'a Value,
    /// Its place among the [`transforms`].
    place: usize,
    /// Set for a Rotate or Flip, and for an Again after one.
    preset: Option<&'a Preset>,
}

/// The newest transform of the session, a box's or a Rotate's or Flip's. A document of another size
/// than the one of the Rotate or Flip was not measured and does not take that one's point.
fn last_transform(s: &Session) -> Result<LastTransform<'_>> {
    let here = |preset: &Preset| s.active().is_some_and(|d| s.instance_of(d.doc.id) == Some(preset.doc) || d.doc.bounds() == preset.canvas);
    let mut presets = s.slot_or_default::<PresetTransforms>().0.iter().rev().peekable();
    let mut place = transforms(s).count();
    for (id, params) in transforms(s).rev() {
        place -= 1;
        while presets.next_if(|preset| preset.place > place).is_some() {}
        let plain = id == "edit.transform";
        match presets.next_if(|preset| preset.place == place && preset.command == *id && (!plain || preset.params == *params)) {
            Some(preset) if here(preset) => return Ok(LastTransform { params: &preset.params, place, preset: Some(preset) }),
            None if plain => return Ok(LastTransform { params, place, preset: None }),
            _ => {}
        }
    }
    Err(EngineError::Other("there is no transform to repeat".into()))
}

fn can_transform_again(s: &Session) -> std::result::Result<(), String> {
    has_doc(s)?;
    let last = last_transform(s).map_err(|error| error.to_string())?.params;
    if let (Some(rect), Some(quad)) = (last.get("rect"), last.get("quad"))
        && crate::channel_cmds::targeted_channel(s).is_none()
        && let Ok(h) = transform_again_homography(rect, quad)
        && !h.is_identity()
        && (h.0[6].abs() >= 1e-12 || h.0[7].abs() >= 1e-12)
        && s.active().is_some_and(|st| {
            let selected = crate::transform_cmds::selection_targets(st);
            crate::transform_cmds::box_targets(&st.doc, &selected).into_iter().any(|id| st.doc.layer(id).is_some_and(crate::transform_cmds::holds_type))
        })
    {
        return Err("Distort and Perspective need rasterized type (Type › Rasterize Type Layer)".into());
    }
    Ok(())
}

/// The map saved for a four-corner transform. A rectangle and quad can also describe an affine edit.
fn transform_again_homography(rect: &Value, quad: &Value) -> Result<photocraft_algo::transform::Homography> {
    let coordinates = |value: &Value| -> Vec<f64> { value.as_array().map(|values| values.iter().filter_map(Value::as_f64).collect()).unwrap_or_default() };
    let r = coordinates(rect);
    let q: Vec<Vec<f64>> = quad.as_array().map(|rows| rows.iter().map(coordinates).collect()).unwrap_or_default();
    if r.len() != 4 || q.len() != 4 || q.iter().any(|row| row.len() < 2) {
        return Err(EngineError::Other("the last transform can't be repeated".into()));
    }
    photocraft_algo::transform::Homography::rect_to_quad(
        [r[0], r[1], r[2], r[3]],
        [[q[0][0], q[0][1]], [q[1][0], q[1][1]], [q[2][0], q[2][1]], [q[3][0], q[3][1]]],
    )
    .ok_or_else(|| EngineError::Other("the last transform can't be repeated".into()))
}

/// The `edit.transform` params that repeat the last transform on the layers `ids` (their frame
/// together is the box it starts from). `with_background`: the Background may come along
/// ([`crate::transform_cmds::again_with_background`]), and the frame is then of whole layers.
fn transform_again_params(s: &Session, ids: &[LayerId], with_background: bool) -> Result<Value> {
    let LastTransform { params: last, place, .. } = last_transform(s)?;
    let (rect, quad) = (last.get("rect"), last.get("quad"));
    let mut p = json!({});
    // A transform that named no method repeats without one, so it finds the same default.
    if let Some(method) = last.get("interpolation") {
        p["interpolation"] = method.clone();
    }
    match (rect, quad, last.get("matrix").cloned()) {
        (Some(r), Some(q), _) => {
            let h = transform_again_homography(r, q)?;
            let d = s.active().ok_or(EngineError::NoDocument)?;
            d.doc.layer(active_id(s)?).ok_or(EngineError::Other("no active layer".into()))?;
            let b = match with_background.then(|| crate::transform_cmds::again_with_background(&d.doc, ids)).flatten() {
                Some(all) => crate::transform_cmds::whole_bounds_of(&d.doc, &all),
                None => crate::transform_cmds::transform_bounds_of(&d.doc, ids),
            };
            if b.is_empty() {
                return Err(EngineError::Other("nothing to transform".into()));
            }
            let nr = [b.x0 as f64, b.y0 as f64, b.x1 as f64, b.y1 as f64];
            let corners = [(nr[0], nr[1]), (nr[2], nr[1]), (nr[2], nr[3]), (nr[0], nr[3])].map(|(x, y)| {
                let (a, b) = h.apply(x, y);
                [a, b]
            });
            p["rect"] = json!(nr);
            p["quad"] = json!(corners);
        }
        (_, _, Some(m)) => p["matrix"] = m,
        _ => {
            let scale = s.edit_state.percent_scales.iter().find(|(at, _)| *at == place);
            let (_, matrix) = scale.ok_or_else(|| EngineError::Other("the last transform can't be repeated".into()))?;
            p["matrix"] = json!(matrix);
        }
    }
    Ok(p)
}

/// Guides further than this from the canvas origin are refused: far past any document (300000 px)
/// yet well within f32 precision.
const MAX_GUIDE_PX: f64 = 1_000_000.0;

/// A guide `position` in document pixels: a number of pixels, or text with a unit as in Photoshop's
/// New Guide dialog ("50%", "2.5 cm", "12 pt"). Percent is of the document's width for a vertical
/// guide and its height for a horizontal one; points and picas follow Units & Rulers › Point Size.
/// `None` when there is no `position`.
fn guide_position(s: &Session, p: &Value, vertical: bool) -> Result<Option<f64>> {
    let Some(v) = p.get("position") else { return Ok(None) };
    let px = match (v.as_f64(), v.as_str()) {
        (Some(n), _) => n,
        (None, Some(text)) => {
            let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
            let extent = if vertical { doc.size.width } else { doc.size.height };
            let per_inch = s.prefs().units_and_rulers.point_size.per_inch();
            // A length, or arithmetic on lengths as Photoshop's field takes ("100% / 3", #10440).
            let to_px = |n: f64, unit: crate::prefs::Unit| unit.to_px(n, doc.resolution_dpi as f64, extent as f64, per_inch);
            crate::prefs::Unit::eval_length(text, crate::prefs::Unit::Pixels, to_px).ok_or_else(|| {
                EngineError::Other(format!(
                    "`position` {text:?} is not a length: give a number of pixels, a number with px, in, cm, mm, pt, pc or %, or arithmetic on them (+ - * /)"
                ))
            })?
        }
        _ => return Err(EngineError::Other("`position` must be a number of pixels or text with a unit".into())),
    };
    if !px.is_finite() || px.abs() > MAX_GUIDE_PX {
        return Err(EngineError::Other(format!("`position` is out of range (at most {MAX_GUIDE_PX} px from the canvas origin)")));
    }
    Ok(Some(px))
}

/// Photoshop's guide colours, in its order, by the names `view.newGuide` takes: New Guide's and
/// New Guide Layout's Color lists. Cyan (the default guide colour in Preferences, so a guide
/// dragged from a ruler reads as Cyan), Magenta and Yellow are the values New Guide Layout first
/// shipped with; the rest approximate Photoshop's on screen, rounded to web-safe steps.
pub const GUIDE_COLORS: [(&str, [u8; 3]); 9] = [
    ("lightBlue", [0x33, 0x66, 0xff]),
    ("lightRed", [0xff, 0x33, 0x33]),
    ("green", [0x33, 0xff, 0x33]),
    ("mediumBlue", [0x33, 0x33, 0xff]),
    ("yellow", [0xff, 0xcc, 0x00]),
    ("magenta", [0xff, 0x00, 0xff]),
    ("cyan", [0x4a, 0xff, 0xff]),
    ("lightGray", [0xe7, 0xe7, 0xe7]),
    ("black", [0x00, 0x00, 0x00]),
];

/// A guide `color`: one of [`GUIDE_COLORS`]' names or `"#rrggbb"`. `None` if omitted.
pub(crate) fn guide_color(p: &Value) -> Result<Option<[u8; 3]>> {
    let Some(v) = p.get("color") else { return Ok(None) };
    let text = v.as_str().ok_or(EngineError::Other("`color` must be a colour name or \"#rrggbb\"".into()))?;
    GUIDE_COLORS.iter().find(|(name, ..)| name.eq_ignore_ascii_case(text)).map(|(.., rgb)| *rgb).or_else(|| crate::prefs::parse_hex(text)).map(Some).ok_or_else(
        || EngineError::Other(format!("`color` {text:?} is not a guide colour: use \"#rrggbb\" or one of {}", GUIDE_COLORS.map(|c| c.0).join(", "))),
    )
}

/// Edit Selected Guides (the guide context menu): change one guide's orientation, position and
/// colour in one history step. A guide that keeps its orientation keeps its index; one that turns
/// goes to the end of the other list. Without `color` it keeps its own colour, or none.
fn edit_guide(s: &mut Session, p: &Value) -> Result<Value> {
    let orientation = |key: &str| match p.get(key).map(|v| v.as_str()) {
        None => Ok(None),
        Some(Some("horizontal")) => Ok(Some(false)),
        Some(Some("vertical")) => Ok(Some(true)),
        Some(_) => Err(EngineError::Other(format!("`{key}` must be \"horizontal\" or \"vertical\""))),
    };
    let from = orientation("orientation")?.unwrap_or(false);
    let to = orientation("newOrientation")?.unwrap_or(from);
    let index = p.get("index").and_then(Value::as_u64).ok_or(EngineError::Other("missing `index`".into()))?;
    let pos = guide_position(s, p, to)?;
    let color = guide_color(p)?;
    s.edit("Edit Selected Guides", |doc, _| {
        let guides = &mut doc.guides;
        let list = if from { &guides.vertical } else { &guides.horizontal };
        let i = usize::try_from(index).ok().filter(|i| *i < list.len()).ok_or(EngineError::Other("no such guide".into()))?;
        let old = list[i];
        let at = pos.unwrap_or(old);
        let rgb = color.or_else(|| guides.color(from, old));
        if from == to {
            let list = if from { &mut guides.vertical } else { &mut guides.horizontal };
            list[i] = at;
        } else {
            (if from { &mut guides.vertical } else { &mut guides.horizontal }).remove(i);
            (if to { &mut guides.vertical } else { &mut guides.horizontal }).push(at);
        }
        guides.prune_colors();
        if rgb.is_some() {
            guides.set_color(to, at, rgb);
        }
        Ok(())
    })?;
    Ok(Value::Null)
}

/// Most guides one `view.deleteGuide` call may name.
const MAX_DELETED_GUIDES: usize = 100_000;

/// `view.deleteGuide` with a `guides` list: Clear Selected Guides with several guides selected (#30846) deletes them
/// all in one history step. Every entry is checked before anything changes: a bad orientation, an index out of range,
/// the same guide twice or an empty list is an error and leaves the guides as they were.
fn delete_guides(s: &mut Session, p: &Value) -> Result<Value> {
    let bad = |msg: &str| EngineError::Other(format!("`guides`: {msg}"));
    let given = |key: &str| p.get(key).is_some_and(|v| !v.is_null());
    if given("orientation") || given("index") {
        return Err(bad("give either `guides` or `orientation` and `index`"));
    }
    let list = p.get("guides").and_then(Value::as_array).ok_or_else(|| bad("must be a list of {orientation, index}"))?;
    if list.is_empty() {
        return Err(bad("must name at least one guide"));
    }
    if list.len() > MAX_DELETED_GUIDES {
        return Err(bad("names more guides than one call may delete"));
    }
    let guides = &s.active().ok_or(EngineError::NoDocument)?.doc.guides;
    let mut picked: Vec<(bool, usize)> = Vec::with_capacity(list.len());
    for entry in list {
        let vertical = match entry.get("orientation").and_then(Value::as_str) {
            Some("vertical") => true,
            Some("horizontal") => false,
            _ => return Err(bad("each `orientation` must be \"horizontal\" or \"vertical\"")),
        };
        let len = if vertical { guides.vertical.len() } else { guides.horizontal.len() };
        let index =
            entry.get("index").and_then(Value::as_u64).and_then(|i| usize::try_from(i).ok()).filter(|i| *i < len).ok_or_else(|| bad("no such guide"))?;
        picked.push((vertical, index));
    }
    // From the highest index down, so the ones still to go keep their numbers.
    picked.sort_by_key(|&(vertical, index)| (std::cmp::Reverse(index), vertical));
    if picked.windows(2).any(|pair| pair.first() == pair.get(1)) {
        return Err(bad("names the same guide twice"));
    }
    let label = if p.get("selected").and_then(Value::as_bool) == Some(true) { "Clear Selected Guides" } else { "Delete Guide" };
    s.edit(label, |doc, _| {
        let guides = &mut doc.guides;
        for &(vertical, index) in &picked {
            let g = if vertical { &mut guides.vertical } else { &mut guides.horizontal };
            if index < g.len() {
                g.remove(index);
            }
        }
        guides.prune_colors();
        Ok(())
    })?;
    Ok(Value::Null)
}

/// View › New Guide / guide moves (undoable as "New Guide" and "Drag Guide").
fn guide_cmd(s: &mut Session, p: &Value, op: &str) -> Result<Value> {
    let vertical = p.get("orientation").and_then(Value::as_str).unwrap_or("horizontal") == "vertical";
    // Move Guide can turn the guide (⌥ while dragging it, as in Photoshop): `toOrientation`.
    let to_vertical = match p.get("toOrientation").map(|v| v.as_str()) {
        None => vertical,
        Some(Some("vertical")) => true,
        Some(Some("horizontal")) => false,
        Some(_) => return Err(EngineError::Other("`toOrientation` must be \"horizontal\" or \"vertical\"".into())),
    };
    if to_vertical != vertical && op != "move" {
        return Err(EngineError::Other("`toOrientation` applies to view.moveGuide only".into()));
    }
    // A % position is of the axis the guide ends up on.
    let pos = guide_position(s, p, to_vertical)?;
    let color = if op == "new" { guide_color(p)? } else { None };
    let preference = crate::guide_layout::preference_color(s);
    let index = p.get("index").and_then(Value::as_u64).map(|v| v as usize);
    let label = match op {
        "new" => "New Guide",
        "move" => "Drag Guide",
        // View › Guides › Clear Selected Guides deletes this way too, under its own name (#30843).
        "delete" if p.get("selected").and_then(Value::as_bool) == Some(true) => "Clear Selected Guides",
        "delete" => "Delete Guide",
        _ => "Clear All Guides",
    };
    s.edit(label, |doc, _| {
        let guides = &mut doc.guides;
        let g = if vertical { &mut guides.vertical } else { &mut guides.horizontal };
        match op {
            "new" => {
                let at = pos.ok_or(EngineError::Other("missing `position`".into()))?;
                // Coincident guides share a colour entry; another guide at this position
                // keeps it unless the caller explicitly asks for a colour.
                let color = color.or_else(|| (!g.contains(&at)).then_some(preference));
                g.push(at);
                if color.is_some() {
                    guides.set_color(vertical, at, color);
                }
            }
            "move" => {
                let i = index.filter(|i| *i < g.len()).ok_or(EngineError::Other("no such guide".into()))?;
                let to = pos.ok_or(EngineError::Other("missing `position`".into()))?;
                let from = if to_vertical == vertical {
                    std::mem::replace(&mut g[i], to)
                } else {
                    let from = g.remove(i);
                    if to_vertical {
                        guides.vertical.push(to)
                    } else {
                        guides.horizontal.push(to)
                    }
                    from
                };
                // The guide takes its colour along; another guide left at the old position keeps it.
                if let Some(rgb) = guides.color(vertical, from) {
                    guides.set_color(to_vertical, to, Some(rgb));
                }
                guides.prune_colors();
            }
            "delete" => {
                let i = index.filter(|i| *i < g.len()).ok_or(EngineError::Other("no such guide".into()))?;
                g.remove(i);
                guides.prune_colors();
            }
            _ => {
                guides.horizontal.clear();
                guides.vertical.clear();
                guides.colors.clear();
            }
        }
        Ok(())
    })?;
    Ok(Value::Null)
}

/// Farthest the ruler zero point may sit from the image, in document pixels.
const MAX_RULER_ORIGIN: f64 = 1.0e7;

/// Move the rulers' zero point (`view.setRulerOrigin`), or put it back at the image's top-left
/// (`view.resetRulerOrigin`, `p` = None). A view change: no history step (#19589), though the
/// document still counts as modified.
fn ruler_origin_cmd(s: &mut Session, p: Option<&Value>) -> Result<Value> {
    let origin = match p {
        None => [0.0, 0.0],
        Some(p) => {
            let axis = |k: &str| {
                p.get(k)
                    .and_then(Value::as_f64)
                    .filter(|v| v.is_finite() && v.abs() <= MAX_RULER_ORIGIN)
                    .ok_or_else(|| EngineError::Other(format!("`{k}` must be a number of pixels within ±{MAX_RULER_ORIGIN}")))
            };
            [axis("x")?, axis("y")?]
        }
    };
    let label = if p.is_some() { "Set Ruler Origin" } else { "Reset Ruler Origin" };
    s.edit_with(label, false, |doc, _| {
        doc.ruler_origin = origin;
        Ok(())
    })?;
    Ok(json!({"x": origin[0], "y": origin[1]}))
}

pub fn specs() -> Vec<CommandSpec> {
    macro_rules! spec {
        ($id:expr, $label:expr, $menu:expr, $sc:expr, $params:expr, $enabled:expr, $run:expr) => {
            CommandSpec { id: $id, label: $label, menu: $menu, shortcut: $sc, params: $params, enabled: $enabled, journal: true, run: $run }
        };
    }
    vec![
        spec!(
            "edit.cut",
            "Cut",
            &["Edit"],
            Some("Cmd+X"),
            r##"{"target":"mask|filterMask|quickMask"|{"color":i}|{"colors":[i,…]}|{"channel":i}?=Channels panel target,"layer":id|name?=active (colour targets only),"wholeLayer":bool?=false} (without a selection a layer's pixels are cut only with wholeLayer, which a selection still limits; a targeted mask, Quick Mask, colour or alpha channel cuts that channel only; a colour set cuts its selected components; the Quick Mask needs a selection)"##,
            has_pixels,
            |s, p| {
                if crate::commands::is_mask_target(p) {
                    let id = active_id(s)?;
                    crate::commands::check_all_unlocked(&s.active().ok_or(EngineError::NoDocument)?.doc, id)?;
                    let result = copy_mask(s, crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::FilterMask)?;
                    let bg = s.tools.background;
                    s.edit("Cut Mask", |doc, _| clear_mask(doc, id, bg, p))?;
                    return Ok(result);
                }
                // An alpha channel or the Quick Mask is cut alone, whatever layer is active (#31169).
                if crate::channel_cmds::is_channel_target(p) {
                    return crate::channel_clip::cut_target(s, p);
                }
                // Refuse a locked layer before copying, so a refused Cut leaves the clipboard alone.
                let colors = crate::color_channels::clip_colors(s, p)?;
                // Composite Cut retains Copy's active-layer semantics. A native colour target uses
                // the same resolved destination for both the copied planes and the cleared samples.
                let id = if colors.is_some() { crate::commands::layer_param(s, p)? } else { active_id(s)? };
                crate::commands::check_pixels_unlocked(&s.active().ok_or(EngineError::NoDocument)?.doc, id)?;
                if let Some(colors) = colors {
                    let result = crate::channel_clip::copy_colors(s, p, colors).map_err(crate::channel_clip::cut_refusal)?;
                    let bg = s.tools.background;
                    s.edit("Cut Pixels", |doc, _| {
                        for k in colors.indices() {
                            crate::channel_cmds::cut_color_channel(doc, id, k, bg)?;
                        }
                        Ok(())
                    })?;
                    return Ok(result);
                }
                // A targeted colour channel cuts that channel only (#2698).
                if let Some(k) = crate::channel_clip::paste_color_target(s, p) {
                    return crate::channel_clip::cut(s, id, k);
                }
                let r = copy_now(s)?;
                let bg = s.tools.background;
                s.edit("Cut Pixels", |doc, _| {
                    clear_selected(doc, id, bg)?;
                    doc.selection = None;
                    Ok(())
                })?;
                Ok(r)
            }
        ),
        spec!(
            "edit.copy",
            "Copy",
            &["Edit"],
            Some("Cmd+C"),
            r##"{"target":"mask|filterMask"|{"color":i}|{"colors":[i,…]}?=Channels panel target,"layer":id|name?=active (colour targets only)} (a targeted mask, colour or alpha channel copies that channel as grayscale, but without a selection a layer mask that is targeted and not shown copies the whole layer; a colour set copies its selected components)"##,
            can_copy,
            |s, p| {
                if crate::commands::is_mask_target(p) {
                    return copy_mask(s, crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::FilterMask);
                }
                match crate::channel_clip::copy(s, p)? {
                    Some(r) => Ok(r),
                    None => copy(s, false, "Copy"),
                }
            }
        ),
        spec!("edit.copyMerged", "Copy Merged", &["Edit"], Some("Cmd+Shift+C"), "{}", has_doc, |s, _| copy(s, true, "Copy Merged")),
        spec!(
            "edit.paste",
            "Paste",
            &["Edit"],
            Some("Cmd+V"),
            concat!(
                r#"{"as":"pixels|path|shape|smart"? (explicit mode: active layered document/composite only; SVG canvas is centred, Path/Shape/Smart require retained vector source; Smart embeds the SVG as a smart object layer named "Vector Smart Object"),"center":[x,y]? (finite explicit coordinates within ±10 million; explicit SVG modes default to the active selection, then viewportCenter, then the canvas; ordinary placement also accounts for same-document copies, masks, channels, whole layers, artboards and oversized content),"keepPosition":bool=false (without a selection, center or viewportCenter, content copied in the same document keeps its original position when it fits),"viewportCenter":[x,y]? (fallback view center if there is no selection placement),"clampToCanvas":bool=true (legacy mode only; keep the paste on the canvas, or at its top-left when larger),"#,
                paste_target!(),
                "}"
            ),
            has_clip,
            |s, p| paste(s, p, false)
        ),
        spec!(
            "file.newFromClipboard",
            "New from Clipboard",
            &["File"],
            None,
            "{} (a new document the size of the clipboard image, holding it as one layer)",
            has_clip_only,
            |s, _| new_from_clipboard(s)
        ),
        spec!(
            "edit.pasteSpecial.pasteInPlace",
            "Paste in Place",
            &["Edit", "Paste Special"],
            Some("Cmd+Shift+V"),
            concat!("{", paste_target!(), "}"),
            has_clip,
            |s, p| paste(s, p, true)
        ),
        spec!(
            "layer.new.layerViaCopy",
            "Layer Via Copy",
            &["Layer", "New"],
            Some("Cmd+J"),
            r##"{"pixels":bool?} (with a selection a shape layer is copied whole; "pixels":true copies its selected pixels)"##,
            layer_new_mode_enabled,
            |s, p| layer_via(s, false, p.get("pixels").and_then(Value::as_bool).unwrap_or(false))
        ),
        spec!("layer.new.layerViaCut", "Layer Via Cut", &["Layer", "New"], Some("Cmd+Shift+J"), "{}", can_layer_via_cut, |s, _| layer_via(s, true, false)),
        spec!("layer.mergeVisible", "Merge Visible", &["Layer"], Some("Cmd+Shift+E"), "{}", has_doc, |s, _| merge_visible(s)),
        spec!(
            "image.autoTone",
            "Auto Tone",
            &["Image"],
            Some("Cmd+Shift+L"),
            r##"{"algorithm":"perChannel|darkLight"="perChannel","snapNeutralMidtones":bool=false} (perChannel stretches each channel to its own ends; darkLight is Find Dark & Light Colors, which makes the darkest and the lightest colour neutral; snapNeutralMidtones adjusts only the gammas to bring near-gray midtones toward neutral: only on the composite, not in CMYK or in a Multichannel document made only of inks)"##,
            auto_layer_enabled,
            auto_tone
        ),
        spec!("image.autoContrast", "Auto Contrast", &["Image"], Some("Cmd+Alt+Shift+L"), "{}", auto_layer_enabled, |s, p| auto_adjust(s, "contrast", p)),
        spec!("image.autoColor", "Auto Color", &["Image"], Some("Cmd+Shift+B"), "{}", auto_color_enabled, |s, p| auto_adjust(s, "color", p)),
        spec!("edit.toggleLastState", "Toggle Last State", &["Edit"], Some("Cmd+Alt+Z"), "{}", can_toggle_last_state, |s, _| toggle_last_state(s)),
        spec!("edit.transform.again", "Again", &["Edit", "Transform"], Some("Cmd+Shift+T"), "{}", can_transform_again, |s, _| transform_again(s)),
        spec!(
            "edit.transform.againCopy",
            "Transform Again on a Copy",
            &[],
            Some("Cmd+Alt+Shift+T"),
            "{} (duplicates the active layer and repeats the last transform on the copy: step and repeat)",
            has_doc,
            |s, _| transform_again_copy(s)
        ),
        spec!(
            "view.newGuide",
            "New Guide…",
            &["View"],
            None,
            r##"{"orientation":"horizontal|vertical","position":px or "<number><unit>","color":"lightBlue|lightRed|green|mediumBlue|yellow|magenta|cyan|lightGray|black" or "#rrggbb"?} (units px, in, cm, mm, pt, pc or %; % is of the width for a vertical guide, the height for a horizontal one; without a color the guide uses the guide colour in Preferences)"##,
            has_doc,
            |s, p| guide_cmd(s, p, "new")
        ),
        spec!(
            "view.moveGuide",
            "Move Guide",
            &[],
            None,
            r##"{"orientation":"horizontal|vertical","index":n,"position":px or "<number><unit>","toOrientation":"horizontal|vertical"?} (units as for view.newGuide; toOrientation turns the guide, its position then on the new axis)"##,
            has_doc,
            |s, p| guide_cmd(s, p, "move")
        ),
        spec!(
            "view.editGuide",
            "Edit Guide",
            &[],
            None,
            r##"{"orientation":"horizontal|vertical","index":n,"newOrientation":"horizontal|vertical"?,"position":px or "<number><unit>"?,"color":name or "#rrggbb"?} (Edit Selected Guides: units and colours as for view.newGuide; % is of the new orientation's extent; whatever is left out stays as it was)"##,
            has_doc,
            edit_guide
        ),
        spec!(
            "view.deleteGuide",
            "Delete Guide",
            &[],
            None,
            r##"{"orientation":"horizontal|vertical","index":n,"guides":[{"orientation":"horizontal|vertical","index":n}]?,"selected":bool?=false} (guides: delete several in one step, in place of orientation and index; selected: name the step Clear Selected Guides)"##,
            has_doc,
            |s, p| if p.get("guides").is_some_and(|v| !v.is_null()) { delete_guides(s, p) } else { guide_cmd(s, p, "delete") }
        ),
        spec!("view.clearGuides", "Clear Guides", &["View"], None, "{}", crate::guide_layout::has_guide, |s, p| guide_cmd(s, p, "clear")),
        spec!(
            "view.setRulerOrigin",
            "Set Ruler Origin",
            &[],
            None,
            r##"{"x":px,"y":px} (the rulers' zero point in document pixels; the rulers and Info panel measure from it)"##,
            has_doc,
            |s, p| ruler_origin_cmd(s, Some(p))
        ),
        spec!("view.resetRulerOrigin", "Reset Ruler Origin", &[], None, "{} (zero point back at the image's top-left)", has_doc, |s, _| ruler_origin_cmd(
            s, None
        )),
    ]
}

#[cfg(test)]
#[path = "edit_copy_whole_pixel_layer_tests.rs"]
mod edit_copy_whole_pixel_layer_tests;

#[cfg(test)]
#[path = "edit_paste_history_name_tests.rs"]
mod edit_paste_history_name_tests;

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "edit_cut_clear_enabled_tests.rs"]
mod edit_cut_clear_enabled_tests;

#[cfg(test)]
#[path = "edit_cut_selection_tests.rs"]
mod edit_cut_selection_tests;

#[cfg(test)]
#[path = "edit_cut_channel_tests.rs"]
mod edit_cut_channel_tests;

#[cfg(test)]
#[path = "flatten_history_match_tests.rs"]
mod flatten_history_match_tests;

#[cfg(test)]
#[path = "edit_paste_in_place_canvas_size_tests.rs"]
mod edit_paste_in_place_canvas_size_tests;

#[cfg(test)]
#[path = "layer_via_copy_locked_tests.rs"]
mod layer_via_copy_locked_tests;

#[cfg(test)]
#[path = "shape_layer_via_copy_tests.rs"]
mod shape_layer_via_copy_tests;

#[cfg(test)]
#[path = "layer_via_cut_locked_group_tests.rs"]
mod layer_via_cut_locked_group_tests;

#[cfg(test)]
#[path = "auto_dark_light_command_tests.rs"]
mod auto_dark_light_command_tests;

#[cfg(test)]
#[path = "transform_again_background_among_tests.rs"]
mod transform_again_background_among_tests;

#[cfg(test)]
#[path = "transform_again_needs_prior_tests.rs"]
mod transform_again_needs_prior_tests;

#[cfg(test)]
#[path = "transform_again_after_presets_tests.rs"]
mod transform_again_after_presets_tests;

#[cfg(test)]
#[path = "merge_visible_single_tests.rs"]
mod merge_visible_single_tests;

#[cfg(test)]
#[path = "merge_visible_name_tests.rs"]
mod merge_visible_name_tests;

#[cfg(test)]
#[path = "image_auto_channel_target_tests.rs"]
mod image_auto_channel_target_tests;

#[cfg(test)]
#[path = "image_auto_cmyk_tests.rs"]
mod image_auto_cmyk_tests;
#[cfg(test)]
#[path = "image_auto_multichannel_tests.rs"]
mod image_auto_multichannel_tests;

#[cfg(test)]
#[path = "image_auto_smart_object_tests.rs"]
mod image_auto_smart_object_tests;

#[cfg(test)]
#[path = "image_auto_enabled_tests.rs"]
mod image_auto_enabled_tests;

#[cfg(test)]
#[path = "transform_again_percent_tests.rs"]
mod transform_again_percent_tests;

#[cfg(test)]
#[path = "layer_new_special_modes_tests.rs"]
mod layer_new_special_modes_tests;

#[cfg(test)]
#[path = "edit_paste_special_history_tests.rs"]
mod edit_paste_special_history_tests;

#[cfg(test)]
#[path = "layer_via_copy_history_tests.rs"]
mod layer_via_copy_history_tests;

#[cfg(test)]
#[path = "layer_via_appearance_tests.rs"]
mod layer_via_appearance_tests;

#[cfg(test)]
#[path = "layer_via_cut_multi_tests.rs"]
mod layer_via_cut_multi_tests;

#[cfg(test)]
#[path = "layer_via_copy_multi_selection_tests.rs"]
mod layer_via_copy_multi_selection_tests;

use std::sync::atomic::{AtomicBool, Ordering};

use photocraft_doc::LayerId;

use super::composite::{composite_layer_effects_with, composite_stack_at, composite_stack_at_with};
use super::content::{RENDER_TILE, empty_in};
use super::ctx::{Ctx, Found, HazeByLayer, RenderVectorMasks, prepare_effects_with, prepare_tones};
use super::prefix::Prepared;
use super::{
    Buffer, BufferAlloc, Document, FallibleBufferAlloc, InfallibleBufferAlloc, Layer, LayerContent, PrefixCache, Rect, Surface, adjust, advanced, cmyk,
    multichannel, native, native_lab, pattern, psblend,
};

/// Every layer the compositor draws, groups before their children: hidden layers and everything
/// inside hidden groups are left out.
pub(crate) fn visible_layers(layers: &[Layer]) -> Vec<&Layer> {
    fn rec<'a>(layers: &'a [Layer], out: &mut Vec<&'a Layer>) {
        for l in layers.iter().filter(|l| l.visible) {
            out.push(l);
            if let Some(children) = l.children() {
                rec(children, out);
            }
        }
    }
    let mut out = Vec::new();
    rec(layers, &mut out);
    out
}

/// Composite the whole document over `rect`, in parallel 256² tiles on
/// native targets (one after another on wasm and with [`super::set_multithreaded`] off).
pub fn render(doc: &Document, rect: Rect) -> Buffer {
    render_tiled(doc, rect, RENDER_TILE)
}

/// Render a single isolated Inner Bevel pass to bake into a clipped pixel layer. The temporary
/// document holds the source layer with only the pass to bake, at Normal blend and full effect
/// opacity. The output alpha measures coverage within the source shape. For a Dissolve layer,
/// pass its intended opacity so rounding the stored alpha preserves the live threshold.
pub fn render_inner_bevel_layer(doc: &Document, layer: LayerId, rect: Rect, dissolve_opacity: Option<f32>) -> Buffer {
    let Some(layer) = doc.layer(layer) else { return Buffer::transparent(Rect::EMPTY) };
    // Use the live bevel's effect source. A mask that hides the finished effect applies through
    // the clipping base, so it does not enter the baked coverage.
    let layer = advanced::effects_source(layer);
    let patterns = pattern::PreparedPatterns::new(&doc.patterns, pattern::PREPARED_PATTERN_BYTES).in_doc(doc);
    let cx = Ctx { inner_bevel_layer: Some(&layer), ..Ctx::for_doc(doc, &patterns) };
    let mut buf = render_tiled_with(doc, rect, RENDER_TILE, &cx);
    let alpha_levels = match doc.depth {
        photocraft_color::SampleType::U8 => Some(255.0),
        photocraft_color::SampleType::U16 => Some(65535.0),
        photocraft_color::SampleType::F32 => None,
    };
    if let (Some(opacity), Some(levels)) = (dissolve_opacity, alpha_levels) {
        let rect = buf.rect;
        let width = rect.width().max(1) as usize;
        for (i, p) in buf.px.iter_mut().enumerate() {
            let alpha = p[3];
            if alpha <= 0.0 || alpha >= 1.0 {
                continue;
            }
            let rounded = (alpha * levels + 0.5).floor();
            let noise = super::dissolve_noise(rect.x0 + (i % width) as i32, rect.y0 + (i / width) as i32);
            let selected = noise < alpha * opacity;
            if selected != (noise < (rounded / levels) * opacity) {
                // Move one stored level when nearest rounding would flip this pixel's Dissolve.
                let step = if selected { 1.0 } else { -1.0 };
                p[3] = (rounded + step) / levels;
            }
        }
    }
    buf
}

/// Most pixels one [`render`] call will produce (2^30, a 16 GiB buffer; 32768² px). Larger rects
/// (a hostile canvas size is up to 300000 px a side) return an empty buffer instead of aborting
/// on allocation; callers wanting more render in pieces.
pub const MAX_RENDER_PIXELS: u64 = 1 << 30;

/// [`render`] with an explicit tile size (tests check tile independence).
pub fn render_tiled(doc: &Document, rect: Rect, tile: i32) -> Buffer {
    let patterns = pattern::PreparedPatterns::new(&doc.patterns, pattern::PREPARED_PATTERN_BYTES).in_doc(doc);
    let cx = Ctx::for_doc(doc, &patterns);
    render_tiled_with(doc, rect, tile, &cx)
}

/// Render a temporary RGB transform preview containing raster proxies of plain groups. Their
/// gradient strokes span `canvas`, the original document's canvas in work pixels, while all
/// other layout and compositing still use `doc`.
pub fn render_with_proxy_group_strokes(doc: &Document, rect: Rect, groups: &[photocraft_doc::LayerId], canvas: Rect) -> Buffer {
    let patterns = pattern::PreparedPatterns::new(&doc.patterns, pattern::PREPARED_PATTERN_BYTES).in_doc(doc);
    let cx = Ctx { proxy_group_stroke_frame: Some((groups, canvas)), ..Ctx::for_doc(doc, &patterns) };
    render_tiled_with(doc, rect, RENDER_TILE, &cx)
}

pub(crate) fn render_tiled_with(doc: &Document, rect: Rect, tile: i32, cx: &Ctx) -> Buffer {
    match render_tiled_with_alloc(doc, rect, tile, cx, None, &InfallibleBufferAlloc) {
        Ok(buffer) => buffer,
        Err(never) => match never {},
    }
}

/// [`render`] through a [`PrefixCache`]: the tiles resume from the composite of the lowest root
/// layers the cache holds for them, unchanged since its last render, and keep it for the next.
/// The pixels are the ones [`render`] gives.
pub fn render_cached(doc: &Document, rect: Rect, cache: &PrefixCache) -> Buffer {
    let patterns = pattern::PreparedPatterns::new(&doc.patterns, pattern::PREPARED_PATTERN_BYTES).in_doc(doc);
    let cx = Ctx::for_doc(doc, &patterns);
    match render_tiled_with_alloc(doc, rect, RENDER_TILE, &cx, Some(cache), &InfallibleBufferAlloc) {
        Ok(buffer) => buffer,
        Err(never) => match never {},
    }
}

/// [`render`] (with `cache`, [`render_cached`]) that gives up (`None`) soon after `stop` is set, in
/// the middle of a tile too: for a redraw that may be replaced while it runs.
pub fn render_until(doc: &Document, rect: Rect, cache: Option<&PrefixCache>, stop: &AtomicBool) -> Option<Buffer> {
    let patterns = pattern::PreparedPatterns::new(&doc.patterns, pattern::PREPARED_PATTERN_BYTES).in_doc(doc);
    let cx = Ctx::for_doc(doc, &patterns);
    render_tiled_with_alloc(doc, rect, RENDER_TILE, &cx, cache, &StoppableBufferAlloc(stop)).ok()
}

/// [`InfallibleBufferAlloc`] that fails once its flag is set: every tile takes several buffers.
struct StoppableBufferAlloc<'a>(&'a AtomicBool);

/// The render was told to stop.
struct Stopped;

impl BufferAlloc for StoppableBufferAlloc<'_> {
    type Error = Stopped;
    fn check(&self) -> Result<(), Stopped> {
        if self.0.load(Ordering::Relaxed) { Err(Stopped) } else { Ok(()) }
    }
    fn filled(&self, rect: Rect, color: [f32; 4]) -> Result<Buffer, Stopped> {
        self.check()?;
        Ok(Buffer::filled(rect, color))
    }
    fn clone(&self, buffer: &Buffer) -> Result<Buffer, Stopped> {
        self.check()?;
        Ok(buffer.clone())
    }
    fn scalar_filled(&self, rect: Rect, value: f32) -> Result<Vec<f32>, Stopped> {
        self.check()?;
        Ok(photocraft_raster::scratch::take(rect.width() as usize * rect.height() as usize, value))
    }
}

/// Largest margin [`spatial_margin`] gives a tile: a tile of 256² px then renders at most
/// 1280² px. Deeper stacks of spatial adjustments can seam where their reaches add up past it.
pub const MAX_SPATIAL_MARGIN: i32 = 512;

/// The margin every tile of `doc` is rendered with so that its spatial adjustment layers
/// ([`adjust::spatial_reach`], e.g. Clarity and Dehaze) see the pixels around the tile: the sum
/// of the reaches of the visible ones (stacked, each reads what the one below made), capped at
/// [`MAX_SPATIAL_MARGIN`]. 0 for a document without any.
pub fn spatial_margin(doc: &Document) -> i32 {
    spatial_margin_in(&doc.layers)
}

/// [`spatial_margin`] of a layer list (a document's root layers).
pub fn spatial_margin_in(layers: &[Layer]) -> i32 {
    summed(layers, adjust::tile_reach).min(MAX_SPATIAL_MARGIN)
}

/// The summed reach of the visible spatial adjustment layers of a layer list (a document's root
/// layers), not capped at [`MAX_SPATIAL_MARGIN`]: how far past an edit below such layers the
/// composite can change, for the damage a repaint must cover. Past [`MAX_SPATIAL_MARGIN`] a
/// tile's result can still change that far, since the pixels its margin holds changed. With a
/// layer that reads the whole image, [`adjust::WHOLE_IMAGE_REACH`].
pub fn spatial_reach_in(layers: &[Layer]) -> i32 {
    summed(layers, adjust::spatial_reach).min(adjust::WHOLE_IMAGE_REACH)
}

/// [`spatial_reach_in`] of the layers a change to layer `id` passes through: those above it, in its
/// group and around that. A change to a layer's own pixels or mask leaves what the layers beneath
/// it, and the layer itself, read as it was. `None` when `id` is not in `layers`.
pub fn spatial_reach_above(layers: &[Layer], id: LayerId) -> Option<i32> {
    layers.iter().enumerate().find_map(|(i, l)| {
        let inside = if l.id == id { 0 } else { spatial_reach_above(l.children()?, id)? };
        Some(inside.saturating_add(spatial_reach_in(layers.get(i + 1..).unwrap_or_default())))
    })
}

fn summed(layers: &[Layer], reach: fn(&photocraft_doc::Adjustment) -> i32) -> i32 {
    visible_layers(layers)
        .iter()
        .filter_map(|l| match &l.content {
            LayerContent::Adjustment(a) => Some(reach(a)),
            _ => None,
        })
        .fold(0i32, i32::saturating_add)
}

/// The area a tile `t` is rendered over with `margin`: `t` grown by it, cut where `limit` ends.
/// `limit` is the canvas together with the whole rect being rendered (not the tile), so the
/// result at a pixel is the same whichever way the rect is cut into tiles.
fn margin_area(limit: Rect, t: Rect, margin: i32) -> Rect {
    if margin <= 0 || t.is_empty() {
        return t;
    }
    t.inflate(margin).intersect(&limit)
}

/// The haze colours of the last render that had to find them ([`prepare_haze`]), with what they
/// were found from. A redraw of another tile of the same document, or after an edit above the
/// Dehaze layers, reuses them.
struct HazeMemo {
    /// The document cut to [`haze_key`]: the root layers up to the topmost Dehaze layer.
    key: Document,
    limit: Rect,
    mode: photocraft_color::ColorMode,
    /// [`Ctx::proxy_group_stroke_frame`]: it moves the colours of those strokes.
    stroke_frame: Option<(Vec<LayerId>, Rect)>,
    /// [`photocraft_raster::spill::read_error_generation`]: a scratch tile that failed or
    /// recovered since reads other pixels, although the document compares equal.
    scratch: u64,
    colours: HazeByLayer,
}
static HAZE_MEMO: std::sync::Mutex<Option<HazeMemo>> = std::sync::Mutex::new(None);
/// How often a document was forgotten ([`forget_haze`]) or a remembered value dropped
/// ([`retain_haze`]); read and changed under the lock of [`HAZE_MEMO`]. A render that was finding
/// its colours meanwhile doesn't keep them: its document may be the closed one. A [`retain_haze`]
/// that drops nothing doesn't count, so the per-pass prune leaves the renders of open documents be.
static HAZE_CLEARED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Drops the remembered haze colours (and the document copy that goes with them) when they are
/// of document `doc`, closed or replaced. A render of `doc` that is finding its colours now
/// doesn't keep them either.
pub fn forget_haze(doc: photocraft_doc::DocId) {
    let mut memo = HAZE_MEMO.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    HAZE_CLEARED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if memo.as_ref().is_some_and(|m| m.key.id == doc) {
        *memo = None;
    }
}

/// Drops the remembered haze colours unless they are of a document `keep` accepts (the open ones).
pub fn retain_haze(keep: impl FnOnce(photocraft_doc::DocId) -> bool) {
    let mut memo = HAZE_MEMO.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if memo.as_ref().is_some_and(|m| !keep(m.key.id)) {
        HAZE_CLEARED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        *memo = None;
    }
}

/// What a haze colour depends on in `doc`: the document with its root layers cut after the
/// topmost one that holds a Dehaze layer and the layers clipped to it (a group with one renders
/// isolated, which changes what an adjustment inside it reads). A layer's haze colour is found
/// from its input, which only the layers below it make, so an edit above that cut leaves the
/// key, and the colours, as they were. So do the topmost Dehaze layer's own sliders and masks (a
/// stroke of the Adjustment Brush paints one), and what
/// never reaches a composite (as in `PrefixCache::prepare`).
fn haze_key(doc: &Document) -> (Document, Option<LayerId>) {
    let top = doc.layers.iter().rposition(|l| l.visible && !whole_image_layers(std::slice::from_ref(l)).is_empty());
    let n = top.map_or(0, |i| i + 1 + doc.layers.iter().skip(i + 1).take_while(|l| l.clipped).count());
    let mut key = doc.clone();
    key.layers.truncate(n);
    let topmost = settle_topmost(&mut key.layers);
    key.selection = None;
    key.guides = Default::default();
    key.paths = Vec::new();
    key.notes = Vec::new();
    key.measurement = Default::default();
    key.name = String::new();
    (key, topmost)
}

/// Sets the topmost visible Dehaze or Light layer of `layers` to fixed sliders without masks; its
/// id, if there is one.
fn settle_topmost(layers: &mut [Layer]) -> Option<LayerId> {
    layers.iter_mut().rev().filter(|l| l.visible).find_map(|l| match &mut l.content {
        LayerContent::Adjustment(a) if adjust::whole_image(a) => {
            use photocraft_doc::Adjustment;
            *a = match a {
                Adjustment::Light { .. } => Adjustment::Light { exposure: 0.0, contrast: 1.0, highlights: 0.0, shadows: 0.0, whites: 0.0, blacks: 0.0 },
                _ => Adjustment::ClarityDehaze { clarity: 0.0, dehaze: 1.0 },
            };
            l.mask = None;
            l.vector_mask = None;
            Some(l.id)
        }
        LayerContent::Group(g) => settle_topmost(&mut g.children),
        _ => None,
    })
}

/// The visible layers whose adjustment reads the whole image.
fn whole_image_layers(layers: &[Layer]) -> Vec<LayerId> {
    visible_layers(layers).into_iter().filter(|l| matches!(&l.content, LayerContent::Adjustment(a) if adjust::whole_image(a))).map(|l| l.id).collect()
}

/// Most pixels the render that finds the haze colours composites (256 MiB of `f32` RGBA): past it
/// they are found on a proxy of the document, so a huge canvas costs neither the memory nor
/// the time of a full-size composite. Every tile and band still uses the same colours.
const HAZE_PIXELS: u64 = 16 << 20;

/// The whole factor that brings `limit` down to [`HAZE_PIXELS`]; 1 when it fits.
fn haze_factor(limit: Rect) -> u32 {
    let area = u64::from(limit.width()) * u64::from(limit.height());
    let k = area.div_ceil(HAZE_PIXELS).isqrt();
    // The root is rounded down, and each side rounds up when divided.
    if area <= HAZE_PIXELS { 1 } else { u32::try_from(k + 1).unwrap_or(u32::MAX) }
}

/// The haze colours of `doc`'s Dehaze layers, from one render of `limit` in `cx`'s modes: each
/// layer there sees its whole input. `stroke_frame` is `cx`'s, in `doc`'s pixels. Without the
/// layers the render never reached (hidden by a mask, say).
fn found_haze<'a, A: BufferAlloc>(
    doc: &'a Document,
    limit: Rect,
    cx: &Ctx,
    stroke_frame: Option<super::ctx::ProxyStrokeFrame<'a>>,
    patterns: &'a pattern::PreparedPatterns<'a>,
    alloc: &A,
) -> Result<HazeByLayer, A::Error> {
    let recorder = Ctx {
        haze: super::ctx::HazeColours::recording(),
        mode: cx.mode,
        transfer: cx.transfer,
        curve_levels: cx.curve_levels,
        doc: cx.doc.map(|_| doc),
        proxy_group_stroke_frame: stroke_frame,
        ..Ctx::for_doc(doc, patterns)
    };
    recorder.set_fx_clip(limit);
    render_tile(doc, limit, 0, limit, &recorder, None, alloc)?;
    Ok(recorder.haze.colours.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner).unwrap_or_default())
}

/// [`found_haze`] of `doc` reduced by `k`, with a colour for every layer of `wanted`. The
/// reduction can drop all of a thin mask, and with it a layer that the full-size render does
/// reach: such a layer is looked for again with the masks on it and on its groups taken off.
fn found_haze_reduced<A: BufferAlloc>(doc: &Document, k: u32, limit: Rect, wanted: &[LayerId], cx: &Ctx, alloc: &A) -> Result<HazeByLayer, A::Error> {
    let s = i32::try_from(k).unwrap_or(i32::MAX);
    let up = |v: i32| v.div_euclid(s) + i32::from(v.rem_euclid(s) != 0);
    let reduce = |r: Rect| Rect::new(r.x0.div_euclid(s), r.y0.div_euclid(s), up(r.x1), up(r.y1));
    let area = reduce(limit);
    let stroke_frame = cx.proxy_group_stroke_frame.map(|(ids, canvas)| (ids, reduce(canvas)));
    let find = |small: &Document| {
        let patterns = pattern::PreparedPatterns::new(&small.patterns, pattern::PREPARED_PATTERN_BYTES).in_doc(small);
        found_haze(small, area, cx, stroke_frame, &patterns, alloc)
    };
    let mut small = super::proxy::proxy_document(doc, k);
    scale_vector_masks(&mut small.layers, 1.0 / f64::from(k));
    let mut colours = find(&small)?;
    let missing: Vec<LayerId> = wanted.iter().copied().filter(|id| !colours.contains_key(&(*id, 0))).collect();
    if !missing.is_empty() {
        unmask(&mut small.layers, &missing);
        let more = find(&small)?;
        // Still not reached (its group's few pixels are gone too, say): white, so that every tile
        // at least uses the same colour.
        colours.extend(missing.iter().map(|id| ((*id, 0), Found::Haze([1.0; 3]))));
        colours.extend(more.into_iter().filter(|((id, _), _)| missing.contains(id)));
    }
    // A Light layer's image was measured on the reduced document: its cells stand for `limit`.
    Ok(colours
        .into_iter()
        .map(|(key, found)| match found {
            Found::Light(image) => (key, Found::Light(image.of_larger(limit))),
            haze @ Found::Haze(_) => (key, haze),
        })
        .collect())
}

/// Scales the vector masks a proxy leaves in document coordinates (it moves a frame's itself).
fn scale_vector_masks<'a>(layers: impl IntoIterator<Item = &'a mut Layer>, s: f64) {
    for l in layers {
        if l.frame.is_none()
            && let Some(m) = &mut l.vector_mask
        {
            m.path = m.path.transform(&photocraft_geom::Affine::scale(s));
            m.feather *= s as f32;
        }
        if let LayerContent::Group(g) = &mut l.content {
            scale_vector_masks(&mut g.children, s);
        }
    }
}

/// Takes the masks off the layers `ids` and the groups around them; whether `layers` holds any.
fn unmask<'a>(layers: impl IntoIterator<Item = &'a mut Layer>, ids: &[LayerId]) -> bool {
    let mut any = false;
    for l in layers {
        let inside = if let LayerContent::Group(g) = &mut l.content { unmask(&mut g.children, ids) } else { false };
        if inside || ids.contains(&l.id) {
            l.mask = None;
            l.vector_mask = None;
            any = true;
        }
    }
    any
}

/// Finds the haze colour of every Dehaze layer of `doc` over `limit` (the canvas: pixels outside
/// it, which a render past the canvas also draws, don't count) into `cx`: the brightest colour of each layer's whole
/// input, the same for every tile and band. One render of all of `limit` finds them
/// ([`found_haze`]), reduced past [`HAZE_PIXELS`]; the last such result is kept for the next
/// render of the same document and area.
fn prepare_haze<A: BufferAlloc>(doc: &Document, limit: Rect, cx: &Ctx, alloc: &A) -> Result<(), A::Error> {
    use photocraft_raster::spill;
    let wanted = whole_image_layers(&doc.layers);
    if wanted.is_empty() || cx.haze.prepared() {
        return Ok(());
    }
    let (key, topmost) = haze_key(doc);
    let scratch = spill::read_error_generation();
    let cleared = || HAZE_CLEARED.load(std::sync::atomic::Ordering::Relaxed);
    let (remembered, cleared_before) = {
        let memo = HAZE_MEMO.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let found = memo
            .as_ref()
            .filter(|m| {
                let framed = m.stroke_frame.as_ref().map(|(ids, canvas)| (ids.as_slice(), *canvas));
                m.scratch == scratch && m.limit == limit && m.mode == cx.mode && framed == cx.proxy_group_stroke_frame && m.key == key
            })
            .map(|m| m.colours.clone());
        (found, cleared())
    };
    let colours = match remembered {
        Some(colours) => colours,
        None => {
            let k = haze_factor(limit);
            let mut colours = if k == 1 {
                found_haze(doc, limit, cx, cx.proxy_group_stroke_frame, cx.patterns, alloc)?
            } else {
                found_haze_reduced(doc, k, limit, &wanted, cx, alloc)?
            };
            // The key leaves out the topmost layer's masks, so what is kept with it must hold that
            // layer even while they hide it all (the Adjustment Brush's before its first dab).
            if let Some(top) = topmost.filter(|id| !colours.contains_key(&(*id, 0))) {
                let mut shown = doc.clone();
                unmask(&mut shown.layers, &[top]);
                colours.extend(found_haze(&shown, limit, cx, cx.proxy_group_stroke_frame, cx.patterns, alloc)?.into_iter().filter(|((id, _), _)| *id == top));
            }
            // Not kept when a scratch tile was unreadable: the colours may be of its placeholder.
            if !spill::any_failed() && spill::read_error_generation() == scratch {
                let stroke_frame = cx.proxy_group_stroke_frame.map(|(ids, canvas)| (ids.to_vec(), canvas));
                let memo = HazeMemo { key, limit, mode: cx.mode, stroke_frame, scratch, colours: colours.clone() };
                let mut kept = HAZE_MEMO.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                if cleared() == cleared_before {
                    *kept = Some(memo);
                }
            }
            colours
        }
    };
    let lights: Vec<_> = visible_layers(&doc.layers)
        .into_iter()
        .filter_map(|l| match &l.content {
            LayerContent::Adjustment(a) => Some((l.id, adjust::light::controls(a)?)),
            _ => None,
        })
        .collect();
    cx.haze.supply(colours, &lights);
    Ok(())
}

/// The pixels of `b` inside `t` (which `b` covers).
fn crop<A: BufferAlloc>(b: &Buffer, t: Rect, alloc: &A) -> Result<Buffer, A::Error> {
    let mut out = alloc.filled(t, [0.0; 4])?;
    let (bw, tw) = (b.rect.width() as usize, t.width() as usize);
    if tw == 0 {
        return Ok(out);
    }
    let x = (t.x0 - b.rect.x0) as usize;
    for (row, dst) in out.px.chunks_exact_mut(tw).enumerate() {
        let start = ((t.y0 - b.rect.y0) as usize + row) * bw + x;
        dst.copy_from_slice(&b.px[start..start + tw]);
    }
    Ok(out)
}

/// Tile `t` of `doc`: its backdrop and the root stack, through `prefix` (the cache and the root
/// layer index this render captures at) when given. With a spatial `margin` the tile is rendered
/// over [`margin_area`] (cut at `limit`) and cut back to `t`; the prefix cache holds tiles without one, so it is
/// not used then.
fn render_tile<A: BufferAlloc>(
    doc: &Document,
    t: Rect,
    margin: i32,
    limit: Rect,
    cx: &Ctx,
    prefix: Option<(&PrefixCache, Prepared)>,
    alloc: &A,
) -> Result<Buffer, A::Error> {
    super::ctx::root_haze_pass(|| render_tile_in_pass(doc, t, margin, limit, cx, prefix, alloc))
}

fn render_tile_in_pass<A: BufferAlloc>(
    doc: &Document,
    t: Rect,
    margin: i32,
    limit: Rect,
    cx: &Ctx,
    prefix: Option<(&PrefixCache, Prepared)>,
    alloc: &A,
) -> Result<Buffer, A::Error> {
    let area = margin_area(limit, t, margin);
    if let Some(layer) = cx.inner_bevel_layer {
        let mut b = alloc.filled(area, [0.0; 4])?;
        if !empty_in(layer, area) {
            composite_layer_effects_with(layer, &[], &mut b, cx, alloc, true)?;
        }
        return if area == t { Ok(b) } else { crop(&b, t, alloc) };
    }
    if area != t {
        let mut b = multichannel::backdrop_with(doc, area, alloc)?;
        composite_stack_at_with(&doc.layers, &mut b, cx, advanced::Scope::ROOT, alloc)?;
        return crop(&b, t, alloc);
    }
    let Some((cache, p)) = prefix else {
        let mut b = multichannel::backdrop_with(doc, t, alloc)?;
        // Never skip layers while measuring a whole-image adjustment's input or projecting
        // source colours. Cached draws below still build the lower stack for later edits.
        if !cx.haze.record
            && alloc.render_mode().is_none()
            && cx.mode == doc.mode
            && eight_bit_rgb(doc)
            && let [_, .., top] = &doc.layers[..]
            && let Some(photo) = plain_photo(top)
            && photo.has_tiles_in(t)
            && photo.rgba(t.x0, t.y0)[3] == 1.0
        {
            // Read directly into the fresh backdrop. The first pixel rules out many partial
            // tiles cheaply, but every pixel has to cover its backdrop for Normal to replace it.
            photo.read_rgba_into(t, &mut b.px);
            if b.px.iter().all(|p| p[3] == 1.0) {
                return Ok(b);
            }
            b.px.fill([0.0; 4]);
        }
        composite_stack_at_with(&doc.layers, &mut b, cx, advanced::Scope::ROOT, alloc)?;
        return Ok(b);
    };
    // The highest composite cached for the tile: the root stack below `from` is unchanged.
    let at = p.at;
    let (mut b, from) = match cache.lookup(t, p) {
        Some((from, buf)) if from <= doc.layers.len() => (alloc.clone(&buf)?, from),
        _ => (multichannel::backdrop_with(doc, t, alloc)?, 0),
    };
    if from < at {
        composite_stack_at_with(&doc.layers[from..at], &mut b, cx, advanced::Scope::ROOT, alloc)?;
        if on_grid(doc, t) {
            cache.store(t, p, &b);
        }
    }
    composite_stack_at_with(&doc.layers[from.max(at)..], &mut b, cx, advanced::Scope::ROOT, alloc)?;
    Ok(b)
}

/// A plain opaque photo on top of a print layout hides all the work beneath it (#9791).
/// The caller still checks the actual pixels for transparency.
fn plain_photo(layer: &Layer) -> Option<&Surface> {
    let LayerContent::Raster(s) = &layer.content else { return None };
    (layer.visible
        && !layer.clipped
        && layer.blend == photocraft_color::BlendMode::Normal
        && layer.opacity == 1.0
        && layer.fill_opacity == 1.0
        && layer.mask.is_none()
        && layer.vector_mask.is_none()
        && layer.frame.is_none()
        && layer.video.is_none()
        && !super::effects::has_effects(layer)
        && layer.excluded_channels == 0
        && layer.blend_if.is_default()
        && layer.advanced.is_default()
        && s.format() == photocraft_color::PixelFormat::RGBA8)
        .then_some(s)
}

/// Whether `t` is a whole tile of the [`RENDER_TILE`] grid, cut at the document's edge: the
/// tiles a full refresh or a background redraw block draws. Others (a brush stroke's damage)
/// would never hit again, and only fill the cache.
fn on_grid(doc: &Document, t: Rect) -> bool {
    let (w, h) = (doc.size.width as i32, doc.size.height as i32);
    let edge = |v: i32, end: i32| v.rem_euclid(RENDER_TILE) == 0 || v == end;
    t.x0.rem_euclid(RENDER_TILE) == 0 && t.y0.rem_euclid(RENDER_TILE) == 0 && edge(t.x1, w) && edge(t.y1, h)
}

/// The tiles a render of `rect` draws, row by row.
fn tile_rects(rect: Rect, tile: i32) -> Vec<Rect> {
    let mut out = Vec::new();
    let mut y = rect.y0;
    while y < rect.y1 {
        let y1 = y.saturating_add(tile).min(rect.y1);
        let mut x = rect.x0;
        while x < rect.x1 {
            let x1 = x.saturating_add(tile).min(rect.x1);
            out.push(Rect::new(x, y, x1, y1));
            x = x1;
        }
        y = y1;
    }
    out
}

pub(crate) fn render_tiled_with_alloc<A: BufferAlloc + Sync>(
    doc: &Document,
    rect: Rect,
    tile: i32,
    cx: &Ctx,
    cache: Option<&PrefixCache>,
    alloc: &A,
) -> Result<Buffer, A::Error> {
    render_tiled_within(doc, rect, rect, tile, cx, cache, alloc)
}

/// [`render_tiled_with_alloc`] of `rect`, a piece of the `whole` rect being rendered (a band of
/// it): the spatial margins are cut at the canvas together with `whole`, not with the piece, so
/// the pixels do not depend on how `whole` is cut into pieces.
fn render_tiled_within<A: BufferAlloc + Sync>(
    doc: &Document,
    rect: Rect,
    whole: Rect,
    tile: i32,
    cx: &Ctx,
    cache: Option<&PrefixCache>,
    alloc: &A,
) -> Result<Buffer, A::Error> {
    let tile = tile.max(1);
    // Lab documents mix Normal blending in CIELAB, as Photoshop does (psblend::LAB_MIX); 32-bit
    // documents don't clip Add / Divide or Hue / Saturation / Color / Luminosity at 1 (psblend::HDR).
    let lab = cx.mode == photocraft_color::ColorMode::Lab;
    let hdr = doc.depth == photocraft_color::SampleType::F32;
    let eight_bit = eight_bit_rgb(doc);
    // CMYK layers are read through the document's own CMYK profile (thread-local scope).
    let cmyk = if cx.mode == doc.mode { cmyk_space(doc) } else { None };
    let cmyk = cmyk.as_ref();
    if rect.is_empty() {
        return alloc.filled(rect, [0.0; 4]);
    }
    // Refuse rects too large to hold: an empty buffer, not an allocation failure.
    if u64::from(rect.width()) * u64::from(rect.height()) > MAX_RENDER_PIXELS {
        return alloc.filled(Rect::EMPTY, [0.0; 4]);
    }
    // A CMYK stack with adjustment layers the inks carry exactly composites on the inks.
    if cx.mode == doc.mode
        && let Some(buf) = native::render_cmyk_with(doc, rect, tile, alloc)?
    {
        return Ok(buf);
    }
    // A Lab stack with adjustment layers that work on L, a and b composites on its stored values.
    if cx.mode == doc.mode
        && let Some(buf) = native_lab::render_lab_with(doc, rect, tile, alloc)?
    {
        return Ok(buf);
    }
    // Spatial adjustment layers need every tile rendered with a margin (see `render_tile`); the
    // effect maps then cover the margins too.
    let margin = spatial_margin(doc);
    let limit = doc.bounds().union(&whole);
    // An RGB prefix has already lost the original ink channels. Reuse the tile scheduler,
    // but composite the whole stack on inks before converting to display RGB. (No spatial
    // adjustment composites on inks, so there is no margin then.)
    let inks = cx.mode == doc.mode && cmyk::blends_on_inks(doc);
    // What they read from the whole image is found once, before any tile.
    photocraft_color::convert::with_cmyk_space(cmyk, || in_blend_space(lab, hdr, eight_bit, || prepare_haze(doc, doc.bounds(), cx, alloc)))?;
    let area = margin_area(limit, rect, margin);
    cx.set_fx_clip(area);
    // The prefix cache holds tiles without a margin, so it sits out such a render (and every
    // layer's effect maps are prepared below, not only those above a cached composite).
    // A filter layer at the top level reads the root layers beneath it past each tile, so it
    // recomposites them; resuming from a cached composite would leave the cached ones out.
    let prefix = cache.filter(|_| !inks && margin == 0).and_then(|c| c.prepare(doc).map(|p| (c, p))).filter(|_| !super::filter_layer::root_filter(&doc.layers));
    let run = |t: Rect| {
        photocraft_color::convert::with_cmyk_space(cmyk, || {
            if inks {
                cmyk::display_tile(doc, t, cx, alloc)
            } else {
                in_blend_space(lab, hdr, eight_bit, || render_tile(doc, t, margin, limit, cx, prefix, alloc))
            }
        })
    };
    if i64::from(rect.width()) <= i64::from(tile) && i64::from(rect.height()) <= i64::from(tile) {
        return run(rect);
    }
    // Effect maps are built once, here, before any tile needs them (#276): only those of the
    // layers above the cached composite when it covers every tile.
    let skip = prefix.filter(|&(c, p)| c.covers(tile_rects(rect, tile), p)).map_or(0, |(_, p)| p.at);
    prepare_effects_with(&doc.layers[skip..], area, cx, alloc, |f| {
        photocraft_color::convert::with_cmyk_space(cmyk, || in_blend_space(lab, hdr, eight_bit, f))
    })?;
    // Tiles are written straight into the output, one row of tiles (a band) at a time, so the
    // peak is the output plus the tiles in flight, not a second full-size copy.
    let w = rect.width() as usize;
    let mut out = alloc.filled(rect, [0.0; 4])?;
    let band_tiles = |y0: i32| {
        let y1 = y0.saturating_add(tile).min(rect.y1);
        let mut v = Vec::new();
        let mut x = rect.x0;
        while x < rect.x1 {
            let x1 = x.saturating_add(tile).min(rect.x1);
            v.push(Rect::new(x, y0, x1, y1));
            x = x1;
        }
        v
    };
    let put = |band: &mut [[f32; 4]], y0: i32, part: &Buffer| {
        let pw = part.rect.width() as usize;
        for (row, src) in part.px.chunks_exact(pw).enumerate() {
            let o = ((part.rect.y0 - y0) as usize + row) * w + (part.rect.x0 - rect.x0) as usize;
            band[o..o + pw].copy_from_slice(src);
        }
    };
    let band_len = w.saturating_mul(tile as usize).min(out.px.len()).max(1);
    #[cfg(not(target_arch = "wasm32"))]
    if super::multithreaded() {
        use rayon::prelude::*;
        let bands = rect.height().div_ceil(tile as u32) as usize;
        if bands >= 2 * rayon::current_num_threads() {
            // Enough bands to keep every core busy: one band per task, its tiles in turn.
            out.px.par_chunks_mut(band_len).enumerate().try_for_each(|(i, band)| {
                let y0 = rect.y0 + i as i32 * tile;
                for t in band_tiles(y0) {
                    let part = run(t)?;
                    put(band, y0, &part);
                }
                Ok::<(), A::Error>(())
            })?;
        } else {
            // Few, wide bands: the tiles of each band in parallel, and the bands too, so a band's
            // slowest tile doesn't leave the other cores idle until the next band starts. Each
            // tile is written as soon as it is done, so only the tiles in flight are held.
            out.px.par_chunks_mut(band_len).enumerate().try_for_each(|(i, band)| {
                let y0 = rect.y0 + i as i32 * tile;
                let band = std::sync::Mutex::new(band);
                band_tiles(y0).into_par_iter().try_for_each(|t| {
                    let part = run(t)?;
                    let mut band = band.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    put(&mut band, y0, &part);
                    Ok::<(), A::Error>(())
                })
            })?;
        }
        return Ok(out);
    }
    for (i, band) in out.px.chunks_mut(band_len).enumerate() {
        let y0 = rect.y0 + i as i32 * tile;
        for t in band_tiles(y0) {
            let part = run(t)?;
            put(band, y0, &part);
        }
    }
    Ok(out)
}

/// Whether `doc` is an 8-bit RGB document ([`psblend::EIGHT_BIT`]); other depths and modes were
/// not measured (#17533).
pub(crate) fn eight_bit_rgb(doc: &Document) -> bool {
    doc.depth == photocraft_color::SampleType::U8 && doc.mode == photocraft_color::ColorMode::Rgb
}

/// Runs `f` with this thread's document blend flags set ([`psblend::LAB_MIX`], [`psblend::HDR`],
/// [`psblend::EIGHT_BIT`]) and no filter layer input being composited on it
/// ([`super::filter_layer::from_top`]),
/// then restores the values they had (also on unwind): a nested rayon job can run another tile
/// on this thread mid-composite, and clearing the flags there broke the outer tile (#1112).
pub(crate) fn in_blend_space<R>(lab: bool, hdr: bool, eight_bit: bool, f: impl FnOnce() -> R) -> R {
    super::filter_layer::from_top(|| psblend::with_lab_mix(lab, || psblend::with_hdr(hdr, || psblend::with_eight_bit(eight_bit, f))))
}

/// The document's own CMYK profile for reading its CMYK pixels (`None`: not a CMYK document,
/// untagged, or the built-in coated CMYK). Enter it with `photocraft_color::convert::with_cmyk_space`
/// around code that converts the document's CMYK pixels or colours to RGB.
pub fn cmyk_space(doc: &Document) -> Option<std::sync::Arc<photocraft_color::convert::CmykSpace>> {
    if doc.mode != photocraft_color::ColorMode::Cmyk {
        return None;
    }
    photocraft_color::convert::CmykSpace::for_profile(doc.icc_profile.as_ref())
}

/// Pixels per band of [`render_bands`] (a 14000 px wide band is ~600 rows, ~130 MB of f32).
pub const BAND_PIXELS: u64 = 8 << 20;

/// Errors reported by [`try_render_bands`]. Allocation errors cover RGBA `Buffer` storage used by
/// compositing and effect-shape construction; non-Buffer temporaries such as masks and effect-map
/// arrays remain infallible.
#[derive(Debug, PartialEq, Eq)]
pub enum RenderBandsError<E> {
    /// The compositor could not reserve or size one of its RGBA buffers. Earlier complete bands
    /// may already have been delivered to the sink.
    Allocation(photocraft_raster::AllocationError),
    /// The caller's sink rejected a completed band.
    Sink(E),
}

pub(crate) enum RenderBandsCoreError<E, A> {
    Allocation(A),
    Sink(E),
}

/// Composite `rect` in horizontal bands, top to bottom, handing each band to `sink` (tiles inside
/// a band render in parallel). Peak memory is one band instead of the whole composite, so huge
/// documents can be exported or displayed without a full-size float copy. `band_rows` of 0 picks
/// about [`BAND_PIXELS`] per band; bands are whole multiples of [`RENDER_TILE`] rows.
pub fn render_bands<E>(doc: &Document, rect: Rect, band_rows: i32, mut sink: impl FnMut(Buffer) -> Result<(), E>) -> Result<(), E> {
    match render_bands_with_alloc(doc, rect, band_rows, None, &InfallibleBufferAlloc, &mut sink) {
        Ok(()) => Ok(()),
        Err(RenderBandsCoreError::Sink(error)) => Err(error),
        Err(RenderBandsCoreError::Allocation(never)) => match never {},
    }
}

/// Fallible `render_bands` variant that reports compositor-owned RGBA buffer allocation failures.
pub fn try_render_bands<E>(doc: &Document, rect: Rect, band_rows: i32, mut sink: impl FnMut(Buffer) -> Result<(), E>) -> Result<(), RenderBandsError<E>> {
    match render_bands_with_alloc(doc, rect, band_rows, None, &FallibleBufferAlloc, &mut sink) {
        Ok(()) => Ok(()),
        Err(RenderBandsCoreError::Allocation(error)) => Err(RenderBandsError::Allocation(error)),
        Err(RenderBandsCoreError::Sink(error)) => Err(RenderBandsError::Sink(error)),
    }
}

/// [`render_bands`] through a [`PrefixCache`] (see [`render_cached`]).
pub fn render_bands_cached<E>(doc: &Document, rect: Rect, band_rows: i32, cache: &PrefixCache, mut sink: impl FnMut(Buffer) -> Result<(), E>) -> Result<(), E> {
    match render_bands_with_alloc(doc, rect, band_rows, Some(cache), &InfallibleBufferAlloc, &mut sink) {
        Ok(()) => Ok(()),
        Err(RenderBandsCoreError::Sink(error)) => Err(error),
        Err(RenderBandsCoreError::Allocation(never)) => match never {},
    }
}

pub(crate) fn render_bands_with_alloc<A: BufferAlloc + Sync, E>(
    doc: &Document,
    rect: Rect,
    band_rows: i32,
    cache: Option<&PrefixCache>,
    alloc: &A,
    sink: &mut impl FnMut(Buffer) -> Result<(), E>,
) -> Result<(), RenderBandsCoreError<E, A::Error>> {
    if rect.is_empty() {
        return Ok(());
    }
    // Keep prepared pixels and compiled vector masks across bands without retaining any rendered band.
    let patterns = pattern::PreparedPatterns::new(&doc.patterns, pattern::PREPARED_PATTERN_BYTES);
    let patterns = match alloc.native_pattern_gray() {
        Some(proj) => patterns.in_native_gray(proj),
        None => patterns.in_doc(doc),
    };
    let mut cx = Ctx::for_doc(doc, &patterns);
    if let Some(mode) = alloc.render_mode() {
        cx.mode = mode;
        cx.transfer = adjust::Transfer::for_profile(mode, doc.depth, doc.icc_profile.as_ref());
    }
    let rows = band_rows_for(rect.width(), band_rows);
    let mut y = rect.y0;
    while y < rect.y1 {
        let y1 = y.saturating_add(rows).min(rect.y1);
        let band =
            render_tiled_within(doc, Rect::new(rect.x0, y, rect.x1, y1), rect, RENDER_TILE, &cx, cache, alloc).map_err(RenderBandsCoreError::Allocation)?;
        sink(band).map_err(RenderBandsCoreError::Sink)?;
        y = y1;
    }
    Ok(())
}

/// Band height for [`render_bands`]: `requested` rounded up to whole tiles, or ~[`BAND_PIXELS`].
pub fn band_rows_for(width: u32, requested: i32) -> i32 {
    let want = if requested > 0 { i64::from(requested) } else { (BAND_PIXELS / u64::from(width.max(1))) as i64 };
    let tiles = (want + i64::from(RENDER_TILE) - 1) / i64::from(RENDER_TILE);
    (tiles.clamp(1, 1 << 16) * i64::from(RENDER_TILE)) as i32
}

/// The document's composite as a pixel surface in `fmt` (straight RGBA converted to its model
/// and depth), optionally flattened over an opaque `background`; rendered and written in bands,
/// so no full-size float composite is held. Tiles equal to the default pixel are pruned.
///
/// Fully transparent pixels are written as the default pixel. Converting transparent black
/// leaves colour behind in CMYK (K = 100%) and Lab (neutral a/b = 0.5), and those pixels would
/// otherwise count as content: the result would span the whole canvas.
///
/// A CMYK document flattened to CMYK is composited in its ink values instead, so flattening
/// doesn't round-trip its pixels through RGB: plain Normal layers by [`native::flatten_cmyk`]
/// (#3778), and masks, groups, clipping, other blend modes and the other layer kinds by [`cmyk`]
/// where its layers mix on their inks (#2220). Otherwise the composite goes back to CMYK through
/// the document's own profile, the one its layers were read through. A Lab document of plain
/// layers is composited in its L, a and b ([`native_lab::flatten_lab`]).
pub fn flatten_to_surface(doc: &Document, fmt: photocraft_color::PixelFormat, background: Option<[f32; 3]>) -> Surface {
    composite_to_surface(doc, doc.bounds(), fmt, background)
}

/// [`flatten_to_surface`] over `rect` only (the rest of the surface stays empty).
pub fn composite_to_surface(doc: &Document, rect: Rect, fmt: photocraft_color::PixelFormat, background: Option<[f32; 3]>) -> Surface {
    let paper = background.is_some_and(|bg| bg == [1.0; 3]);
    if (background.is_none() || paper)
        && let Some(s) = native::flatten_cmyk(doc, rect, fmt, paper)
    {
        return s;
    }
    if (background.is_none() || paper)
        && let Some(s) = native_lab::flatten_lab(doc, rect, fmt, paper)
    {
        return s;
    }
    let space = cmyk_space(doc);
    let to_cmyk = fmt.mode == photocraft_color::ColorMode::Cmyk && doc.mode == photocraft_color::ColorMode::Cmyk;
    if to_cmyk && cmyk::renders_inks(doc) {
        return composite_inks_to_surface(doc, rect, fmt, background, space.as_ref());
    }
    // The composite separates back to CMYK through the document's own profile, the one its
    // pixels were read through.
    let mut s = Surface::new(fmt);
    let n = fmt.channels();
    let empty = s.default_pixel();
    let _ = render_bands(doc, rect, 0, |band| -> Result<(), ()> {
        let band = match background {
            Some(bg) => band.over_background(bg),
            None => band,
        };
        let mut data = photocraft_raster::scratch::take(band.px.len() * n, 0.0f32);
        photocraft_color::convert::with_cmyk_space(space.as_ref(), || {
            for (p, out) in band.px.iter().zip(data.chunks_exact_mut(n)) {
                if fmt.alpha && (p[3] <= 0.0 || p[3].is_nan()) && empty.len() == n {
                    out.copy_from_slice(&empty);
                } else {
                    photocraft_raster::from_rgba_into(&fmt, *p, out);
                }
            }
        });
        s.write_region(band.rect, &data);
        photocraft_raster::scratch::give(data);
        Ok(())
    });
    s.prune();
    s
}

/// One CMYK pixel's output channels into `data`: its inks (over `paper` when given) and alpha.
fn push_ink_pixel(data: &mut Vec<f32>, p: &[f32; 5], paper: Option<[f32; 4]>, fmt: photocraft_color::PixelFormat, empty: &[f32]) {
    if paper.is_none() && fmt.alpha && (p[4] <= 0.0 || p[4].is_nan()) && empty.len() == fmt.channels() {
        data.extend_from_slice(empty);
        return;
    }
    // Over the paper (fully covered pixels keep their inks exactly), or straight.
    let ink = |c: usize| match paper {
        Some(bg) if p[4] < 1.0 => p[c] * p[4] + bg[c] * (1.0 - p[4]),
        _ => p[c],
    };
    data.extend((0..4).map(ink));
    if fmt.alpha {
        data.push(if paper.is_some() { 1.0 } else { p[4] });
    }
}

/// [`composite_to_surface`] for a CMYK document flattened to CMYK, composited in its inks.
fn composite_inks_to_surface(
    doc: &Document,
    rect: Rect,
    fmt: photocraft_color::PixelFormat,
    background: Option<[f32; 3]>,
    space: Option<&std::sync::Arc<photocraft_color::convert::CmykSpace>>,
) -> Surface {
    let mut s = Surface::new(fmt);
    let n = fmt.channels();
    let empty = s.default_pixel();
    let mut data = Vec::new();
    // White paper is no ink; another background colour goes through the profile.
    let paper = background
        .map(|bg| if bg == [1.0; 3] { [0.0; 4] } else { photocraft_color::convert::with_cmyk_space(space, || photocraft_color::convert::rgb_to_cmyk(bg)) });
    let _ = cmyk::render_cmyk_bands(doc, rect, 0, |band| -> Result<(), ()> {
        data.clear();
        data.reserve(band.px.len() * n);
        for p in &band.px {
            push_ink_pixel(&mut data, p, paper, fmt, &empty);
        }
        s.write_region(band.rect, &data);
        Ok(())
    });
    s.prune();
    s
}

/// Composite the full canvas.
pub fn flatten(doc: &Document) -> Buffer {
    render(doc, doc.bounds())
}

/// Render an arbitrary subset: a single layer (e.g. for thumbnails), isolated.
/// Rects past [`MAX_RENDER_PIXELS`] give an empty buffer.
pub fn render_layer(layer: &Layer, rect: Rect) -> Buffer {
    if u64::from(rect.width()) * u64::from(rect.height()) > MAX_RENDER_PIXELS {
        return Buffer::transparent(Rect::EMPTY);
    }
    let mut buf = Buffer::transparent(rect);
    let patterns = pattern::PreparedPatterns::new(&[], pattern::PREPARED_PATTERN_BYTES);
    composite_stack_at(
        std::slice::from_ref(layer),
        &mut buf,
        &Ctx {
            canvas: rect,
            transfer: adjust::Transfer::Srgb,
            light: photocraft_doc::GlobalLight::default(),
            patterns: &patterns,
            mode: photocraft_color::ColorMode::Rgb,
            depth: photocraft_color::SampleType::F32,
            vector_masks: RenderVectorMasks::default(),
            cmyk_shapes: Default::default(),
            projected_shapes: Default::default(),
            fx_maps: Default::default(),
            fx_clip: Default::default(),
            paged_fx: Default::default(),
            fx_admission: Default::default(),
            paged_stroke_bounds: Default::default(),
            fx_over_budget: false,
            tone_luts: prepare_tones(std::slice::from_ref(layer), 0),
            curve_levels: true,
            doc: None,
            proxy_group_stroke_frame: None,
            inner_bevel_layer: None,
            layer_keys: Default::default(),
            haze: Default::default(),
        },
        advanced::Scope::ROOT,
    );
    buf
}

/// [`render_layer`] in `doc`'s context: the layer alone over `rect`, with the document's patterns,
/// Global Light, colour mode, depth and canvas (fill layers and gradients are laid out on it), as
/// the canvas composites it. Bakes (Scripts › Flatten All Layer Effects) render through this so
/// the pixels match what was on screen (#5719). Rects past [`MAX_RENDER_PIXELS`] give an empty
/// buffer.
pub fn render_layer_in(doc: &Document, layer: &Layer, rect: Rect) -> Buffer {
    if rect.is_empty() {
        return Buffer::transparent(rect);
    }
    if u64::from(rect.width()) * u64::from(rect.height()) > MAX_RENDER_PIXELS {
        return Buffer::transparent(Rect::EMPTY);
    }
    let patterns = pattern::PreparedPatterns::new(&doc.patterns, pattern::PREPARED_PATTERN_BYTES).in_doc(doc);
    // Keep artboard ancestry and isolate knockouts from the document's Background.
    let cx = Ctx::for_doc(doc, &patterns);
    let lab = doc.mode == photocraft_color::ColorMode::Lab;
    let hdr = doc.depth == photocraft_color::SampleType::F32;
    let eight_bit = eight_bit_rgb(doc);
    let cmyk = cmyk_space(doc);
    photocraft_color::convert::with_cmyk_space(cmyk.as_ref(), || {
        let mut buf = Buffer::transparent(rect);
        in_blend_space(lab, hdr, eight_bit, || composite_stack_at(std::slice::from_ref(layer), &mut buf, &cx, advanced::Scope::ISOLATED));
        buf
    })
}

/// Composite in bounded bands, retaining native colour-model paths, with cancellation.
pub fn composite_to_surface_with_interrupt(
    doc: &Document,
    rect: Rect,
    fmt: photocraft_color::PixelFormat,
    background: Option<[f32; 3]>,
    ctl: &photocraft_raster::Interrupt,
) -> Result<Surface, photocraft_raster::Cancelled> {
    ctl.check()?;
    let mut out = Surface::new(fmt);
    let rows = band_rows_for(rect.width(), 64);
    let mut y = rect.y0;
    while y < rect.y1 {
        ctl.check()?;
        let end = y.saturating_add(rows).min(rect.y1);
        let band = Rect::new(rect.x0, y, rect.x1, end);
        let part = composite_to_surface(doc, band, fmt, background);
        ctl.check()?;
        let mut pixels = Vec::new();
        part.read_region_into(band, &mut pixels);
        out.write_region(band, &pixels);
        y = end;
    }
    out.prune();
    Ok(out)
}

#[cfg(test)]
mod fallible_bands_tests {
    use super::*;
    use photocraft_color::{Color, ColorMode, SampleType};
    use photocraft_doc::{Adjustment, Document, Fill, Knockout, Layer, LayerContent};
    use photocraft_geom::Size;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct FailBufferAt {
        fail_at: usize,
        attempts: AtomicUsize,
    }

    impl FailBufferAt {
        fn attempt(&self) -> Result<(), usize> {
            let n = self.attempts.fetch_add(1, Ordering::Relaxed) + 1;
            if n == self.fail_at { Err(n) } else { Ok(()) }
        }
    }

    impl BufferAlloc for FailBufferAt {
        type Error = usize;

        fn check(&self) -> Result<(), Self::Error> {
            self.attempt()
        }

        fn filled(&self, rect: Rect, color: [f32; 4]) -> Result<Buffer, Self::Error> {
            self.attempt()?;
            Buffer::try_filled(rect, color).map_err(|_| usize::MAX)
        }

        fn clone(&self, buffer: &Buffer) -> Result<Buffer, Self::Error> {
            self.attempt()?;
            buffer.try_clone().map_err(|_| usize::MAX)
        }

        fn scalar_filled(&self, rect: Rect, value: f32) -> Result<Vec<f32>, Self::Error> {
            self.attempt()?;
            let len = (rect.width() as usize).checked_mul(rect.height() as usize).ok_or(usize::MAX)?;
            photocraft_raster::scratch::try_take(len, value).ok_or(usize::MAX)
        }
    }

    fn nested_document() -> Document {
        let mut doc = Document::new("fallible bands", Size::new(8, 8), ColorMode::Rgb, SampleType::U8);
        let mut fill = Layer::new("fill", LayerContent::Fill(Fill::Solid(Color::BLACK)));
        fill.advanced.knockout = Knockout::Shallow;
        doc.layers.push(Layer::group("nested", vec![fill]));
        doc
    }

    fn outlined_effect_document() -> Document {
        let mut doc = Document::new("fallible outlined effect", Size::new(512, 256), ColorMode::Rgb, SampleType::U8);
        let path = photocraft_doc::vector::Path {
            subpaths: vec![photocraft_doc::vector::Subpath::polygon(&[(12.0, 12.0), (60.0, 12.0), (60.0, 60.0), (12.0, 60.0)])],
            ..Default::default()
        };
        let mut cache = photocraft_doc::Surface::new(photocraft_color::PixelFormat::RGBA8);
        cache.fill_rect(Rect::new(12, 12, 60, 60), &[0.0, 0.0, 0.0, 1.0]);
        let shape = photocraft_doc::vector::ShapeLayer { path, fill: Some(Fill::Solid(Color::BLACK)), cache: Some(cache), ..Default::default() };
        let mut layer = Layer::new("outlined shape", LayerContent::Shape(shape));
        layer.effects.items.push(photocraft_doc::Effect::default_drop_shadow());
        doc.layers.push(layer);
        doc
    }

    #[test]
    fn fail_nth_buffer_constructor_propagates_through_nested_rendering() {
        let doc = nested_document();
        let rect = doc.bounds();
        let patterns = pattern::PreparedPatterns::new(&doc.patterns, pattern::PREPARED_PATTERN_BYTES).in_doc(&doc);
        let ctx = Ctx::for_doc(&doc, &patterns);
        let count = {
            let mut backdrop = Buffer::filled(rect, [0.0; 4]);
            let alloc = FailBufferAt { fail_at: usize::MAX, attempts: AtomicUsize::new(0) };
            composite_stack_at_with(&doc.layers, &mut backdrop, &ctx, advanced::Scope::ROOT, &alloc).unwrap();
            alloc.attempts.load(Ordering::Relaxed)
        };
        assert!(count >= 4, "nested shallow knockout exercises buffers and clones");
        for fail_at in 1..=count {
            let mut backdrop = Buffer::filled(rect, [0.0; 4]);
            let alloc = FailBufferAt { fail_at, attempts: AtomicUsize::new(0) };
            assert!(composite_stack_at_with(&doc.layers, &mut backdrop, &ctx, advanced::Scope::ROOT, &alloc).is_err());
            assert_eq!(alloc.attempts.load(Ordering::Relaxed), fail_at);
        }
        let regular = render_tiled(&doc, rect, 8);
        let mut composited = Buffer::filled(rect, [0.0; 4]);
        composite_stack_at_with(&doc.layers, &mut composited, &ctx, advanced::Scope::ROOT, &InfallibleBufferAlloc).unwrap();
        assert_eq!(composited, regular);
        let alloc = FallibleBufferAlloc;
        assert_eq!(render_tiled_with_alloc(&doc, rect, 8, &ctx, None, &alloc).unwrap(), regular);
    }

    /// The native CMYK and Lab passes take one buffer for the whole rect: they stop at a band.
    #[test]
    fn native_ink_and_lab_renders_stop_after_their_output_buffer() {
        for mode in [ColorMode::Cmyk, ColorMode::Lab] {
            let mut doc = Document::with_background("native", Size::new(64, 64), mode, SampleType::U8, Color::WHITE);
            doc.layers.push(Layer::new("invert", LayerContent::Adjustment(Adjustment::Invert)));
            assert!(native::render_cmyk(&doc, doc.bounds(), 8).is_some() || native_lab::render_lab(&doc, doc.bounds(), 8).is_some(), "{mode:?} is native");
            let patterns = pattern::PreparedPatterns::new(&doc.patterns, pattern::PREPARED_PATTERN_BYTES).in_doc(&doc);
            let cx = Ctx::for_doc(&doc, &patterns);
            let alloc = FailBufferAt { fail_at: 2, attempts: AtomicUsize::new(0) };
            assert_eq!(render_tiled_with_alloc(&doc, doc.bounds(), 8, &cx, None, &alloc).err(), Some(2), "{mode:?}");
        }
    }

    #[test]
    fn render_bands_with_alloc_reports_outer_and_tile_allocations_before_the_sink() {
        let doc = Document::new("fallible tile", Size::new(512, 256), ColorMode::Rgb, SampleType::U8);
        for fail_at in [1, 2] {
            let alloc = FailBufferAt { fail_at, attempts: AtomicUsize::new(0) };
            let mut delivered = 0;
            let result = render_bands_with_alloc(&doc, doc.bounds(), RENDER_TILE, None, &alloc, &mut |_| {
                delivered += 1;
                Ok::<(), ()>(())
            });
            assert!(matches!(result, Err(RenderBandsCoreError::Allocation(error)) if error == fail_at));
            assert_eq!(delivered, 0, "failed output or tile allocation must not deliver a partial band");
            if fail_at == 1 {
                assert_eq!(alloc.attempts.load(Ordering::Relaxed), 1, "the output allocation is sequential");
            } else {
                assert!(alloc.attempts.load(Ordering::Relaxed) >= 2, "parallel tile allocation may have other in-flight attempts");
            }
        }
    }

    #[test]
    fn effect_shape_buffer_failure_is_not_cached_and_retry_uses_the_successful_cache() {
        let mut doc = Document::new("fallible effect shape", Size::new(512, 256), ColorMode::Rgb, SampleType::U8);
        let fill = Layer::new("group fill", LayerContent::Fill(Fill::Solid(Color::BLACK)));
        let mut layer = Layer::group("styled group", vec![fill]);
        layer.effects.items.push(photocraft_doc::Effect::default_drop_shadow());
        doc.layers.push(layer);
        let patterns = pattern::PreparedPatterns::new(&doc.patterns, pattern::PREPARED_PATTERN_BYTES).in_doc(&doc);
        let cx = Ctx::for_doc(&doc, &patterns);

        for _ in 0..2 {
            let alloc = FailBufferAt { fail_at: 1, attempts: AtomicUsize::new(0) };
            let mut delivered = 0;
            let result = render_bands_with_alloc(&doc, doc.bounds(), RENDER_TILE, None, &alloc, &mut |_| {
                delivered += 1;
                Ok::<(), ()>(())
            });
            assert!(matches!(result, Err(RenderBandsCoreError::Allocation(1))));
            assert_eq!(delivered, 0, "failed effect-shape allocation must happen before the sink");
            assert_eq!(alloc.attempts.load(Ordering::Relaxed), 1, "the cold effect shape requests an RGBA buffer before output");
        }

        let alloc = FallibleBufferAlloc;
        render_tiled_with_alloc(&doc, doc.bounds(), RENDER_TILE, &cx, None, &alloc).unwrap();
        let cache_hit_alloc = FailBufferAt { fail_at: 1, attempts: AtomicUsize::new(0) };
        crate::fx_cache::effect_maps_with(&doc.layers[0], doc.bounds(), &cx, &cache_hit_alloc).unwrap();
        assert_eq!(cache_hit_alloc.attempts.load(Ordering::Relaxed), 0, "the successful render-context cache avoids rebuilding its RGBA shape");

        let outlined = outlined_effect_document();
        let alloc = FailBufferAt { fail_at: 1, attempts: AtomicUsize::new(0) };
        let mut delivered = 0;
        let result = render_bands_with_alloc(&outlined, outlined.bounds(), RENDER_TILE, None, &alloc, &mut |_| {
            delivered += 1;
            Ok::<(), ()>(())
        });
        assert!(matches!(result, Err(RenderBandsCoreError::Allocation(1))));
        assert_eq!(delivered, 0, "outline alpha extraction must use the fallible surface buffer path");
    }

    #[test]
    fn fallible_bands_preserves_sink_errors_as_a_separate_variant() {
        let doc = nested_document();
        let result = try_render_bands(&doc, doc.bounds(), 4, |_| Err::<(), _>("sink stopped"));
        assert_eq!(result, Err(RenderBandsError::Sink("sink stopped")));
    }

    #[test]
    fn legacy_and_fallible_band_apis_deliver_the_same_pixels() {
        let doc = nested_document();
        let mut legacy = Vec::new();
        render_bands(&doc, doc.bounds(), 8, |band| {
            legacy.push(band);
            Ok::<(), ()>(())
        })
        .unwrap();
        let mut fallible = Vec::new();
        try_render_bands(&doc, doc.bounds(), 8, |band| {
            fallible.push(band);
            Ok::<(), ()>(())
        })
        .unwrap();
        assert_eq!(legacy, fallible);
    }

    fn fill(name: &str, gray: f32) -> Layer {
        Layer::new(name, LayerContent::Fill(Fill::Solid(Color::rgb(gray, gray, gray))))
    }

    fn document() -> Document {
        let mut doc = Document::new("haze key", Size::new(8, 8), ColorMode::Rgb, SampleType::U8);
        doc.layers.push(fill("below", 0.5));
        doc.layers.push(Layer::new("dehaze", LayerContent::Adjustment(Adjustment::ClarityDehaze { clarity: 0.0, dehaze: 50.0 })));
        doc.layers.push(fill("above", 0.25));
        doc
    }

    #[test]
    fn edits_above_the_topmost_dehaze_layer_keep_the_haze_key() {
        let doc = document();
        let key = haze_key(&doc).0;
        assert_eq!(key.layers.len(), 2, "the key stops at the Dehaze layer");

        let mut above = doc.clone();
        above.layers[2] = fill("above", 0.75);
        above.layers.push(fill("another", 0.1));
        assert!(haze_key(&above).0 == key, "a change above the Dehaze layer leaves the colours as they were");

        let mut below = doc.clone();
        below.layers[0] = fill("below", 0.6);
        assert!(haze_key(&below).0 != key, "a change below it can change the colours");

        let mut own = doc.clone();
        own.layers[1].content = LayerContent::Adjustment(Adjustment::ClarityDehaze { clarity: 0.0, dehaze: 60.0 });
        assert!(haze_key(&own).0 == key, "the topmost layer's own sliders don't change its input");

        let mut lower = doc.clone();
        lower.layers.insert(1, own.layers[1].clone());
        let mut lower_moved = lower.clone();
        lower_moved.layers[1].content = LayerContent::Adjustment(Adjustment::ClarityDehaze { clarity: 0.0, dehaze: 20.0 });
        assert!(haze_key(&lower_moved).0 != haze_key(&lower).0, "a lower one's sliders change what the topmost reads");
    }
}

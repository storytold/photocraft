//! A stroked shape layer split into its fill and its vector stroke (rasterised over the canvas),
//! so layer Fill can scale the interior and the stroke can draw above clipped layers. Cached by
//! shape, format and colour profile so tiles and GPU textures can reuse the rasterisation.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, OnceLock};

use crate::pattern::{PREPARED_PATTERN_BYTES, PatternSpace, PreparedPatterns};
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::vector::ShapeLayer;
use photocraft_doc::{Fill, Layer, LayerContent, LayerId, Pattern};
use photocraft_geom::{Rect, TileCoord};
use photocraft_raster::Surface;
use photocraft_vector::{CompiledShape, DEFAULT_TOLERANCE};

use crate::content::{surface_to_buffer_with, surface_to_scratch_with};
use crate::{Buffer, BufferAlloc, Ctx};

/// (fill, stroke), last use, and the shape's pixels the stroke was fitted to (kept alive so
/// their tile addresses, part of the key, can't be reused).
type Entry = ((Surface, Surface), u64, Option<Surface>);
type Cache = (HashMap<u64, Entry>, u64);

fn cache() -> &'static Mutex<Cache> {
    static C: OnceLock<Mutex<Cache>> = OnceLock::new();
    C.get_or_init(|| Mutex::new((HashMap::new(), 0)))
}

pub(crate) fn purge() {
    cache().lock().unwrap_or_else(|e| e.into_inner()).0.clear();
}

/// Pixel-byte budget for split parts and their pinned source surfaces (#4530).
#[cfg(not(test))]
const BUDGET: usize = 256 << 20;
/// Small under test, so a few 512² shapes exercise the eviction.
#[cfg(test)]
const BUDGET: usize = 8 << 20;

/// Pixel bytes retained by the parts and their source; overflow makes the entry oversized.
fn entry_bytes(parts: &(Surface, Surface), source: Option<&Surface>) -> usize {
    [&parts.0, &parts.1].into_iter().chain(source).flat_map(|s| s.tiles().map(|(_, t)| t.len())).fold(0, usize::saturating_add)
}

/// Look up a split, refreshing recency on a hit.
fn get(c: &Mutex<Cache>, key: u64) -> Option<(Surface, Surface)> {
    let mut c = c.lock().unwrap_or_else(|e| e.into_inner());
    c.1 += 1;
    let tick = c.1;
    let entry = c.0.get_mut(&key)?;
    entry.1 = tick;
    Some(entry.0.clone())
}

/// Cache a split only when its retained pixel bytes fit the budget and are nonzero.
fn insert(c: &Mutex<Cache>, key: u64, parts: &(Surface, Surface), source: Option<&Surface>) {
    let new_bytes = entry_bytes(parts, source);
    // Don't cache entries that hold no pixels or exceed the byte budget.
    if new_bytes == 0 || new_bytes > BUDGET {
        return;
    }
    let mut c = c.lock().unwrap_or_else(|e| e.into_inner());
    // Another caller may have filled this key while we rendered. Charge its replacement once.
    c.0.remove(&key);
    // Count the retained pixels once, then subtract each eviction's charge.
    let mut held: usize = c.0.values().map(|e| entry_bytes(&e.0, e.2.as_ref())).sum();
    // Least recently used first, until the new entry fits the byte budget.
    loop {
        if held.saturating_add(new_bytes) <= BUDGET {
            break;
        }
        let Some(old) = c.0.iter().min_by_key(|e| (e.1).1).map(|e| *e.0) else { break };
        let Some(removed) = c.0.remove(&old) else { break };
        held = held.saturating_sub(entry_bytes(&removed.0, removed.2.as_ref()));
    }
    c.1 += 1;
    let tick = c.1;
    c.0.insert(key, (parts.clone(), tick, source.cloned()));
}

/// Drop every cached split (Edit › Purge › All), returning its retained pixel bytes. Callers may
/// still hold returned surfaces, so this is not a measure of freed process memory.
pub fn purge_cache() -> usize {
    let mut c = cache().lock().unwrap_or_else(|e| e.into_inner());
    let bytes = c.0.values().map(|e| entry_bytes(&e.0, e.2.as_ref())).sum();
    c.0.clear();
    bytes
}

/// (fill only, stroke only) of a stroked shape, rendered over `canvas` in RGBA at `depth`.
/// `None` without a stroke. Where the shape's pixels
/// (Photoshop's rendering, `sh.cache`) reach past our fill, the part the fill doesn't explain is
/// stroke: the stroke follows Photoshop's coverage (psd-tools double-stroke-effects).
pub fn split(sh: &ShapeLayer, canvas: Rect, depth: SampleType) -> Option<(Surface, Surface)> {
    split_with_patterns(sh, canvas, depth, &[], PatternSpace::Mode(ColorMode::Rgb))
}

/// Conversion can supply off-canvas cache pixels. Keep the fill/stroke split over
/// those pixels while still anchoring both paints to the original canvas.
pub(crate) fn split_for_render(sh: &ShapeLayer, canvas: Rect, rect: Rect, depth: SampleType, patterns: &PreparedPatterns) -> Option<(Surface, Surface)> {
    let clip = if canvas.contains_rect(&rect) { canvas } else { cached_clip(sh, canvas) };
    split_in_clip(sh, canvas, clip, depth, patterns)
}

fn cached_clip(sh: &ShapeLayer, canvas: Rect) -> Rect {
    sh.cache.as_ref().map_or(canvas, |cache| canvas.union(&crate::bounds::content_bounds(cache)))
}

type CmykShapeSlot = Arc<OnceLock<(CompiledSplit, Rect)>>;

/// Prepared native CMYK shapes shared by the tiles and bands of one document render.
#[derive(Default)]
pub(crate) struct RenderCmykShapes(Mutex<HashMap<usize, CmykShapeSlot>>);

impl RenderCmykShapes {
    /// Only document layers reach this path. Their addresses are stable throughout the render.
    pub(crate) fn split(&self, sh: &ShapeLayer, canvas: Rect, rect: Rect, depth: SampleType, patterns: &PreparedPatterns) -> (Surface, Surface) {
        let key = std::ptr::from_ref(sh) as usize;
        let slot = self.0.lock().unwrap_or_else(|e| e.into_inner()).entry(key).or_default().clone();
        let (compiled, clip) = slot.get_or_init(|| {
            let generation = photocraft_raster::spill::read_error_generation();
            let clip = cached_clip(sh, canvas);
            let compiled = crate::par::nested(|| CompiledSplit::new_over(sh, clip, canvas, patterns));
            if compiled.transient_pattern || !stroke_readable(sh, patterns.source(), generation) {
                // Current bands may share the conversion. Later bands must reacquire
                // uncached pixels or retry a failed scratch read.
                self.0.lock().unwrap_or_else(|e| e.into_inner()).remove(&key);
            }
            (compiled, clip)
        });
        let fmt = PixelFormat::CMYKA8.with_sample(depth);
        let clip = rect.intersect(clip);
        let mut parts = compiled.render(fmt, clip);
        // Keep the full canvas as the gradient and feather frame, but only read this tile
        // from the layer's cache. No full-canvas split is needed even for oversized shapes.
        if !clip.is_empty()
            && let Some(cache) = fitting_cache(sh, fmt)
        {
            fit_stroke_rect(&mut parts.0, &mut parts.1, cache, clip, depth == SampleType::F32, compiled.cached_pattern);
        }
        parts
    }
}

/// Feather coverage planes kept by one projected render; a shape past it is compiled per read.
const PROJECTED_FEATHER_BUDGET: usize = 256 << 20;

type ProjectedShapeSlot = Arc<OnceLock<CompiledSplit>>;

/// A projected shape by layer and, for a feathered one, the area its coverage was blurred over.
type ProjectedKey = (LayerId, Option<Rect>);

#[derive(Default)]
struct ProjectedSlots {
    /// Each with the bytes of its feather plane.
    slots: HashMap<ProjectedKey, (ProjectedShapeSlot, usize)>,
    /// Bytes of the feather planes in `slots`.
    feather_bytes: usize,
}

impl ProjectedSlots {
    /// Drop `slot` if it is still kept, and give its feather plane's bytes back.
    fn forget(&mut self, slot: &ProjectedShapeSlot) {
        let mut freed = 0;
        self.slots.retain(|_, (kept, bytes)| {
            let drop = Arc::ptr_eq(kept, slot);
            freed += if drop { *bytes } else { 0 };
            !drop
        });
        self.feather_bytes = self.feather_bytes.saturating_sub(freed);
    }
}

/// Prepared Mode-converted stroked shapes and frame strokes shared across the tiles and bands of
/// one projected render.
#[derive(Default)]
pub(crate) struct RenderProjectedShapes {
    shapes: Mutex<ProjectedSlots>,
    frames: Mutex<HashMap<LayerId, Arc<OnceLock<CompiledShape>>>>,
}

impl RenderProjectedShapes {
    /// Let go of the feathered shapes compiled for the previous band.
    pub(crate) fn release_band(&self) {
        let mut state = self.shapes.lock().unwrap_or_else(|e| e.into_inner());
        state.slots.retain(|(_, area), _| area.is_none());
        state.feather_bytes = 0;
    }

    /// The slot for a shape over `clip`, and the area to blur its feather over: the band (or
    /// `clip`, when that lies outside it) and what the blur reads around it, so a small selection
    /// on a large canvas never builds a canvas-sized plane.
    fn slot(&self, id: LayerId, sh: &ShapeLayer, clip: Rect, cx: &Ctx) -> (ProjectedShapeSlot, Rect) {
        let sigma = photocraft_vector::feather::feather_sigma(sh.feather);
        if sigma <= 0.0 {
            let mut state = self.shapes.lock().unwrap_or_else(|e| e.into_inner());
            return (state.slots.entry((id, None)).or_default().0.clone(), cx.canvas);
        }
        let band = cx.fx_clip.lock().unwrap_or_else(|e| e.into_inner()).filter(|band| band.contains_rect(&clip)).unwrap_or(clip);
        // Align Edges can move the path by up to a pixel.
        let reach = i32::try_from(photocraft_vector::feather::reach(sigma)).unwrap_or(i32::MAX).saturating_add(1);
        let area = band.inflate(reach).intersect(&cx.canvas);
        let plane = photocraft_vector::feather::path_area(&sh.path, sigma).inflate(1).intersect(&area);
        let bytes = (plane.width() as usize).saturating_mul(plane.height() as usize).saturating_mul(std::mem::size_of::<f32>());
        let mut state = self.shapes.lock().unwrap_or_else(|e| e.into_inner());
        let key = (id, Some(area));
        if let Some((slot, _)) = state.slots.get(&key) {
            return (slot.clone(), area);
        }
        let slot = ProjectedShapeSlot::default();
        let held = state.feather_bytes.saturating_add(bytes);
        if held <= PROJECTED_FEATHER_BUDGET {
            state.feather_bytes = held;
            state.slots.insert(key, (slot.clone(), bytes));
        }
        (slot, area)
    }

    /// Split a stroked shape over `rect` using its Mode-converted fill and stroke metadata,
    /// rasterizing only `rect ∩ canvas` so huge sparse canvases stay selection-bounded.
    pub(crate) fn split_with<A: BufferAlloc>(
        &self,
        id: LayerId,
        sh: &ShapeLayer,
        rect: Rect,
        mask: Option<&[f32]>,
        cx: &Ctx,
        alloc: &A,
    ) -> Result<(Buffer, Buffer), A::Error> {
        let converted = alloc.shape(id).unwrap_or((sh.fill.as_ref(), sh.stroke.as_ref()));
        let clip = rect.intersect(&cx.canvas);
        if clip.is_empty() {
            return Ok((alloc.filled(rect, [0.0; 4])?, alloc.filled(rect, [0.0; 4])?));
        }
        let pattern_stroke = matches!(converted.1.map(|stroke| &stroke.paint), Some(Fill::Pattern { .. }));
        let (slot, area) = self.slot(id, sh, clip, cx);
        let compiled = slot.get_or_init(|| {
            let generation = photocraft_raster::spill::read_error_generation();
            let projected = ShapeLayer {
                path: sh.path.clone(),
                fill: converted.0.cloned(),
                stroke: converted.1.cloned(),
                live: sh.live.clone(),
                cache: None,
                psd_raw: None,
                use_aligned_rendering: sh.use_aligned_rendering,
                density: sh.density,
                feather: sh.feather,
            };
            let compiled = crate::par::nested(|| CompiledSplit::new_over(&projected, area, cx.canvas, cx.patterns));
            // As in `RenderCmykShapes::split`: an uncached or unreadable pattern is not retained.
            if compiled.transient_pattern || !stroke_readable(sh, cx.patterns.source(), generation) {
                self.shapes.lock().unwrap_or_else(|e| e.into_inner()).forget(&slot);
            }
            compiled
        });
        let fmt = PixelFormat::RGBA8.with_sample(cx.depth);
        let mut fill = alloc.filled(clip, [0.0; 4])?;
        let mut stroke = alloc.filled(clip, [0.0; 4])?;
        crate::par::nested(|| compiled.fill.render(fmt, clip)).read_rgba_into(clip, &mut fill.px);
        if pattern_stroke {
            // The pattern is sampled in the document's own mode and converted per pixel, as
            // pattern fills are; the conversion does the depth rounding.
            crate::par::nested(|| compiled.stroke.render(fmt.with_sample(SampleType::F32), clip)).read_rgba_into(clip, &mut stroke.px);
            cx.patterns.project_buffer(&mut stroke.px);
        } else {
            crate::par::nested(|| compiled.stroke.render(fmt, clip)).read_rgba_into(clip, &mut stroke.px);
        }
        if let Some(cache) = &sh.cache {
            let cropped = mask.filter(|_| clip != rect).map(|mask| crop_coverage(mask, rect, clip, alloc)).transpose()?;
            let cached = surface_to_scratch_with(cache, clip, cropped.as_deref().or(mask), alloc)?;
            fit_samples(&mut fill.px, &mut stroke.px, &cached.px, cx.depth == SampleType::F32, compiled.cached_pattern);
        }
        if clip == rect {
            return Ok((fill, stroke));
        }
        Ok((place_in(&fill, rect, alloc)?, place_in(&stroke, rect, alloc)?))
    }

    /// A frame's stroke over `rect ∩ canvas`, compiled once per render. `None` outside the canvas.
    fn frame_stroke<A: BufferAlloc>(&self, id: LayerId, shape: &ShapeLayer, rect: Rect, cx: &Ctx, alloc: &A) -> Result<Option<Buffer>, A::Error> {
        let clip = rect.intersect(&cx.canvas);
        if clip.is_empty() {
            return Ok(None);
        }
        let slot = self.frames.lock().unwrap_or_else(|e| e.into_inner()).entry(id).or_default().clone();
        let compiled = slot.get_or_init(|| crate::par::nested(|| CompiledShape::new(shape, DEFAULT_TOLERANCE, cx.canvas)));
        let mut buffer = alloc.filled(rect, [0.0; 4])?;
        crate::par::nested(|| compiled.render(PixelFormat::RGBA8.with_sample(cx.depth), clip)).read_rgba_into(rect, &mut buffer.px);
        Ok(Some(buffer))
    }
}

/// Runs `copy(from, to, len)` for every row of `inner` between a buffer over it and one over `outer`.
fn for_rows(inner: Rect, outer: Rect, mut copy: impl FnMut(usize, usize, usize)) {
    let (iw, ow) = (inner.width() as usize, outer.width() as usize);
    for y in 0..inner.height() as usize {
        copy(y * iw, ((inner.y0 - outer.y0) as usize + y) * ow + (inner.x0 - outer.x0) as usize, iw);
    }
}

/// The part of `mask` (over `rect`) that covers `clip`, which lies inside `rect`.
fn crop_coverage<A: BufferAlloc>(mask: &[f32], rect: Rect, clip: Rect, alloc: &A) -> Result<Vec<f32>, A::Error> {
    let mut out = alloc.scalar_filled(clip, 1.0)?;
    for_rows(clip, rect, |inner, outer, n| {
        if let (Some(to), Some(from)) = (out.get_mut(inner..inner + n), mask.get(outer..outer + n)) {
            to.copy_from_slice(from);
        }
    });
    Ok(out)
}

/// `part`, which lies inside `rect`, in a transparent buffer over `rect`.
fn place_in<A: BufferAlloc>(part: &Buffer, rect: Rect, alloc: &A) -> Result<Buffer, A::Error> {
    let mut out = alloc.filled(rect, [0.0; 4])?;
    for_rows(part.rect, rect, |inner, outer, n| {
        if let (Some(to), Some(from)) = (out.px.get_mut(outer..outer + n), part.px.get(inner..inner + n)) {
            to.copy_from_slice(from);
        }
    });
    Ok(out)
}

fn stroke_readable(sh: &ShapeLayer, patterns: &[Pattern], generation: u64) -> bool {
    let Some(Fill::Pattern { id, name, .. }) = sh.stroke.as_ref().map(|s| &s.paint) else { return true };
    photocraft_raster::spill::check_since(generation).is_ok()
        && photocraft_doc::pattern::find(patterns, id, name).is_none_or(|p| p.surface.scratch_health().is_ok())
}

struct CompiledSplit {
    fill: CompiledShape,
    canvas_fill: Option<(Rect, CompiledShape)>,
    stroke: CompiledShape,
    cached_pattern: bool,
    /// True when `stroke` holds a live pattern tile that `PreparedPatterns` did not retain, or
    /// lacks one only because its conversion failed and may succeed later, so the compiled split
    /// must not be kept across bands.
    transient_pattern: bool,
}

impl CompiledSplit {
    /// Compile both parts with a feather's coverage built over `coverage`; gradients and patterns
    /// still lay out in `canvas`.
    fn new_over(sh: &ShapeLayer, coverage: Rect, canvas: Rect, patterns: &PreparedPatterns) -> Self {
        use std::sync::atomic::{AtomicBool, Ordering};

        // Fit the whole shape (the stroke's outer edge) to pixels once, never each part
        // to its own bounds. Compiling also builds any feather plane before tiling.
        let aligned = photocraft_vector::align_edges::aligned_shape(sh, DEFAULT_TOLERANCE);
        // `None` also means the whole shape is already aligned: neither part may realign alone.
        let base = aligned.as_ref().unwrap_or(sh);
        let fill = ShapeLayer { stroke: None, cache: None, use_aligned_rendering: false, ..base.clone() };
        let stroke = ShapeLayer { fill: None, cache: None, use_aligned_rendering: false, ..base.clone() };
        let transient_pattern = AtomicBool::new(false);
        // A combined cache cannot tell us the stroke colour or alpha over an opaque fill.
        let compiled_stroke = CompiledShape::with_paints(&stroke, DEFAULT_TOLERANCE, coverage, canvas, &|paint, bounds| {
            let Fill::Pattern { id, name, .. } = paint else { return None };
            let Some(tile) = patterns.get(id, name) else {
                // A failed conversion of an uncached pattern (memory) may succeed on a later band.
                if patterns.failed_get_may_retry(id, name) {
                    transient_pattern.store(true, Ordering::Relaxed);
                }
                return None;
            };
            let placed = crate::shape_paint::place_pattern(tile, paint, bounds, canvas)?;
            if !patterns.retains(id, name) {
                transient_pattern.store(true, Ordering::Relaxed);
            }
            Some(placed)
        });
        Self {
            fill: CompiledShape::with_frames(&fill, DEFAULT_TOLERANCE, coverage, canvas),
            canvas_fill: (fill.fill.is_some() && fill.feather > 0.0 && !canvas.contains_rect(&coverage))
                .then(|| (canvas, CompiledShape::new(&fill, DEFAULT_TOLERANCE, canvas))),
            stroke: compiled_stroke,
            cached_pattern: matches!(&sh.fill, Some(Fill::Pattern { .. })),
            transient_pattern: transient_pattern.into_inner(),
        }
    }

    fn render(&self, fmt: PixelFormat, clip: Rect) -> (Surface, Surface) {
        crate::par::nested(|| (self.render_fill(fmt, clip), self.stroke.render(fmt, clip)))
    }

    // Feathering depends on the blur boundary. Preserve the original plane on
    // the canvas and render only the overhang with the extended plane.
    fn render_fill(&self, fmt: PixelFormat, clip: Rect) -> Surface {
        let Some((canvas, original)) = &self.canvas_fill else { return self.fill.render(fmt, clip) };
        let inside = canvas.intersect(&clip);
        if inside.is_empty() {
            return self.fill.render(fmt, clip);
        }
        let mut pixels = original.render(fmt, inside);
        if inside != clip {
            for strip in [
                Rect::new(clip.x0, clip.y0, clip.x1, inside.y0),
                Rect::new(clip.x0, inside.y1, clip.x1, clip.y1),
                Rect::new(clip.x0, inside.y0, inside.x0, inside.y1),
                Rect::new(inside.x1, inside.y0, clip.x1, inside.y1),
            ]
            .into_iter()
            .filter(|r| !r.is_empty())
            {
                let extra = self.fill.render(fmt, strip);
                for (coord, tile) in extra.tiles() {
                    let rect = coord.rect();
                    if strip.contains_rect(&rect) {
                        pixels.put_tiles([(*coord, tile.clone())]);
                    } else {
                        let patch = rect.intersect(&strip);
                        pixels.write_region(patch, &extra.read_region(patch));
                    }
                }
            }
        }
        pixels
    }
}

fn fitting_cache(sh: &ShapeLayer, fmt: PixelFormat) -> Option<&Surface> {
    sh.cache.as_ref().filter(|cache| fmt.mode != ColorMode::Cmyk || (cache.format().mode == fmt.mode && cache.format().alpha))
}

/// [`split`] with the document's pattern paints for vector strokes.
pub fn split_with_patterns(sh: &ShapeLayer, canvas: Rect, depth: SampleType, patterns: &[Pattern], space: PatternSpace) -> Option<(Surface, Surface)> {
    let prepared = PreparedPatterns::new(patterns, PREPARED_PATTERN_BYTES).in_space(space);
    split_in_clip(sh, canvas, canvas, depth, &prepared)
}

/// The split rendered over `clip`, both paints anchored to `canvas`.
fn split_in_clip(sh: &ShapeLayer, canvas: Rect, clip: Rect, depth: SampleType, prepared: &PreparedPatterns) -> Option<(Surface, Surface)> {
    let (patterns, space) = (prepared.source(), prepared.space());
    let fmt = PixelFormat::RGBA8.with_sample(depth);
    let generation = photocraft_raster::spill::read_error_generation();
    let stroke = sh.stroke.as_ref()?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    if let Fill::Pattern { id, name, .. } = &stroke.paint {
        // Imported patterns can share an id across documents without sharing pixels.
        space.hash(&mut h);
        photocraft_doc::pattern::find(patterns, id, name).map(|p| (p.width, p.height, p.surface.generation())).hash(&mut h);
    }
    (canvas.x0, canvas.y0, canvas.x1, canvas.y1, clip.x0, clip.y0, clip.x1, clip.y1).hash(&mut h);
    fmt.hash(&mut h);
    photocraft_color::convert::active_cmyk_space().map(|space| space.id).hash(&mut h);
    format!("{:?}{:?}{:?}{:?}", sh.path, sh.fill, sh.stroke, sh.live).hash(&mut h);
    (sh.density.to_bits(), sh.feather.to_bits()).hash(&mut h);
    // Align Edges moves both parts at render time without touching the path.
    sh.use_aligned_rendering.hash(&mut h);
    if let Some(c) = &sh.cache {
        format!("{:?}{:?}", c.format(), c.default_pixel()).hash(&mut h);
        for (k, t) in c.tiles() {
            (k.tx, k.ty, std::sync::Arc::as_ptr(t) as usize).hash(&mut h);
        }
    }
    let key = h.finish();
    if let Some(parts) = get(cache(), key) {
        return Some(parts);
    }
    let compiled = crate::par::nested(|| CompiledSplit::new_over(sh, clip, canvas, prepared));
    let mut parts = compiled.render(fmt, clip);
    if let Some(cache) = fitting_cache(sh, fmt) {
        fit_stroke(&mut parts, cache, clip, compiled.cached_pattern);
    }
    if photocraft_raster::spill::check_since(generation).is_err()
        || sh.cache.as_ref().is_some_and(|c| c.scratch_health().is_err())
        || !stroke_readable(sh, patterns, generation)
    {
        return Some(parts);
    }
    insert(cache(), key, &parts, sh.cache.as_ref());
    Some(parts)
}

/// The stroke-only shape a Frame's stroke draws: the Frame tool's own border (`Layer::frame`),
/// else a Photoshop Frame's `Group::frame_stroke` along the group's enabled vector mask (the
/// frame outline). `None` for other layers and for a frame without a visible stroke (or, for a
/// Photoshop Frame, a vector mask).
pub fn frame_shape(layer: &Layer) -> Option<ShapeLayer> {
    let LayerContent::Group(g) = &layer.content else { return None };
    if let Some(shape) = layer.frame.as_ref().and_then(|f| f.stroke_shape()) {
        return Some(shape);
    }
    let stroke = g.frame_stroke.as_ref().filter(|s| s.width.is_finite() && s.width > 0.0 && s.opacity > 0.0)?;
    let vm = layer.vector_mask.as_ref().filter(|m| m.enabled && !m.path.is_empty())?;
    Some(ShapeLayer { path: vm.path.clone(), fill: None, stroke: Some(stroke.clone()), ..ShapeLayer::default() })
}

/// A Photoshop Frame's stroke ([`frame_shape`]) rendered over `canvas` in RGBA at `depth`, from
/// the same cache as the shape strokes. It goes above the frame's (masked) content.
pub fn frame_stroke(layer: &Layer, canvas: Rect, depth: SampleType) -> Option<Surface> {
    split(&frame_shape(layer)?, canvas, depth).map(|(_, stroke)| stroke)
}

/// Frame stroke read into a buffer over `rect`. Projected renders rasterize only `rect ∩ canvas`
/// directly into an RGBA buffer without invoking `alloc.surface` (which converts document sources).
pub(crate) fn frame_stroke_buffer_with<A: BufferAlloc>(layer: &Layer, rect: Rect, cx: &Ctx, alloc: &A) -> Result<Option<Buffer>, A::Error> {
    if alloc.render_mode().is_some() {
        let Some(shape) = frame_shape(layer) else { return Ok(None) };
        return cx.projected_shapes.frame_stroke(layer.id, &shape, rect, cx, alloc);
    }
    let Some(stroke) = frame_stroke(layer, cx.canvas, cx.depth) else { return Ok(None) };
    Ok(Some(surface_to_buffer_with(&stroke, rect, alloc)?))
}

/// Fits the stroke part to the shape's own pixels: where they reach past the fill, the stroke
/// covers what the fill doesn't (`(pixels - fill) / (1 - fill)`), in the pixels' colour where we
/// drew no stroke, and elsewhere in the colour that, drawn over the fill, gives back the pixels'
/// colour. Our stroke's own colour would be wrong where the file's fill covers more of the pixel
/// than ours (shapes snapped to whole pixels with a stroke thinner than a pixel): the fitted
/// stroke is then mostly the file's fill, and an edge drawn in the stroke's full colour is far
/// too dark.
fn fit_stroke(parts: &mut (Surface, Surface), cache: &Surface, canvas: Rect, cached_pattern: bool) {
    let (fill, stroke) = parts;
    // Where either has pixels (the stroke may reach past the shape's pixels, and vice versa).
    let (cb, sb) = (crate::bounds::content_bounds(cache), crate::bounds::content_bounds(stroke));
    let r = if cb.is_empty() {
        sb
    } else if sb.is_empty() {
        cb
    } else {
        cb.union(&sb)
    }
    .intersect(&canvas);
    if r.is_empty() {
        return;
    }
    let float = stroke.format().sample == SampleType::F32;
    // Tiles none of the three reaches read as the defaults; with transparent defaults the fit
    // leaves the stroke's default pixel there, so those tiles are exact skips and we can scan
    // just the union of the three surfaces' allocated tiles instead of every canvas tile (two
    // sparse regions on a 300k×300k document would otherwise walk ~1.4M empty tiles). A
    // non-transparent default is everywhere, so the scan falls back to the full rectangle.
    let whole = r;
    let bare_transparent = [fill, &*stroke, cache].iter().all(|s| s.default_pixel().iter().all(|v| *v == 0.0));
    if bare_transparent {
        let mut coords: Vec<TileCoord> = fill.tiles().map(|(c, _)| *c).chain(stroke.tiles().map(|(c, _)| *c)).chain(cache.tiles().map(|(c, _)| *c)).collect();
        coords.sort_unstable();
        coords.dedup();
        for c in coords {
            let r = c.rect().intersect(&whole);
            if !r.is_empty() {
                fit_stroke_rect(fill, stroke, cache, r, float, cached_pattern);
            }
        }
    } else {
        for t in whole.tiles() {
            let r = t.rect().intersect(&whole);
            if !r.is_empty() {
                fit_stroke_rect(fill, stroke, cache, r, float, cached_pattern);
            }
        }
    }
}

/// [`fit_stroke`] over one rectangle.
fn fit_stroke_rect(fill: &mut Surface, stroke: &mut Surface, cache: &Surface, r: Rect, float: bool, cached_pattern: bool) {
    if stroke.format().mode == ColorMode::Cmyk {
        let (mut f, mut s, mut c) = (Vec::new(), Vec::new(), Vec::new());
        fill.read_region_into(r, &mut f);
        stroke.read_region_into(r, &mut s);
        cache.read_region_into(r, &mut c);
        fit_samples(f.as_chunks_mut::<5>().0, s.as_chunks_mut::<5>().0, c.as_chunks::<5>().0, float, cached_pattern);
        if cached_pattern {
            fill.write_region(r, &f);
        }
        stroke.write_region(r, &s);
        return;
    }
    let n = r.width() as usize * r.height() as usize;
    let (mut f, mut s, mut c) = (vec![[0.0f32; 4]; n], vec![[0.0f32; 4]; n], vec![[0.0f32; 4]; n]);
    fill.read_rgba_into(r, &mut f);
    stroke.read_rgba_into(r, &mut s);
    cache.read_rgba_into(r, &mut c);
    fit_samples(&mut f, &mut s, &c, float, cached_pattern);
    if cached_pattern {
        fill.write_region(r, f.as_flattened());
    }
    stroke.write_region(r, s.as_flattened());
}

fn fit_samples<const N: usize>(fill: &mut [[f32; N]], stroke: &mut [[f32; N]], cache: &[[f32; N]], float: bool, cached_pattern: bool) {
    for ((fp, sp), cp) in fill.iter_mut().zip(stroke).zip(cache) {
        if cached_pattern {
            *fp = recover_pattern_fill(sp, *cp, float);
        } else {
            *sp = fit_sample(*fp, *sp, *cp, float);
        }
    }
}

/// A shape's pattern fill may only be available in its combined pixel cache. Outside the vector stroke
/// the cache is the fill. Where they overlap, use the vector stroke's estimated coverage and
/// undo source-over to recover the visible pattern beneath it.
fn recover_pattern_fill<const N: usize>(stroke: &mut [f32; N], cache: [f32; N], hdr: bool) -> [f32; N] {
    let alpha = N - 1;
    let sa = stroke[alpha];
    if sa <= 0.0 {
        return cache;
    }
    let under = cache[alpha] - sa;
    if under <= 0.0 {
        *stroke = cache;
        return [0.0; N];
    }
    let mut fill = cache;
    for i in 0..alpha {
        let value = (cache[alpha] * cache[i] - sa * stroke[i]) / under;
        fill[i] = if hdr { value } else { value.clamp(0.0, 1.0) };
    }
    fill[alpha] = under / (1.0 - sa);
    fill
}

/// Recover the stroke channels and coverage from a cached source-over pixel.
fn fit_sample<const N: usize>(fill: [f32; N], mut stroke: [f32; N], cache: [f32; N], hdr: bool) -> [f32; N] {
    let alpha = N - 1;
    if fill[alpha] < 1.0 - 1e-3 {
        let a = ((cache[alpha] - fill[alpha]) / (1.0 - fill[alpha])).clamp(0.0, 1.0);
        if stroke[alpha] <= 0.0 {
            stroke = cache;
        } else if a > 1e-3 {
            let k = fill[alpha] * (1.0 - a);
            for i in 0..alpha {
                let value = (cache[alpha] * cache[i] - k * fill[i]) / a;
                stroke[i] = if hdr { value } else { value.clamp(0.0, 1.0) };
            }
        }
        stroke[alpha] = a;
    }
    stroke
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_color::Color;
    use photocraft_doc::Fill;
    use photocraft_doc::vector::{Path, ShapeStroke, Subpath};

    fn shape(x: f64) -> ShapeLayer {
        ShapeLayer {
            path: Path::new(vec![Subpath::polygon(&[(x, 10.0), (x + 400.0, 10.0), (x + 400.0, 500.0), (x, 500.0)])]),
            fill: Some(Fill::Solid(Color::rgb(0.2, 0.4, 0.6))),
            stroke: Some(ShapeStroke { width: 6.0, ..ShapeStroke::default() }),
            live: None,
            cache: None,
            psd_raw: None,
            ..ShapeLayer::default()
        }
    }

    #[test]
    fn crossing_tiles_keep_the_canvas_feather_and_the_overhang() {
        let canvas = Rect::new(0, 0, 64, 64);
        let reach = Rect::new(-32, 0, 64, 64);
        let mut sh = shape(-8.0);
        sh.path = Path::new(vec![Subpath::polygon(&[(-8.0, 8.0), (52.0, 8.0), (52.0, 56.0), (4.0, 56.0)])]);
        sh.feather = 6.0;
        let fmt = PixelFormat::RGBA8;
        let mut cache = photocraft_vector::render_shape(&sh, fmt, canvas);
        let outside = Rect::new(-32, 0, 0, 64);
        let expanded = CompiledShape::with_frames(&sh, DEFAULT_TOLERANCE, reach, canvas).render(fmt, outside);
        cache.write_region(outside, &expanded.read_region(outside));
        sh.cache = Some(cache);
        let original = split(&sh, canvas, SampleType::U8).unwrap();
        let no_patterns = PreparedPatterns::new(&[], PREPARED_PATTERN_BYTES);
        let crossing = split_for_render(&sh, canvas, reach, SampleType::U8, &no_patterns).unwrap();
        assert!(crossing.0.read_region(outside).iter().any(|&x| x > 0.0));
        for (part, expected) in [(&crossing.0, &original.0), (&crossing.1, &original.1)] {
            assert!(part.read_region(canvas) == expected.read_region(canvas));
        }
    }

    fn held() -> usize {
        cache().lock().unwrap_or_else(|e| e.into_inner()).0.values().map(|e| entry_bytes(&e.0, e.2.as_ref())).sum()
    }

    fn tile(sample: SampleType, value: f32) -> Surface {
        let mut surface = Surface::new(PixelFormat::RGBA8.with_sample(sample));
        surface.fill_rect(Rect::new(0, 0, 1, 1), &[value, value, value, 1.0]);
        surface
    }

    /// A hit protects that entry while one or several older entries make room for the new split.
    #[test]
    fn split_cache_evicts_the_exact_least_recently_used_entry() {
        for sample in [SampleType::F32, SampleType::U8] {
            let c = Mutex::new(Cache::default());
            let parts = (tile(sample, 0.25), tile(sample, 0.5));
            let source = tile(SampleType::U8, 0.75);
            let bytes = entry_bytes(&parts, Some(&source));
            let slots = (BUDGET / bytes) as u64;
            let incoming = (tile(SampleType::F32, 0.5), tile(SampleType::F32, 0.75));
            let incoming_bytes = entry_bytes(&incoming, Some(&source));
            let victims = (incoming_bytes / bytes) as u64;
            assert_eq!(incoming_bytes % bytes, 0);
            assert!(slots > victims);
            for key in 0..slots {
                assert!(get(&c, key).is_none());
                insert(&c, key, &parts, Some(&source));
            }
            assert!(get(&c, 0).is_some());
            assert!(get(&c, slots).is_none());
            insert(&c, slots, &incoming, Some(&source));
            let c = c.lock().unwrap();
            assert_eq!(c.0.len(), (slots - victims + 1) as usize);
            for key in 0..=slots {
                assert_eq!(c.0.contains_key(&key), key == 0 || key > victims, "{sample:?}: entry {key}");
            }
            assert_eq!(c.0.values().map(|e| entry_bytes(&e.0, e.2.as_ref())).sum::<usize>(), bytes * (slots - victims) as usize + incoming_bytes);
        }
    }

    /// Replacement accounts only the new parts/source and releases the previous tile owners.
    #[test]
    fn split_cache_replacement_updates_bytes_and_releases_old_surfaces() {
        let c = Mutex::new(Cache::default());
        let old_parts = (tile(SampleType::U8, 0.25), tile(SampleType::U8, 0.5));
        let source = tile(SampleType::U8, 0.75);
        let old_part = std::sync::Arc::downgrade(old_parts.0.tiles().next().unwrap().1);
        let old_source = std::sync::Arc::downgrade(source.tiles().next().unwrap().1);
        assert!(get(&c, 7).is_none());
        insert(&c, 7, &old_parts, Some(&source));
        drop(old_parts);
        drop(source);
        assert!(old_part.upgrade().is_some() && old_source.upgrade().is_some());
        let new_parts = (tile(SampleType::F32, 0.5), tile(SampleType::F32, 0.75));
        let source = tile(SampleType::U16, 0.25);
        let expected = entry_bytes(&new_parts, Some(&source));
        insert(&c, 7, &new_parts, Some(&source));
        assert!(old_part.upgrade().is_none() && old_source.upgrade().is_none());
        assert_eq!(get(&c, 7).unwrap().0.pixel(0, 0), new_parts.0.pixel(0, 0));
        let c = c.lock().unwrap();
        assert_eq!(c.0.len(), 1);
        assert_eq!(c.0.values().map(|e| entry_bytes(&e.0, e.2.as_ref())).sum::<usize>(), expected);
    }

    /// Two callers may miss before either renders; the second completion replaces the first.
    #[test]
    fn split_cache_duplicate_misses_do_not_evict_unrelated_entries() {
        let c = Mutex::new(Cache::default());
        let parts = (tile(SampleType::F32, 0.25), tile(SampleType::F32, 0.5));
        let bytes = entry_bytes(&parts, None);
        let slots = (BUDGET / bytes) as u64;
        assert!(slots >= 2);
        for key in 0..slots - 1 {
            assert!(get(&c, key).is_none());
            insert(&c, key, &parts, None);
        }
        // These are the lookup/insert lock acquisitions of two overlapping cold splits.
        assert!(get(&c, slots - 1).is_none());
        assert!(get(&c, slots - 1).is_none());
        insert(&c, slots - 1, &parts, None);
        insert(&c, slots - 1, &parts, None);
        let c = c.lock().unwrap();
        assert_eq!(c.0.len(), slots as usize, "replacing the first result must not evict a neighbor");
        for key in 0..slots {
            assert!(c.0.contains_key(&key), "entry {key} must survive");
        }
        assert_eq!(c.0.values().map(|e| entry_bytes(&e.0, e.2.as_ref())).sum::<usize>(), bytes * slots as usize);
    }

    /// Two cold splits can both miss before either completes; completion order sets recency.
    #[test]
    fn split_cache_orders_overlapping_misses_by_completion() {
        let c = Mutex::new(Cache::default());
        let parts = (tile(SampleType::F32, 0.25), tile(SampleType::F32, 0.5));
        let slots = (BUDGET / entry_bytes(&parts, None)) as u64;
        assert!(slots >= 2);
        assert!(get(&c, 0).is_none());
        assert!(get(&c, 1).is_none());
        insert(&c, 0, &parts, None);
        insert(&c, 1, &parts, None);
        {
            let c = c.lock().unwrap();
            assert!(c.0[&0].1 < c.0[&1].1, "the later completion must get a newer tick");
        }
        for key in 2..=slots {
            insert(&c, key, &parts, None);
        }
        let c = c.lock().unwrap();
        assert_eq!(c.0.len(), slots as usize);
        assert!(!c.0.contains_key(&0), "evict the earlier completion");
        assert!(c.0.contains_key(&1), "keep the later completion");
    }

    /// The split cache stays within its byte budget, evicting the least recently used, and
    /// Edit › Purge › All empties it (#4530).
    #[test]
    fn split_cache_keeps_to_its_budget_and_purges() {
        let canvas = Rect::new(0, 0, 1024, 512);
        for i in 0..6 {
            let parts = split(&shape(f64::from(i) * 10.0), canvas, SampleType::U8).expect("stroked");
            assert!(entry_bytes(&parts, None) > 0);
            assert!(held() <= BUDGET, "shape {i}: {} bytes held", held());
        }
        // Other tests share the cache, so only what this test can rely on: a purge frees bytes.
        assert!(purge_cache() > 0, "something to purge");
    }

    /// Align Edges: the fill and stroke parts (used under layer effects) both take the whole
    /// shape's transform. A 1 px stroke on 10..30 has its outer edge at 9.5..30.5, so the whole
    /// shape moves by +0.5: the fill must move too, though its own bounds are already whole.
    #[test]
    fn align_edges_split_parts_share_the_whole_shape_transform() {
        let canvas = Rect::new(0, 0, 48, 48);
        let sh = ShapeLayer {
            path: photocraft_vector::shapes::rect(10.0, 10.0, 20.0, 20.0),
            fill: Some(Fill::Solid(Color::BLACK)),
            stroke: Some(ShapeStroke { width: 1.0, ..Default::default() }),
            use_aligned_rendering: true,
            ..Default::default()
        };
        let (fill, stroke) = split(&sh, canvas, SampleType::U8).unwrap();
        let alpha = |s: &Surface, x| photocraft_raster::to_rgba(&s.format(), &s.pixel(x, 20))[3];
        // Stroke on columns 10 and 30 (its outer edge 10..31), the fill 10.5..30.5 inside it.
        assert_eq!([alpha(&stroke, 9), alpha(&stroke, 10), alpha(&stroke, 11), alpha(&stroke, 30), alpha(&stroke, 31)], [0.0, 1.0, 0.0, 1.0, 0.0]);
        assert!((alpha(&fill, 10) - 0.5).abs() < 0.01 && (alpha(&fill, 30) - 0.5).abs() < 0.01, "the fill moved with the stroke");
        // Off: both parts at their stored place.
        let (fill, _) = split(&ShapeLayer { use_aligned_rendering: false, ..sh.clone() }, canvas, SampleType::U8).unwrap();
        assert_eq!([alpha(&fill, 9), alpha(&fill, 10), alpha(&fill, 29), alpha(&fill, 30)], [0.0, 1.0, 1.0, 0.0]);
    }

    /// Align Edges on a shape whose stroke already ends on whole pixels (a 1 px stroke around
    /// 10.5..30.5 reaches 10..31): nothing moves, so the fill must not snap to its own bounds.
    #[test]
    fn align_edges_leaves_both_parts_in_place_when_the_whole_shape_is_already_aligned() {
        let canvas = Rect::new(0, 0, 48, 48);
        let sh = ShapeLayer {
            path: photocraft_vector::shapes::rect(10.5, 10.5, 20.0, 20.0),
            fill: Some(Fill::Solid(Color::BLACK)),
            stroke: Some(ShapeStroke { width: 1.0, ..Default::default() }),
            use_aligned_rendering: true,
            ..Default::default()
        };
        let alpha = |s: &Surface, x| photocraft_raster::to_rgba(&s.format(), &s.pixel(x, 20))[3];
        let aligned = split(&sh, canvas, SampleType::U8).unwrap();
        let stored = split(&ShapeLayer { use_aligned_rendering: false, ..sh.clone() }, canvas, SampleType::U8).unwrap();
        for x in [9, 10, 11, 29, 30, 31] {
            assert!((alpha(&aligned.0, x) - alpha(&stored.0, x)).abs() < 0.01, "fill moved at column {x}");
            assert!((alpha(&aligned.1, x) - alpha(&stored.1, x)).abs() < 0.01, "stroke moved at column {x}");
        }
    }
}

/// A plane that is not kept takes no room in the feather budget, however often it is compiled.
#[cfg(test)]
#[test]
fn a_forgotten_projected_shape_gives_its_feather_budget_back() {
    let mut state = ProjectedSlots { feather_bytes: 30, ..Default::default() };
    let (gone, kept) = (ProjectedShapeSlot::default(), ProjectedShapeSlot::default());
    state.slots.insert((LayerId(1), None), (gone.clone(), 10));
    state.slots.insert((LayerId(2), None), (kept, 20));
    state.forget(&gone);
    state.forget(&gone);
    assert_eq!((state.slots.len(), state.feather_bytes), (1, 20));
}

#[cfg(test)]
mod pattern_retention_tests {
    use super::*;
    use crate::InfallibleBufferAlloc;
    use photocraft_color::Color;
    use photocraft_doc::vector::{Path, ShapeStroke, Subpath};
    use photocraft_doc::{Document, Pattern};
    use photocraft_geom::Size;

    fn pattern_stroked_shape(id: &str, name: &str) -> ShapeLayer {
        ShapeLayer {
            path: Path::new(vec![Subpath::polygon(&[(4.0, 4.0), (36.0, 4.0), (36.0, 36.0), (4.0, 36.0)])]),
            fill: Some(Fill::Solid(Color::rgb(0.2, 0.4, 0.6))),
            stroke: Some(ShapeStroke {
                width: 6.0,
                paint: Fill::Pattern { id: id.into(), name: name.into(), scale: 100.0, angle: 0.0, link: true, phase: (0.0, 0.0) },
                ..ShapeStroke::default()
            }),
            ..ShapeLayer::default()
        }
    }

    fn paintable_pattern(id: &str) -> Pattern {
        let mut surface = Surface::new(PixelFormat::RGBA8);
        surface.fill_rect(Rect::new(0, 0, 8, 8), &[0.9, 0.2, 0.1, 1.0]);
        Pattern { id: id.into(), name: id.into(), width: 8, height: 8, surface, source_mode: None, source_table: None }
    }

    fn unpaintable_pattern(id: &str) -> Pattern {
        Pattern { id: id.into(), name: id.into(), width: 0, height: 0, surface: Surface::new(PixelFormat::RGBA8), source_mode: None, source_table: None }
    }

    fn over_uncached_cap_pattern(id: &str) -> Pattern {
        // 10_000 x 10_000 RGBA f32 = 1.6 GB > MAX_UNCACHED_PATTERN_BYTES; sparse surface allocates nothing.
        Pattern {
            id: id.into(),
            name: id.into(),
            width: 10_000,
            height: 10_000,
            surface: Surface::new(PixelFormat::RGBA8),
            source_mode: None,
            source_table: None,
        }
    }

    /// #34374: a missing, unpaintable, or over-uncached-cap stroke pattern holds no pattern pixels,
    /// so CMYK and projected renders must retain the compiled shape slot across tiles instead of recompiling.
    #[test]
    fn missing_and_unpaintable_stroke_patterns_retain_compiled_split_slots() {
        let canvas = Rect::new(0, 0, 40, 40);
        let tile_a = Rect::new(0, 0, 20, 40);
        let tile_b = Rect::new(20, 0, 40, 40);
        let cases = [
            ("missing", Vec::new(), pattern_stroked_shape("no-such-pattern", "Missing")),
            ("unpaintable", vec![unpaintable_pattern("empty-pat")], pattern_stroked_shape("empty-pat", "Empty")),
            ("over_uncached_cap", vec![over_uncached_cap_pattern("huge-pat")], pattern_stroked_shape("huge-pat", "Huge")),
        ];
        for (label, doc_patterns, sh) in cases {
            let mut doc = Document::new(label, Size::new(40, 40), ColorMode::Cmyk, SampleType::U8);
            doc.patterns = doc_patterns;
            let patterns = PreparedPatterns::new(&doc.patterns, PREPARED_PATTERN_BYTES).in_doc(&doc);

            let cmyk = RenderCmykShapes::default();
            let key = std::ptr::from_ref(&sh) as usize;
            let _ = cmyk.split(&sh, canvas, tile_a, SampleType::U8, &patterns);
            let first = cmyk.0.lock().unwrap().get(&key).cloned().expect("CMYK slot should be retained");
            let _ = cmyk.split(&sh, canvas, tile_b, SampleType::U8, &patterns);
            let second = cmyk.0.lock().unwrap().get(&key).cloned().expect("CMYK slot should stay retained");
            assert!(Arc::ptr_eq(&first, &second), "{label}: CMYK split must reuse the compiled slot");

            let cx = Ctx::for_doc(&doc, &patterns);
            let id = LayerId(7);
            let _ = cx.projected_shapes.split_with(id, &sh, tile_a, None, &cx, &InfallibleBufferAlloc).unwrap();
            let first = cx.projected_shapes.shapes.lock().unwrap().slots.get(&(id, None)).map(|(s, _)| s.clone()).expect("projected slot should be retained");
            let _ = cx.projected_shapes.split_with(id, &sh, tile_b, None, &cx, &InfallibleBufferAlloc).unwrap();
            let second =
                cx.projected_shapes.shapes.lock().unwrap().slots.get(&(id, None)).map(|(s, _)| s.clone()).expect("projected slot should stay retained");
            assert!(Arc::ptr_eq(&first, &second), "{label}: projected split must reuse the compiled slot");
        }
    }

    /// Over-budget live patterns returned by `PreparedPatterns::get` must still be evicted so
    /// uncached pattern pixels are released after rendering the tile; in-budget patterns stay kept.
    #[test]
    fn live_uncached_stroke_patterns_still_evict_compiled_split_slots() {
        let canvas = Rect::new(0, 0, 40, 40);
        let sh = pattern_stroked_shape("live-pat", "Live");
        let mut doc = Document::new("budget", Size::new(40, 40), ColorMode::Cmyk, SampleType::U8);
        doc.patterns = vec![paintable_pattern("live-pat")];

        // Over budget (0 bytes): `get` builds an uncached tile -> slot must be evicted.
        let uncached = PreparedPatterns::new(&doc.patterns, 0).in_doc(&doc);
        let cmyk = RenderCmykShapes::default();
        let key = std::ptr::from_ref(&sh) as usize;
        let _ = cmyk.split(&sh, canvas, canvas, SampleType::U8, &uncached);
        assert!(!cmyk.0.lock().unwrap().contains_key(&key), "CMYK slot must evict over-budget live pattern");

        let cx = Ctx::for_doc(&doc, &uncached);
        let id = LayerId(9);
        let _ = cx.projected_shapes.split_with(id, &sh, canvas, None, &cx, &InfallibleBufferAlloc).unwrap();
        assert!(!cx.projected_shapes.shapes.lock().unwrap().slots.contains_key(&(id, None)), "projected slot must evict over-budget live pattern");

        // Within budget: `get` caches the tile -> slot stays retained.
        let cached = PreparedPatterns::new(&doc.patterns, PREPARED_PATTERN_BYTES).in_doc(&doc);
        let cmyk = RenderCmykShapes::default();
        let _ = cmyk.split(&sh, canvas, canvas, SampleType::U8, &cached);
        assert!(cmyk.0.lock().unwrap().contains_key(&key), "CMYK slot must retain in-budget pattern");

        let cx = Ctx::for_doc(&doc, &cached);
        let _ = cx.projected_shapes.split_with(id, &sh, canvas, None, &cx, &InfallibleBufferAlloc).unwrap();
        assert!(cx.projected_shapes.shapes.lock().unwrap().slots.contains_key(&(id, None)), "projected slot must retain in-budget pattern");
    }

    /// #35014: RGB compositing must pass the render's shared `PreparedPatterns` into
    /// `shape_split::split_for_render` instead of rebuilding a fresh `PreparedPatterns` per miss.
    #[test]
    fn rgb_compositor_shares_prepared_patterns_across_split_cache_misses() {
        let canvas = Rect::new(0, 0, 40, 40);
        let pat_id = "rgb-split-shared-35014";
        let mut sh = pattern_stroked_shape(pat_id, pat_id);
        sh.cache = Some(photocraft_vector::render_shape(&sh, PixelFormat::RGBA8, canvas));
        let mut doc = Document::new("rgb-split-shared", Size::new(40, 40), ColorMode::Rgb, SampleType::U8);
        doc.patterns = vec![paintable_pattern(pat_id)];
        let mut layer = Layer::new("shape", LayerContent::Shape(sh.clone()));
        layer.fill_opacity = 0.5;
        doc.layers.push(layer);

        let prepared = PreparedPatterns::new(&doc.patterns, PREPARED_PATTERN_BYTES).in_doc(&doc);
        assert!(!prepared.retains(pat_id, pat_id));
        let cx = Ctx::for_doc(&doc, &prepared);
        let rendered = crate::render::render_tiled_with_alloc(&doc, canvas, 16, &cx, None, &InfallibleBufferAlloc).unwrap();

        assert!(prepared.retains(pat_id, pat_id), "RGB compositor must populate the render's shared PreparedPatterns when splitting a pattern stroke");
        let (_, stroke) = split_with_patterns(&sh, canvas, SampleType::U8, &doc.patterns, PatternSpace::of(&doc)).unwrap();
        assert!(rendered.px.iter().any(|p| p[3] > 0.0) && stroke.pixel(4, 20)[3] > 0.0);
    }
}

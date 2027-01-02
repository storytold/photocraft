use super::composite::{adjustment_quantum, blend_into};
use super::ctx::Ctx;
use super::extents::{effect_shape, effects_reach, mask_vals, recycle_mask};
use super::fx_cache::effect_maps;
use super::{
    BlendMode, Buffer, BufferAlloc, Document, Fill, InfallibleBufferAlloc, Layer, LayerContent, Pattern, Rect, Surface, bounds, effects, gradient_fill,
    pattern, shape_split,
};

/// Tile size for parallel rendering (tile results are independent).
pub const RENDER_TILE: i32 = 256;

#[cfg(test)]
#[test]
fn scratch_reuse_preserves_pixels() {
    // 256 × 256 pixels of [f32; 4] (1 MiB): over `MIN_POOLED_BYTES`, so the pool keeps it.
    let rect = Rect::new(-2, -3, 254, 253);
    for fmt in [photocraft_color::PixelFormat::RGBA8, photocraft_color::PixelFormat::RGBA16, photocraft_color::PixelFormat::RGBA32F] {
        let s = Surface::with_default(fmt, &[0.2, 0.4, 0.6, 0.8]);
        let mut buf = surface_to_scratch(&s, rect);
        assert_eq!(buf, surface_to_buffer(&s, rect));
        buf.px.fill([1.0; 4]);
        // A dropped buffer goes back to the pool; the next one must come out cleared.
        drop(buf);
        let reused = Buffer::transparent(rect);
        assert!(reused.px.iter().all(|p| p == &[0.0; 4]));
        let nested = Buffer::transparent(rect);
        assert_ne!(nested.px.as_ptr(), reused.px.as_ptr());
    }
}

/// `layer`'s cached fill pixels, while they stand for its fill `f` as `alloc` renders it: a
/// gradient `alloc` prepared says so itself.
pub(crate) fn valid_fill_cache<'a, A: BufferAlloc + ?Sized>(layer: &'a Layer, f: &Fill, alloc: &A) -> Option<&'a photocraft_doc::FillCache> {
    let gradient = if matches!(f, Fill::Gradient { .. }) { alloc.gradient(layer.id) } else { None };
    layer.fill_cache.as_ref().filter(|c| gradient.map_or_else(|| c.fill == *f, |(_, _, cache_matches)| cache_matches))
}

/// Render a layer's own content (no blending into the backdrop yet) into an isolated buffer.
/// Returns None for layers that operate on the backdrop (adjustments, pass-through groups).
#[cfg(test)]
pub(crate) fn render_content(layer: &Layer, rect: Rect, cx: &Ctx) -> Option<Buffer> {
    match render_content_with(layer, rect, cx, &InfallibleBufferAlloc) {
        Ok(buffer) => buffer,
        Err(never) => match never {},
    }
}

pub(crate) fn render_content_with<A: BufferAlloc>(layer: &Layer, rect: Rect, cx: &Ctx, alloc: &A) -> Result<Option<Buffer>, A::Error> {
    // Native source conversion must see exact combined coverage before validating channels.
    // Defer group masks until after their children, retaining the existing nesting footprint.
    let early_mask = alloc.render_mode().is_some() && !matches!(&layer.content, LayerContent::Group(_) | LayerContent::Adjustment(_));
    let mask = if early_mask { mask_vals(layer, rect, cx) } else { None };
    let mut buf = match &layer.content {
        LayerContent::Group(g) => {
            let mut b = alloc.filled(rect, [0.0; 4])?;
            super::composite::composite_stack_at_with(&g.children, &mut b, cx, super::advanced::Scope::ISOLATED, alloc)?;
            b
        }
        LayerContent::Fill(original) => {
            let gradient = if matches!(original, Fill::Gradient { .. }) { alloc.gradient(layer.id) } else { None };
            let projected = alloc.fill(original);
            let f = gradient.map(|(fill, _, _)| fill).or(projected.as_ref()).unwrap_or(original);
            let cache = valid_fill_cache(layer, f, alloc);
            let mut fill_buf = match cache {
                // Photoshop's own rendering, valid while the fill is unchanged.
                Some(c) => surface_to_scratch_with(&c.surface, rect, mask.as_deref(), alloc)?,
                _ if gradient.is_some() => {
                    let mut buffer = alloc.filled(rect, [0.0; 4])?;
                    if let Some((fill, ramp, _)) = gradient {
                        gradient_fill::render_prepared_into(fill, ramp, rect, fill_frame(layer, cx.canvas), adjustment_quantum(cx.depth), &mut buffer.px);
                    }
                    buffer
                }
                _ if cx.mode == photocraft_color::ColorMode::Cmyk => {
                    let frame = fill_frame(layer, cx.canvas);
                    let native_rect = if matches!(f, Fill::Solid(_)) { Rect::new(0, 0, 1, 1) } else { rect };
                    match gradient_fill::render_cmyk_fill(f, native_rect, frame, cx.depth) {
                        Some(s) if matches!(f, Fill::Solid(_)) => alloc.filled(rect, s.rgba(0, 0))?,
                        Some(s) => surface_to_buffer_with(&s, rect, alloc)?,
                        None => render_fill_with(f, rect, frame, Some(pattern_anchor(layer, frame)), cx.patterns, adjustment_quantum(cx.depth), alloc)?,
                    }
                }
                _ => {
                    let frame = fill_frame(layer, cx.canvas);
                    render_fill_with(f, rect, frame, Some(pattern_anchor(layer, frame)), cx.patterns, adjustment_quantum(cx.depth), alloc)?
                }
            };
            // A valid cache keeps the shape its pixels give it, past the canvas too.
            if let Some(end) = alloc.fills_end_at().filter(|end| cache.is_none() && !end.contains_rect(&rect)) {
                let w = rect.width().max(1) as usize;
                for (i, p) in fill_buf.px.iter_mut().enumerate() {
                    let (x, y) = (rect.x0.saturating_add((i % w) as i32), rect.y0.saturating_add((i / w) as i32));
                    if !(end.x0..end.x1).contains(&x) || !(end.y0..end.y1).contains(&y) {
                        *p = [0.0; 4];
                    }
                }
            }
            fill_buf
        }
        LayerContent::Adjustment(_) => return Ok(None),
        _ => match layer.surface() {
            Some(s) => surface_to_scratch_with(s, rect, mask.as_deref(), alloc)?,
            None => alloc.filled(rect, [0.0; 4])?,
        },
    };
    if let Some(m) = if early_mask { mask } else { mask_vals(layer, rect, cx) } {
        for (p, k) in buf.px.iter_mut().zip(&m) {
            p[3] *= k;
        }
        recycle_mask(Some(m));
    }
    // A Frame's stroke lies over its masked content; the frame doesn't clip it.
    if let Some(stroke) = shape_split::frame_stroke_buffer_with(layer, rect, cx, alloc)? {
        blend_into(&mut buf, &stroke, BlendMode::Normal, 1.0);
    }
    Ok(Some(buf))
}

/// The shape `layer`'s effect maps are built from over `rect` (row-major; for the GPU
/// compositor): its content's alpha (masks applied), joined with the [`effect_outline`] of a
/// filled shape. Zero for adjustment layers. A fill layer's shape ends at the canvas (zero past
/// it), as does a group's fill layers' share of its shape, though they render on past it.
///
/// See also [`stroke_frame`].
pub fn layer_shape(doc: &Document, layer: &Layer, rect: Rect) -> Vec<f32> {
    let patterns = pattern::PreparedPatterns::new(&doc.patterns, pattern::PREPARED_PATTERN_BYTES).in_doc(doc);
    let cx = Ctx::for_doc(doc, &patterns);
    effect_shape(layer, rect, &cx)
}

/// The frame a gradient stroke `st` of `layer` is laid out in (`effects::FxMaps::stroke_frame`),
/// from the layer's cached effect maps; `None` when `st` isn't a gradient stroke of the layer or
/// has Align with Layer off (it then spans the layer's effects frame). For the GPU compositor.
pub fn stroke_frame(doc: &Document, layer: &Layer, st: &photocraft_doc::StrokeFx) -> Option<Rect> {
    if !matches!(st.paint, photocraft_doc::FxPaint::Gradient(_)) || !effects::has_effects(layer) {
        return None;
    }
    let patterns = pattern::PreparedPatterns::new(&doc.patterns, pattern::PREPARED_PATTERN_BYTES).in_doc(doc);
    let cx = Ctx::for_doc(doc, &patterns);
    if effects::distant_shadow_in_children(layer) {
        // The same frame as the CPU maps: a plain group's stroke spans the canvas.
        if let Some(canvas) = super::fx_cache::group_stroke_canvas(layer, &cx) {
            return Some(canvas);
        }
        let bounds = match super::fx_cache::distant_group_stroke_bounds(layer, &cx, &InfallibleBufferAlloc) {
            Ok(bounds) => bounds,
            Err(never) => match never {},
        };
        return bounds.map(|(shape, whole)| effects::stroke_frame_from_bounds(shape, effects::stroke_widths(st).1, whole));
    }
    effect_maps(layer, doc.bounds(), &cx).stroke_frame(st)
}

/// Exact live Gradient Stroke geometry and coverage from the compositor's existing maps.
/// Gradient strokes are non-local maps: effect_region_in uses the same full source region for
/// this lookup, CPU partial rendering and GPU planning. The global map key is unchanged.
pub fn gradient_stroke_layout(doc: &Document, layer: &Layer) -> Option<effects::GradientStrokeLayout> {
    if !layer.effects.enabled || !layer.effects.items.iter().any(|e| {
        matches!(e, photocraft_doc::Effect::Stroke(st) if st.common.enabled && st.common.opacity > 0.0 && matches!(st.paint, photocraft_doc::FxPaint::Gradient(_)))
    }) {
        return None;
    }
    let source = crate::advanced::effects_source(layer);
    let strokes: Vec<_> = source
        .effects
        .items
        .iter()
        .filter_map(|e| match e {
            photocraft_doc::Effect::Stroke(st) if st.common.enabled && st.common.opacity > 0.0 && matches!(st.paint, photocraft_doc::FxPaint::Gradient(_)) => {
                Some(st)
            }
            _ => None,
        })
        .collect();
    if strokes.is_empty() {
        return None;
    }
    let patterns = pattern::PreparedPatterns::new(&doc.patterns, pattern::PREPARED_PATTERN_BYTES).in_doc(doc);
    let cx = Ctx::for_doc(doc, &patterns);
    let cmyk = crate::cmyk_space(doc);
    let maps = photocraft_color::convert::with_cmyk_space(cmyk.as_ref(), || {
        crate::render::in_blend_space(
            doc.mode == photocraft_color::ColorMode::Lab,
            doc.depth == photocraft_color::SampleType::F32,
            crate::render::eight_bit_rgb(doc),
            || effect_maps(&source, doc.bounds(), &cx),
        )
    });
    let frames = strokes.iter().map(|st| maps.stroke_frame(st)).collect();
    Some(effects::GradientStrokeLayout { shape: maps.gradient_shape()?.clone(), frames })
}

pub fn surface_to_buffer(s: &Surface, rect: Rect) -> Buffer {
    let mut buf = Buffer::transparent(rect);
    s.read_rgba_into(rect, &mut buf.px);
    buf
}

pub(crate) fn surface_to_buffer_with<A: BufferAlloc>(s: &Surface, rect: Rect, alloc: &A) -> Result<Buffer, A::Error> {
    if let Some(buffer) = alloc.surface(s, rect)? {
        return Ok(buffer);
    }
    let mut buf = alloc.filled(rect, [0.0; 4])?;
    s.read_rgba_into(rect, &mut buf.px);
    Ok(buf)
}

fn render_fill_with<A: BufferAlloc>(
    fill: &Fill,
    rect: Rect,
    frame: Rect,
    anchor: Option<(f64, f64)>,
    patterns: &pattern::PreparedPatterns<'_>,
    quantum: Option<f32>,
    alloc: &A,
) -> Result<Buffer, A::Error> {
    match fill {
        Fill::Solid(c) => {
            let rgb = c.to_rgb();
            alloc.filled(rect, [rgb[0], rgb[1], rgb[2], c.alpha])
        }
        Fill::Gradient { .. } => {
            let mut buffer = alloc.filled(rect, [0.0; 4])?;
            gradient_fill::render_quantized_into(fill, rect, frame, quantum, &mut buffer.px);
            Ok(buffer)
        }
        Fill::Pattern { name, id, scale, angle, link, phase } => {
            let mut buffer = alloc.filled(rect, [0.0; 4])?;
            if let Some(tile) = patterns.get(id, name) {
                let place = match anchor {
                    Some(pt) => pattern::Placement::fill_anchored(pt, *link, *phase, *scale, *angle),
                    None => pattern::Placement::fill(frame, *link, *phase, *scale, *angle),
                };
                pattern::render_into(&tile, &place, rect, &mut buffer.px);
                patterns.project_buffer(&mut buffer.px);
            }
            Ok(buffer)
        }
    }
}

#[cfg(test)]
fn surface_to_scratch(s: &Surface, rect: Rect) -> Buffer {
    let mut buf = Buffer::transparent(rect);
    s.read_rgba_into(rect, &mut buf.px);
    buf
}

pub(crate) fn surface_to_scratch_with<A: BufferAlloc>(s: &Surface, rect: Rect, coverage: Option<&[f32]>, alloc: &A) -> Result<Buffer, A::Error> {
    if let Some(buffer) = alloc.surface_with_coverage(s, rect, coverage)? {
        return Ok(buffer);
    }
    let mut buf = alloc.filled(rect, [0.0; 4])?;
    s.read_rgba_into(rect, &mut buf.px);
    Ok(buf)
}

/// A pattern fill layer's PSD `fxrp` effects reference point rounded to whole pixels, when both
/// its coordinates are finite; `None` otherwise, as for a layer without one.
pub fn reference_anchor(layer: &Layer) -> Option<(f64, f64)> {
    let (x, y) = layer.effects.reference?;
    (x.is_finite() && y.is_finite()).then(|| (x.round(), y.round()))
}

/// Anchor point for a pattern fill layer: its [`reference_anchor`] when present, else the
/// top-left of `frame`.
pub fn pattern_anchor(layer: &Layer, frame: Rect) -> (f64, f64) {
    if let Some(anchor) = reference_anchor(layer) {
        return anchor;
    }
    if frame.is_empty() { (0.0, 0.0) } else { (f64::from(frame.x0), f64::from(frame.y0)) }
}

/// The frame a fill layer's gradient is laid out in ("Align with layer", Photoshop's default):
/// the layer's bounds, i.e. the area its masks reveal: a hide-all pixel mask's painted area, or
/// the vector mask's path; otherwise the canvas.
pub fn fill_frame(layer: &Layer, canvas: Rect) -> Rect {
    frame_in(layer, canvas, true, false)
}

/// How far a hide-all pixel mask moves the corner of a fill layer's [`fill_frame`]: from the
/// corner the frame has without that mask (the canvas's, or the vector mask path's) to the
/// corner of the mask's painted area. A linked pattern fill is tiled from the frame's corner,
/// while a PSD measures its phase as if the pixel mask were not there (#19990). (0, 0) when
/// the layer has no such mask.
///
/// A vector mask edge within [`PATH_SNAP`] of a whole pixel counts as on it: a PSD stores path
/// points as 8.24 fixed-point fractions of the document size, so an edge at x = 100 of a 300 px
/// document reopens at 99.999994. Saving and opening then get the same shift.
pub fn pixel_mask_frame_shift(layer: &Layer, canvas: Rect) -> (i32, i32) {
    let masked = frame_in(layer, canvas, true, true);
    let bare = frame_in(layer, canvas, false, true);
    (masked.x0 - bare.x0, masked.y0 - bare.y0)
}

/// How far from a whole pixel [`pixel_mask_frame_shift`] still puts a vector mask edge on it:
/// more than the 8.24 fixed-point rounding of a path point in the largest PSB (300,000 px,
/// 300,000 / 2^25 < 0.009 px), far less than a pixel.
const PATH_SNAP: f64 = 1.0 / 64.0;

/// `v` to a whole pixel with `outward` (`f64::floor` for a near edge, `f64::ceil` for a far
/// one); with `snap`, to the nearest one when it lies within [`PATH_SNAP`] of it.
fn path_edge(v: f64, outward: fn(f64) -> f64, snap: bool) -> i32 {
    let nearest = v.round();
    if snap && (v - nearest).abs() < PATH_SNAP { nearest as i32 } else { outward(v) as i32 }
}

/// [`fill_frame`]; `pixel_mask: false` leaves the layer's pixel mask out, `snap_path: true`
/// rounds vector mask edges as [`pixel_mask_frame_shift`] does.
fn frame_in(layer: &Layer, canvas: Rect, pixel_mask: bool, snap_path: bool) -> Rect {
    let mut frame = canvas;
    // "Align with layer" off: the canvas (the Gradient tool's live gradients).
    if let LayerContent::Fill(Fill::Gradient { align: false, .. }) = &layer.content {
        return frame;
    }
    if pixel_mask
        && let Some(m) = &layer.mask
        && m.enabled
        && m.surface.default_pixel().first().is_some_and(|v| *v <= 0.0)
    {
        let b = bounds::content_bounds(&m.surface).intersect(&canvas);
        if !b.is_empty() {
            frame = b;
        }
    }
    if let Some(vm) = &layer.vector_mask
        && vm.enabled
        && !vm.path.inverted
        && let Some((x0, y0, x1, y1)) = vm.path.control_bounds()
    {
        let (x0, y0) = (path_edge(x0, f64::floor, snap_path), path_edge(y0, f64::floor, snap_path));
        let (x1, y1) = (path_edge(x1, f64::ceil, snap_path), path_edge(y1, f64::ceil, snap_path));
        let b = Rect::new(x0, y0, x1, y1).intersect(&frame);
        if !b.is_empty() {
            frame = b;
        }
    }
    frame
}

/// A fill layer's content over `canvas`, laid out in the frame its masks give it (as the
/// compositor does) but without applying the masks: the pixels a PSD fill layer stores. A pattern
/// keeps its own colours; [`render_fill_content_in`] paints it as a document does.
pub fn render_fill_content(layer: &Layer, f: &Fill, canvas: Rect, patterns: &[Pattern]) -> Buffer {
    render_fill_content_in(layer, f, canvas, patterns, pattern::PatternSpace::Mode(photocraft_color::ColorMode::Rgb))
}

/// [`render_fill_content`] with a pattern painted in `space`. A file stores the pixels of a
/// document's fill layers in [`pattern::PatternSpace::of_pixels`] of the document, so they are
/// what the compositor shows for the layer.
pub fn render_fill_content_in(layer: &Layer, f: &Fill, canvas: Rect, patterns: &[Pattern], space: pattern::PatternSpace) -> Buffer {
    let prepared = pattern::PreparedPatterns::new(patterns, pattern::PREPARED_PATTERN_BYTES).in_space(space);
    let frame = fill_frame(layer, canvas);
    render_fill_anchored(f, canvas, frame, Some(pattern_anchor(layer, frame)), &prepared, None)
}

/// [`render_fill_content_in`] over `rect` alone, the fill still laid out as it is over `canvas`:
/// part of the canvas without rendering all of it. Fails rather than aborts when the pixels cannot
/// be allocated.
pub fn try_render_fill_content_over(
    layer: &Layer,
    f: &Fill,
    rect: Rect,
    canvas: Rect,
    patterns: &[Pattern],
    space: pattern::PatternSpace,
) -> Result<Buffer, photocraft_raster::AllocationError> {
    let prepared = pattern::PreparedPatterns::new(patterns, pattern::PREPARED_PATTERN_BYTES).in_space(space);
    let frame = fill_frame(layer, canvas);
    render_fill_with(f, rect, frame, Some(pattern_anchor(layer, frame)), &prepared, None, &crate::FallibleBufferAlloc)
}

/// The native inks of the solid or gradient fill `f` over `canvas`, written into `out` block by block. They come in a
/// surface, which holds whole tiles: a wide canvas is split into columns, not into thinner bands.
fn render_cmyk_fill_blocks(f: &Fill, canvas: Rect, frame: Rect, depth: photocraft_color::SampleType, out: &mut Surface) {
    let tile = photocraft_geom::TILE_SIZE as u64;
    let width = u64::from(canvas.width()).min(crate::BAND_PIXELS / tile);
    let height = crate::BAND_PIXELS / width / tile * tile;
    let mut values: Vec<f32> = Vec::new();
    for y in (canvas.y0..canvas.y1).step_by(height as usize) {
        for x in (canvas.x0..canvas.x1).step_by(width as usize) {
            let part = Rect::new(x, y, x.saturating_add(width as i32).min(canvas.x1), y.saturating_add(height as i32).min(canvas.y1));
            if let Some(inks) = gradient_fill::render_cmyk_fill(f, part, frame, depth) {
                let inks = if inks.format() == out.format() { inks } else { inks.convert(out.format()) };
                inks.read_region_into(part, &mut values);
                out.write_region(part, &values);
            }
        }
    }
}

/// Writes into `out`, a surface in the pixel format of a document of `mode` and `depth`, the pixels the compositor draws
/// for the fill layer `layer` over `canvas` in that document, laid out in the frame its masks give it but without applying
/// them. A solid or gradient fill of a CMYK document keeps its native inks; a dithered gradient is rounded to the depth's
/// levels. One band of rows at a time, each of about [`crate::BAND_PIXELS`] pixels, so a large canvas needs no buffer of
/// its own size. Call it in the document's CMYK space ([`crate::cmyk_space`]). Writes nothing for another layer.
pub fn render_fill_content_bands(
    layer: &Layer,
    canvas: Rect,
    patterns: &[Pattern],
    space: pattern::PatternSpace,
    mode: photocraft_color::ColorMode,
    depth: photocraft_color::SampleType,
    out: &mut Surface,
) {
    let LayerContent::Fill(f) = &layer.content else { return };
    if canvas.is_empty() {
        return;
    }
    let prepared = pattern::PreparedPatterns::new(patterns, pattern::PREPARED_PATTERN_BYTES).in_space(space);
    let frame = fill_frame(layer, canvas);
    let anchor = pattern_anchor(layer, frame);
    let fmt = out.format();
    if mode == photocraft_color::ColorMode::Cmyk && !matches!(f, Fill::Pattern { .. }) {
        return render_cmyk_fill_blocks(f, canvas, frame, depth, out);
    }
    let rows = (crate::BAND_PIXELS / u64::from(canvas.width().max(1))).clamp(1, u64::from(canvas.height().max(1))) as i32;
    let mut values: Vec<f32> = Vec::new();
    let mut y = canvas.y0;
    while y < canvas.y1 {
        let band = Rect::new(canvas.x0, y, canvas.x1, y.saturating_add(rows).min(canvas.y1));
        let buf = render_fill_anchored(f, band, frame, Some(anchor), &prepared, adjustment_quantum(depth));
        values.clear();
        values.extend(buf.px.iter().flat_map(|p| photocraft_raster::from_rgba(&fmt, *p)));
        out.write_region(band, &values);
        y = band.y1;
    }
}

/// `quantum`: the document depth's levels, which a dithered gradient is rounded to
/// ([`gradient_fill::render_quantized`]); `None` keeps it in float.
#[cfg(test)]
pub(crate) fn render_fill(f: &Fill, rect: Rect, canvas: Rect, patterns: &pattern::PreparedPatterns<'_>, quantum: Option<f32>) -> Buffer {
    render_fill_anchored(f, rect, canvas, None, patterns, quantum)
}

fn render_fill_anchored(
    f: &Fill,
    rect: Rect,
    canvas: Rect,
    anchor: Option<(f64, f64)>,
    patterns: &pattern::PreparedPatterns<'_>,
    quantum: Option<f32>,
) -> Buffer {
    match render_fill_with(f, rect, canvas, anchor, patterns, quantum, &InfallibleBufferAlloc) {
        Ok(buffer) => buffer,
        Err(never) => match never {},
    }
}

/// `true` when a pixel-backed layer has nothing to contribute in `rect`:
/// no allocated tiles there, a transparent default, and no effects (which
/// could reach in from outside). Clipped layers depend on the base, so they
/// vanish with it.
pub(crate) fn empty_in(layer: &Layer, rect: Rect) -> bool {
    if effects::has_effects(layer) {
        // An adjustment layer changes the backdrop wherever it lies, however far its effects reach.
        if matches!(layer.content, LayerContent::Adjustment(_)) {
            return false;
        }
        // Render tiles away from a small text layer and its effects skip it entirely.
        return effects_reach(layer).is_some_and(|r| r.intersect(&rect).is_empty());
    }
    match &layer.content {
        LayerContent::Raster(_) | LayerContent::Text(_) | LayerContent::Shape(_) | LayerContent::Smart(_) => match layer.surface() {
            Some(s) => !s.has_tiles_in(rect) && s.default_pixel().last().is_some_and(|a| *a <= 0.0) && s.format().alpha,
            None => true,
        },
        _ => false,
    }
}

/// Blending Options › Channels as per-channel weights over display RGB (1 = the layer's result,
/// 0 = the backdrop's value kept), or `None` when every channel blends. RGB documents map R, G, B
/// directly and a grayscale document's single channel covers all three; other modes composite in
/// display RGB, where a restriction to their own channels has no exact equivalent, so it is
/// ignored there.
pub fn channel_weights(layer: &Layer, mode: photocraft_color::ColorMode) -> Option<[f32; 3]> {
    use photocraft_color::ColorMode as M;
    let x = layer.excluded_channels;
    if x == 0 {
        return None;
    }
    let keep = |bit: u32| if x & (1 << bit) != 0 { 0.0 } else { 1.0 };
    match mode {
        M::Rgb => Some([keep(0), keep(1), keep(2)]),
        M::Grayscale | M::Duotone => Some([keep(0); 3]),
        _ => None,
    }
    .filter(|w| w != &[1.0; 3])
}

/// Put back the backdrop's values in the channels a layer leaves out (`w` from
/// [`channel_weights`]); alpha stays the layer's result.
pub(crate) fn restore_channels(out: &mut Buffer, before: &Buffer, w: [f32; 3]) {
    for (p, b) in out.px.iter_mut().zip(&before.px) {
        for c in 0..3 {
            p[c] = b[c] + (p[c] - b[c]) * w[c];
        }
    }
}

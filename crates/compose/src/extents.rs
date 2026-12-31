use photocraft_doc::{Fill, GlobalLight};

use super::content::{render_content_with, surface_to_buffer_with, valid_fill_cache};
use super::ctx::Ctx;
use super::{
    BlendMode, BufferAlloc, Document, InfallibleBufferAlloc, Layer, LayerContent, Rect, adjustment_quantum, advanced, bounds, effects, masks, shape_split,
};

/// Bounds of a layer's own pixels (union over group children; the canvas
/// for fill layers; an artboard's board).
pub fn layer_bounds(layer: &Layer, canvas: Rect) -> Rect {
    layer_bounds_with(layer, canvas, bounds::content_bounds)
}

/// Like [`layer_bounds`], measuring pixel surfaces by opacity (`painted_bounds`) so erased
/// clear pixels that keep their colour do not expand the bounds (#29295).
pub fn painted_layer_bounds(layer: &Layer, canvas: Rect) -> Rect {
    layer_bounds_with(layer, canvas, bounds::painted_bounds)
}

fn layer_bounds_with(layer: &Layer, canvas: Rect, surface_bounds: fn(&photocraft_raster::Surface) -> Rect) -> Rect {
    if let Some(f) = &layer.frame {
        // Empty placeholders are shell overlays, so they must not schedule a full frame-sized
        // mask/composite on either renderer (particularly on 24+ MP documents).
        if layer.children().is_some_and(|c| c.is_empty()) && f.stroke.as_ref().is_none_or(|s| s.width <= 0.0 || s.opacity <= 0.0) {
            return Rect::EMPTY;
        }
        let b = f.bounds();
        let n = f.stroke.as_ref().map_or(0, |s| s.width.ceil() as i32);
        let grown = Rect::new(b.x0.saturating_sub(n), b.y0.saturating_sub(n), b.x1.saturating_add(n), b.y1.saturating_add(n));
        // A mitered corner of the stroke reaches past the width: where the compiled stroke draws counts too.
        let stroke = frame_stroke_bounds(layer, canvas);
        return if stroke.is_empty() { grown } else { grown.union(&stroke) };
    }
    // Transparency Shapes Layer off: effects and knockout cover the whole layer (the canvas).
    if advanced::shapeless(layer) {
        return canvas;
    }
    match &layer.content {
        LayerContent::Group(g) if g.artboard.is_some() => g.artboard.as_ref().map_or(Rect::EMPTY, |a| a.rect),
        LayerContent::Group(g) => g.children.iter().filter(|c| c.visible).fold(frame_stroke_bounds(layer, canvas), |acc, c| {
            let b = layer_bounds_with(c, canvas, surface_bounds);
            if b.is_empty() {
                acc
            } else if acc.is_empty() {
                b
            } else {
                acc.union(&b)
            }
        }),
        // A filter layer changes what is beneath it anywhere on the canvas, and spreads it.
        LayerContent::Fill(_) | LayerContent::Filter(_) => canvas,
        _ => {
            let b = layer.surface().map_or(Rect::EMPTY, surface_bounds);
            let b = match &layer.content {
                LayerContent::Shape(sh) => {
                    let p = shape_bounds(sh).map(|r| r.intersect(&canvas)).unwrap_or(Rect::EMPTY);
                    if !b.is_empty() && !p.is_empty() {
                        b.union(&p)
                    } else if !p.is_empty() {
                        p
                    } else {
                        b
                    }
                }
                _ => b,
            };
            // Effects follow a filled shape's outline, also where its fill is transparent.
            with_effect_outline(layer, b)
        }
    }
}

/// `painted` (a layer's own pixel bounds) joined with the bounds of the outline its effects follow,
/// when it has one ([`effect_outline`]) and an effect is on: the effects draw along a filled
/// shape's path also where its fill is transparent or rounds to zero opacity.
pub fn with_effect_outline(layer: &Layer, painted: Rect) -> Rect {
    match effect_outline(layer).and_then(|_| effect_outline_bounds(layer)).filter(|_| effects::has_effects(layer)) {
        Some(p) if !painted.is_empty() => painted.union(&p),
        Some(p) => p,
        None => painted,
    }
}

/// The bounds of the outline the effects of `layer` follow: [`paint_bounds`], or, where that is
/// empty because the path is narrower than one pixel (its edges truncate to the same pixel), the
/// path's control bounds rounded outwards. The effects still draw along such a path
/// ([`effect_shape`] builds the shape from the path's coverage), so the bounds must not be empty.
fn effect_outline_bounds(layer: &Layer) -> Option<Rect> {
    paint_bounds(layer).or_else(|| {
        let LayerContent::Shape(sh) = &layer.content else { return None };
        let (x0, y0, x1, y1) = sh.path.control_bounds()?;
        let r = Rect::new(x0.floor() as i32, y0.floor() as i32, x1.ceil() as i32, y1.ceil() as i32);
        (!r.is_empty()).then_some(r)
    })
}

/// Where a Photoshop Frame's stroke ([`shape_split::frame_shape`]) draws, within `canvas`; empty
/// for other layers. Taken from the compiled stroke the renderer draws, not the path grown by the
/// stroke width: a mitered corner reaches up to `miter_limit` widths past the path, and a frame
/// has no pixels of its own that would cover it.
fn frame_stroke_bounds(layer: &Layer, canvas: Rect) -> Rect {
    shape_split::frame_shape(layer)
        .and_then(|sh| super::par::nested(|| photocraft_vector::CompiledShape::new(&sh, photocraft_vector::DEFAULT_TOLERANCE, canvas)).bounds())
        .map_or(Rect::EMPTY, |r| r.intersect(&canvas))
}

/// Where a layer's effects take their shape from: [`layer_bounds`], except that a group's
/// children count with their own effects (a child's outside stroke shapes the group's drop
/// shadow and must not be cut off at the child's pixels, #3274).
pub fn effect_source_bounds(layer: &Layer, canvas: Rect) -> Rect {
    if layer.frame.is_some() {
        return layer_bounds(layer, canvas);
    }
    match &layer.content {
        // A Frame's stroke is part of the group's content its effects are built from.
        LayerContent::Group(g) if g.artboard.is_none() && !advanced::shapeless(layer) => {
            g.children.iter().filter(|c| c.visible).fold(frame_stroke_bounds(layer, canvas), |acc, c| {
                let b = effects::output_bounds(c, effect_source_bounds(c, canvas));
                if b.is_empty() {
                    acc
                } else if acc.is_empty() {
                    b
                } else {
                    acc.union(&b)
                }
            })
        }
        _ => layer_bounds(layer, canvas),
    }
}

/// The path a shape layer's effects are shaped by: its fill path. Photoshop builds a filled
/// shape's layer effects from its vector outline, not from its pixels: a stroke runs along the
/// whole path even where a gradient fill fades out (psd-tools stroke-effects). `None` for other
/// layers, shapes without fill, empty and inverted paths, and shapes whose vector stroke reaches
/// past the path (their pixels give the outline: psd-tools double-stroke-effects), and shapes
/// with a density or feather.
pub fn effect_outline(layer: &Layer) -> Option<&photocraft_doc::vector::Path> {
    let LayerContent::Shape(sh) = &layer.content else { return None };
    let stroke_inside = sh.stroke.as_ref().is_none_or(|s| s.width <= 0.0 || s.align == photocraft_doc::vector::StrokeAlign::Inside);
    // A soft (feathered or less dense) fill's own alpha is its outline.
    (sh.fill.is_some() && stroke_inside && !sh.path.is_empty() && !sh.path.inverted && !sh.has_soft_mask()).then_some(&sh.path)
}

/// The shape a layer's effects are built from over `rect` (row-major): its content's alpha
/// (masks applied), completed for shapes with an [`effect_outline`] by the outline's coverage
/// where the fill is see-through. With `l` the alpha and `f` the fill's own opacity (the largest
/// alpha around), the shape is `l + (1 - f) × coverage`: Photoshop's own rasterization where the
/// fill is opaque (it can differ from ours by a fraction of a pixel: psd-tools shape-fx2), the
/// path where the fill fades out (psd-tools stroke-effects).
///
/// Exception: a fill layer without a valid fill cache renders on past the canvas, but its shape
/// ends there (zero past it), and a group holding one is rendered past the canvas with those fill
/// layers' pixels ending at the canvas ([`fill_layer_ends_at_canvas`]).
pub(crate) fn effect_shape(layer: &Layer, rect: Rect, cx: &Ctx) -> Vec<f32> {
    match effect_shape_with(layer, rect, cx, &InfallibleBufferAlloc) {
        Ok(shape) => shape,
        Err(never) => match never {},
    }
}

pub(crate) fn effect_shape_with<A: BufferAlloc>(layer: &Layer, rect: Rect, cx: &Ctx, alloc: &A) -> Result<Vec<f32>, A::Error> {
    let n = rect.width() as usize * rect.height() as usize;
    // Transparency Shapes Layer off: the effects take the whole layer as their shape (its masks
    // still apply).
    if !layer.advanced.transparency_shapes {
        return Ok(mask_vals(layer, rect, cx).unwrap_or_else(|| vec![1.0; n]));
    }
    let shape_alloc = ForEffectShape { alloc };
    let Some(path) = effect_outline(layer).filter(|_| n > 0) else {
        // A group holding a fill layer is rendered once, with its fills ending at the canvas
        // ([`FillsEndAt`]): inside the canvas that is the plain render, past it the group's shape.
        let rendered = if matches!(layer.content, LayerContent::Group(_)) && !cx.canvas.contains_rect(&rect) && holds_fill(layer) {
            render_content_with(layer, rect, cx, &FillsEndAt { alloc: &shape_alloc, canvas: cx.canvas })?
        } else {
            render_content_with(layer, rect, cx, &shape_alloc)?
        };
        let mut a: Vec<f32> = rendered.map(|b| b.px.iter().map(|p| p[3]).collect()).unwrap_or_else(|| vec![0.0; n]);
        fill_past_canvas(layer, rect, cx, &mut a);
        fill_layer_ends_at_canvas(layer, rect, cx, &shape_alloc, &mut a);
        return Ok(a);
    };
    // Unmasked: the masks scale the shape, they aren't the fill's transparency.
    let a: Vec<f32> = match layer.surface() {
        Some(s) => surface_to_buffer_with(s, rect, &shape_alloc)?.px.iter().map(|p| p[3]).collect(),
        None => vec![0.0; n],
    };
    let cov = super::par::nested(|| photocraft_vector::path_coverage(path, rect));
    let mv = mask_vals(layer, rect, cx);
    let (w, h) = (rect.width() as usize, rect.height() as usize);
    let mut out = vec![0.0; n];
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            // A pixel the outline covers is inside, whatever the fill's opacity.
            let v = if cov[i] >= 1.0 - 1e-3 {
                1.0
            } else {
                let mut f = 0.0f32;
                for yy in y.saturating_sub(1)..(y + 2).min(h) {
                    for xx in x.saturating_sub(1)..(x + 2).min(w) {
                        f = f.max(a[yy * w + xx]);
                    }
                }
                (a[i] + (1.0 - f.min(1.0)) * cov[i]).clamp(0.0, 1.0)
            };
            out[i] = v * mask_k(&mv, i);
        }
    }
    recycle_mask(mv);
    Ok(out)
}

/// Whether `layer` is a filled, inverted shape: its fill has no edge of its own at the canvas.
pub(crate) fn fills_past_canvas(layer: &Layer) -> bool {
    matches!(&layer.content, LayerContent::Shape(sh) if sh.path.inverted && sh.fill.is_some())
}

/// An inverted shape's fill runs on past the canvas, where its cached pixels stop: there its
/// effects take the path's own coverage (at the shape's Density, as the fill is drawn inside), so
/// the canvas edge isn't an edge of the shape. Without this an Outside stroke ran along the canvas
/// border, and a group's Outer Bevel lit it (#9048); Photoshop strokes only the hole.
fn fill_past_canvas(layer: &Layer, rect: Rect, cx: &Ctx, a: &mut [f32]) {
    let LayerContent::Shape(sh) = &layer.content else { return };
    if !fills_past_canvas(layer) || cx.canvas.contains_rect(&rect) {
        return;
    }
    let cov = super::par::nested(|| photocraft_vector::path_coverage(&sh.path, rect));
    let density = if sh.density.is_finite() { sh.density.clamp(0.0, 1.0) } else { 1.0 };
    let mv = mask_vals(layer, rect, cx);
    let w = rect.width() as usize;
    for (i, v) in a.iter_mut().enumerate() {
        let (x, y) = (rect.x0.saturating_add((i % w.max(1)) as i32), rect.y0.saturating_add((i / w.max(1)) as i32));
        if !(cx.canvas.x0..cx.canvas.x1).contains(&x) || !(cx.canvas.y0..cx.canvas.y1).contains(&y) {
            *v = (1.0 - density * (1.0 - cov.get(i).copied().unwrap_or(0.0))) * mask_k(&mv, i);
        }
    }
    recycle_mask(mv);
}

/// Whether `layer`'s effect shape ends at the canvas though its content renders on past it: a
/// fill layer, or a group holding one ([`fill_layer_ends_at_canvas`]).
pub(crate) fn shape_ends_at_canvas(layer: &Layer) -> bool {
    holds_fill(layer)
}

/// Whether `layer` is a fill layer or a group holding one (at any depth).
fn holds_fill(layer: &Layer) -> bool {
    match &layer.content {
        LayerContent::Fill(_) => true,
        LayerContent::Group(g) => g.children.iter().any(holds_fill),
        _ => false,
    }
}

/// A fill layer's shape ends at the canvas, as its cached pixels (the reference application's own
/// rendering) do, though its fill renders on past it: the canvas border is an edge of the shape,
/// so an Inside stroke frames a fill layer that covers the canvas (#16209). A fill whose cache is
/// valid is left as the cache gives it, past the canvas too: an artboard's file keeps a loose
/// fill's layout as such a cache, so the board's edge is no edge of the fill (#22400).
///
/// A group's shape is built from its children, so a fill layer inside it ends at the canvas too:
/// past the canvas the group's shape is the group rendered with its fill layers' pixels ending at
/// the canvas ([`FillsEndAt`], rendered in `effect_shape_with`). Everything else stays: their
/// effects (built from shapes that end at the canvas), the layers clipped to them (they end with
/// their base), and the other children's pixels past the canvas (an inverted shape's fill, pixels
/// kept after a crop).
///
/// This zeroes a fill layer's own shape past the canvas; a group's is already made.
#[inline(never)]
fn fill_layer_ends_at_canvas<A: BufferAlloc>(layer: &Layer, rect: Rect, cx: &Ctx, alloc: &A, a: &mut [f32]) {
    let LayerContent::Fill(original) = &layer.content else { return };
    if cx.canvas.contains_rect(&rect) {
        return;
    }
    let projected = alloc.fill(original);
    if valid_fill_cache(layer, projected.as_ref().unwrap_or(original), alloc).is_some() {
        return;
    }
    let w = rect.width() as usize;
    for (i, v) in a.iter_mut().enumerate() {
        let (x, y) = (rect.x0.saturating_add((i % w.max(1)) as i32), rect.y0.saturating_add((i / w.max(1)) as i32));
        if !(cx.canvas.x0..cx.canvas.x1).contains(&x) || !(cx.canvas.y0..cx.canvas.y1).contains(&y) {
            *v = 0.0;
        }
    }
}

/// `alloc`, with fill layers' pixels ending at `canvas` ([`BufferAlloc::fills_end_at`]). It holds
/// `alloc` as a trait object, so wrapping it again (a group in the group) gives the same type.
struct FillsEndAt<'a, E> {
    alloc: &'a dyn BufferAlloc<Error = E>,
    canvas: Rect,
}

impl<E: Send> BufferAlloc for FillsEndAt<'_, E> {
    type Error = E;
    fn render_mode(&self) -> Option<photocraft_color::ColorMode> {
        self.alloc.render_mode()
    }
    fn native_pattern_gray(&self) -> Option<super::pattern::NativePatternGray<'_>> {
        self.alloc.native_pattern_gray()
    }
    fn surface(&self, surface: &photocraft_raster::Surface, rect: Rect) -> Result<Option<super::Buffer>, Self::Error> {
        self.alloc.surface(surface, rect)
    }
    fn surface_with_coverage(&self, surface: &photocraft_raster::Surface, rect: Rect, coverage: Option<&[f32]>) -> Result<Option<super::Buffer>, Self::Error> {
        self.alloc.surface_with_coverage(surface, rect, coverage)
    }
    fn surface_for_effect_shape(
        &self,
        surface: &photocraft_raster::Surface,
        rect: Rect,
        coverage: Option<&[f32]>,
    ) -> Result<Option<super::Buffer>, Self::Error> {
        self.alloc.surface_for_effect_shape(surface, rect, coverage)
    }
    fn fill(&self, fill: &photocraft_doc::Fill) -> Option<photocraft_doc::Fill> {
        self.alloc.fill(fill)
    }
    fn gradient(&self, layer: photocraft_doc::LayerId) -> Option<(&photocraft_doc::Fill, &super::gradient_fill::Ramp, bool)> {
        self.alloc.gradient(layer)
    }
    fn effects(&self, layer: photocraft_doc::LayerId) -> Option<&photocraft_doc::Effects> {
        self.alloc.effects(layer)
    }
    fn shape(&self, layer: photocraft_doc::LayerId) -> Option<(Option<&photocraft_doc::Fill>, Option<&photocraft_doc::vector::ShapeStroke>)> {
        self.alloc.shape(layer)
    }
    fn fills_end_at(&self) -> Option<Rect> {
        Some(self.canvas)
    }
    fn reserve_effect_bytes(&self, held: u64, bytes: u64) -> Result<(), Self::Error> {
        self.alloc.reserve_effect_bytes(held, bytes)
    }
    fn release_effect_bytes(&self, bytes: u64) {
        self.alloc.release_effect_bytes(bytes);
    }
    fn filled(&self, rect: Rect, color: [f32; 4]) -> Result<super::Buffer, Self::Error> {
        self.alloc.filled(rect, color)
    }
    fn clone(&self, buffer: &super::Buffer) -> Result<super::Buffer, Self::Error> {
        self.alloc.clone(buffer)
    }
    fn scalar_filled(&self, rect: Rect, value: f32) -> Result<Vec<f32>, Self::Error> {
        self.alloc.scalar_filled(rect, value)
    }
}

/// `alloc` routed through [`BufferAlloc::surface_for_effect_shape`], so silhouette pixels outside
/// a selection still contribute to effects whose reach crosses the selection boundary.
struct ForEffectShape<'a, E> {
    alloc: &'a dyn BufferAlloc<Error = E>,
}

impl<E: Send> BufferAlloc for ForEffectShape<'_, E> {
    type Error = E;
    fn render_mode(&self) -> Option<photocraft_color::ColorMode> {
        self.alloc.render_mode()
    }
    fn native_pattern_gray(&self) -> Option<super::pattern::NativePatternGray<'_>> {
        self.alloc.native_pattern_gray()
    }
    fn surface(&self, surface: &photocraft_raster::Surface, rect: Rect) -> Result<Option<super::Buffer>, Self::Error> {
        self.alloc.surface_for_effect_shape(surface, rect, None)
    }
    fn surface_with_coverage(&self, surface: &photocraft_raster::Surface, rect: Rect, coverage: Option<&[f32]>) -> Result<Option<super::Buffer>, Self::Error> {
        self.alloc.surface_for_effect_shape(surface, rect, coverage)
    }
    fn surface_for_effect_shape(
        &self,
        surface: &photocraft_raster::Surface,
        rect: Rect,
        coverage: Option<&[f32]>,
    ) -> Result<Option<super::Buffer>, Self::Error> {
        self.alloc.surface_for_effect_shape(surface, rect, coverage)
    }
    fn fill(&self, fill: &photocraft_doc::Fill) -> Option<photocraft_doc::Fill> {
        self.alloc.fill(fill)
    }
    fn gradient(&self, layer: photocraft_doc::LayerId) -> Option<(&photocraft_doc::Fill, &super::gradient_fill::Ramp, bool)> {
        self.alloc.gradient(layer)
    }
    fn effects(&self, layer: photocraft_doc::LayerId) -> Option<&photocraft_doc::Effects> {
        self.alloc.effects(layer)
    }
    fn shape(&self, layer: photocraft_doc::LayerId) -> Option<(Option<&photocraft_doc::Fill>, Option<&photocraft_doc::vector::ShapeStroke>)> {
        self.alloc.shape(layer)
    }
    fn fills_end_at(&self) -> Option<Rect> {
        self.alloc.fills_end_at()
    }
    fn reserve_effect_bytes(&self, held: u64, bytes: u64) -> Result<(), Self::Error> {
        self.alloc.reserve_effect_bytes(held, bytes)
    }
    fn release_effect_bytes(&self, bytes: u64) {
        self.alloc.release_effect_bytes(bytes);
    }
    fn filled(&self, rect: Rect, color: [f32; 4]) -> Result<super::Buffer, Self::Error> {
        self.alloc.filled(rect, color)
    }
    fn clone(&self, buffer: &super::Buffer) -> Result<super::Buffer, Self::Error> {
        self.alloc.clone(buffer)
    }
    fn scalar_filled(&self, rect: Rect, value: f32) -> Result<Vec<f32>, Self::Error> {
        self.alloc.scalar_filled(rect, value)
    }
}

/// The frame layer-effect gradients and linked patterns are laid out in, when it isn't the
/// layer's pixel bounds: a shape layer's path bounds, truncated to whole pixels. Its rendered
/// pixels can extend past the path (transparent anti-aliasing margin), which Photoshop ignores:
/// psd-tools shape-fx2's 45° overlay spans the 0.92–29.61 path as 0–29 (29 px, centred at 14.5),
/// not the 32 px of pixels.
pub fn paint_bounds(layer: &Layer) -> Option<Rect> {
    let LayerContent::Shape(sh) = &layer.content else { return None };
    let (x0, y0, x1, y1) = sh.path.control_bounds()?;
    let r = Rect::new(x0.floor() as i32, y0.floor() as i32, x1.floor() as i32, y1.floor() as i32);
    (!r.is_empty()).then_some(r)
}

/// The frame a layer's effects are laid out in: [`paint_bounds`] for a shape, else the layer's
/// bounds ([`layer_bounds`]). A Gradient Overlay spans it, linked patterns tile from its corner.
pub fn effects_frame(layer: &Layer, canvas: Rect) -> Rect {
    if reveal_all_group_mask(layer) {
        return canvas;
    }
    paint_bounds(layer).unwrap_or_else(|| layer_bounds(layer, canvas))
}

/// A group whose layer mask reveals everything and holds no pixels (Photoshop stores it with an
/// empty rectangle and a white default): Photoshop lays the group's effects out over the whole
/// document then: a Gradient Overlay on such a group spans the canvas, not its children's
/// bounds (measured in Photoshop 2026 on a group over a wide band of children).
pub fn reveal_all_group_mask(layer: &Layer) -> bool {
    matches!(layer.content, LayerContent::Group(_))
        && layer.mask.as_ref().is_some_and(|m| m.enabled && m.surface.tile_count() == 0 && m.surface.default_pixel().first().is_some_and(|v| *v >= 0.999))
}

/// The box a Gradient Overlay aligned with the layer spans, given the layer's [`effects_frame`]
/// `frame`. For an 8- or 16-bit pixel layer with an enabled Gradient Overlay it is the bounds of
/// the pixels at least half opaque (alpha 128 of 255, 32768 of 65535), so faint pixels don't
/// stretch the gradient, as in the reference application (#14910, #16805). Everything else keeps
/// `frame`: other layer kinds, 32 bit (not measured), a layer with no half-opaque pixel at all, and a layer with no
/// enabled overlay aligned with it. Only an overlay with Align with Layer on uses this box
/// ([`gradient_overlay_box`]); one with it off keeps `frame` (not measured).
pub fn gradient_overlay_frame_in(layer: &Layer, frame: Rect) -> Rect {
    let LayerContent::Raster(s) = &layer.content else { return frame };
    if layer.frame.is_some()
        || advanced::shapeless(layer)
        || !layer.effects.items.iter().any(|e| e.enabled() && matches!(e, photocraft_doc::Effect::GradientOverlay { gradient, .. } if gradient.align))
    {
        return frame;
    }
    bounds::half_opaque_bounds(s).filter(|b| !b.is_empty()).unwrap_or(frame)
}

/// The box one Gradient Overlay spans, given the layer's frames `(frame, aligned)` from
/// [`effects_frames`]: `aligned` with Align with Layer on, else `frame` as before.
pub fn gradient_overlay_box(gradient: &photocraft_doc::Gradient, (frame, aligned): (Rect, Rect)) -> Rect {
    if gradient.align { aligned } else { frame }
}

/// The frames a layer's effects are laid out in: its [`effects_frame`] (patterns, strokes,
/// glows) and its Gradient Overlay box ([`gradient_overlay_frame_in`]). Effects that span them
/// are laid out again when either moves.
pub fn effects_frames(layer: &Layer, canvas: Rect) -> (Rect, Rect) {
    let frame = effects_frame(layer, canvas);
    (frame, gradient_overlay_frame_in(layer, frame))
}

/// The pixels a change from `a` to `b` repaints beyond those it changed: where a layer whose
/// effects span its frame ([`effects::spans_frame`]) moved that frame, the layer's whole composite
/// before and after. Painting on a layer with a Gradient Overlay lays the one gradient out again
/// over the grown layer, as Photoshop does after each stroke; damage that covers only the stroke
/// leaves the old gradient around earlier strokes (#4053). Empty when no such frame moved.
pub fn relayout_damage(a: &Document, b: &Document) -> Rect {
    let mut out = Rect::EMPTY;
    let mut add = |r: Rect| {
        if !r.is_empty() {
            out = if out.is_empty() { r } else { out.union(&r) };
        }
    };
    for (_, _, y) in b.walk() {
        if !y.visible || !effects::spans_frame(y) {
            continue;
        }
        let Some(x) = a.layer(y.id) else { continue };
        if effects_frames(x, a.bounds()) == effects_frames(y, b.bounds()) {
            continue;
        }
        add(change_bounds(x, a.bounds()).unwrap_or_else(|| a.bounds()));
        add(change_bounds(y, b.bounds()).unwrap_or_else(|| b.bounds()));
    }
    out
}

/// The bounding box of a shape layer's path and stroke, ignoring its Density and Feather: its
/// path control bounds plus stroke width (a conservative reach for any alignment, cap and join).
pub fn hard_shape_bounds(sh: &photocraft_doc::ShapeLayer) -> Option<Rect> {
    if sh.fill.is_none() && sh.stroke.as_ref().is_none_or(|s| s.width <= 0.0 || s.opacity <= 0.0) {
        return None;
    }
    let (x0, y0, x1, y1) = sh.path.control_bounds()?;
    let stroke_margin = sh.stroke.as_ref().filter(|s| s.opacity > 0.0).map_or(0.0, |s| s.width.ceil()) as i32;
    let r = Rect::new(x0.floor() as i32, y0.floor() as i32, x1.ceil() as i32, y1.ceil() as i32).inflate(stroke_margin);
    (!r.is_empty()).then_some(r)
}

/// A conservative reach for a bounded shape, before compiling its actual fill and stroke.
pub fn shape_render_reach(sh: &photocraft_doc::ShapeLayer) -> Option<Rect> {
    if sh.fill.is_some() && (sh.path.inverted || (sh.density.is_finite() && sh.density < 1.0)) {
        return None;
    }
    let bounds = shape_bounds(sh)?;
    // Aligned Edges can move the path, and a miter can reach past the stroke width.
    let miter = sh
        .stroke
        .as_ref()
        .filter(|s| s.join == photocraft_doc::vector::LineJoin::Miter)
        .map_or(0, |s| (s.width * (s.miter_limit.max(1.0) - 1.0)).ceil() as i32);
    Some(bounds.inflate(miter.saturating_add(2)))
}

/// The transform frame of a shape includes the paint outside the canvas. A soft shape
/// is framed by its hard outline, as when it fits entirely inside the canvas.
pub fn shape_transform_frame(sh: &photocraft_doc::ShapeLayer, doc: &photocraft_doc::Document) -> Rect {
    let canvas = doc.bounds();
    let cached = || sh.cache.as_ref().map_or(Rect::EMPTY, bounds::content_bounds);
    if sh.has_soft_mask() {
        let mut hard = sh.clone();
        hard.density = 1.0;
        hard.feather = 0.0;
        hard.path.inverted = false;
        return full_shape_frame(&hard, doc, false).unwrap_or(Rect::EMPTY);
    }
    if shape_render_reach(sh).is_none_or(|reach| canvas.contains_rect(&reach)) {
        return cached();
    }
    cached().union(&full_shape_frame(sh, doc, sh.cache.is_some()).unwrap_or(Rect::EMPTY))
}

fn full_shape_frame(sh: &photocraft_doc::ShapeLayer, doc: &photocraft_doc::Document, cached: bool) -> Option<Rect> {
    let (canvas, format) = (doc.bounds(), doc.pixel_format());
    // The frame is asked for on every pass of the canvas, and a pattern is converted whole for each: past this size one
    // is measured as if it were opaque.
    let large = |fill: &Fill| match fill {
        Fill::Pattern { name, id, .. } => {
            photocraft_doc::pattern::find(&doc.patterns, id, name).is_some_and(|p| p.is_paintable() && u64::from(p.width) * u64::from(p.height) > 1 << 18)
        }
        _ => false,
    };
    let opaque = Fill::Solid(photocraft_color::Color::BLACK);
    let mut measured = std::borrow::Cow::Borrowed(sh);
    if sh.fill.as_ref().is_some_and(large) {
        measured.to_mut().fill = Some(opaque.clone());
    }
    if sh.stroke.as_ref().is_some_and(|stroke| large(&stroke.paint))
        && let Some(stroke) = measured.to_mut().stroke.as_mut()
    {
        stroke.paint = opaque;
    }
    let shape = crate::shape_paint::compile_shape(doc, &measured, photocraft_vector::DEFAULT_TOLERANCE, canvas);
    let bounds = shape.bounds()?;
    // Preserve exact trimming on the canvas even when an edge strip crosses it.
    // Only the work beyond the document is unbounded by the canvas size.
    let mut remaining = 1_u64 << 20;
    let mut over_budget = false;
    let mut scan = |region: Rect| {
        trim_to_painted(region, |strip| {
            let pixels = strip.size().area() - strip.intersect(&canvas).size().area();
            if pixels > remaining {
                over_budget = true;
                return strip;
            }
            remaining -= pixels;
            shape.render(format, strip).content_bounds()
        })
    };
    let inside = bounds.intersect(&canvas);
    // The caller already includes cached hard paint. Scan only the four outside
    // strips so a narrow overhang cannot trigger another full-canvas rasterization.
    let frame = if cached && !inside.is_empty() {
        [
            Rect::new(bounds.x0, bounds.y0, bounds.x1, inside.y0),
            Rect::new(bounds.x0, inside.y1, bounds.x1, bounds.y1),
            Rect::new(bounds.x0, inside.y0, inside.x0, inside.y1),
            Rect::new(inside.x1, inside.y0, bounds.x1, inside.y1),
        ]
        .into_iter()
        .filter_map(&mut scan)
        .reduce(|a, b| a.union(&b))
    } else {
        scan(bounds)
    };
    if over_budget { Some(bounds) } else { frame }
}

/// The frame Free Transform, the Move tool's transform controls, snapping and Properties show for
/// a soft shape (Density below 100 % or a Feather), whose rendering reaches past its path: the
/// pixels the same shape renders in `format` over `canvas` at full Density without Feather, so
/// the frame is exactly the hard shape's whatever the stroke's alignment, cap and join (in
/// Photoshop a shape's transform frame follows its path and stroke whatever its mask Density and
/// Feather, #5846). An inverted path's frame is its own outline, not the whole canvas. Renders
/// only the strips along the edges of the rasterizers' (1 px conservative) bounds.
pub fn soft_shape_frame(sh: &photocraft_doc::ShapeLayer, format: photocraft_color::PixelFormat, canvas: Rect) -> Option<Rect> {
    let mut path = sh.path.clone();
    path.inverted = false;
    let hard = photocraft_doc::ShapeLayer { density: 1.0, feather: 0.0, path, fill: sh.fill.clone(), stroke: sh.stroke.clone(), ..Default::default() };
    let shape = super::par::nested(|| photocraft_vector::CompiledShape::new(&hard, photocraft_vector::DEFAULT_TOLERANCE, canvas));
    let r = shape.bounds()?.intersect(&canvas);
    trim_to_painted(r, |strip| super::par::nested(|| shape.render(format, strip)).content_bounds())
}

/// The pixels a shape's path covers within `canvas`, whatever its stroke, fill, Density and Feather
/// add or leave out: the frame the same shape has with a plain fill and no stroke. The path is
/// taken where Align Edges draws it, and `format` is the document's, as in [`soft_shape_frame`]:
/// its depth decides which faint edge pixels count. `None` for a path that encloses nothing,
/// without rendering the box a long diagonal line spans.
pub fn shape_path_frame(sh: &photocraft_doc::ShapeLayer, format: photocraft_color::PixelFormat, canvas: Rect) -> Option<Rect> {
    if sh.path.subpaths.iter().all(is_straight) {
        return None;
    }
    let path = photocraft_vector::align_edges::aligned_path(sh, photocraft_vector::DEFAULT_TOLERANCE).unwrap_or_else(|| sh.path.clone());
    let fill = Some(photocraft_doc::Fill::Solid(photocraft_doc::Color::BLACK));
    let plain = photocraft_doc::ShapeLayer { path, fill, ..Default::default() };
    soft_shape_frame(&plain, format, canvas)
}

/// Whether every anchor and handle of `sub` lies on one line, so its fill has no area.
fn is_straight(sub: &photocraft_doc::vector::Subpath) -> bool {
    let points = || sub.knots.iter().flat_map(|k| [k.anchor, k.in_ctrl, k.out_ctrl]);
    let Some(start) = points().next() else { return true };
    let from_start = |p: photocraft_geom::Point| (p.x - start.x, p.y - start.y);
    let (dx, dy) = points().map(from_start).fold((0.0, 0.0), |far: (f64, f64), p| if p.0.hypot(p.1) > far.0.hypot(far.1) { p } else { far });
    let length = dx.hypot(dy);
    // Within a millionth of a pixel: a transformed line is off by rounding only.
    points().map(from_start).all(|(x, y)| (x * dy - y * dx).abs() <= 1e-6 * length)
}

/// `r` shrunk to the pixels `painted` reports (the painted bounds within a strip of `r`, empty if
/// none), looking in from each edge through strips that double in thickness: a few renders per
/// edge however wide the empty margin (a subtracted or intersected subpath can leave most of the
/// rasterizers' bounds empty), and none of `r`'s inside rendered at once.
pub(crate) fn trim_to_painted(mut r: Rect, mut painted: impl FnMut(Rect) -> Rect) -> Option<Rect> {
    // Top: the first strip holding paint gives the first painted row.
    let mut t = 1;
    while !r.is_empty() {
        let strip = Rect::new(r.x0, r.y0, r.x1, r.y0.saturating_add(t).min(r.y1));
        let p = painted(strip).intersect(&strip);
        if !p.is_empty() {
            r.y0 = p.y0;
            break;
        }
        r.y0 = strip.y1;
        t = t.saturating_mul(2);
    }
    let mut t = 1;
    while !r.is_empty() {
        let strip = Rect::new(r.x0, r.y1.saturating_sub(t).max(r.y0), r.x1, r.y1);
        let p = painted(strip).intersect(&strip);
        if !p.is_empty() {
            r.y1 = p.y1;
            break;
        }
        r.y1 = strip.y0;
        t = t.saturating_mul(2);
    }
    let mut t = 1;
    while !r.is_empty() {
        let strip = Rect::new(r.x0, r.y0, r.x0.saturating_add(t).min(r.x1), r.y1);
        let p = painted(strip).intersect(&strip);
        if !p.is_empty() {
            r.x0 = p.x0;
            break;
        }
        r.x0 = strip.x1;
        t = t.saturating_mul(2);
    }
    let mut t = 1;
    while !r.is_empty() {
        let strip = Rect::new(r.x1.saturating_sub(t).max(r.x0), r.y0, r.x1, r.y1);
        let p = painted(strip).intersect(&strip);
        if !p.is_empty() {
            r.x1 = p.x1;
            break;
        }
        r.x1 = strip.x0;
        t = t.saturating_mul(2);
    }
    (!r.is_empty()).then_some(r)
}

/// The bounding box of a shape layer's vector content: its path control bounds plus stroke width
/// (and the reach of a soft fill).
pub fn shape_bounds(sh: &photocraft_doc::ShapeLayer) -> Option<Rect> {
    let r = hard_shape_bounds(sh)?;
    // A soft fill reaches past the path: by its feather, or everywhere below 100 % density.
    if sh.fill.is_some() && sh.has_soft_mask() {
        if sh.density.is_finite() && sh.density < 1.0 {
            return Some(Rect::new(i32::MIN / 4, i32::MIN / 4, i32::MAX / 4, i32::MAX / 4));
        }
        return Some(r.union(&photocraft_vector::feather::path_area(&sh.path, masks::feather_sigma(sh.feather))));
    }
    Some(r)
}

/// The finite coverage of a fill layer whose vector mask hides everything outside its path.
pub fn bounded_fill_mask_area(layer: &Layer) -> Option<Rect> {
    if !matches!(&layer.content, LayerContent::Fill(_)) {
        return None;
    }
    let mask = layer.vector_mask.as_ref().filter(|m| m.enabled && !m.path.inverted && m.density >= 1.0)?;
    let sigma = masks::feather_sigma(mask.feather);
    let area = if sigma > 0.0 {
        photocraft_vector::feather::path_area(&mask.path, sigma)
    } else {
        photocraft_vector::fill_rasterizer(&mask.path, photocraft_vector::DEFAULT_TOLERANCE).pixel_bounds()?
    };
    (!area.is_empty()).then_some(area)
}

/// `canvas` grown over the part of the mask's `area` that `rect` reads, not all of it: a path can be far larger than
/// the canvas while an effect looks only a few pixels past it. The growth is a power of two, so the tiles of one
/// render share a few masks, plus the feathers' reach, so the values are those of the whole mask.
pub(crate) fn extended_canvas(layer: &Layer, canvas: Rect, area: Rect, rect: Rect) -> Rect {
    let gap = |a: i32, b: i32| i64::from(a) - i64::from(b);
    let past = [gap(canvas.x0, rect.x0), gap(canvas.y0, rect.y0), gap(rect.x1, canvas.x1), gap(rect.y1, canvas.y1)].into_iter().max().unwrap_or(0);
    let grow = (past.max(256) as u64).next_power_of_two();
    let sigmas = [layer.vector_mask.as_ref().map_or(0.0, |m| m.feather), layer.mask.as_ref().map_or(0.0, |m| m.feather)];
    let reach = sigmas.into_iter().map(|feather| photocraft_vector::feather::reach(masks::feather_sigma(feather))).max().unwrap_or(0);
    let grow = i32::try_from(grow.saturating_add(reach as u64)).unwrap_or(i32::MAX);
    canvas.union(&area.intersect(&canvas.inflate(grow)))
}

/// The layer's effective mask over `rect` (row-major), read once per tile: the pixel mask
/// times the rasterized vector mask.
pub(crate) fn mask_vals(layer: &Layer, rect: Rect, cx: &Ctx) -> Option<Vec<f32>> {
    // Feathers blur across tiles: read the cached, canvas-wide combined mask.
    if masks::has_feather(layer)
        && let Some(s) = masks::combined_mask(layer, cx.canvas)
    {
        let mut v = photocraft_raster::scratch::take_cap(rect.width() as usize * rect.height() as usize);
        s.read_region_into(rect, &mut v);
        if !cx.canvas.contains_rect(&rect)
            && let Some(area) = bounded_fill_mask_area(layer).filter(|area| !cx.canvas.contains_rect(area))
            && let Some(extended) = masks::combined_mask(layer, extended_canvas(layer, cx.canvas, area, rect))
        {
            let mut outside = photocraft_raster::scratch::take_cap(v.len());
            extended.read_region_into(rect, &mut outside);
            let width = rect.width() as usize;
            for (i, (value, extra)) in v.iter_mut().zip(&outside).enumerate() {
                let (x, y) = (rect.x0 + (i % width) as i32, rect.y0 + (i / width) as i32);
                if !cx.canvas.contains(x, y) {
                    *value = *extra;
                }
            }
            photocraft_raster::scratch::give(outside);
        }
        return Some(v);
    }
    let vector = layer.vector_mask.as_ref().map(|vm| cx.vector_masks.values(vm, rect));
    let Some(m) = layer.mask.as_ref() else { return vector };
    let mut v = photocraft_raster::scratch::take_cap(rect.width() as usize * rect.height() as usize);
    m.values_into(rect, &mut v);
    if let Some(vm) = vector {
        for (a, b) in v.iter_mut().zip(vm) {
            *a *= b;
        }
    }
    Some(v)
}

/// Hand a [`mask_vals`] result back to the scratch pool once its tile is done.
pub(crate) fn recycle_mask(m: Option<Vec<f32>>) {
    if let Some(v) = m {
        photocraft_raster::scratch::give(v);
    }
}

#[inline]
pub(crate) fn mask_k(m: &Option<Vec<f32>>, i: usize) -> f32 {
    m.as_ref().map_or(1.0, |v| v[i])
}

/// For the narrow `tsly=0` case where only local stroke effects are enabled, the effects cannot
/// contribute outside the stroke reach from the layer's pixels. Other `tsly=0` effects can cover
/// the full layer, and advanced blending can change the backdrop independently of those pixels.
pub(crate) fn shapeless_stroke_bounds(layer: &Layer) -> Option<Rect> {
    use photocraft_doc::Knockout;

    if layer.advanced.transparency_shapes
        || layer.advanced.knockout != Knockout::None
        || layer.advanced.blend_interior
        || layer.clipped
        || !layer.blend_if.is_default()
        || layer.mask.as_ref().is_some_and(|m| m.enabled)
        || layer.vector_mask.as_ref().is_some_and(|m| m.enabled)
        || !transparent_outside(layer)
        || !effects::maps_are_local(layer)
    {
        return None;
    }

    if !layer.effects.enabled
        || !layer.effects.items.iter().any(|e| e.enabled())
        || layer.effects.items.iter().any(|e| e.enabled() && !matches!(e, photocraft_doc::Effect::Stroke(_)))
    {
        return None;
    }

    match &layer.content {
        LayerContent::Raster(_) | LayerContent::Text(_) | LayerContent::Shape(_) | LayerContent::Smart(_) => {
            let b = layer.surface().map_or(Rect::EMPTY, bounds::content_bounds);
            // A filled shape's effects follow its outline, also where its fill is transparent (as
            // in `layer_bounds`).
            Some(match effect_outline(layer).and_then(|_| effect_outline_bounds(layer)) {
                Some(p) if !b.is_empty() => b.union(&p),
                Some(p) => p,
                None => b,
            })
        }
        _ => None,
    }
}

/// Where `layer`'s composite (its pixels and effects; a group's visible children with theirs) can
/// be non-transparent, or `None` when it may draw anywhere (a surface with an opaque default
/// pixel). Outside it, compositing the layer leaves the backdrop unchanged in every blend mode.
/// Adjustment layers count as empty: they only change pixels already there (which is what an
/// isolated group needs; see [`change_bounds`] for the document-level question).
pub fn composite_bounds(layer: &Layer, canvas: Rect) -> Option<Rect> {
    composite_bounds_impl(layer, canvas, None, true)
}

/// A merge's output bounds, including effects placed by the document light and pixels outside
/// the original canvas. The canvas is still the source extent for canvas-sized layers.
pub fn composite_bounds_uncropped(layer: &Layer, canvas: Rect, light: &GlobalLight) -> Option<Rect> {
    composite_bounds_impl(layer, canvas, Some(light), false)
}

fn composite_bounds_impl(layer: &Layer, canvas: Rect, light: Option<&GlobalLight>, crop: bool) -> Option<Rect> {
    let output = |source| {
        let bounds = effects::output_bounds_with_light(layer, source, light);
        if crop { bounds.intersect(&canvas) } else { bounds }
    };
    if layer.frame.is_some() {
        return Some(output(layer_bounds(layer, canvas)));
    }
    if !transparent_outside(layer) {
        return None;
    }
    let own = match &layer.content {
        // A shapeless group's effects cover the whole layer: `layer_bounds` gives the canvas.
        LayerContent::Group(g) if g.artboard.is_none() && !advanced::shapeless(layer) => {
            // Children up to its effects' reach off the canvas still cast them onto it (group
            // effects are built past the canvas).
            let near = if crop && effects::has_effects(layer) { canvas.inflate(effects::bounds_margin(layer)) } else { canvas };
            let mut acc = frame_stroke_bounds(layer, near);
            for c in g.children.iter().filter(|c| c.visible) {
                let b = composite_bounds_impl(c, near, light, crop)?;
                if !b.is_empty() {
                    acc = if acc.is_empty() { b } else { acc.union(&b) };
                }
            }
            acc
        }
        LayerContent::Adjustment(_) => Rect::EMPTY,
        _ => layer_bounds(layer, canvas),
    };
    if own.is_empty() {
        return Some(Rect::EMPTY);
    }
    Some(output(own))
}

/// The document pixels that showing, hiding, moving or restyling `layer` can change, or `None`
/// for anywhere: an adjustment layer (and a pass-through group holding one) reaches everything
/// beneath it. Clipped layers above stay within their base's bounds, so they are covered too;
/// effects of groups around the layer can reach further (callers grow the rect by that reach).
pub fn change_bounds(layer: &Layer, canvas: Rect) -> Option<Rect> {
    fn reaches_below(l: &Layer) -> bool {
        match &l.content {
            LayerContent::Adjustment(_) => !l.clipped,
            LayerContent::Filter(_) => true,
            // Clipped to a base, an adjustment changes only the base's pixels; one with no base
            // beneath it in its list composites as an ordinary adjustment (#6535).
            LayerContent::Group(g) if l.blend == BlendMode::PassThrough => g.children.iter().enumerate().any(|(k, c)| {
                let orphan =
                    c.clipped && matches!(c.content, LayerContent::Adjustment(_)) && g.children.get(..k).is_none_or(|below| below.iter().all(|b| b.clipped));
                orphan || reaches_below(c)
            }),
            _ => false,
        }
    }
    if matches!(layer.content, LayerContent::Adjustment(_) | LayerContent::Filter(_)) || reaches_below(layer) {
        return None;
    }
    composite_bounds(layer, canvas)
}

/// The lists holding the groups around a sibling list, outermost first: each list, and the
/// group's index there (empty at the top level).
pub type Ancestors<'a> = [(&'a [Layer], usize)];

/// The union of two bounds, either of which may be empty.
fn join(a: Rect, b: Rect) -> Rect {
    if a.is_empty() {
        b
    } else if b.is_empty() {
        a
    } else {
        a.union(&b)
    }
}

/// [`change_bounds`] of `layers[k]` in its sibling list (bottom→top), which also bounds:
/// - a clipped adjustment layer: it changes only its clip base's pixels, so it reaches as far as
///   showing, hiding or restyling that base does (#6535). Still `None` when there is no base below
///   it (the compositor then draws it as an ordinary adjustment) or the base is an adjustment
///   itself (layers clipped to one composite atop the adjusted backdrop, everywhere). A
///   pass-through group that is a clip base renders isolated while it holds a visible
///   adjustment, so showing or hiding one inside can change the whole group.
/// - an unclipped adjustment layer, and a pass-through group holding one (see
///   [`adjustment_reach`]).
///
/// `ancestors` are the lists holding the groups around `layers`, outermost first; `depth` is the
/// document's, which decides whether adjustments round the backdrop ([`adjustment_quantum`]).
///
/// The result is an **in-place** bound: what changes if the layer changes where it is. For an
/// adjustment it covers the layers beneath it (or its clip base), which don't move with it, so it
/// must never be translated, as a Move drag preview would. Use the context-free [`change_bounds`],
/// which moves with the layer, for that.
pub fn change_bounds_in(layers: &[Layer], k: usize, ancestors: &Ancestors, depth: photocraft_color::SampleType, canvas: Rect) -> Option<Rect> {
    let layer = layers.get(k)?;
    if layer.clipped && matches!(layer.content, LayerContent::Adjustment(_)) {
        let base = layers.get(..k)?.iter().rev().find(|l| !l.clipped)?;
        if matches!(base.content, LayerContent::Adjustment(_)) {
            return None;
        }
        if let Some((outer, g)) = ancestors.last()
            && let Some(group) = outer.get(*g)
            && group.blend == BlendMode::PassThrough
            && !group.clipped
            && outer.get(g + 1).is_some_and(|above| above.clipped)
        {
            // The group bounds its base too.
            return change_bounds(group, canvas);
        }
        return change_bounds(base, canvas);
    }
    match &layer.content {
        LayerContent::Adjustment(_) => adjustment_reach(layers, k, ancestors, depth, canvas),
        LayerContent::Group(g) if layer.blend == BlendMode::PassThrough && !layer.clipped && change_bounds(layer, canvas).is_none() => {
            // Its own pixels, plus where each adjustment inside reaches.
            let mut acc = composite_bounds(layer, canvas)?;
            let mut inner = ancestors.to_vec();
            inner.push((layers, k));
            for (j, c) in g.children.iter().enumerate() {
                if matches!(c.content, LayerContent::Adjustment(_)) || matches!(c.content, LayerContent::Group(_)) && c.blend == BlendMode::PassThrough {
                    acc = join(acc, change_bounds_in(&g.children, j, &inner, depth, canvas)?);
                }
            }
            Some(acc)
        }
        _ => change_bounds(layer, canvas),
    }
}

/// Where showing, hiding or restyling the unclipped adjustment `layers[k]` can change the
/// document, or `None` for anywhere. It changes only pixels already drawn beneath it in its
/// isolation scope: the visible layers below it, and inside a pass-through group the layers below
/// the group too, up to the top level or the first isolated group (a pass-through group the
/// compositor isolates reaches less, so this still covers it). Adjustments draw no alpha of their
/// own, so what is transparent there stays so.
///
/// In a 32-bit document it also changes only where its layer mask lets it through (an enabled
/// mask that hides by default at full density, grown by the feather). An integer document rounds
/// the whole backdrop to its levels after every visible adjustment layer, masked or not (#9033),
/// so there the mask bounds nothing. Layers clipped to an adjustment composite atop the adjusted
/// backdrop wherever they draw, and a knockout reveals what lies beneath it: both stay `None`.
pub fn adjustment_reach(layers: &[Layer], k: usize, ancestors: &Ancestors, depth: photocraft_color::SampleType, canvas: Rect) -> Option<Rect> {
    let layer = layers.get(k)?;
    if layers.get(k + 1).is_some_and(|above| above.clipped) || layer.advanced.knockout != photocraft_doc::Knockout::None {
        return None;
    }
    let mask = adjustment_quantum(depth).is_none().then(|| adjustment_mask_bounds(layer)).flatten();
    let below = beneath(layers, k, ancestors, canvas);
    let reach = match (mask, below) {
        (Some(m), Some(b)) => m.intersect(&b).intersect(&canvas),
        (Some(m), None) => m.intersect(&canvas),
        (None, b) => b?,
    };
    // A pass-through group that is a clip base renders isolated while it holds a visible
    // adjustment, so showing or hiding the last one switches how the whole group composites: the
    // two agree outside `beneath` only up to float rounding. The clipped branch of
    // [`change_bounds_in`] covers the group the same way.
    if let Some((outer, g)) = ancestors.last()
        && let Some(group) = outer.get(*g)
        && group.blend == BlendMode::PassThrough
        && !group.clipped
        && outer.get(g + 1).is_some_and(|above| above.clipped)
    {
        return Some(join(reach, composite_bounds(group, canvas)?));
    }
    Some(reach)
}

/// Where an adjustment's layer mask can let it through: an enabled mask that hides by default at
/// full density, so outside its painted tiles (grown by its feather, or a vector mask's, since
/// the two multiply) it hides the layer.
fn adjustment_mask_bounds(layer: &Layer) -> Option<Rect> {
    let m = layer.mask.as_ref().filter(|m| m.enabled && m.density >= 1.0)?;
    if !m.surface.default_pixel().first().is_some_and(|v| *v <= 0.0) {
        return None;
    }
    let vector = layer.vector_mask.as_ref().filter(|v| v.enabled).map_or(0.0, |v| photocraft_vector::feather::feather_sigma(v.feather));
    let sigma = photocraft_vector::feather::feather_sigma(m.feather).max(vector);
    let tiles = m.surface.tile_bounds();
    Some(if sigma > 0.0 { photocraft_vector::feather::grow(tiles, sigma) } else { tiles })
}

/// The union of [`composite_bounds`] of the visible layers below `layers[k]`, continuing below a
/// pass-through group into the list holding it; `None` when any may draw anywhere.
fn beneath(layers: &[Layer], k: usize, ancestors: &Ancestors, canvas: Rect) -> Option<Rect> {
    let mut acc = Rect::EMPTY;
    for l in layers.get(..k)?.iter().filter(|l| l.visible) {
        acc = join(acc, composite_bounds(l, canvas)?);
    }
    if let Some((&(outer, g), rest)) = ancestors.split_last()
        && let Some(group) = outer.get(g)
        && group.blend == BlendMode::PassThrough
    {
        if group.clipped {
            return None;
        }
        // An artboard's background lies beneath its layers.
        if let LayerContent::Group(gr) = &group.content
            && let Some(ab) = gr.artboard.as_ref().filter(|ab| ab.background.rgba().is_some())
        {
            acc = join(acc, ab.rect.intersect(&canvas));
        }
        acc = join(acc, beneath(outer, g, rest, canvas)?);
    }
    Some(acc)
}

/// Where a layer sits: its sibling list, its index there, and the lists around it ([`Ancestors`]).
pub type Placement<'a> = (&'a [Layer], usize, Vec<(&'a [Layer], usize)>);

/// Where layer `id` sits in `doc` ([`Placement`]).
pub fn siblings_of(doc: &Document, id: photocraft_doc::LayerId) -> Option<Placement<'_>> {
    fn find<'a>(layers: &'a [Layer], id: photocraft_doc::LayerId, path: &mut Vec<(&'a [Layer], usize)>) -> Option<(&'a [Layer], usize)> {
        for (k, l) in layers.iter().enumerate() {
            if l.id == id {
                return Some((layers, k));
            }
            if let Some(c) = l.children() {
                path.push((layers, k));
                if let Some(hit) = find(c, id, path) {
                    return Some(hit);
                }
                path.pop();
            }
        }
        None
    }
    let mut path = Vec::new();
    let (layers, k) = find(&doc.layers, id, &mut path)?;
    Some((layers, k, path))
}

/// [`change_bounds_in`] of layer `id` where it sits in `doc`, grown by the reach of the effects
/// of the groups around it (a parent's drop shadow), or `None` for anywhere (or no such layer, or
/// a visible filter layer above it in its stack or a stack around it).
/// An in-place bound: never translate it (see [`change_bounds_in`]).
pub fn layer_change_bounds(doc: &Document, id: photocraft_doc::LayerId) -> Option<Rect> {
    let (layers, k, ancestors) = siblings_of(doc, id)?;
    // A visible filter layer above spreads what changes here as far as its filter reaches (the
    // renderer's reach may be the whole canvas): anywhere, as `step_damage` redraws it (#11408).
    let above = |ls: &[Layer], from: usize| ls.get(from..).is_some_and(|rest| rest.iter().any(|l| l.visible && super::filter_layer::is_filter(l)));
    if above(layers, k + 1) || ancestors.iter().any(|(ls, g)| above(ls, g + 1)) {
        return None;
    }
    let reach =
        ancestors.iter().filter_map(|(ls, g)| ls.get(*g)).filter(|l| effects::has_effects(l)).fold(0i32, |r, l| r.saturating_add(effects::bounds_margin(l)));
    // Bounded within that reach of the canvas, not on it: a layer just off the canvas still
    // moves a parent's shadow onto it (group effects are built past the canvas).
    let canvas = doc.bounds();
    let r = change_bounds_in(layers, k, &ancestors, doc.depth, canvas.inflate(reach))?;
    Some(if r.is_empty() { r } else { r.inflate(reach).intersect(&canvas) })
}

/// Where a layer with effects can change anything: its pixels (a group's children with their own
/// effects; a shapeless stroke-only layer's stroke reach) grown by `effects::margin`, past the
/// canvas too. `None` when it can reach anywhere (its content isn't transparent outside its
/// bounds). A CPU render tile outside it skips the layer.
pub fn effects_reach(layer: &Layer) -> Option<Rect> {
    if !transparent_outside(layer) {
        return None;
    }
    let everywhere = Rect::new(i32::MIN / 4, i32::MIN / 4, i32::MAX / 4, i32::MAX / 4);
    let bounds = shapeless_stroke_bounds(layer).unwrap_or_else(|| effect_source_bounds(layer, everywhere));
    Some(effects::output_bounds(layer, bounds))
}

/// Whether the layer's content is transparent outside its bounds (every surface it draws from
/// has a transparent default pixel), so its effects can't change pixels beyond its bounds grown
/// by their reach.
pub fn transparent_outside(layer: &Layer) -> bool {
    match &layer.content {
        LayerContent::Group(g) => g.children.iter().filter(|c| c.visible).all(transparent_outside),
        // Fill layers cover the canvas (their bounds); adjustments draw nothing of their own.
        LayerContent::Fill(_) | LayerContent::Adjustment(_) => true,
        _ => layer.surface().is_none_or(|s| s.format().alpha && s.default_pixel().last().is_some_and(|a| *a <= 0.0)),
    }
}

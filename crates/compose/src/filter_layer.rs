//! Filter layers (#11408): a filter applied to the composite beneath the layer and mixed back in by
//! the layer's opacity, blend mode and masks, as an adjustment layer's result is.
//!
//! The filters live in the engine, above this crate: the engine installs a [`FilterLayerRenderer`]
//! once per process ([`set_renderer`]). Without one (this crate's own tests) a filter layer leaves
//! the backdrop as it is.
//!
//! A filter reads a neighbourhood around each pixel, so a tile's result needs the composite beneath
//! the layer past the tile's edges. The layers below it in its stack are composited again over the
//! tile grown by the filter's reach (the whole canvas when the reach is not bounded), starting from
//! the stack's starting backdrop repeated outward from its edges. Every stack that holds a filter
//! layer starts from a backdrop that is the same everywhere: transparent in a group (a pass-through
//! group renders isolated while a visible filter layer is among its own layers, see
//! [`root_filter`]), the document's
//! backdrop at the top level (which a [`crate::PrefixCache`] then does not shortcut). So the grown
//! composite is what the neighbouring tiles hold, and a tiled render matches a whole one.
//!
//! Known limit: each level of filter layers inside another's input composites the layers beneath
//! it again, so the work doubles with every level. Past [`MAX_NESTED`] levels the input beyond a
//! tile is the stack's starting backdrop alone, and pixels within the deepest filters' reach of a
//! tile edge can differ from a whole-canvas render (docs/filter-layers.md).

use std::cell::Cell;
use std::sync::OnceLock;

use photocraft_doc::{Document, FilterLayer, Layer, LayerContent};

use super::composite::{adjustment_quantum, blend_adjusted_with, composite_stack_at_with};
use super::ctx::Ctx;
use super::extents::{mask_vals, recycle_mask};
use super::{Buffer, BufferAlloc, advanced};

/// Runs a filter layer's filter for the compositor.
pub trait FilterLayerRenderer: Send + Sync {
    /// How far past an output pixel `filter` reads on `canvas`, in pixels; `None` when it may read
    /// the whole canvas.
    fn reach(&self, filter: &FilterLayer, canvas: photocraft_geom::Rect) -> Option<i32>;

    /// `filter` applied to `input` (straight-alpha RGBA in the compositor's blend space, over
    /// `input.rect`), its neighbourhoods repeating the edge pixels of `canvas` as a filter on a
    /// layer does. The result covers `input.rect`. `Ok(None)` (a filter the renderer does not
    /// offer, or an empty input): the layer's result is its backdrop unchanged, which the layers
    /// clipped to it are still composited onto, as onto an adjustment that changes nothing.
    /// `Err(message)`: the filter failed (for example out of memory or an authorization refusal);
    /// fallible renders surface the error instead of returning unfiltered pixels.
    fn apply(&self, filter: &FilterLayer, input: &Buffer, canvas: photocraft_geom::Rect) -> Result<Option<Buffer>, String>;
}

static RENDERER: OnceLock<&'static dyn FilterLayerRenderer> = OnceLock::new();

/// Installs the process's filter layer renderer. `false` when one was installed already (the first
/// one stays).
pub fn set_renderer(renderer: &'static dyn FilterLayerRenderer) -> bool {
    RENDERER.set(renderer).is_ok()
}

/// Whether `layer` is a filter layer.
pub fn is_filter(layer: &Layer) -> bool {
    matches!(layer.content, LayerContent::Filter(_))
}

/// Groups nested deeper than this count as holding a filter layer (the scan stays bounded).
const MAX_SCAN_DEPTH: u32 = 256;

/// Whether a visible filter layer is among `layers` or inside their visible groups.
pub fn holds_filter(layers: &[Layer]) -> bool {
    fn scan(layers: &[Layer], depth: u32) -> bool {
        depth > MAX_SCAN_DEPTH || layers.iter().filter(|l| l.visible).any(|l| is_filter(l) || l.children().is_some_and(|c| scan(c, depth + 1)))
    }
    scan(layers, 0)
}

/// Whether `doc` draws a filter layer anywhere. The GPU compositor leaves such a document to the CPU
/// one, and an edit beneath a filter layer changes pixels as far as its filter reaches, past the
/// edit's own bounds.
pub fn has_filter_layers(doc: &Document) -> bool {
    holds_filter(&doc.layers)
}

/// How far past an edit's own bounds `doc`'s visible filter layers can carry the change, in pixels:
/// their reaches added up, since a filter above another reads its result. A reach that is not
/// bounded spans the canvas; 0 without a filter layer or a renderer.
pub fn spread(doc: &Document) -> i32 {
    fn scan(layers: &[Layer], depth: u32, reach: &dyn Fn(&FilterLayer) -> i32, whole: i32) -> i32 {
        if depth > MAX_SCAN_DEPTH {
            return whole;
        }
        layers.iter().filter(|l| l.visible).fold(0, |sum: i32, l| {
            let own = match &l.content {
                LayerContent::Filter(filter) => reach(filter),
                _ => l.children().map_or(0, |c| scan(c, depth + 1, reach, whole)),
            };
            sum.saturating_add(own)
        })
    }
    let Some(renderer) = RENDERER.get().copied() else { return 0 };
    let canvas = doc.bounds();
    let whole = i32::try_from(canvas.width().max(canvas.height())).unwrap_or(i32::MAX);
    scan(&doc.layers, 0, &|filter| renderer.reach(filter, canvas).map_or(whole, |m| m.clamp(0, whole)), whole)
}

/// Whether a visible filter layer sits at the top level of `layers` (not inside a group): the
/// composite beneath it then depends on every root layer below it.
pub(crate) fn root_filter(layers: &[Layer]) -> bool {
    layers.iter().any(|l| l.visible && is_filter(l))
}

/// The stack a filter layer sits in, as the compositor reached it.
#[derive(Clone, Copy)]
pub(crate) struct Stack<'a> {
    /// The layers below the filter layer in its stack, bottom first.
    pub below: &'a [Layer],
    /// The backdrop the stack started from, before any of its layers.
    pub start: &'a Buffer,
    pub scope: advanced::Scope,
}

thread_local! {
    /// Filter layers whose input is being composited on this thread, one inside another's. Every
    /// render of a tile starts from 0 ([`from_top`]): a thread waiting inside a filter's input can
    /// run another tile's rayon job, which must not inherit the count.
    static NESTED: Cell<u32> = const { Cell::new(0) };
}

/// Past this many filter layers inside one another's input, a filter's input beyond the tile is
/// the stack's starting backdrop alone: each level composites the layers beneath it again, so the
/// work doubles with each level. A deeper filter can then differ from a whole-canvas render within
/// its reach of a tile edge (the module's known limit).
const MAX_NESTED: u32 = 4;

/// Sets [`NESTED`] to `value` and puts the previous value back when dropped, also on unwind.
struct Nesting(u32);

impl Nesting {
    fn set(value: u32) -> Self {
        Self(NESTED.with(|n| n.replace(value)))
    }
}

impl Drop for Nesting {
    fn drop(&mut self) {
        NESTED.with(|n| n.set(self.0));
    }
}

/// Runs `f`, the render of a tile, band or document, with no filter layer input being composited
/// on this thread, then restores the count (also on unwind). A tile's render must not depend on
/// which thread runs it.
pub(crate) fn from_top<R>(f: impl FnOnce() -> R) -> R {
    let _top = Nesting::set(0);
    f()
}

/// Composite the filter layer `layer` (with the layers `clipped` to it) onto `backdrop`, which holds
/// `stack.below` composited over `stack.start`. With `own_result`, returns the layer's own result
/// (the filtered backdrop, before the clipped layers and before it is mixed in), which Blend If
/// judges "This Layer" by; `None` when the layer is skipped (fully masked or transparent).
pub(crate) fn composite_with<A: BufferAlloc>(
    layer: &Layer,
    clipped: &[Layer],
    stack: Stack<'_>,
    backdrop: &mut Buffer,
    cx: &Ctx,
    own_result: bool,
    alloc: &A,
) -> Result<Option<Buffer>, A::Error> {
    let LayerContent::Filter(filter) = &layer.content else { return Ok(None) };
    let rect = backdrop.rect;
    if rect.is_empty() {
        return Ok(None);
    }
    let opacity = layer.opacity * layer.fill_opacity;
    let mv = mask_vals(layer, rect, cx);
    if mv.as_ref().is_some_and(|values| values.iter().all(|&value| opacity * value <= 0.0)) {
        recycle_mask(mv);
        return Ok(None);
    }
    let filtered = match RENDERER.get().copied().map(|renderer| filtered_with(filter, renderer, stack, backdrop, cx, alloc)) {
        Some(Ok(Some(filtered))) => filtered,
        // The filter didn't run: its result is the backdrop. Without clipped layers to show on it,
        // that changes nothing.
        None | Some(Ok(None)) if !clipped.iter().any(|c| c.visible) => {
            recycle_mask(mv);
            return own_result.then(|| alloc.clone(backdrop)).transpose();
        }
        None | Some(Ok(None)) => match alloc.clone(backdrop) {
            Ok(unchanged) => unchanged,
            Err(e) => {
                recycle_mask(mv);
                return Err(e);
            }
        },
        Some(Err(e)) => {
            recycle_mask(mv);
            return Err(e);
        }
    };
    let own = if own_result {
        match alloc.clone(&filtered) {
            Ok(own) => Some(own),
            Err(e) => {
                recycle_mask(mv);
                return Err(e);
            }
        }
    } else {
        None
    };
    blend_adjusted_with(layer, clipped, filtered, mv, backdrop, cx, alloc)?;
    Ok(own)
}

/// The filter's result over the tile `backdrop.rect`, or `None` when the renderer leaves the
/// backdrop unchanged.
fn filtered_with<A: BufferAlloc>(
    filter: &FilterLayer,
    renderer: &dyn FilterLayerRenderer,
    stack: Stack<'_>,
    backdrop: &Buffer,
    cx: &Ctx,
    alloc: &A,
) -> Result<Option<Buffer>, A::Error> {
    let input = input_with(filter, renderer, stack, backdrop, cx, alloc)?;
    let mut out = match renderer.apply(filter, &input, cx.canvas) {
        Ok(Some(out)) => out,
        Ok(None) => return Ok(None),
        Err(message) => {
            alloc.filter_failed(message)?;
            return Ok(None);
        }
    };
    // An integer document clips a filter's result as storing it on a layer would, before it is
    // mixed in; sharpening and noise go past 0..1.
    if adjustment_quantum(cx.depth).is_some() {
        for v in out.px.as_flattened_mut() {
            *v = v.clamp(0.0, 1.0);
        }
    }
    let mut filtered = alloc.clone(backdrop)?;
    paste(&out, &mut filtered);
    Ok(Some(filtered))
}

/// The composite beneath the filter layer over the tile `backdrop.rect` grown by the filter's reach
/// (within the canvas); the tile itself is `backdrop`.
fn input_with<A: BufferAlloc>(
    filter: &FilterLayer,
    renderer: &dyn FilterLayerRenderer,
    stack: Stack<'_>,
    backdrop: &Buffer,
    cx: &Ctx,
    alloc: &A,
) -> Result<Buffer, A::Error> {
    let rect = backdrop.rect;
    let wide = match renderer.reach(filter, cx.canvas) {
        Some(m) => rect.inflate(m.max(0)).intersect(&cx.canvas),
        None => cx.canvas,
    };
    if rect.contains_rect(&wide) {
        return alloc.clone(backdrop);
    }
    let wide = wide.union(&rect);
    let mut input = alloc.filled(wide, [0.0; 4])?;
    extend_from(stack.start, &mut input);
    let nested = NESTED.with(Cell::get);
    if nested < MAX_NESTED {
        let _deeper = Nesting::set(nested + 1);
        composite_stack_at_with(stack.below, &mut input, cx, stack.scope, alloc)?;
        // A spatial adjustment beneath (Clarity and Dehaze) is exact only a margin inside the tile's
        // edges, and the wider composite is exact as far as the filter reads.
        if super::render::spatial_margin_in(stack.below) > 0 {
            return Ok(input);
        }
    }
    // The tile holds what the stack composited there; only the margin is recomposited.
    paste(backdrop, &mut input);
    Ok(input)
}

/// Fill `out` from `start`, each pixel from the nearest pixel of `start` (its edge pixels repeated
/// outward).
fn extend_from(start: &Buffer, out: &mut Buffer) {
    let s = start.rect;
    let w = out.rect.width() as usize;
    if s.is_empty() || w == 0 {
        return;
    }
    for (row, dst) in out.px.chunks_exact_mut(w).enumerate() {
        let y = (out.rect.y0 + row as i32).clamp(s.y0, s.y1 - 1);
        for (col, p) in dst.iter_mut().enumerate() {
            let x = (out.rect.x0 + col as i32).clamp(s.x0, s.x1 - 1);
            *p = start.get(x, y);
        }
    }
}

/// Copy the pixels of `src` that lie inside `dst` into it.
fn paste(src: &Buffer, dst: &mut Buffer) {
    let r = src.rect.intersect(&dst.rect);
    if r.is_empty() {
        return;
    }
    let (sw, dw, rw) = (src.rect.width() as usize, dst.rect.width() as usize, r.width() as usize);
    for y in r.y0..r.y1 {
        let s0 = (y - src.rect.y0) as usize * sw + (r.x0 - src.rect.x0) as usize;
        let d0 = (y - dst.rect.y0) as usize * dw + (r.x0 - dst.rect.x0) as usize;
        dst.px[d0..d0 + rw].copy_from_slice(&src.px[s0..s0 + rw]);
    }
}

#[cfg(test)]
mod tests;

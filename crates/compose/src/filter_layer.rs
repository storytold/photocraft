//! Filter layers (#11408): a filter applied to the composite beneath the layer and mixed back in by
//! the layer's opacity, blend mode and masks, as an adjustment layer's result is.
//!
//! The filters live in the engine, above this crate: the engine installs a [`FilterLayerRenderer`]
//! once per process ([`set_renderer`]). Without one (this crate's own tests) a filter layer leaves
//! the backdrop as it is.
//!
//! A filter reads a neighbourhood around each pixel, so a tile's result needs the composite beneath
//! the layer past the tile's edges. When a stack holds visible filter layers at its root,
//! [`super::composite::composite_stack_at_with`] walks the stack backwards to compute the expanded
//! rect each layer needs (clamped to the canvas) and then composites the stack in a single forward
//! pass: every layer is composited once and every filter runs once, shrinking the working buffer
//! down to the next layer's required rect as each filter finishes. Every stack that holds a filter
//! layer starts from a backdrop that is the same everywhere: transparent in a group (a pass-through
//! group renders isolated while a visible filter layer is among its own layers, see
//! [`root_filter`]), the document's backdrop at the top level (which a [`crate::PrefixCache`] then
//! does not shortcut). So the grown composite is what the neighbouring tiles hold, and a tiled
//! render matches a whole one for any number of stacked filter layers in O(N) work.

use std::sync::OnceLock;

use photocraft_doc::{Document, FilterLayer, Layer, LayerContent};
use photocraft_geom::Rect;

use super::composite::adjustment_quantum;
use super::ctx::Ctx;
use super::extents::{mask_vals, recycle_mask};
use super::{Buffer, BufferAlloc, psblend};

/// Runs a filter layer's filter for the compositor.
pub trait FilterLayerRenderer: Send + Sync {
    /// How far past an output pixel `filter` reads on `canvas`, in pixels; `None` when it may read
    /// the whole canvas.
    fn reach(&self, filter: &FilterLayer, canvas: photocraft_geom::Rect) -> Option<i32>;

    /// `filter` applied to `input` (straight-alpha RGBA in the compositor's blend space, over
    /// `input.rect`), its neighbourhoods repeating the edge pixels of `canvas` as a filter on a
    /// layer does. The result covers `input.rect`. `None` (a filter the renderer can't run, or one
    /// that failed): the layer's result is its backdrop unchanged, which the layers clipped to it
    /// are still composited onto, as onto an adjustment that changes nothing.
    fn apply(&self, filter: &FilterLayer, input: &Buffer, canvas: photocraft_geom::Rect) -> Option<Buffer>;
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

/// The input rect `filter` needs to produce exact output over `out` on `canvas`.
pub(crate) fn input_rect(filter: &FilterLayer, out: Rect, canvas: Rect) -> Rect {
    if out.is_empty() {
        return out;
    }
    let Some(renderer) = RENDERER.get().copied() else {
        return out;
    };
    let wide = match renderer.reach(filter, canvas) {
        Some(m) => out.inflate(m.max(0)).intersect(&canvas),
        None => canvas,
    };
    wide.union(&out)
}

/// Recycles a mask buffer if dropped before being handed off.
pub(crate) struct MaskGuard(Option<Vec<f32>>);

impl MaskGuard {
    fn take(&mut self) -> Option<Vec<f32>> {
        self.0.take()
    }
}

impl Drop for MaskGuard {
    fn drop(&mut self) {
        recycle_mask(self.0.take());
    }
}

/// Maximum `out_rect` pixel count for which [`plan`] keeps its precomputed mask buffer alive
/// across the forward pass; larger expanded rects recycle the buffer immediately and recompute it
/// in [`prepare_with`] so stacked masked filters do not pin multiple huge masks simultaneously.
const RETAIN_MASK_MAX_PIXELS: u64 = 256 * 256;

/// Planned execution of a filter layer over its output rectangle.
pub(crate) enum FilterPlan {
    /// Fully masked out, transparent, or empty output: skip without expanding the input rect.
    Skip,
    /// Active over the output rect, optionally carrying the precomputed mask values for the
    /// forward pass (`None` when the mask was dropped during planning to bound peak memory).
    Apply(Option<MaskGuard>),
}

/// Evaluate whether `layer` can affect `out_rect` before planning its expanded input rect.
///
/// Mirrors [`super::composite::blend_adjusted_with`]'s effective coverage calculation so planning
/// and blending agree on special-fill blend modes. Reuses the computed mask values in
/// [`prepare_with`] for tile-sized rects, dropping oversized masks to avoid pinning multiple
/// expanded mask buffers across the pass.
pub(crate) fn plan(layer: &Layer, out_rect: Rect, cx: &Ctx) -> FilterPlan {
    if out_rect.is_empty() {
        return FilterPlan::Skip;
    }
    let coverage = if layer.fill_opacity < 1.0 && psblend::fill_is_special(layer.blend) { layer.opacity } else { layer.opacity * layer.fill_opacity };
    if coverage <= 0.0 {
        return FilterPlan::Skip;
    }
    let mv = MaskGuard(mask_vals(layer, out_rect, cx));
    if mv.0.as_ref().is_some_and(|values| values.iter().all(|&value| coverage * value <= 0.0)) {
        return FilterPlan::Skip;
    }
    let pixels = (out_rect.width() as u64).saturating_mul(out_rect.height() as u64);
    let retained = if mv.0.is_none() || pixels <= RETAIN_MASK_MAX_PIXELS { Some(mv) } else { None };
    FilterPlan::Apply(retained)
}

/// Output of [`prepare_with`]: the shrunk backdrop, the filter's result over `out_rect` (when the
/// layer is active), and its mask values over `out_rect`.
pub(crate) struct Prepared {
    pub backdrop: Buffer,
    pub filtered: Option<Buffer>,
    pub mask: Option<Vec<f32>>,
}

/// Run the filter layer `layer` on `backdrop` (which holds the composite beneath it over at least
/// `input_rect(filter, out_rect, cx.canvas)` when `plan` is [`FilterPlan::Apply`]), returning the
/// backdrop cropped to `out_rect`, the filter's result over `out_rect` (or `None` when the layer
/// is skipped or leaves the backdrop unchanged with no visible clipped layers), and the layer's
/// mask values over `out_rect`.
pub(crate) fn prepare_with<A: BufferAlloc>(
    layer: &Layer,
    clipped: &[Layer],
    backdrop: Buffer,
    out_rect: Rect,
    plan: FilterPlan,
    cx: &Ctx,
    alloc: &A,
) -> Result<Prepared, A::Error> {
    let LayerContent::Filter(filter) = &layer.content else {
        let backdrop = if backdrop.rect == out_rect { backdrop } else { crop_with(&backdrop, out_rect, alloc)? };
        return Ok(Prepared { backdrop, filtered: None, mask: None });
    };
    let mut mv = match plan {
        FilterPlan::Skip => {
            let backdrop = if backdrop.rect == out_rect {
                backdrop
            } else if out_rect.is_empty() {
                alloc.filled(out_rect, [0.0; 4])?
            } else {
                crop_with(&backdrop, out_rect, alloc)?
            };
            return Ok(Prepared { backdrop, filtered: None, mask: None });
        }
        FilterPlan::Apply(Some(mv)) => mv,
        FilterPlan::Apply(None) => MaskGuard(mask_vals(layer, out_rect, cx)),
    };
    let raw_out = RENDERER.get().copied().and_then(|renderer| renderer.apply(filter, &backdrop, cx.canvas));
    // Shrink the backdrop to `out_rect` and drop the wider input before allocating blend buffers.
    let next = if backdrop.rect == out_rect { backdrop } else { crop_with(&backdrop, out_rect, alloc)? };
    let filtered = match raw_out {
        Some(out) => {
            let mut filtered = if out.rect == out_rect {
                out
            } else if out.rect.contains_rect(&out_rect) {
                crop_with(&out, out_rect, alloc)?
            } else {
                let mut f = alloc.clone(&next)?;
                paste(&out, &mut f);
                f
            };
            // An integer document clips a filter's result as storing it on a layer would, before it
            // is mixed in; sharpening and noise go past 0..1.
            if adjustment_quantum(cx.depth).is_some() {
                for v in filtered.px.as_flattened_mut() {
                    *v = v.clamp(0.0, 1.0);
                }
            }
            filtered
        }
        // The filter didn't run: its result is the backdrop. Without clipped layers to show on it,
        // that changes nothing.
        None if !clipped.iter().any(|c| c.visible) => return Ok(Prepared { backdrop: next, filtered: None, mask: None }),
        None => alloc.clone(&next)?,
    };
    Ok(Prepared { backdrop: next, filtered: Some(filtered), mask: mv.take() })
}

/// Fill `out` from `start`, each pixel from the nearest pixel of `start` (its edge pixels repeated
/// outward).
pub(crate) fn extend_from(start: &Buffer, out: &mut Buffer) {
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

/// Copy the sub-rectangle `rect` out of `src` into a newly allocated buffer.
pub(crate) fn crop_with<A: BufferAlloc>(src: &Buffer, rect: Rect, alloc: &A) -> Result<Buffer, A::Error> {
    let mut out = alloc.filled(rect, [0.0; 4])?;
    paste(src, &mut out);
    Ok(out)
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

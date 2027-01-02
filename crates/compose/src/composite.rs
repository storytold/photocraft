use super::content::{channel_weights, empty_in, render_content_with, restore_channels, surface_to_buffer_with};
use super::ctx::Ctx;
use super::extents::{effects_frame, effects_frames, effects_reach, mask_k, mask_vals, recycle_mask, shapeless_stroke_bounds};
use super::fx_cache::effect_maps_with;
use super::{
    BlendMode, Buffer, BufferAlloc, Fill, InfallibleBufferAlloc, Layer, LayerContent, Rect, Surface, advanced, blend, effects, filter_layer, psblend,
    shape_split,
};

/// Composite a sibling list (bottom→top) onto `backdrop`; `scope` says where the stack sits (see
/// [`advanced::Scope`]: it decides what knockouts reveal).
pub(crate) fn composite_stack_at(layers: &[Layer], backdrop: &mut Buffer, cx: &Ctx, scope: advanced::Scope) {
    match composite_stack_at_with(layers, backdrop, cx, scope, &InfallibleBufferAlloc) {
        Ok(()) => {}
        Err(never) => match never {},
    }
}

pub(crate) fn composite_stack_at_with<A: BufferAlloc>(
    layers: &[Layer],
    backdrop: &mut Buffer,
    cx: &Ctx,
    scope: advanced::Scope,
    alloc: &A,
) -> Result<(), A::Error> {
    if filter_layer::root_filter(layers) && !backdrop.rect.is_empty() {
        return composite_stack_with_filters(layers, backdrop, cx, scope, alloc);
    }
    // Shallow knockouts stop at the bottom of this stack: the backdrop it starts from.
    let floor = if !scope.root && advanced::needs_floor(layers) { Some(alloc.clone(backdrop)?) } else { None };
    let mut i = 0;
    while i < layers.len() {
        let base = &layers[i];
        // Collect the clipping group: following layers with `clipped = true`.
        let mut j = i + 1;
        while j < layers.len() && layers[j].clipped && !base.clipped {
            j += 1;
        }
        let clipped = &layers[i + 1..j];
        if base.visible {
            let ko = advanced::knockout_target_with(base, floor.as_ref(), backdrop.rect, cx, scope, alloc)?;
            composite_layer_with(base, clipped, backdrop, cx, ko.as_deref(), scope, alloc)?;
            if let (LayerContent::Adjustment(_), Some(q)) = (&base.content, adjustment_quantum(cx.depth)) {
                quantize(backdrop, q);
            }
        }
        i = j.max(i + 1);
    }
    Ok(())
}

/// Composite a stack that contains one or more visible root filter layers in a single forward pass:
/// computes the expanded rect each layer needs backwards from `backdrop.rect`, composites each
/// layer once, and shrinks the working buffer down at each filter layer.
fn composite_stack_with_filters<A: BufferAlloc>(layers: &[Layer], backdrop: &mut Buffer, cx: &Ctx, scope: advanced::Scope, alloc: &A) -> Result<(), A::Error> {
    let mut groups: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i < layers.len() {
        let base = &layers[i];
        let mut j = i + 1;
        while j < layers.len() && layers[j].clipped && !base.clipped {
            j += 1;
        }
        groups.push((i, j));
        i = j.max(i + 1);
    }

    let mut needed = vec![backdrop.rect; groups.len() + 1];
    let mut plans: Vec<Option<filter_layer::FilterPlan>> = Vec::with_capacity(groups.len());
    plans.resize_with(groups.len(), || None);
    for k in (0..groups.len()).rev() {
        alloc.check()?;
        let (idx, _) = groups[k];
        let base = &layers[idx];
        needed[k] = if base.visible
            && let LayerContent::Filter(filter) = &base.content
        {
            let plan = filter_layer::plan(base, needed[k + 1], cx);
            let rect = match &plan {
                filter_layer::FilterPlan::Skip => needed[k + 1],
                filter_layer::FilterPlan::Apply(_) => filter_layer::input_rect(filter, needed[k + 1], cx.canvas),
            };
            plans[k] = Some(plan);
            rect
        } else {
            needed[k + 1]
        };
    }

    let mut work = if needed[0] != backdrop.rect {
        let mut buf = alloc.filled(needed[0], [0.0; 4])?;
        filter_layer::extend_from(backdrop, &mut buf);
        buf
    } else {
        std::mem::replace(backdrop, Buffer { rect: Rect::EMPTY, px: Vec::new() })
    };

    // Shallow knockouts stop at the bottom of this stack: keep `floor` matched to `work.rect`.
    let mut floor = if !scope.root && advanced::needs_floor(layers) { Some(alloc.clone(&work)?) } else { None };

    for (k, ((idx, end), plan)) in groups.into_iter().zip(plans).enumerate() {
        alloc.check()?;
        let base = &layers[idx];
        if !base.visible {
            continue;
        }
        let clipped = &layers[idx + 1..end];
        let out_rect = needed[k + 1];
        match &base.content {
            LayerContent::Filter(_) => {
                let plan = plan.unwrap_or(filter_layer::FilterPlan::Skip);
                let filter_layer::Prepared { backdrop: mut next, filtered, mask: mv } =
                    filter_layer::prepare_with(base, clipped, work, out_rect, plan, cx, alloc)?;
                if let Some(filtered) = filtered {
                    // Channel restrictions and Blend If hold back the filter's result as they
                    // hold back a pixel layer's (`composite_layer_with`).
                    let w = channel_weights(base, cx.mode);
                    let blend_if = blend_if_active(base, cx.mode);
                    let before = if w.is_some() || blend_if {
                        match alloc.clone(&next) {
                            Ok(b) => Some(b),
                            Err(e) => {
                                recycle_mask(mv);
                                return Err(e);
                            }
                        }
                    } else {
                        None
                    };
                    let own = if blend_if {
                        match alloc.clone(&filtered) {
                            Ok(o) => Some(o),
                            Err(e) => {
                                recycle_mask(mv);
                                return Err(e);
                            }
                        }
                    } else {
                        None
                    };
                    blend_adjusted_with(base, clipped, filtered, mv, &mut next, cx, alloc)?;
                    if let Some(before) = &before {
                        if let Some(w) = w {
                            restore_channels(&mut next, before, w);
                        }
                        if blend_if {
                            blend_if_mix(base, cx, own.as_ref(), before, &mut next);
                        }
                    }
                } else {
                    recycle_mask(mv);
                }
                if let Some(q) = adjustment_quantum(cx.depth) {
                    quantize(&mut next, q);
                }
                if let Some(f) = &mut floor
                    && f.rect != out_rect
                {
                    *f = filter_layer::crop_with(f, out_rect, alloc)?;
                }
                work = next;
            }
            _ => {
                let ko = advanced::knockout_target_with(base, floor.as_ref(), work.rect, cx, scope, alloc)?;
                composite_layer_with(base, clipped, &mut work, cx, ko.as_deref(), scope, alloc)?;
                if let (LayerContent::Adjustment(_), Some(q)) = (&base.content, adjustment_quantum(cx.depth)) {
                    quantize(&mut work, q);
                }
            }
        }
    }

    *backdrop = work;
    Ok(())
}

/// Steps per unit of an integer document's samples: Photoshop applies adjustment layers to
/// buffers of the document's depth (8-bit: 255 levels, 16-bit: 32768), so their result is
/// rounded there; a steep curve then amplifies the rounding of its input exactly as in
/// Photoshop (psd-tools adjustment_nested_composition_4: 9.6 → 5.1 % of pixels off;
/// exposure_grayscale passes). Blends stay in float (quantising them too made other files
/// worse).
pub fn adjustment_quantum(depth: photocraft_color::SampleType) -> Option<f32> {
    match depth {
        photocraft_color::SampleType::U8 => Some(255.0),
        photocraft_color::SampleType::U16 => Some(32768.0),
        photocraft_color::SampleType::F32 => None,
    }
}

pub(crate) fn quantize(b: &mut Buffer, q: f32) {
    for p in &mut b.px {
        for v in p.iter_mut() {
            *v = branchless_floor(*v * q + 0.5) / q;
        }
    }
}

/// `x.floor()`, bit for bit (signed zeros, infinities and NaNs included), without a call: baseline
/// x86-64 has no SSE4.1 `roundss`, so `floor` is a software routine there, called once per sample
/// of the backdrop under every adjustment layer ([`quantize`]). This form has no branch, so the
/// loop vectorizes.
#[inline]
pub(crate) fn branchless_floor(x: f32) -> f32 {
    // From 2^23 on every f32 is whole. Below it, adding and taking away 2^23 rounds to the
    // nearest whole number; where that went up, step down.
    const WHOLE: f32 = 8_388_608.0;
    let a = x.abs();
    let r = ((a + WHOLE) - WHOLE).copysign(x);
    let r = if r > x { r - 1.0 } else { r };
    if a < WHOLE { r } else { x }
}

/// Blend an adjustment layer's result (`adjusted`) back into the backdrop it was made from, each
/// pixel by its coverage `ks` (opacity × mask) in blend mode `mode` at layer Fill `fill`: below
/// 100% the special eight ([`psblend::fill_is_special`]) blend a result pulled toward the mode's
/// neutral colour, as a pixel layer does (#9501); for every other mode Fill is in `ks`.
/// `with_alpha`: the result has a coverage of its own (a filter layer's blur spreads it), mixed in
/// with the colour; otherwise the backdrop keeps its alpha, as an adjustment leaves it.
fn blend_back(backdrop: &mut [[f32; 4]], adjusted: &[[f32; 4]], ks: impl Iterator<Item = f32>, mode: BlendMode, fill: f32, with_alpha: bool) {
    for ((b, a), k) in backdrop.iter_mut().zip(adjusted).zip(ks) {
        if k <= 0.0 {
            continue;
        }
        let s = [a[0], a[1], a[2]];
        // Normal is the source as it is (`blend_rgb` gives exactly that), and most adjustment
        // layers are Normal: no per-pixel mode dispatch for them.
        let blended = if mode == BlendMode::Normal { s } else { blend::blend_rgb_fill(mode, [b[0], b[1], b[2]], s, fill) };
        // `b·(1−k) + s·k`, not `b + (s − b)·k`: with a huge 32-bit backdrop the difference loses a
        // small result to f32 rounding, so full coverage gave 0 instead of a lookup's 0.5 (#9483).
        let j = 1.0 - k;
        if with_alpha && (b[3] < 1.0 || a[3] < 1.0) {
            // Straight alpha: mix premultiplied colour and coverage, then divide back out.
            let alpha = b[3] * j + a[3] * k;
            if alpha <= 0.0 {
                *b = [b[0], b[1], b[2], 0.0];
                continue;
            }
            // Where the backdrop is partly or wholly transparent the mode has less to blend
            // with: the source shows there as it is, `(1 − αb)·s + αb·B(b, s)`, as
            // `blend::composite_with` mixes a pixel layer (a blur's halo in Multiply over nothing
            // keeps its colour instead of turning black).
            let blended = if mode == BlendMode::Normal { blended } else { std::array::from_fn(|c| s[c] * (1.0 - b[3]) + blended[c] * b[3]) };
            let mix = |c: usize| (b[c] * b[3] * j + blended[c] * a[3] * k) / alpha;
            *b = [mix(0), mix(1), mix(2), alpha];
            continue;
        }
        *b = [b[0] * j + blended[0] * k, b[1] * j + blended[1] * k, b[2] * j + blended[2] * k, b[3]];
    }
}

/// Blend an adjustment or filter layer's result `adjusted` (its backdrop, changed) back into
/// `backdrop`, after compositing the layers `clipped` to it atop the result, by the layer's opacity,
/// blend mode and mask values `mv` (which it gives back to the pool).
pub(crate) fn blend_adjusted_with<A: BufferAlloc>(
    layer: &Layer,
    clipped: &[Layer],
    mut adjusted: Buffer,
    mv: Option<Vec<f32>>,
    backdrop: &mut Buffer,
    cx: &Ctx,
    alloc: &A,
) -> Result<(), A::Error> {
    let rect = backdrop.rect;
    let opacity = layer.opacity * layer.fill_opacity;
    let with_alpha = filter_layer::is_filter(layer);
    // Clipped layers onto an adjustment are uncommon; they composite atop the adjusted result.
    if let Err(e) = advanced::composite_clipped_with(clipped, &mut adjusted, cx, alloc) {
        recycle_mask(mv);
        return Err(e);
    }
    if layer.blend == BlendMode::Dissolve {
        // An adjustment has no standalone source alpha. Its effective coverage comes from its
        // own opacity and mask, not a continuous RGB mix (#3050).
        for y in rect.y0..rect.y1 {
            for x in rect.x0..rect.x1 {
                let i = ((y - rect.y0) as usize) * rect.width() as usize + (x - rect.x0) as usize;
                let k = opacity * mask_k(&mv, i);
                if k > 0.0 && dissolve_noise(x, y) < k {
                    let a = adjusted.px[i];
                    backdrop.px[i] = [a[0], a[1], a[2], if with_alpha { a[3] } else { backdrop.px[i][3] }];
                }
            }
        }
    } else {
        // Fill below 100% in one of the special eight changes the blend itself and leaves
        // coverage to Opacity, as for a pixel layer (psblend::composite_fill, #9501).
        let (k, fill) = if layer.fill_opacity < 1.0 && psblend::fill_is_special(layer.blend) { (layer.opacity, layer.fill_opacity) } else { (opacity, 1.0) };
        match &mv {
            Some(m) => blend_back(&mut backdrop.px, &adjusted.px, m.iter().map(|v| k * v), layer.blend, fill, with_alpha),
            None => blend_back(&mut backdrop.px, &adjusted.px, std::iter::repeat(k), layer.blend, fill, with_alpha),
        }
    }
    recycle_mask(mv);
    Ok(())
}

/// Deterministic hash for Dissolve (document-coordinate based, so it is stable under tiling).
#[inline]
pub(crate) fn dissolve_noise(x: i32, y: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343) ^ (y as u32).wrapping_mul(0xd816_3841) ^ 0x9e37_79b9;
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    (h & 0xffff) as f32 / 65536.0
}

/// Whether `layer` replaces everything beneath it in its stack: a visible, unclipped fill layer
/// in Normal mode at full opacity and fill, without masks, effects, channel restrictions or Blend
/// If, whose fill is opaque everywhere (a solid colour, or a gradient whose colour and opacity
/// stops are all opaque). Normal blending at alpha 1 returns the layer's colour exactly, so the
/// layers below can be skipped (the live Gradient tool's preview recomposites the whole canvas on
/// every pointer move). The caller must still rule out clipped layers that blend individually
/// (`advanced::clips_individually`): a clipped shallow knockout may reveal what is beneath the fill.
pub fn occludes_below(layer: &Layer, mode: photocraft_color::ColorMode) -> bool {
    let LayerContent::Fill(f) = &layer.content else { return false };
    let opaque = match f {
        Fill::Solid(c) => c.alpha >= 1.0,
        Fill::Gradient { stops, opacity_stops, .. } => {
            !stops.is_empty() && stops.iter().all(|(_, c)| c.alpha >= 1.0) && opacity_stops.iter().all(|(_, o)| *o >= 1.0)
        }
        Fill::Pattern { .. } => false,
    };
    // A cached render in use (a PSD's stored fill pixels) may not be opaque.
    let cached = layer.fill_cache.as_ref().is_some_and(|c| c.fill == *f);
    opaque
        && !cached
        && layer.visible
        && !layer.clipped
        && layer.blend == photocraft_color::BlendMode::Normal
        && layer.opacity >= 1.0
        && layer.fill_opacity >= 1.0
        && !layer.mask.as_ref().is_some_and(|m| m.enabled)
        && !layer.vector_mask.as_ref().is_some_and(|m| m.enabled)
        && !effects::has_effects(layer)
        && layer.excluded_channels == 0
        && !blend_if_active(layer, mode)
}

/// Whether Blending Options › Blend If changes how `layer` composites in a `mode` document.
/// RGB documents test Gray and R, G, B; grayscale (and duotone) documents their one channel.
/// Other modes composite in display RGB, where ranges over their own channels have no exact
/// equivalent, so (like channel restrictions) the setting round-trips but isn't applied there.
pub fn blend_if_active(layer: &Layer, mode: photocraft_color::ColorMode) -> bool {
    use photocraft_color::ColorMode as M;
    matches!(mode, M::Rgb | M::Grayscale | M::Duotone) && !layer.blend_if.is_default()
}

/// How much of a pixel shows through `layer`'s Blend If ranges, given the layer's own colour
/// (`this`, `None` where the layer has no content of its own there) and the colour beneath it
/// (`under`, `None` where nothing is beneath). Every range multiplies in.
fn blend_if_weight(layer: &Layer, cx: &Ctx, this: Option<[f32; 4]>, under: Option<[f32; 4]>) -> f32 {
    use photocraft_color::ColorMode as M;
    let bi = &layer.blend_if;
    // 8-bit RGB documents fade split points over both ends (#14855); deeper documents and the
    // one-channel modes (not measured) keep the plain ramp.
    let levels = cx.depth == photocraft_color::SampleType::U8 && cx.mode == M::Rgb;
    let w = |r: photocraft_doc::BlendRange, v: f32| if levels { r.weight_8bit(v) } else { r.weight(v) };
    let mut k = 1.0;
    for (side, px) in [this, under].into_iter().enumerate() {
        let Some(p) = px else { continue };
        let v = |c: usize| blend_if_level(p[c]);
        match cx.mode {
            // Gray, then R, G, B.
            M::Rgb => {
                let gray = blend_if_gray(v(0), v(1), v(2));
                k *= w(bi.get(0)[side], gray);
                for c in 0..3 {
                    k *= w(bi.get(c + 1)[side], v(c));
                }
            }
            // One channel: the PSD spec marks the composite-gray entry irrelevant here, so the
            // channel's own entry carries the setting; both are honoured.
            _ => k *= w(bi.get(0)[side], v(0)) * w(bi.get(1)[side], v(0)),
        }
        if k <= 0.0 {
            return 0.0;
        }
    }
    k
}

/// A channel value on Blend If's 0..=255 scale. Photoshop compares Blend If at its 16-bit
/// precision (0..=32768): a cutoff at level `c` falls on the step `round(c · 32768 / 255)`, and a
/// value on that step is exactly level `c`, inside both a black point and a white point there
/// (#9521: RGB16 32895 is step 16448, level 128's, so it passes a hard black point at 128; read as
/// 127.996 it didn't). Every 8-bit level is on its own step, which also absorbs compositing's few
/// millionths of drift (a level-20 backdrop at partial alpha reads 19.999998). The GPU compositor
/// (`compose.wgsl` `blend_if_weight`) snaps alike.
fn blend_if_level(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    let v = x * 255.0;
    let level = v.round();
    if (x * 32768.0).round() == (level * 32768.0 / 255.0).round() { level } else { v }
}

/// Blend If's Gray from channel levels: Photoshop's (30 R + 59 G + 11 B) / 100, rounded half down
/// on 8-bit levels (#9522). Measured in Photoshop 2025: pure red passes a black point at 20 from
/// 66 (19.8) but not 65 (19.5), pure blue at 28 from 251 (27.61) but not 250 (27.5); (123, 126,
/// 151) is 128 (127.85) and (120, 129, 149) is 128 (128.5), where Rec. 601 luma gave 127.95 and
/// 128.59. Levels between whole ones (deeper documents) keep the unrounded weighting.
fn blend_if_gray(r: f32, g: f32, b: f32) -> f32 {
    let sum = 30.0 * r + 59.0 * g + 11.0 * b;
    if [r, g, b].iter().all(|c| c.fract() == 0.0) { ((sum + 49.0) / 100.0).floor() } else { sum / 100.0 }
}

/// Blend If groups inside one another whose own colour is still rendered separately. Each extra
/// level multiplies the work by the tree's depth, so the cost is polynomial, not exponential.
const MAX_BLEND_IF_GROUP_DEPTH: u32 = 2;

thread_local! {
    /// Blend If groups being rendered for their own colour on this thread.
    static BLEND_IF_GROUPS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Apply `layer`'s Blend If to a finished composite: `out` (the backdrop with the layer drawn)
/// is mixed back towards `before` (the backdrop without it) where the ranges hide the layer.
/// Mixing premultiplied colour by `k` equals compositing the layer at `k` × its alpha, since
/// every blend mode's source-over result is linear in the source alpha.
fn apply_blend_if_with<A: BufferAlloc>(layer: &Layer, before: &Buffer, out: &mut Buffer, cx: &Ctx, alloc: &A) -> Result<(), A::Error> {
    // "This Layer" is the layer's own colour. An adjustment layer (no content of its own) is
    // judged by its result at full strength, before Opacity and its mask mix it in, as Photoshop
    // does (#9542). Groups nested deeper than `MAX_BLEND_IF_GROUP_DEPTH` Blend Ifs are judged by
    // the composite: a group's own colour re-composites its children, which doubles the work at
    // every level of Blend If groups inside one another.
    let is_group = matches!(layer.content, LayerContent::Group(_));
    let nested = BLEND_IF_GROUPS.with(std::cell::Cell::get);
    let own = if let LayerContent::Adjustment(adj) = &layer.content {
        let mut result = alloc.clone(before)?;
        cx.apply_layer_adjustment(layer.id, adj, &mut result);
        Some(result)
    } else if is_group && nested >= MAX_BLEND_IF_GROUP_DEPTH {
        None
    } else {
        BLEND_IF_GROUPS.with(|d| d.set(nested + u32::from(is_group)));
        let own = render_content_with(layer, out.rect, cx, alloc);
        BLEND_IF_GROUPS.with(|d| d.set(nested));
        own?
    };
    blend_if_mix(layer, cx, own.as_ref(), before, out);
    Ok(())
}

/// Mix `out` (the backdrop with `layer` drawn) back towards `before` (the backdrop without it)
/// where `layer`'s Blend If ranges hide it. "This Layer" is the layer's own colour `own`, or the
/// composite `out` without one.
fn blend_if_mix(layer: &Layer, cx: &Ctx, own: Option<&Buffer>, before: &Buffer, out: &mut Buffer) {
    let bounded = adjustment_quantum(cx.depth).is_some();
    for (i, (p, b)) in out.px.iter_mut().zip(&before.px).enumerate() {
        let this = match own {
            Some(o) => Some(o.px[i]).filter(|q| q[3] > 0.0),
            None => Some(*p),
        };
        let under = Some(*b).filter(|q| q[3] > 0.0);
        let k = blend_if_weight(layer, cx, this, under);
        if k >= 1.0 {
            continue;
        }
        let a = b[3] + (p[3] - b[3]) * k;
        *p = if a > 0.0 {
            let mix = |c: usize| (b[c] * b[3] + (p[c] * p[3] - b[c] * b[3]) * k) / a;
            // Bounded depths hold 0..1; 32-bit keeps values past white, so a layer Blend If hides
            // wholly leaves such a backdrop as it was.
            let c = |c: usize| if bounded { mix(c).clamp(0.0, 1.0) } else { mix(c) };
            [c(0), c(1), c(2), a]
        } else {
            [0.0; 4]
        };
    }
}

/// Composite `layer` (plus its clipping group) onto `backdrop`, honouring its channel restrictions
/// and Blend If, and knocking out to `ko` when it has a knockout (see [`advanced`]).
pub(crate) fn composite_layer_with<A: BufferAlloc>(
    layer: &Layer,
    clipped: &[Layer],
    backdrop: &mut Buffer,
    cx: &Ctx,
    ko: Option<&Buffer>,
    scope: advanced::Scope,
    alloc: &A,
) -> Result<(), A::Error> {
    // Blend Clipped Layers as Group off: the base alone, then each clipped layer in its own mode.
    if advanced::clips_individually(layer, clipped) {
        advanced::composite_clipped_individually_with(layer, clipped, backdrop, cx, ko, scope, alloc)?;
        return Ok(());
    }
    let w = channel_weights(layer, cx.mode);
    let blend_if = blend_if_active(layer, cx.mode);
    let before = if w.is_some() || blend_if { Some(alloc.clone(backdrop)?) } else { None };
    match ko {
        Some(target) => advanced::knockout_with(layer, backdrop, target, false, cx, alloc, |b| composite_layer_any_with(layer, clipped, b, cx, scope, alloc))?,
        None => composite_layer_any_with(layer, clipped, backdrop, cx, scope, alloc)?,
    }
    if let Some(before) = &before {
        if let Some(w) = w {
            restore_channels(backdrop, before, w);
        }
        if blend_if {
            apply_blend_if_with(layer, before, backdrop, cx, alloc)?;
        }
    }
    Ok(())
}

fn composite_layer_any_with<A: BufferAlloc>(
    layer: &Layer,
    clipped: &[Layer],
    backdrop: &mut Buffer,
    cx: &Ctx,
    scope: advanced::Scope,
    alloc: &A,
) -> Result<(), A::Error> {
    if let LayerContent::Group(g) = &layer.content
        && let Some(ab) = &g.artboard
    {
        composite_artboard_with(layer, ab, clipped, backdrop, cx, scope, alloc)?;
        return Ok(());
    }
    composite_layer_plain_with(layer, clipped, backdrop, cx, scope, alloc)
}

/// An artboard: its background and the group, composited only inside the board (contents and
/// effects outside it are clipped away; the backdrop there is untouched).
fn composite_artboard_with<A: BufferAlloc>(
    layer: &Layer,
    ab: &photocraft_doc::Artboard,
    clipped: &[Layer],
    backdrop: &mut Buffer,
    cx: &Ctx,
    scope: advanced::Scope,
    alloc: &A,
) -> Result<(), A::Error> {
    let board = ab.rect.intersect(&backdrop.rect);
    if board.is_empty() {
        return Ok(());
    }
    let (bw, w) = (board.width() as usize, backdrop.rect.width() as usize);
    let row0 = |y: i32| (y - backdrop.rect.y0) as usize * w + (board.x0 - backdrop.rect.x0) as usize;
    let mut sub = alloc.filled(board, [0.0; 4])?;
    for y in board.y0..board.y1 {
        let o = row0(y);
        let so = (y - board.y0) as usize * bw;
        sub.px[so..so + bw].copy_from_slice(&backdrop.px[o..o + bw]);
    }
    if let Some(bg) = ab.background.rgba() {
        let background = alloc.filled(board, bg)?;
        blend_into(&mut sub, &background, BlendMode::Normal, 1.0);
    }
    composite_layer_plain_with(layer, clipped, &mut sub, cx, scope, alloc)?;
    for y in board.y0..board.y1 {
        let o = row0(y);
        let so = (y - board.y0) as usize * bw;
        backdrop.px[o..o + bw].copy_from_slice(&sub.px[so..so + bw]);
    }
    Ok(())
}

/// The surface `render_content` reads `layer`'s pixels from, when that is all it draws.
pub(crate) fn pixel_surface(layer: &Layer) -> Option<&Surface> {
    if matches!(layer.content, LayerContent::Group(_) | LayerContent::Fill(_) | LayerContent::Adjustment(_)) {
        return None;
    }
    layer.surface()
}

/// A pixel layer (nothing clipped to it) onto `backdrop`, read from its tiles a row at a time:
/// the same arithmetic as `render_content` + `blend_into_fill`, without a tile-sized copy of the
/// layer (a megabyte per 256² render tile).
pub(crate) fn composite_pixel_layer(layer: &Layer, surf: &Surface, backdrop: &mut Buffer, cx: &Ctx) {
    let rect = backdrop.rect;
    let w = rect.width() as usize;
    if w == 0 {
        return;
    }
    let mv = mask_vals(layer, rect, cx);
    let gamma = text_gamma(layer);
    let mut row = vec![[0.0f32; 4]; w];
    for (ry, dst) in backdrop.px.chunks_exact_mut(w).enumerate() {
        let y = rect.y0 + ry as i32;
        surf.read_rgba_into(Rect::new(rect.x0, y, rect.x1, y + 1), &mut row);
        if let Some(m) = mv.as_ref().and_then(|m| m.get(ry * w..(ry + 1) * w)) {
            for (p, k) in row.iter_mut().zip(m) {
                p[3] *= k;
            }
        }
        blend_span_fill(dst, &row, rect.x0, y, layer.blend, layer.opacity, layer.fill_opacity, gamma);
    }
    recycle_mask(mv);
}

#[cfg(test)]
pub(crate) fn composite_layer_plain(layer: &Layer, clipped: &[Layer], backdrop: &mut Buffer, cx: &Ctx, scope: advanced::Scope) {
    match composite_layer_plain_with(layer, clipped, backdrop, cx, scope, &InfallibleBufferAlloc) {
        Ok(()) => {}
        Err(never) => match never {},
    }
}

/// Composite ordinary content, including pass-through groups whose children affect the backdrop.
/// Clipping reconstructs the group's premultiplied contribution; F32 keeps signed and above-white
/// RGB while integer depths remain bounded. Alpha and transparent-black normalization stay bounded.
fn composite_layer_plain_with<A: BufferAlloc>(
    layer: &Layer,
    clipped: &[Layer],
    backdrop: &mut Buffer,
    cx: &Ctx,
    scope: advanced::Scope,
    alloc: &A,
) -> Result<(), A::Error> {
    let rect = backdrop.rect;
    // An ordinary zero-opacity raster cannot contribute, so native conversion must not
    // validate its hidden channels. Clipping bases, advanced blending, effects and Fill
    // retain their source coverage and existing special-blend behavior.
    if alloc.render_mode().is_some()
        && layer.opacity == 0.0
        && layer.blend == BlendMode::Normal
        && matches!(layer.content, LayerContent::Raster(_))
        && clipped.is_empty()
        && layer.advanced.is_default()
        && layer.frame.is_none()
        && !effects::has_effects(layer)
    {
        return Ok(());
    }
    // A TSL-off stroke base that is transparent here can still have visible clipped siblings;
    // keep the full clipping path for it instead of the stroke-bounds shortcut. Other bases keep
    // the usual skip (their clipped layers vanish with them).
    if (clipped.is_empty() || shapeless_stroke_bounds(layer).is_none()) && empty_in(layer, rect) {
        return Ok(());
    }
    let opacity = layer.opacity * layer.fill_opacity;

    // Pass-through groups composite their children straight into the backdrop. Below 100% fill
    // Photoshop renders the group isolated, like Normal (psd-tools passthrough_fill_*: an
    // adjustment inside no longer reaches the layers beneath), and so it does for a group that
    // is the base of a clipping group and holds an adjustment layer (psd-tools
    // passthrough_clipping_mask_adjustment: an Exposure inside leaves the layers beneath alone),
    // while such a group's blend modes still reach the backdrop (passthrough_clipping_mask_blendmode).
    // A group with Blend If renders isolated too: an adjustment inside it no longer changes the
    // layers beneath (#9554).
    let clip_base_adjusts = clipped.iter().any(|c| c.visible)
        && matches!(&layer.content, LayerContent::Group(g) if g.children.iter().any(|c| c.visible && matches!(c.content, LayerContent::Adjustment(_))));
    // A group with a visible filter layer among its own layers renders isolated too: the filter
    // reads the layers beneath it in the group past each tile, recomposited from the group's
    // transparent bottom (#11408). A filter layer deeper down is in a group of its own, which
    // renders isolated in turn.
    if let LayerContent::Group(g) = &layer.content
        && layer.frame.is_none()
        && layer.blend == BlendMode::PassThrough
        && layer.fill_opacity >= 1.0
        && !effects::has_effects(layer)
        && !clip_base_adjusts
        && !blend_if_active(layer, cx.mode)
        && !filter_layer::root_filter(&g.children)
    {
        let needs_mix = opacity < 1.0 || layer.mask.is_some() || layer.vector_mask.is_some();
        let has_clipped = clipped.iter().any(|c| c.visible);
        // Children can draw directly unless mixing or clipping needs the original backdrop.
        let before = if needs_mix || has_clipped { Some(alloc.clone(backdrop)?) } else { None };
        composite_stack_at_with(&g.children, backdrop, cx, scope.pass_through(), alloc)?;
        if needs_mix && let Some(before) = &before {
            let mv = mask_vals(layer, rect, cx);
            for (i, (p, a)) in backdrop.px.iter_mut().zip(&before.px).enumerate() {
                let k = opacity * mask_k(&mv, i);
                let b = *p;
                // Coverage mixes premultiplied colour; the stored buffer remains straight alpha.
                let wa = a[3] * (1.0 - k);
                let wb = b[3] * k;
                let alpha = wa + wb;
                *p = if alpha > 0.0 {
                    let c = |c: usize| (a[c] * wa + b[c] * wb) / alpha;
                    [c(0), c(1), c(2), alpha]
                } else {
                    [0.0; 4]
                };
            }
            recycle_mask(mv);
        }
        // A Frame's stroke over the frame's content, at the group's opacity.
        if let Some(stroke) = shape_split::frame_stroke_buffer_with(layer, rect, cx, alloc)? {
            blend_into(backdrop, &stroke, BlendMode::Normal, opacity);
        }
        // Layers clipped to a pass-through group sit atop the group's
        // isolated rendering; their effect (isolated result with vs. without
        // them, each placed over the original backdrop) is added to the
        // pass-through result. Exact when the children blend Normal, close
        // otherwise (matches psd-tools clipping-mask3/4/5).
        if has_clipped && let (Some(before), Some(iso)) = (before, super::ctx::isolated_haze_pass(layer.id, || render_content_with(layer, rect, cx, alloc))?) {
            let mut clipped_iso = alloc.clone(&iso)?;
            advanced::composite_clipped_with(clipped, &mut clipped_iso, cx, alloc)?;
            let mut without = alloc.clone(&before)?;
            blend_into(&mut without, &iso, BlendMode::Normal, opacity);
            let mut with = before;
            blend_into(&mut with, &clipped_iso, BlendMode::Normal, opacity);
            let hdr = cx.depth == photocraft_color::SampleType::F32;
            for ((p, w), wo) in backdrop.px.iter_mut().zip(&with.px).zip(&without.px) {
                let pa = p[3];
                let mut pm = [p[0] * pa, p[1] * pa, p[2] * pa, pa];
                for c in 0..3 {
                    pm[c] += w[c] * w[3] - wo[c] * wo[3];
                }
                pm[3] += w[3] - wo[3];
                let a = pm[3].clamp(0.0, 1.0);
                *p = if a > 0.0 {
                    let channel = |c: usize| {
                        let value = pm[c] / a;
                        if hdr { value } else { value.clamp(0.0, 1.0) }
                    };
                    [channel(0), channel(1), channel(2), a]
                } else {
                    [0.0; 4]
                };
            }
        }
        return Ok(());
    }

    // Adjustment layers transform the backdrop, then blend the result back in.
    if let LayerContent::Adjustment(adj) = &layer.content {
        let mv = mask_vals(layer, rect, cx);
        if mv.as_ref().is_some_and(|values| values.iter().all(|&value| opacity * value <= 0.0)) {
            recycle_mask(mv);
            return Ok(());
        }
        let mut adjusted = alloc.filled(rect, [0.0; 4])?;
        adjusted.px.copy_from_slice(&backdrop.px);
        cx.apply_layer_adjustment(layer.id, adj, &mut adjusted);
        return blend_adjusted_with(layer, clipped, adjusted, mv, backdrop, cx, alloc);
    }

    if effects::has_effects(layer) {
        // Layer / Vector Mask Hides Effects: the effects are built without that mask, which then
        // hides the finished layer and effects.
        let src = advanced::effects_source(layer);
        let hide = advanced::hiding_mask(layer, rect, cx);
        let before = if hide.is_some() { Some(alloc.clone(backdrop)?) } else { None };
        composite_layer_effects_with(&src, clipped, backdrop, cx, alloc, false)?;
        if let (Some(m), Some(b)) = (&hide, &before) {
            advanced::apply_hiding_mask(backdrop, b, m, effects_reach(layer));
        }
        recycle_mask(hide);
        return Ok(());
    }
    let split_fill = split_layer_fill(layer);
    if (split_fill || clipped.iter().any(|c| c.visible))
        && let Some((mut content, stroke, mask)) = split_parts_with(layer, rect, cx, alloc)?
    {
        advanced::composite_clipped_with(clipped, &mut content, cx, alloc)?;
        let fill = if split_fill { layer.fill_opacity } else { 1.0 };
        merge_shape_stroke(&mut content, &stroke, &mask, fill);
        if split_fill {
            // Fill has already faded the interior. At zero Fill, the remaining stroke uses the
            // layer's full blend equation even when Transparency Shapes Layer is off.
            blend_into(backdrop, &content, layer.blend, layer.opacity);
        } else {
            blend_layer_into(backdrop, &content, layer, cx, 1.0);
        }
        recycle_mask(mask);
        return Ok(());
    }
    // A projected source must go through the fallible profile-aware surface reader.
    if alloc.render_mode().is_none()
        && !matches!(layer.content, LayerContent::Group(_) | LayerContent::Fill(_) | LayerContent::Adjustment(_))
        && let Some(s) = layer.surface()
        && layer.blend == BlendMode::Normal
        && opacity >= 1.0
        && !clipped.iter().any(|c| c.visible)
        && layer.mask.is_none()
        && layer.vector_mask.is_none()
        && text_gamma(layer) == 1.0
        && !psblend::LAB_MIX.with(|l| l.get())
        && backdrop.px.iter().all(|p| p[3] <= 0.0)
    {
        s.read_rgba_into(rect, &mut backdrop.px);
        for p in &mut backdrop.px {
            if p[3] <= 0.0 {
                *p = [0.0; 4];
            } else if p[3] < 1.0 {
                *p = psblend::composite_normal_rgb([0.0; 4], *p, 1.0);
            }
        }
        return Ok(());
    }
    // The row-at-a-time fast path blends like `blend_into_fill`; Transparency Shapes Layer off
    // with one of the special eight needs `blend_layer_into`'s per-pixel mask split.
    if alloc.render_mode().is_none()
        && clipped.is_empty()
        && (layer.advanced.transparency_shapes || !psblend::fill_is_special(layer.blend))
        && let Some(surf) = pixel_surface(layer)
    {
        composite_pixel_layer(layer, surf, backdrop, cx);
        return Ok(());
    }
    let Some(mut content) = render_content_with(layer, rect, cx, alloc)? else { return Ok(()) };
    advanced::composite_clipped_with(clipped, &mut content, cx, alloc)?;
    blend_layer_into(backdrop, &content, layer, cx, text_gamma(layer));
    Ok(())
}
/// A layer with effects (and its clipping group) onto `backdrop`, or the isolated Inner Bevel
/// pass onto a transparent buffer for Create Layer.
pub(crate) fn composite_layer_effects_with<A: BufferAlloc>(
    layer: &Layer,
    clipped: &[Layer],
    backdrop: &mut Buffer,
    cx: &Ctx,
    alloc: &A,
    bake_inner_bevel: bool,
) -> Result<(), A::Error> {
    let rect = backdrop.rect;
    // Neighbourhoods are already captured by the full-region effect maps;
    // content and effect application only need the output rectangle.
    // A stroked shape's vector stroke stays above its clipped layers and interior effects.
    let (mut content, parts) = match split_parts_with(layer, rect, cx, alloc)? {
        Some((fill, stroke, mask)) => (fill, Some((stroke, mask))),
        None => {
            let Some(content) = render_content_with(layer, rect, cx, alloc)? else { return Ok(()) };
            (content, None)
        }
    };
    advanced::composite_clipped_with(clipped, &mut content, cx, alloc)?;
    let vstroke = parts.as_ref().map(|(s, m)| effects::VectorStroke { stroke: s, mask: m.as_deref() });
    let maps = effect_maps_with(layer, rect, cx, alloc)?;
    let frames = effects_frames(layer, cx.canvas);
    if bake_inner_bevel {
        effects::paint_inner_bevel_layer(layer, &content, backdrop, (&maps, vstroke), frames, cx.patterns);
    } else {
        effects::composite_with_effects_prepared_with(
            layer,
            &content,
            backdrop,
            (&maps, vstroke, adjustment_quantum(cx.depth), Some(cx.canvas)),
            frames,
            cx.patterns,
            alloc,
        )?;
    }
    if let Some((_, mask)) = parts {
        recycle_mask(mask);
    }
    Ok(())
}

/// The coverage-mixing gamma of a layer: the text blending gamma
/// ([`psblend::set_text_gamma`], Photoshop's default 1.45) for type layers, else 1.
pub fn text_gamma(layer: &Layer) -> f32 {
    if matches!(layer.content, LayerContent::Text(_)) { psblend::text_gamma() } else { 1.0 }
}

/// Unmasked shape fill, vector stroke and shared mask values.
type ShapeParts = (Buffer, Buffer, Option<Vec<f32>>);

/// Separate the stroke when the interior is hidden or Fill can scale its coverage directly.
/// Partial Fill in the special eight belongs inside their blend equations.
pub fn split_layer_fill(layer: &Layer) -> bool {
    layer.fill_opacity < 1.0
        && (layer.fill_opacity <= 0.0 || !psblend::fill_is_special(layer.blend))
        && matches!(&layer.content, LayerContent::Shape(s) if s.stroke.is_some())
}

fn merge_shape_stroke(content: &mut Buffer, stroke: &Buffer, mask: &Option<Vec<f32>>, fill: f32) {
    for (i, (p, s)) in content.px.iter_mut().zip(&stroke.px).enumerate() {
        p[3] *= fill;
        *p = psblend::composite(BlendMode::Normal, *p, *s, 1.0);
        p[3] *= mask_k(mask, i);
    }
}

/// A stroked shape layer's (fill, vector stroke, mask values) over `rect`; `None` for other
/// layers. Fill and stroke are unmasked: the mask applies to them together. Layer effects paint
/// the fill's interior effects beneath the vector stroke (psd-tools stroke-composite: a colour
/// overlay leaves the stroke, the stroke effect covers it).
fn split_parts_with<A: BufferAlloc>(layer: &Layer, rect: Rect, cx: &Ctx, alloc: &A) -> Result<Option<ShapeParts>, A::Error> {
    let LayerContent::Shape(sh) = &layer.content else { return Ok(None) };
    if sh.stroke.is_none() {
        return Ok(None);
    }
    if alloc.render_mode().is_some() {
        let mask = mask_vals(layer, rect, cx);
        let (fill, stroke) = cx.projected_shapes.split_with(layer.id, sh, rect, mask.as_deref(), cx, alloc)?;
        return Ok(Some((fill, stroke, mask)));
    }
    let Some((fs, ss)) = shape_split::split_for_render(sh, cx.canvas, rect, cx.depth, cx.patterns.source(), cx.patterns.space()) else {
        return Ok(None);
    };
    Ok(Some((surface_to_buffer_with(&fs, rect, alloc)?, surface_to_buffer_with(&ss, rect, alloc)?, mask_vals(layer, rect, cx))))
}

pub(crate) fn texture_ctx<'a>(layer: &Layer, region: Rect, cx: &Ctx<'a>) -> effects::TextureCtx<'a> {
    let sb = effects_frame(layer, cx.canvas);
    effects::TextureCtx { rect: region, patterns: cx.patterns.source(), anchor: layer.effects.reference.unwrap_or((f64::from(sb.x0), f64::from(sb.y0))) }
}

/// Composite `layer` onto `base` restricted to the base's alpha (clipping mask semantics),
/// honouring its channel restrictions and Blend If.
pub(crate) fn composite_atop_with<A: BufferAlloc>(layer: &Layer, base: &mut Buffer, cx: &Ctx, alloc: &A) -> Result<(), A::Error> {
    let w = channel_weights(layer, cx.mode);
    let blend_if = blend_if_active(layer, cx.mode);
    let before = if w.is_some() || blend_if { Some(alloc.clone(base)?) } else { None };
    composite_atop_any_with(layer, base, cx, alloc)?;
    if let Some(before) = &before {
        if let Some(w) = w {
            restore_channels(base, before, w);
        }
        if blend_if {
            apply_blend_if_with(layer, before, base, cx, alloc)?;
        }
    }
    Ok(())
}

/// Whether `layer`, clipped to a base, is a pass-through group whose children composite onto the
/// clipping group's content (the base and the layers clipped below it) instead of rendering
/// isolated: a group holding an adjustment layer, which isolated has nothing to adjust (#12612).
/// The isolating cases of an unclipped pass-through group (Fill below 100%, effects, Blend If, a
/// Frame) keep it isolated, and so does a visible filter layer among its own layers, which filters
/// only the group's layers beneath it (#11408).
pub fn clipped_group_passes_through(layer: &Layer, mode: photocraft_color::ColorMode) -> bool {
    fn holds_adjustment(children: &[Layer]) -> bool {
        children.iter().any(|c| {
            c.visible
                && match &c.content {
                    LayerContent::Adjustment(_) => true,
                    LayerContent::Group(g) => c.blend == BlendMode::PassThrough && !filter_layer::root_filter(&g.children) && holds_adjustment(&g.children),
                    _ => false,
                }
        })
    }
    matches!(&layer.content, LayerContent::Group(g) if g.artboard.is_none() && !filter_layer::root_filter(&g.children) && holds_adjustment(&g.children))
        && layer.frame.is_none()
        && layer.blend == BlendMode::PassThrough
        && layer.fill_opacity >= 1.0
        && !effects::has_effects(layer)
        && !blend_if_active(layer, mode)
}

fn composite_atop_any_with<A: BufferAlloc>(layer: &Layer, base: &mut Buffer, cx: &Ctx, alloc: &A) -> Result<(), A::Error> {
    let rect = base.rect;
    if let LayerContent::Group(g) = &layer.content
        && clipped_group_passes_through(layer, cx.mode)
    {
        // The children composite onto the base as if it were opaque, as a clipped pixel layer
        // blends below; the result is mixed back by the group's opacity and masks inside the
        // base's alpha. Its own alpha weighs in too, so a child's knockout leaves the base showing.
        let mut opaque = alloc.clone(base)?;
        for p in &mut opaque.px {
            p[3] = 1.0;
        }
        composite_stack_at_with(&g.children, &mut opaque, cx, advanced::Scope::ISOLATED, alloc)?;
        let mv = mask_vals(layer, rect, cx);
        for (i, (p, o)) in base.px.iter_mut().zip(&opaque.px).enumerate() {
            let k = layer.opacity * mask_k(&mv, i) * o[3].clamp(0.0, 1.0);
            if p[3] <= 0.0 || k <= 0.0 {
                continue;
            }
            // `p·(1−k) + o·k`, as `blend_back` mixes, so a huge 32-bit base keeps a small result.
            let j = 1.0 - k;
            for c in 0..3 {
                p[c] = p[c] * j + o[c] * k;
            }
        }
        recycle_mask(mv);
        return Ok(());
    }
    if let LayerContent::Adjustment(adj) = &layer.content {
        let mut adjusted = alloc.clone(base)?;
        cx.apply_layer_adjustment(layer.id, adj, &mut adjusted);
        let mv = mask_vals(layer, rect, cx);
        for (i, p) in base.px.iter_mut().enumerate() {
            let k = layer.opacity * layer.fill_opacity * mask_k(&mv, i);
            let a = adjusted.px[i];
            if layer.blend == BlendMode::Dissolve {
                let x = rect.x0 + (i % rect.width() as usize) as i32;
                let y = rect.y0 + (i / rect.width() as usize) as i32;
                if dissolve_noise(x, y) < k {
                    *p = [a[0], a[1], a[2], p[3]];
                }
                continue;
            }
            let bl = blend::blend_rgb(layer.blend, [p[0], p[1], p[2]], [a[0], a[1], a[2]]);
            for c in 0..3 {
                p[c] += (bl[c] - p[c]) * k;
            }
        }
        recycle_mask(mv);
        return Ok(());
    }
    if effects::has_effects(layer) {
        // Effects of a clipped layer are clipped to the base too: render
        // them over the base (treated as opaque) and keep the base's alpha.
        // The full-region effect maps already capture their neighbourhoods.
        // A mask that hides the effects applies to the finished result instead.
        let hide = advanced::hiding_mask(layer, rect, cx);
        let reach = effects_reach(layer);
        let src = advanced::effects_source(layer);
        let layer = src.as_ref();
        let (content, parts) = match split_parts_with(layer, rect, cx, alloc)? {
            Some((fill, stroke, mask)) => (fill, Some((stroke, mask))),
            None => {
                let Some(content) = render_content_with(layer, rect, cx, alloc)? else {
                    recycle_mask(hide);
                    return Ok(());
                };
                (content, None)
            }
        };
        let vstroke = parts.as_ref().map(|(s, m)| effects::VectorStroke { stroke: s, mask: m.as_deref() });
        let mut opaque = alloc.clone(base)?;
        for p in &mut opaque.px {
            p[3] = 1.0;
        }
        let maps = effect_maps_with(layer, rect, cx, alloc)?;
        effects::composite_with_effects_prepared_with(
            layer,
            &content,
            &mut opaque,
            (&maps, vstroke, adjustment_quantum(cx.depth), Some(cx.canvas)),
            effects_frames(layer, cx.canvas),
            cx.patterns,
            alloc,
        )?;
        if let Some((_, mask)) = parts {
            recycle_mask(mask);
        }
        if let Some(m) = &hide {
            let mut plain = alloc.clone(base)?;
            for p in &mut plain.px {
                p[3] = 1.0;
            }
            advanced::apply_hiding_mask(&mut opaque, &plain, m, reach);
        }
        recycle_mask(hide);
        for (p, o) in base.px.iter_mut().zip(&opaque.px) {
            if p[3] > 0.0 {
                *p = [o[0], o[1], o[2], p[3]];
            }
        }
        return Ok(());
    }
    // Transparency Shapes Layer off in one of the special eight takes the layer's own
    // transparency inside the blend, as Fill, and covers with Opacity × masks only, as
    // `blend_layer_into` does for an unclipped layer (#24130). A stroked shape whose Fill can
    // scale its coverage directly keeps the split path, where the stroke blends at the layer's
    // full equation. Otherwise Fill stays apart from Opacity so the special eight blend it as
    // they do unclipped (#15696).
    let (content, opacity, fill, shapeless, mv) = if split_layer_fill(layer)
        && let Some((mut content, stroke, mask)) = split_parts_with(layer, rect, cx, alloc)?
    {
        merge_shape_stroke(&mut content, &stroke, &mask, layer.fill_opacity);
        recycle_mask(mask);
        (content, layer.opacity, 1.0, false, None)
    } else {
        let Some(content) = render_content_with(layer, rect, cx, alloc)? else { return Ok(()) };
        let fill = layer.fill_opacity.clamp(0.0, 1.0);
        if !layer.advanced.transparency_shapes && psblend::fill_is_special(layer.blend) {
            (content, layer.opacity, fill, true, mask_vals(layer, rect, cx))
        } else {
            (content, layer.opacity, fill, false, None)
        }
    };
    let gamma = text_gamma(layer);
    for (i, p) in base.px.iter_mut().enumerate() {
        let alpha = p[3];
        if alpha <= 0.0 {
            continue;
        }
        let s = content.px[i];
        if layer.blend == BlendMode::Dissolve {
            // Clipping preserves the opaque base's alpha. Dissolve still selects source
            // pixels by spatial coverage instead of continuously mixing the colours (#3052).
            let x = rect.x0 + (i as i32 % rect.width() as i32);
            let y = rect.y0 + (i as i32 / rect.width() as i32);
            if dissolve_noise(x, y) < s[3] * opacity * fill {
                *p = [s[0], s[1], s[2], alpha];
            }
            continue;
        }
        if shapeless {
            // `content` carries alpha × masks; split them again, as `blend_layer_into` does:
            // the masks carry the coverage, the layer's own alpha blends as Fill.
            if s[3] <= 0.0 {
                continue;
            }
            let m = mv.as_ref().map_or(1.0, |v| v.get(i).copied().unwrap_or(1.0));
            let cover = m.max(s[3]);
            let own = (s[3] / cover).clamp(0.0, 1.0);
            let r = psblend::composite_fill(layer.blend, [p[0], p[1], p[2], 1.0], [s[0], s[1], s[2], cover], opacity, fill * own, gamma);
            *p = [r[0], r[1], r[2], alpha];
        } else {
            // Blend as if the base were opaque, then keep the base's alpha. Fill stays apart from
            // Opacity so the special eight blend it as they do unclipped (#15696).
            let r = blend::composite_fill(layer.blend, [p[0], p[1], p[2], 1.0], s, opacity, fill, gamma);
            *p = [r[0], r[1], r[2], alpha];
        }
    }
    recycle_mask(mv);
    Ok(())
}

/// Blend an isolated layer buffer into the backdrop.
pub(crate) fn blend_into(backdrop: &mut Buffer, src: &Buffer, mode: BlendMode, opacity: f32) {
    blend_into_g(backdrop, src, mode, opacity, 1.0);
}

/// `layer`'s masked content `src` blended into the backdrop with its own mode, Opacity and Fill
/// ([`blend_into_fill`]). With Transparency Shapes Layer off, the special eight
/// ([`psblend::fill_is_special`]) take the layer's own transparency (its content's alpha, not its
/// masks) inside the blend, as Fill: Photoshop composites a pixel of alpha `a` at Fill `f` as
/// an opaque one at Fill `a × f`, covering the backdrop with Opacity × masks only. Other modes
/// look the same either way (#5692).
fn blend_layer_into(backdrop: &mut Buffer, src: &Buffer, layer: &Layer, cx: &Ctx, gamma: f32) {
    let (mode, opacity, fill) = (layer.blend, layer.opacity, layer.fill_opacity);
    if layer.advanced.transparency_shapes || !psblend::fill_is_special(mode) {
        return blend_into_fill(backdrop, src, mode, opacity, fill, gamma);
    }
    let mv = mask_vals(layer, backdrop.rect, cx);
    let fill = fill.clamp(0.0, 1.0);
    for (i, (b, s)) in backdrop.px.iter_mut().zip(&src.px).enumerate() {
        // `src` carries alpha × masks; split them again. A Frame's stroke lies over its masked
        // content, so alpha can be more than the masks let through: it covers there, as with the
        // option on, instead of vanishing where the mask is 0 (#15600).
        let m = mv.as_ref().map_or(1.0, |v| v.get(i).copied().unwrap_or(1.0));
        if s[3] <= 0.0 {
            continue;
        }
        let cover = m.max(s[3]);
        let alpha = (s[3] / cover).clamp(0.0, 1.0);
        *b = psblend::composite_fill(mode, *b, [s[0], s[1], s[2], cover], opacity, fill * alpha, gamma);
    }
    recycle_mask(mv);
}

/// [`blend_into_g`] for a layer's own `opacity` and `fill`: Fill is part of the blend for
/// Photoshop's special eight ([`psblend::composite_fill`]), plain coverage otherwise.
pub(crate) fn blend_into_fill(backdrop: &mut Buffer, src: &Buffer, mode: BlendMode, opacity: f32, fill: f32, gamma: f32) {
    for_rows(backdrop, src, |dst, s, x0, y| blend_span_fill(dst, s, x0, y, mode, opacity, fill, gamma));
}

/// [`blend_into`] mixing coverage in a `gamma` space (type layers).
pub(crate) fn blend_into_g(backdrop: &mut Buffer, src: &Buffer, mode: BlendMode, opacity: f32, gamma: f32) {
    for_rows(backdrop, src, |dst, s, x0, y| blend_span_g(dst, s, x0, y, mode, opacity, gamma));
}

/// Runs `f(backdrop row, src row, x0, y)` over the rows of two buffers covering the same rect.
fn for_rows(backdrop: &mut Buffer, src: &Buffer, mut f: impl FnMut(&mut [[f32; 4]], &[[f32; 4]], i32, i32)) {
    let rect = backdrop.rect;
    let w = (rect.width() as usize).max(1);
    for (ry, (dst, s)) in backdrop.px.chunks_mut(w).zip(src.px.chunks(w)).enumerate() {
        f(dst, s, rect.x0, rect.y0 + ry as i32);
    }
}

/// [`blend_into_fill`] of one row: `dst` and `src` start at pixel (`x0`, `y`).
#[allow(clippy::too_many_arguments)]
fn blend_span_fill(dst: &mut [[f32; 4]], src: &[[f32; 4]], x0: i32, y: i32, mode: BlendMode, opacity: f32, fill: f32, gamma: f32) {
    if fill >= 1.0 || !psblend::fill_is_special(mode) {
        return blend_span_g(dst, src, x0, y, mode, opacity * fill, gamma);
    }
    for (b, s) in dst.iter_mut().zip(src) {
        if s[3] > 0.0 {
            *b = psblend::composite_fill(mode, *b, *s, opacity, fill, gamma);
        }
    }
}

/// [`blend_into_g`] of one row: `dst` and `src` start at pixel (`x0`, `y`).
fn blend_span_g(dst: &mut [[f32; 4]], src: &[[f32; 4]], x0: i32, y: i32, mode: BlendMode, opacity: f32, gamma: f32) {
    // The blend space is constant in this loop. Some TLS implementations synchronise even a
    // boolean read, so select the common Normal kernel once instead of once per pixel.
    if mode == BlendMode::Normal && gamma == 1.0 && !psblend::LAB_MIX.with(|l| l.get()) {
        return psblend::composite_normal_rgb_span(dst, src, opacity);
    }
    for (x, (b, s)) in (x0..).zip(dst.iter_mut().zip(src)) {
        let mut s = *s;
        if s[3] <= 0.0 {
            continue;
        }
        if mode == BlendMode::Dissolve {
            s[3] = if dissolve_noise(x, y) < s[3] * opacity { 1.0 } else { 0.0 };
            *b = blend::composite(BlendMode::Normal, *b, s, 1.0);
            continue;
        }
        *b = blend::composite_gamma(mode, *b, s, opacity, gamma);
    }
}

#[cfg(test)]
#[path = "blend_if_split_fade_tests.rs"]
mod blend_if_split_fade_tests;

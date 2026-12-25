//! CPU reference renderer for layer effects (layer styles).
//!
//! Render order, bottom to top (Photoshop's layer-style stack read upwards):
//! drop shadows, outer glows, outer bevel, then the layer itself (content at
//! fill opacity) with pattern/gradient/colour overlays, satin, inner glows,
//! inner shadows, strokes and the inner bevel on top. Exterior effects blend
//! straight into the backdrop with their own modes; the layer blends with its
//! mode and the interior effects paint over the result, or blend with it as a
//! group (Blend Interior Effects as Group, [`premerges_layer`]). Emboss and pillow emboss then
//! shade the composited result (inside and outside halves). Layer opacity
//! applies to the whole stack; fill opacity only to the layer's own pixels.
//!
//! Interior effects are painted relative to the layer's shape and then take the shape's alpha
//! (an overlay recolours a half-transparent edge without adding coverage). The outside parts
//! of strokes blend onto the backdrop with their own modes, an upper stroke covering the
//! lower ones. Drop shadows are knocked out through see-through fill, and beneath the whole shape
//! when the layer's mode lets what's under it show through (see [`shadow_see_through`]).
//!
//! Shapes come from the layer's alpha (after its mask). A stroke's outer edge, and precise glows /
//! chiselled bevels, use an exact Euclidean transform: a 5 × 5 chamfer's level sets are polygons,
//! which a wide stroke shows as flat facets (#3646). Inside stroke edges and spread / choke keep the
//! cheaper chamfer. Soft falloffs are two box blurs (a tent).

use photocraft_color::blend::BlendMode;
use photocraft_doc::Pattern;
use photocraft_doc::{
    Bevel, BevelStyle, BevelTechnique, Contour, Effect, FxPaint, GlobalLight, Glow, GlowSource, GlowTechnique, Gradient, GradientStyle, Layer, Shadow,
    StrokePosition,
};
use photocraft_geom::Rect;

use crate::pattern::{PREPARED_PATTERN_BYTES, Placement, PreparedPatterns};
use crate::{Buffer, psblend};

mod bevel;
mod blur;
mod composite;
mod distance;
mod paint;

pub use bevel::{BEVEL_H_EPS, BevelGeom, BevelPaint, TextureCtx, bevel_chisel_h, bevel_geom, satin_distance};
#[cfg(test)]
use bevel::{bevel_maps, satin_map};
#[cfg(test)]
use blur::{blur, box_line, dilate, tent, tent_direct};
pub use blur::{size_one_kernel, tent_kernel};
pub(crate) use composite::stroke_shape_bounds;
pub(crate) use composite::{VectorStroke, build_maps_prepared, composite_with_effects_prepared_with, map_count, stroke_frame_from_bounds};
pub use composite::{
    build_maps, build_maps_with_stroke_frame, composite_with_effects, estimates_edge, fill_in_blend, groups_interior, outline_share, premerges_layer,
    shadow_see_through, stroke_under_interior, stroke_widths,
};
pub use distance::{FieldKind, STROKE_CHAMFER_MAX, bevel_distance_fields, distance_field, stroke_outside_exact};
#[cfg(test)]
use distance::{
    SharpEdges, THREADS, bevel_dist_inside, bevel_dist_outside, chamfer_nearest, dist_inside, dist_outside, edge_offset, edt, edt_nearest, par_units,
    sharp_edges,
};
use paint::dissolves;
pub use paint::{
    GradientMapping, aa_shift, anti_aliased_contour, bevel_contour_lut, glow_gradient_gain, glow_lut, glow_paint_lut, gradient_t, gradient_units, hash_noise,
    inner_glow_pixel_area, measured_glow_jitter, overlay_gradient_t, precise_outer_glow_alpha_distance_scale, ranged_lut, sample_gradient, satin_aa_shift,
    satin_lut, spread_split,
};
pub use paint::{PRECISE_INNER_GLOW_ALPHA_OFFSET, PRECISE_INNER_GLOW_PATCH_LIMIT, PRECISE_INNER_GLOW_PATCH_SLACK, precise_inner_glow_uses_alpha};
#[cfg(test)]
use paint::{glow_map, lut_at, noise, offset, outer_glow_noise, shadow_map};

/// `true` if the layer has at least one enabled effect and the master switch is on.
pub fn has_effects(layer: &Layer) -> bool {
    layer.effects.enabled && layer.effects.items.iter().any(Effect::enabled)
}

/// Whether an enabled effect is laid out over the layer's frame ([`crate::effects_frame`]), so
/// growing or shrinking the layer repaints it everywhere, not only where its pixels changed: a
/// Gradient Overlay, a gradient stroke (its frame is the shape's extent, or with Align with Layer
/// off the layer's effects frame), and patterns linked with the layer without an effects reference point (overlays, pattern strokes and glows, and bevel
/// textures tile from the frame's top-left).
pub fn spans_frame(layer: &Layer) -> bool {
    let unanchored = layer.effects.reference.is_none();
    let pattern = |p: &FxPaint| unanchored && matches!(p, FxPaint::Pattern { .. });
    has_effects(layer)
        && layer.effects.items.iter().filter(|e| e.enabled()).any(|e| match e {
            Effect::GradientOverlay { .. } => true,
            Effect::PatternOverlay { link, .. } => *link && unanchored,
            Effect::Stroke(s) => matches!(s.paint, FxPaint::Gradient(_)) || (s.fill.link && pattern(&s.paint)),
            Effect::OuterGlow(g) | Effect::InnerGlow(g) => pattern(&g.paint),
            Effect::BevelEmboss(b) => unanchored && b.texture.as_ref().is_some_and(|t| t.link),
            _ => false,
        })
}

/// Pixels an effect stack can reach beyond the layer's shape.
pub fn margin(layer: &Layer) -> i32 {
    map_margin(layer, true)
}

/// Padding for the compositor's maps that still share the layer shape's origin.
pub fn local_margin(layer: &Layer) -> i32 {
    map_margin(layer, false)
}

fn map_margin(layer: &Layer, include_distant: bool) -> i32 {
    let mut m = 0.0f32;
    for e in layer.effects.items.iter().filter(|e| e.enabled()) {
        let r = match e {
            Effect::DropShadow(s) if !include_distant && distant_drop_shadow(s) => 0.0,
            Effect::DropShadow(s) | Effect::InnerShadow(s) => s.distance + s.size,
            Effect::OuterGlow(g) | Effect::InnerGlow(g) => g.size,
            Effect::Stroke(s) => s.size,
            Effect::Satin(s) => satin_distance(s) + s.size,
            Effect::BevelEmboss(b) => b.size + b.soften,
            _ => 0.0,
        };
        if r.is_finite() {
            m = m.max(r);
        }
    }
    // Bounded so malformed values can't request huge buffers; effects that
    // reach further are clipped at this distance.
    m.clamp(0.0, MAX_REACH).ceil() as i32 + 2
}

/// Maximum padding (px) for local effect maps and kernels.
pub const MAX_REACH: f32 = 512.0;

/// Large Drop Shadows keep the whole-pixel translation outside their filter window.
pub fn distant_drop_shadow(shadow: &Shadow) -> bool {
    let distance = shadow.distance.abs();
    // Larger imported values can still use the normal bounded path if the projected offset is
    // unrepresentable. Keep the signed translation and its inverse representable.
    distance > MAX_REACH && distance < i32::MAX as f32
}

/// Whether `layer`'s `shadow` is cast from a shape of its own, translated to it, instead of the
/// shape the layer's other effects share: a distant one, and any of a solid colour fill, which goes
/// on past the canvas for its shadows alone ([`crate::extents::casts_from_past_canvas`]).
pub fn displaced_drop_shadow(layer: &Layer, shadow: &Shadow) -> bool {
    distant_drop_shadow(shadow) || (shadow.distance.abs() <= MAX_REACH && crate::extents::casts_from_past_canvas(layer))
}

/// Bounds of what a displaced `shadow` of `layer` is cast from.
pub fn drop_shadow_source_bounds(layer: &Layer, shadow: &Shadow, canvas: Rect) -> Rect {
    let bounds = crate::effect_source_bounds(layer, canvas);
    if crate::extents::casts_from_past_canvas(layer) {
        // As far past the canvas as a shadow on it can come from.
        bounds.inflate((shadow.distance.abs().ceil() as i32).saturating_add(drop_shadow_halo(shadow)))
    } else {
        bounds
    }
}

fn distant_shadow_size(shadow: &Shadow) -> f32 {
    shadow.size.clamp(0.0, MAX_REACH).max(0.0)
}

/// Filter, spread and subpixel padding for a translated Drop Shadow.
pub fn drop_shadow_halo(shadow: &Shadow) -> i32 {
    distant_shadow_size(shadow).ceil() as i32 + 2
}

/// The translated map uses the same bounded filter support on CPU and GPU.
/// Its displacement is independent of that support.
pub fn bounded_distant_shadow(shadow: &Shadow) -> std::borrow::Cow<'_, Shadow> {
    let size = distant_shadow_size(shadow);
    let spread = shadow.spread.clamp(0.0, 1.0).max(0.0);
    if size == shadow.size && spread == shadow.spread {
        std::borrow::Cow::Borrowed(shadow)
    } else {
        std::borrow::Cow::Owned(Shadow { size, spread, ..shadow.clone() })
    }
}

/// Whole-pixel shadow placement shared by both compositors. Each map is filtered in place
/// after its input rectangle is translated back to the layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DropShadowOffset {
    x: i32,
    y: i32,
}

impl DropShadowOffset {
    pub fn new(shadow: &Shadow, light: &GlobalLight) -> Option<Self> {
        let angle = if shadow.use_global_light { light.angle } else { shadow.angle };
        if !angle.is_finite() {
            return None;
        }
        let (x, y) = paint::offset(angle, shadow.distance);
        Some(Self { x: x as i32, y: y as i32 })
    }

    pub fn source(self, destination: Rect) -> Rect {
        destination.translate(self.x.saturating_neg(), self.y.saturating_neg())
    }

    pub fn destination(self, source: Rect) -> Rect {
        source.translate(self.x, self.y)
    }

    /// Output footprint, including the existing filter reach but no space between it and the source.
    pub fn footprint(self, shadow: &Shadow, source: Rect) -> Rect {
        let placed = self.destination(source);
        if placed.is_empty() {
            return Rect::EMPTY;
        }
        let addressable = self.destination(Rect::new(i32::MIN, i32::MIN, i32::MAX, i32::MAX));
        placed.inflate(drop_shadow_halo(shadow)).intersect(&addressable)
    }
}

/// Largest reach for queries without a light angle, such as finding off-canvas children of a
/// group casting a shadow. This is a bounds query, never padding for an effect-map allocation.
pub fn bounds_margin(layer: &Layer) -> i32 {
    layer.effects.items.iter().filter(|e| e.enabled()).fold(margin(layer), |reach, e| match e {
        Effect::DropShadow(s) if distant_drop_shadow(s) => reach.max((s.distance.abs().ceil() as i32).saturating_add(drop_shadow_halo(s))),
        _ => reach,
    })
}

/// Conservative output bounds for culling and damage. If global light is unavailable, allow the
/// full range of angles. The actual displaced map uses the resolved angle and its own rectangle.
pub fn output_bounds(layer: &Layer, source: Rect) -> Rect {
    output_bounds_with_light(layer, source, None)
}

pub(crate) fn output_bounds_with_light(layer: &Layer, source: Rect, light: Option<&GlobalLight>) -> Rect {
    if source.is_empty() || !has_effects(layer) {
        return source;
    }
    layer.effects.items.iter().filter(|e| e.enabled()).fold(source.inflate(local_margin(layer)), |bounds, e| match e {
        Effect::DropShadow(s) if distant_drop_shadow(s) => bounds.union(&if s.use_global_light && light.is_none() {
            source.inflate((s.distance.abs().ceil() as i32).saturating_add(drop_shadow_halo(s)))
        } else {
            DropShadowOffset::new(s, light.unwrap_or(&GlobalLight::default())).map_or(Rect::EMPTY, |offset| offset.footprint(s, source))
        }),
        _ => bounds,
    })
}

/// A styled group can sample both a child's normal content and a distant shadow. Build local
/// maps of such groups over the requested window even when their source bounds span the gap.
pub fn distant_shadow_in_children(layer: &Layer) -> bool {
    layer.children().is_some_and(|children| {
        children.iter().filter(|c| c.visible).any(|c| {
            has_effects(c) && c.effects.items.iter().any(|e| e.enabled() && matches!(e, Effect::DropShadow(s) if distant_drop_shadow(s)))
                || distant_shadow_in_children(c)
        })
    })
}

/// Whether every enabled effect's maps are local: each map pixel depends only on the shape
/// within [`margin`] of it (shifts, chamfer distances compared with a size, tent blurs), so
/// maps built over a part of the layer's region padded by twice the margin equal the
/// whole-region maps over that part (#1909). Not local: gradient strokes (laid out over the whole
/// shape's extent), Precise glows and chiselled bevels (exact Euclidean distances, whose f32
/// arithmetic depends on where the region starts) and noise (it speckles any coverage above
/// zero, so it would pick up the blur's float noise, which depends on where the region starts).
/// Dissolve is not local for the same reason: it turns any coverage above zero into a chance of
/// a full pixel.
pub(crate) fn maps_are_local(layer: &Layer) -> bool {
    layer.effects.items.iter().filter(|e| e.enabled()).all(|e| {
        !dissolves(e)
            && match e {
                Effect::Stroke(s) => !matches!(s.paint, FxPaint::Gradient(_)),
                Effect::DropShadow(s) | Effect::InnerShadow(s) => s.noise <= 0.0,
                Effect::OuterGlow(g) | Effect::InnerGlow(g) => g.technique != GlowTechnique::Precise && g.noise <= 0.0,
                Effect::BevelEmboss(b) => b.technique == BevelTechnique::Smooth,
                _ => true,
            }
    })
}

/// A single-channel map over a rectangle.
#[derive(Clone)]
struct Map {
    w: usize,
    h: usize,
    v: Vec<f32>,
}

impl Map {
    fn new(w: usize, h: usize, fill: f32) -> Self {
        Map { w, h, v: vec![fill; w * h] }
    }
    fn get(&self, x: i64, y: i64) -> f32 {
        if x < 0 || y < 0 || x >= self.w as i64 || y >= self.h as i64 { 0.0 } else { self.v[y as usize * self.w + x as usize] }
    }
    /// Shifted copy (bilinear), outside reads `outside`.
    fn shifted(&self, dx: f32, dy: f32, outside: f32) -> Map {
        let mut out = Map::new(self.w, self.h, 0.0);
        // A hostile distance (±1e30, inf, NaN) would overflow the i64 offsets below; no shift beyond
        // 2^30 px can land inside a map, so clamp (non-finite shifts read as none).
        let reach = |d: f32| if d.is_finite() { d.clamp(-1.0e9, 1.0e9) } else { 0.0 };
        let (dx, dy) = (reach(dx), reach(dy));
        let (fx, fy) = (dx.floor(), dy.floor());
        let (ax, ay) = (dx - fx, dy - fy);
        let s = |x: i64, y: i64| if x < 0 || y < 0 || x >= self.w as i64 || y >= self.h as i64 { outside } else { self.v[y as usize * self.w + x as usize] };
        for y in 0..self.h as i64 {
            for x in 0..self.w as i64 {
                let (sx, sy) = (x - fx as i64, y - fy as i64);
                let v00 = s(sx, sy);
                let v10 = s(sx - 1, sy);
                let v01 = s(sx, sy - 1);
                let v11 = s(sx - 1, sy - 1);
                let top = v00 * (1.0 - ax) + v10 * ax;
                let bot = v01 * (1.0 - ax) + v11 * ax;
                out.v[y as usize * self.w + x as usize] = top * (1.0 - ay) + bot * ay;
            }
        }
        out
    }
    fn map(mut self, f: impl Fn(f32) -> f32) -> Self {
        for v in &mut self.v {
            *v = f(*v);
        }
        self
    }
}

/// Small, renderer-derived shape fingerprints, retained with the existing effect maps.
/// Absolute 32-pixel blocks keep comparison independent of the map's padded region.
#[derive(Clone)]
pub struct GradientShape {
    pub bounds: Rect,
    blocks: Vec<((i32, i32), u64)>,
}

impl GradientShape {
    fn new(shape: &Map, rect: Rect) -> Self {
        use std::hash::Hasher;
        let block = 32;
        let (bx, by) = (rect.x0.div_euclid(block), rect.y0.div_euclid(block));
        let width = if rect.is_empty() { 0 } else { (rect.x1 - 1).div_euclid(block) - bx + 1 };
        let height = if rect.is_empty() { 0 } else { (rect.y1 - 1).div_euclid(block) - by + 1 };
        let mut hashes = vec![std::collections::hash_map::DefaultHasher::new(); (width * height) as usize];
        let mut occupied = vec![false; hashes.len()];
        let mut bounds = Rect::EMPTY;
        for y in 0..shape.h {
            for x in 0..shape.w {
                let value = shape.v[y * shape.w + x];
                let (x, y) = (rect.x0 + x as i32, rect.y0 + y as i32);
                if value > distance::INSIDE_EPS {
                    bounds = bounds.union(&Rect::new(x, y, x + 1, y + 1));
                }
                if value != 0.0 {
                    let (cx, cy) = (x.div_euclid(block), y.div_euclid(block));
                    let index = ((cy - by) * width + cx - bx) as usize;
                    let offset = y.rem_euclid(block) * block + x.rem_euclid(block);
                    hashes[index].write_u64(((offset as u64) << 32) | u64::from(value.to_bits()));
                    occupied[index] = true;
                }
            }
        }
        let blocks =
            hashes.iter().enumerate().filter(|(i, _)| occupied[*i]).map(|(i, h)| (((by + i as i32 / width), (bx + i as i32 % width)), h.finish())).collect();
        Self { bounds, blocks }
    }

    /// Blocks whose actual rendered coverage changed, including non-local mask fallback or
    /// feather-rounding changes. No mask-locality assumption or second pixel scan is needed.
    pub fn changed_bounds(&self, current: &Self) -> Rect {
        let mut before = self.blocks.iter().peekable();
        let mut after = current.blocks.iter().peekable();
        let mut changed = Rect::EMPTY;
        while before.peek().is_some() || after.peek().is_some() {
            let entry = match (before.peek(), after.peek()) {
                (Some(a), Some(b)) if a.0 == b.0 => {
                    let entry = (a.1 != b.1).then_some(a.0);
                    before.next();
                    after.next();
                    entry
                }
                (Some(a), Some(b)) if a.0 < b.0 => before.next().map(|a| a.0),
                (Some(_), Some(_)) => after.next().map(|a| a.0),
                (Some(_), None) => before.next().map(|a| a.0),
                (None, Some(_)) => after.next().map(|a| a.0),
                (None, None) => None,
            };
            if let Some((y, x)) = entry {
                changed = changed.union(&Rect::new(x * 32, y * 32, x * 32 + 32, y * 32 + 32));
            }
        }
        changed
    }
}

/// Exact Stroke frames and compact coverage metadata from one renderer map build.
#[derive(Clone)]
pub struct GradientStrokeLayout {
    pub shape: GradientShape,
    /// Per gradient stroke ([`FxMaps::stroke_frame`]); `None` spans the layer's effects frame.
    pub frames: Vec<Option<Rect>>,
}

/// Effect maps derived from a layer's shape (its alpha), computed once over the layer's whole
/// region and cropped per render tile. They depend only on the shape, the effect settings and the
/// global light, never on the backdrop, so they can be cached across tiles and edits.
///
/// The arrays sit behind one `Arc` beside the rectangle they cover, so maps that a whole-pixel
/// move leaves unchanged are placed at the new origin without copying them ([`FxMaps::rebased`]).
pub struct FxMaps {
    rect: Rect,
    arrays: std::sync::Arc<FxArrays>,
    /// Per enabled effect index, in destination coordinates. These are local to this render.
    distant_shadows: Vec<(usize, Rect, Map)>,
}

/// The arrays of [`FxMaps`], all over its `rect` (row-major).
pub struct FxArrays {
    shape: Map,
    /// Per enabled effect (in `items` order): the maps it paints through.
    per: Vec<Vec<Map>>,
    bevel_paint: Vec<BevelPaint>,
    din: Option<Vec<f32>>,
    /// Stroke outside distance below [`STROKE_CHAMFER_MAX`]: the fitted 5 × 5 chamfer.
    dout: Option<Vec<f32>>,
    /// Stroke outside distance at or above [`STROKE_CHAMFER_MAX`]: the exact Euclidean transform.
    dout_exact: Option<Vec<f32>>,
    /// Shape layers: chamfer distance outside the vector outline (from local coverage).
    vdout: Option<Vec<f32>>,
    /// Shape layers: exact Euclidean distance outside the vector outline (from local coverage).
    vdout_exact: Option<Vec<f32>>,
    /// Shape layers: the vector outline's coverage of each edge pixel, estimated from its
    /// neighbours (the share of an edge pixel an outside stroke fills beneath the line).
    vcov: Option<Vec<f32>>,
    /// `shape` joins the alpha with a filled shape's outline (`crate::effect_outline`).
    outline: bool,
    /// Frames of gradient strokes by outside width (bits): see [`stroke_frame`]. Absolute, so
    /// maps holding any are never rebased (gradient strokes aren't [`maps_are_local`]).
    frames: Vec<(u32, Rect)>,
    gradient_shape: Option<GradientShape>,
}

impl std::ops::Deref for FxMaps {
    type Target = FxArrays;
    fn deref(&self) -> &FxArrays {
        &self.arrays
    }
}

impl FxMaps {
    /// The rectangle the maps cover.
    pub(crate) fn rect(&self) -> Rect {
        self.rect
    }

    /// The layer's shape over [`FxMaps::rect`] (what the maps were built from).
    pub(crate) fn shape(&self) -> &[f32] {
        &self.arrays.shape.v
    }

    /// The same arrays placed with their top-left at `origin`, sharing them (no copy). Only
    /// exact where nothing in them depends on where the region starts: the caller checks that
    /// (`fx_cache`'s move reuse).
    pub(crate) fn rebased(&self, origin: (i32, i32)) -> FxMaps {
        let (w, h) = (self.rect.width(), self.rect.height());
        let rect = Rect::new(origin.0, origin.1, origin.0.saturating_add(w as i32), origin.1.saturating_add(h as i32));
        FxMaps { rect, arrays: self.arrays.clone(), distant_shadows: Vec::new() }
    }

    /// Identity of the arrays allocation, shared by rebased copies (the cache counts each once).
    pub(crate) fn arrays_id(&self) -> usize {
        std::sync::Arc::as_ptr(&self.arrays) as usize
    }

    /// Whether `other` shares these maps' arrays (a rebased copy).
    #[cfg(test)]
    pub(crate) fn shares_arrays(&self, other: &FxMaps) -> bool {
        std::sync::Arc::ptr_eq(&self.arrays, &other.arrays)
    }

    /// Whether every array equals `other`'s, bit for bit (tests compare rebased and fresh maps).
    #[cfg(test)]
    pub(crate) fn same_arrays(&self, other: &FxMaps) -> bool {
        let bits = |a: &[f32], b: &[f32]| a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits());
        let map = |a: &Map, b: &Map| a.w == b.w && a.h == b.h && bits(&a.v, &b.v);
        let opt = |a: &Option<Vec<f32>>, b: &Option<Vec<f32>>| match (a, b) {
            (Some(a), Some(b)) => bits(a, b),
            (None, None) => true,
            _ => false,
        };
        let (a, b) = (&*self.arrays, &*other.arrays);
        map(&a.shape, &b.shape)
            && a.per.len() == b.per.len()
            && a.per.iter().zip(&b.per).all(|(x, y)| x.len() == y.len() && x.iter().zip(y).all(|(p, q)| map(p, q)))
            && a.bevel_paint == b.bevel_paint
            && opt(&a.din, &b.din)
            && opt(&a.dout, &b.dout)
            && opt(&a.dout_exact, &b.dout_exact)
            && opt(&a.vdout, &b.vdout)
            && opt(&a.vdout_exact, &b.vdout_exact)
            && opt(&a.vcov, &b.vcov)
            && a.outline == b.outline
            && a.frames == b.frames
    }
}

impl FxMaps {
    pub fn gradient_shape(&self) -> Option<&GradientShape> {
        self.gradient_shape.as_ref()
    }

    /// The frame of a gradient stroke `st` of this layer (see [`stroke_frame`]), if built. `None`
    /// for a stroke with Align with Layer off: it spans the layer's effects frame, as an unaligned
    /// Gradient Overlay does ([`crate::gradient_overlay_box`]).
    pub fn stroke_frame(&self, st: &photocraft_doc::StrokeFx) -> Option<Rect> {
        if matches!(&st.paint, FxPaint::Gradient(g) if !g.align) {
            return None;
        }
        self.frames.iter().find(|f| f.0 == stroke_widths(st).1.to_bits()).map(|f| f.1)
    }
}

impl FxMaps {
    /// Approximate heap size (for cache budgeting).
    pub fn bytes(&self) -> usize {
        let n = self.shape.v.len();
        let map_pixels: usize = self.per.iter().flatten().map(|m| m.v.len()).chain(self.distant_shadows.iter().map(|(_, _, m)| m.v.len())).sum();
        ((1 + usize::from(self.din.is_some())
            + usize::from(self.dout.is_some())
            + usize::from(self.dout_exact.is_some())
            + usize::from(self.vdout.is_some())
            + usize::from(self.vdout_exact.is_some())
            + usize::from(self.vcov.is_some()))
            * n
            + map_pixels)
            * 4
            + self.gradient_shape.as_ref().map_or(0, |s| s.blocks.len() * std::mem::size_of::<((i32, i32), u64)>())
    }

    /// Bytes of the displaced shadow maps alone.
    pub(crate) fn displaced_bytes(&self) -> usize {
        self.distant_shadows.iter().map(|(_, _, m)| m.v.len()).sum::<usize>() * 4
    }

    fn crop_vec(&self, v: &[f32], to: Rect, fill: f32) -> Vec<f32> {
        Self::crop_vec_at(v, self.rect, to, fill)
    }

    fn crop_vec_at(v: &[f32], r: Rect, to: Rect, fill: f32) -> Vec<f32> {
        let (w, h) = (to.width() as usize, to.height() as usize);
        let mut out = vec![fill; w * h];
        let inter = r.intersect(&to);
        if inter.is_empty() {
            return out;
        }
        let sw = r.width() as usize;
        for y in inter.y0..inter.y1 {
            let s0 = (y - r.y0) as usize * sw + (inter.x0 - r.x0) as usize;
            let d0 = (y - to.y0) as usize * w + (inter.x0 - to.x0) as usize;
            let n = inter.width() as usize;
            out[d0..d0 + n].copy_from_slice(&v[s0..s0 + n]);
        }
        out
    }

    /// Attach only the displaced maps visible in this tile. Shared maps at the layer origin
    /// stay reusable across tiles and moves; the windowed maps never enter the shared cache.
    pub(crate) fn with_distant_shadows<A: crate::BufferAlloc>(
        maps: std::sync::Arc<Self>,
        layer: &Layer,
        rect: Rect,
        cx: &crate::ctx::Ctx<'_>,
        alloc: &A,
    ) -> Result<std::sync::Arc<Self>, A::Error> {
        let mut distant_shadows = Vec::new();
        // Bytes of the maps in `distant_shadows`, reserved until they are counted as live (below),
        // and given back if a later build fails.
        let mut kept = crate::fx_cache::Reservation::empty(alloc);
        for (i, effect) in layer.effects.items.iter().filter(|e| e.enabled()).enumerate() {
            let Effect::DropShadow(shadow) = effect else { continue };
            if !displaced_drop_shadow(layer, shadow) {
                continue;
            }
            let source_bounds = drop_shadow_source_bounds(layer, shadow, cx.canvas);
            let Some(offset) = DropShadowOffset::new(shadow, &cx.light) else { continue };
            let whole = offset.footprint(shadow, source_bounds);
            let visible = rect.intersect(&whole);
            if visible.is_empty() {
                continue;
            }
            let window = visible.inflate(drop_shadow_halo(shadow)).intersect(&whole);
            let mut reserved = crate::fx_cache::reserve_build(1, window, cx, alloc)?;
            let shape =
                Map { w: window.width() as usize, h: window.height() as usize, v: crate::extents::shadow_shape_with(layer, offset.source(window), cx, alloc)? };
            let map = paint::shadow_map_shifted(&shape, &bounded_distant_shadow(shadow), (0.0, 0.0), false, (window.x0, window.y0));
            // The source is gone, the map stays.
            reserved.shrink_to(4 * map.v.len() as u64);
            kept.merge(reserved);
            distant_shadows.push((i, window, map));
        }
        if distant_shadows.is_empty() {
            return Ok(maps);
        }
        let maps = std::sync::Arc::new(Self { rect: maps.rect, arrays: maps.arrays.clone(), distant_shadows });
        // The tile's compositor holds the maps while it crops and paints them: they stay counted
        // until it drops them, not until the next build starts.
        kept.hand_over(cx, || crate::fx_cache::track_live(&maps, cx, alloc));
        Ok(maps)
    }

    pub(crate) fn use_stroke_shape_bounds(&mut self, bounds: Rect, whole: Rect) {
        if let Some(arrays) = std::sync::Arc::get_mut(&mut self.arrays) {
            for (width, frame) in &mut arrays.frames {
                *frame = stroke_frame_from_bounds(bounds, f32::from_bits(*width), whole);
            }
        }
    }

    fn crop_distant_shadow(&self, i: usize, to: Rect) -> Map {
        let Some((_, r, m)) = self.distant_shadows.iter().find(|(item, _, _)| *item == i) else {
            return Map::new(to.width() as usize, to.height() as usize, 0.0);
        };
        Map { w: to.width() as usize, h: to.height() as usize, v: Self::crop_vec_at(&m.v, *r, to, 0.0) }
    }

    fn crop(&self, m: &Map, to: Rect, fill: f32) -> Map {
        Map { w: to.width() as usize, h: to.height() as usize, v: self.crop_vec(&m.v, to, fill) }
    }
}

#[cfg(test)]
mod drop_shadow_anti_alias_tests;
#[cfg(test)]
mod inner_shadow_anti_alias_tests;
#[cfg(test)]
mod inner_shadow_size_one_tests;
#[cfg(test)]
mod outer_glow_anti_alias_tests;
#[cfg(test)]
mod outer_glow_precise_alpha_tests;

#[cfg(test)]
mod inner_shadow_noise_tests;

#[cfg(test)]
mod inner_glow_jitter_tests;
#[cfg(test)]
mod outer_glow_jitter_tests;
#[cfg(test)]
mod outer_glow_noise_tests;
#[cfg(test)]
mod outer_glow_precise_edge_tests;
#[cfg(test)]
mod outer_glow_softer_edge_tests;
#[cfg(test)]
mod outer_glow_softer_flat_edge_tests;
#[cfg(test)]
mod stroke_emboss_outside_tests;

#[cfg(test)]
mod outer_glow_size_one_tests;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod outer_glow_range_one_tests;

#[cfg(test)]
mod satin_anti_alias_tests;
#[cfg(test)]
mod satin_invert_contour_tests;
#[cfg(test)]
mod satin_size_one_tests;

#[cfg(test)]
mod inner_glow_precise_alpha_tests;
#[cfg(test)]
mod inner_glow_size_one_tests;

#[cfg(test)]
mod gradient_overlay_centre_tests;

#[cfg(test)]
mod gradient_overlay_alpha_box_tests;

#[cfg(test)]
mod gradient_overlay_dither_tests;
#[cfg(test)]
mod inner_glow_noise_tests;

#[cfg(test)]
mod stroke_fill_tests;
#[cfg(test)]
mod stroke_partial_alpha_tests;
#[cfg(test)]
mod stroke_shape_burst_tests;

#[cfg(test)]
mod inner_glow_anti_alias_tests;
#[cfg(test)]
mod inner_glow_gradient_render_tests;

#[cfg(test)]
mod pattern_overlay_resampling_tests;

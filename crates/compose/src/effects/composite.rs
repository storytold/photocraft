use super::bevel::{BevelPaint, TextureCtx, bevel_geom, bevel_maps, satin_map};
use super::distance::{INSIDE_EPS, Metric, dist_outside_by, local_coverage, stroke_inside_distance, stroke_outside_exact};
use super::paint::{
    dissolves_in, glow_map, paint_burst, paint_color, paint_fx, paint_glow, paint_gradient, paint_gradient_overlay, paint_pattern, rgb, shadow_map,
    shape_burst_t,
};
use super::{
    Bevel, BevelStyle, BlendMode, Buffer, Effect, FxArrays, FxMaps, FxPaint, GlobalLight, Layer, MAX_REACH, Map, PREPARED_PATTERN_BYTES, Pattern, Placement,
    PreparedPatterns, Rect, StrokePosition, distant_drop_shadow, psblend,
};
use crate::{BufferAlloc, InfallibleBufferAlloc};

/// Build every effect map for `layer` from its alpha `shape` over `rect`.
pub fn build_maps(layer: &Layer, shape: Vec<f32>, rect: Rect, light: &GlobalLight, tex: &TextureCtx) -> FxMaps {
    build_maps_with_stroke_frame(layer, shape, rect, light, tex, None)
}

/// Build maps for resampled pixels, with an explicit gradient-stroke frame when their original
/// layer is a plain group. The frame and shape rectangle are in the same coordinate system.
pub fn build_maps_with_stroke_frame(layer: &Layer, shape: Vec<f32>, rect: Rect, light: &GlobalLight, tex: &TextureCtx, stroke_frame: Option<Rect>) -> FxMaps {
    let prepared = PreparedPatterns::new(tex.patterns, PREPARED_PATTERN_BYTES);
    let mut maps = build_maps_prepared(layer, shape, rect, light, tex, &prepared, stroke_frame);
    // The caller supplied only this rectangle, so its map can sample only the shape here.
    // Document rendering uses the windowed path with the actual source outside the output rect.
    for (i, e) in layer.effects.items.iter().filter(|e| e.enabled()).enumerate() {
        if let Effect::DropShadow(s) = e
            && distant_drop_shadow(s)
        {
            let map = shadow_map(&maps.shape, &super::bounded_distant_shadow(s), light, false, (rect.x0, rect.y0));
            maps.distant_shadows.push((i, rect, map));
        }
    }
    maps
}

#[cfg(test)]
#[test]
fn distant_shadow_preview_uses_the_bounded_filter() {
    let shadow = photocraft_doc::Shadow {
        common: photocraft_doc::FxCommon::new(photocraft_color::BlendMode::Normal, 1.0),
        color: photocraft_color::Color::BLACK,
        angle: 0.0,
        use_global_light: false,
        distance: 600.0,
        spread: 1.5,
        size: 700.0,
        contour: photocraft_doc::Contour::Linear,
        anti_alias: false,
        noise: 0.0,
        knocks_out: true,
    };
    let mut layer = Layer::raster("shadow", photocraft_color::PixelFormat::RGBA8);
    layer.effects.items = vec![Effect::DropShadow(shadow.clone())];
    let rect = Rect::new(0, 0, 1_200, 5);
    let light = GlobalLight::default();
    let tex = TextureCtx { rect, patterns: &[], anchor: (0.0, 0.0) };
    let mut shape = vec![0.0; rect.width() as usize * rect.height() as usize];
    shape[2 * rect.width() as usize + 900] = 1.0;
    let maps = build_maps(&layer, shape, rect, &light, &tex);
    let (_, window, preview) = &maps.distant_shadows[0];
    let bounded = super::bounded_distant_shadow(&shadow);
    let expected = shadow_map(&maps.shape, &bounded, &light, false, (window.x0, window.y0));
    let unbounded = shadow_map(&maps.shape, &shadow, &light, false, (window.x0, window.y0));
    assert!(unbounded.v.iter().any(|&alpha| alpha > 0.0));
    assert!(expected.v.iter().any(|&alpha| alpha > 0.0));
    assert_ne!(unbounded.v, expected.v, "the fixture distinguishes the unbounded preview filter");
    assert_eq!(preview.v, expected.v);
}

/// How many region-sized arrays [`build_maps_prepared`] builds for `layer` (what
/// [`FxMaps::bytes`] counts): the shape, each effect's maps, and a stroke's distance fields. Kept
/// next to the builder so the effect cache's estimate (#8330) follows it.
/// Whether an outside stroke fills beneath the edge pixels of `layer`'s estimated outline: an
/// unfilled shape with a hard edge. On a feathered or less dense one the estimate would take every
/// pixel of the soft ramp for an edge; so would it on one under an enabled layer or vector mask,
/// whose feather, density or soft painting makes a ramp in the effect shape too.
pub fn estimates_edge(layer: &Layer) -> bool {
    let masked = layer.mask.as_ref().is_some_and(|m| m.enabled) || layer.vector_mask.as_ref().is_some_and(|v| v.enabled);
    !masked && matches!(&layer.content, photocraft_doc::LayerContent::Shape(sh) if sh.fill.is_none() && !sh.has_soft_mask())
}

pub(crate) fn map_count(layer: &Layer) -> usize {
    let items: Vec<&Effect> = layer.effects.items.iter().filter(|e| e.enabled()).collect();
    let per: usize = items
        .iter()
        .map(|e| match e {
            Effect::DropShadow(s) if distant_drop_shadow(s) => 0,
            Effect::DropShadow(_) | Effect::InnerShadow(_) | Effect::OuterGlow(_) | Effect::InnerGlow(_) | Effect::Satin(_) => 1,
            Effect::BevelEmboss(_) => 2,
            _ => 0,
        })
        .sum();
    let out_widths: Vec<f32> =
        items.iter().filter_map(|e| if let Effect::Stroke(st) = e { Some(stroke_widths(st).1) } else { None }).filter(|w| *w > 0.0).collect();
    let has_stroke = items.iter().any(|e| matches!(e, Effect::Stroke(_)));
    let outside = usize::from(out_widths.iter().any(|&w| !stroke_outside_exact(w))) + usize::from(out_widths.iter().any(|&w| stroke_outside_exact(w)));
    let stroke = if has_stroke { 1 + outside } else { 0 };
    // A shape without a filled outline: its vector distance fields and, when unfilled, its
    // estimated edge coverage. Only an outside stroke reads them.
    let needs_vector_outline = outside > 0 && matches!(layer.content, photocraft_doc::LayerContent::Shape(_)) && crate::effect_outline(layer).is_none();
    let vector_outline = if needs_vector_outline { outside + usize::from(estimates_edge(layer)) } else { 0 };
    1 + per + stroke + vector_outline
}

/// [`build_maps`] with prepared patterns. `stroke_canvas` is the frame of every gradient stroke
/// when it doesn't follow the effect shape's bounds (a plain group's: the canvas, see
/// `fx_cache::group_stroke_canvas`).
pub(crate) fn build_maps_prepared(
    layer: &Layer,
    shape: Vec<f32>,
    rect: Rect,
    light: &GlobalLight,
    tex: &TextureCtx,
    patterns: &PreparedPatterns<'_>,
    stroke_canvas: Option<Rect>,
) -> FxMaps {
    let (w, h) = (rect.width() as usize, rect.height() as usize);
    let shape = Map { w, h, v: shape };
    let items: Vec<&Effect> = layer.effects.items.iter().filter(|e| e.enabled()).collect();
    let mut bevel_paint = vec![BevelPaint::Inner; items.len()];
    let per: Vec<Vec<Map>> = items
        .iter()
        .enumerate()
        .map(|(i, e)| match e {
            Effect::DropShadow(s) if distant_drop_shadow(s) => Vec::new(),
            Effect::DropShadow(s) => vec![shadow_map(&shape, s, light, false, (rect.x0, rect.y0))],
            Effect::InnerShadow(s) => vec![shadow_map(&shape, s, light, true, (rect.x0, rect.y0))],
            Effect::OuterGlow(g) => vec![glow_map(&shape, g, false, (rect.x0, rect.y0))],
            Effect::InnerGlow(g) => vec![glow_map(&shape, g, true, (rect.x0, rect.y0))],
            Effect::Satin(s) => vec![satin_map(&shape, s)],
            // Stroke Emboss (#8639): an Inner Bevel of the layer's outline with its Stroke effects
            // (the stroked shape's outer edge, inside the stroke too), shading only the strokes,
            // over the finished layer, as Photoshop's corpus files show it. Several strokes emboss
            // as their union (a 4 px stroke over a 10 px one shades the whole 10 px band). Without
            // a stroke it has nothing to emboss.
            Effect::BevelEmboss(b) if b.style == BevelStyle::StrokeEmboss => {
                let strokes: Vec<&photocraft_doc::StrokeFx> = items.iter().filter_map(|e| if let Effect::Stroke(st) = e { Some(st) } else { None }).collect();
                let band = strokes.iter().map(|st| stroke_band(&shape, st)).reduce(|mut acc, m| {
                    for (a, s) in acc.v.iter_mut().zip(&m.v) {
                        *a = a.max(*s);
                    }
                    acc
                });
                // Strokes inside the layer shade with the layer, as an Inner Bevel does; one
                // reaching outside shades over the finished layer and its backdrop.
                bevel_paint[i] = if strokes_inside(&strokes) { BevelPaint::Inner } else { BevelPaint::Both };
                match band {
                    Some(band) => {
                        // Strokes wholly outside (and not a vector outline's): Photoshop embosses outward from
                        // the shape's own edge across the stroke band, shading the stroke's colour before its
                        // anti-aliased coverage composites — an Outer Bevel of the shape alone, masked to the
                        // band, painted inside the outside-stroke composite (#24006). Center and Inside strokes
                        // keep the combined-outline path below.
                        let outside_only = strokes_outside_only(&strokes)
                            && (!matches!(layer.content, photocraft_doc::LayerContent::Shape(_)) || crate::effect_outline(layer).is_some());
                        let mut maps = if outside_only {
                            bevel_maps(&shape, &Bevel { style: BevelStyle::OuterBevel, ..(*b).clone() }, light, tex, patterns).0
                        } else {
                            // The shape keeps its own (anti-aliased) edge; the stroke adds what lies outside it.
                            let outline = Map { w, h, v: shape.v.iter().zip(&band.v).map(|(a, s)| if *a > INSIDE_EPS { *a } else { a.max(*s) }).collect() };
                            bevel_maps(&outline, &Bevel { style: BevelStyle::InnerBevel, ..(*b).clone() }, light, tex, patterns).0
                        };
                        // Outside-only emboss shading is clipped to the band, then composited by the band's
                        // anti-aliased coverage once (paint_outside_strokes_with): masking the map itself by the
                        // fractional band coverage would count that coverage twice (#24034 review).
                        for m in &mut maps {
                            for (v, s) in m.v.iter_mut().zip(&band.v) {
                                *v *= if outside_only { f32::from(*s > 0.0) } else { *s };
                            }
                        }
                        maps
                    }
                    None => vec![Map::new(w, h, 0.0), Map::new(w, h, 0.0)],
                }
            }
            Effect::BevelEmboss(b) => {
                let (maps, paint) = bevel_maps(&shape, b, light, tex, patterns);
                bevel_paint[i] = paint;
                maps
            }
            _ => Vec::new(),
        })
        .collect();
    let has_stroke = items.iter().any(|e| matches!(e, Effect::Stroke(_)));
    let vector_shape = matches!(layer.content, photocraft_doc::LayerContent::Shape(_));
    // A stroke's outer edge keeps the 5 × 5 chamfer while its outside width is under
    // `STROKE_CHAMFER_MAX` — Photoshop matches the chamfer's sub-pixel edge seeding at small
    // offsets — and uses the exact Euclidean transform at or above it, where the chamfer's octagon
    // facets a wide stroke (#3646). Inside stroke distances always keep the chamfer. Each outer
    // field is built only when a stroke of that width is present; the compositor picks per stroke,
    // so one layer may hold both a narrow and a wide stroke.
    let out_widths: Vec<f32> =
        items.iter().filter_map(|e| if let Effect::Stroke(st) = e { Some(stroke_widths(st).1) } else { None }).filter(|w| *w > 0.0).collect();
    let chamfer_out = out_widths.iter().any(|&w| !stroke_outside_exact(w));
    let exact_out = out_widths.iter().any(|&w| stroke_outside_exact(w));
    let (din, dout, dout_exact) = if has_stroke {
        (
            Some(stroke_inside_distance(&shape, matches!(layer.content, photocraft_doc::LayerContent::Raster(_)))),
            chamfer_out.then(|| dist_outside_by(&shape, Metric::Chamfer)),
            exact_out.then(|| dist_outside_by(&shape, Metric::Euclidean)),
        )
    } else {
        (None, None, None)
    };
    // Without an outline (unfilled shapes), estimate the vector outline from local coverage; it
    // picks the chamfer or the exact transform the same way.
    let outline = crate::effect_outline(layer).is_some();
    let (vdout, vdout_exact, vcov) = if !out_widths.is_empty() && vector_shape && !outline {
        let lc = local_coverage(&shape);
        (
            chamfer_out.then(|| dist_outside_by(&lc, Metric::Chamfer)),
            exact_out.then(|| dist_outside_by(&lc, Metric::Euclidean)),
            estimates_edge(layer).then_some(lc.v),
        )
    } else {
        (None, None, None)
    };
    let gradient_shape =
        items.iter().any(|e| matches!(e, Effect::Stroke(st) if matches!(st.paint, FxPaint::Gradient(_)))).then(|| super::GradientShape::new(&shape, rect));
    let mut frames: Vec<(u32, Rect)> = Vec::new();
    for e in &items {
        if let Effect::Stroke(st) = e
            && matches!(st.paint, FxPaint::Gradient(_))
        {
            let out_w = stroke_widths(st).1;
            if !frames.iter().any(|f| f.0 == out_w.to_bits()) {
                let frame = stroke_canvas.unwrap_or_else(|| stroke_frame(gradient_shape.as_ref().map_or(Rect::EMPTY, |s| s.bounds), out_w, rect));
                frames.push((out_w.to_bits(), frame));
            }
        }
    }
    FxMaps {
        rect,
        distant_shadows: Vec::new(),
        arrays: std::sync::Arc::new(FxArrays { shape, per, bevel_paint, din, dout, dout_exact, vdout, vdout_exact, vcov, outline, frames, gradient_shape }),
    }
}

/// Far outside any shape (distance fill for cropped distance fields).
const FAR: f32 = 1.0e9;

/// Keep an exterior effect behind the layer's shape when Fill is partly or wholly
/// transparent. The visible part beneath a fully opaque fill is already covered by the
/// layer, so avoid attenuating anti-aliased edges twice in that case.
fn knock_out_exterior(map: &mut Map, shape: &Map, fill_opacity: f32) {
    let see_through = 1.0 - fill_opacity.clamp(0.0, 1.0);
    for (coverage, alpha) in map.v.iter_mut().zip(&shape.v) {
        *coverage *= 1.0 - alpha * see_through;
    }
}

/// How far the layer lets a knocked-out drop shadow show beneath its own shape (Layer Knocks Out
/// Drop Shadow), 0 = covered, 1 = knocked out wholly. In a normal mode an opaque layer covers the
/// shadow anyway, so only see-through fill knocks it out (and anti-aliased edges are not
/// attenuated twice). In any other mode the layer blends with what's beneath it, shadow and all:
/// an Exclusion or Difference layer would invert it, Multiply darken by it, Screen show it as
/// grey. Photoshop keeps it out from under the shape, so here it's knocked out wholly.
/// Below 100 % fill a normal-mode layer knocks it out wholly too, not in proportion to the
/// see-through share: in Photoshop 2026 a 50 % fill layer with a knocked-out shadow is exactly
/// as bright inside as with no shadow; knocking out half left a quarter of the shadow under it.
pub fn shadow_see_through(layer: &Layer) -> f32 {
    if matches!(layer.blend, BlendMode::Normal | BlendMode::Dissolve | BlendMode::PassThrough) && layer.fill_opacity >= 1.0 { 0.0 } else { 1.0 }
}

/// Blend Interior Effects as Group with Fill below 100 %: the interior effects are combined with
/// the layer's content first, and Fill applies to that combination (`paint_interior`). Shared by
/// the CPU path and the GPU planner.
pub fn groups_interior(layer: &Layer) -> bool {
    layer.advanced.blend_interior && layer.fill_opacity < 1.0
}

/// A shape without a fill is its stroke: the interior effects (overlays, satin, inner glow and
/// shadow) paint over its vector stroke, which otherwise stays above them (#16271). Not when the
/// interior effects are grouped with the content: Fill scales that group, and the vector stroke
/// keeps its own opacity, so it stays above. Shared by the CPU path and the GPU planner.
pub fn stroke_under_interior(layer: &Layer) -> bool {
    matches!(&layer.content, photocraft_doc::LayerContent::Shape(s) if s.fill.is_none()) && !groups_interior(layer)
}

/// Blend Interior Effects as Group off (Photoshop's default): the layer's mode applies to its
/// own pixels only, and the interior effects paint over the blended result. The layer is merged
/// into the backdrop before they paint, so an Overlay colour overlay on a black Color-mode layer
/// tints the grey beneath it (#3996). A Normal layer merges only when an interior effect blends
/// in another mode: below 100 % fill that effect sees the backdrop through the layer, so a Soft
/// Light overlay on a Fill 0 % layer soft-lights the backdrop instead of showing its own colour
/// (#6232). Normal effects give the same result either way, and the merge would count a
/// half-transparent backdrop twice, so those layers keep the plain composite.
pub fn premerges_layer(layer: &Layer) -> bool {
    !layer.advanced.blend_interior
        && match layer.blend {
            BlendMode::PassThrough | BlendMode::Dissolve => false,
            BlendMode::Normal => blends_inside(layer),
            _ => true,
        }
}

/// A premerged layer in one of the special eight modes below 100 % Fill: Fill is part of its blend
/// (`psblend::composite_fill`), as without layer effects, not coverage (#23394). Its pixels then
/// merge at full fill. At Fill 0 the body is invisible and stays out of the blend, so the backdrop keeps its
/// highlights where Color Burn, Color Dodge, Linear Light and Hard Mix would clip it. Shared by the CPU path and
/// the GPU planner.
pub fn fill_in_blend(layer: &Layer) -> bool {
    premerges_layer(layer) && layer.fill_opacity > 0.0 && layer.fill_opacity < 1.0 && psblend::fill_is_special(layer.blend)
}

/// Coverage of `st`'s band around `shape` (row-major over the same region): its inside part as
/// far in as the inside width, its outside part as far out as the outside width, as the
/// compositor paints them. The shape Stroke Emboss bevels (#8639).
fn stroke_band(shape: &Map, st: &photocraft_doc::StrokeFx) -> Map {
    let (in_w, out_w) = stroke_widths(st);
    let din = (in_w > 0.0).then(|| stroke_inside_distance(shape, false));
    let metric = if stroke_outside_exact(out_w) { Metric::Euclidean } else { Metric::Chamfer };
    let dout = (out_w > 0.0).then(|| dist_outside_by(shape, metric));
    let mut band = Map::new(shape.w, shape.h, 0.0);
    for (i, (b, a)) in band.v.iter_mut().zip(&shape.v).enumerate() {
        *b = if *a > INSIDE_EPS {
            din.as_ref().and_then(|d| d.get(i)).map_or(0.0, |d| (in_w + 0.5 - d).clamp(0.0, 1.0))
        } else {
            dout.as_ref().and_then(|d| d.get(i)).map_or(0.0, |d| (out_w + 0.5 - d).clamp(0.0, 1.0))
        };
    }
    band
}

/// `true` if there are strokes and none reaches outside the layer: Stroke Emboss then shades with
/// the layer, as an Inner Bevel does.
fn strokes_inside(strokes: &[&photocraft_doc::StrokeFx]) -> bool {
    !strokes.is_empty() && strokes.iter().all(|st| stroke_widths(st).1 <= 0.0)
}

/// `true` if there are strokes and every one lies wholly outside the layer: Stroke Emboss then
/// shades outward from the shape's edge across the stroke band (#24006).
fn strokes_outside_only(strokes: &[&photocraft_doc::StrokeFx]) -> bool {
    !strokes.is_empty()
        && strokes.iter().all(|st| {
            let (inside_w, outside_w) = stroke_widths(st);
            inside_w <= 0.0 && outside_w > 0.0
        })
}

/// `true` if an enabled effect painted inside the layer (with its content) blends in a mode
/// other than Normal.
pub(super) fn blends_inside(layer: &Layer) -> bool {
    let blends = |m: BlendMode| m != BlendMode::Normal;
    // Stroke Emboss with its strokes wholly inside shades with the layer (`BevelPaint::Inner` in
    // `build_maps_prepared`), as an Inner Bevel does; one reaching outside shades over the
    // finished layer.
    let strokes: Vec<&photocraft_doc::StrokeFx> =
        layer.effects.items.iter().filter(|e| e.enabled()).filter_map(|e| if let Effect::Stroke(st) = e { Some(st) } else { None }).collect();
    let stroke_inside = strokes_inside(&strokes);
    layer.effects.items.iter().filter(|e| e.enabled()).any(|e| match e {
        Effect::ColorOverlay { common, .. } | Effect::GradientOverlay { common, .. } | Effect::PatternOverlay { common, .. } => blends(common.blend),
        Effect::Satin(s) => blends(s.common.blend),
        Effect::InnerGlow(g) => blends(g.common.blend),
        Effect::InnerShadow(s) => blends(s.common.blend),
        Effect::Stroke(s) => stroke_widths(s).0 > 0.0 && blends(s.common.blend),
        Effect::BevelEmboss(b) if b.style == BevelStyle::StrokeEmboss => stroke_inside && (blends(b.highlight.blend) || blends(b.shadow.blend)),
        Effect::BevelEmboss(b) => bevel_geom(b).paint == BevelPaint::Inner && (blends(b.highlight.blend) || blends(b.shadow.blend)),
        Effect::DropShadow(_) | Effect::OuterGlow(_) => false,
    })
}

/// `true` where an inside stroke's Overprint flag changes how the layer composites it (#15000).
/// The issue measured a solid-colour stroke over an RGB pixel layer at full fill, on an opaque
/// backdrop, in an RGB document with the layer blending in Normal; gradient and pattern paint, a
/// layer that is not pixels, a Fill below 100 %, a layer in another blend mode, and a CMYK or Lab
/// document are not measured and keep today's behaviour, where neither compositor reads the flag.
/// A layer blending in another mode matters for the knockout: with Blend Interior Effects as Group
/// its band would come back unmultiplied where today's path multiplies it (the GPU composites such
/// layers on the CPU anyway - `advanced_active`). So is a layer with more than one stroke reaching
/// inside it: the issue measured one stroke, and an upper stroke blending over a lower one's
/// knocked-out band is a rule it did not measure (`stacked_inside_strokes_keep_today_s_pixels`). So
/// is a stroke at 0 % opacity, which today paints nothing
/// (`zero_opacity_inside_stroke_keeps_the_layer_s_own_pixels`). A Normal stroke without Overprint
/// replaces the layer under its band already (#6735), so the default stroke stays on the path the
/// GPU draws too. The GPU planner calls this as well, so the two agree on which rule applies.
pub fn stroke_overprint_shown(layer: &Layer, st: &photocraft_doc::StrokeFx, doc_mode: photocraft_color::ColorMode) -> bool {
    let inside_strokes = layer.effects.items.iter().filter(|e| e.enabled() && matches!(e, Effect::Stroke(s) if stroke_widths(s).0 > 0.0)).count();
    doc_mode == photocraft_color::ColorMode::Rgb
        && layer.blend == BlendMode::Normal
        && (st.overprint || st.common.blend != BlendMode::Normal)
        && matches!(st.paint, FxPaint::Color(_))
        && st.common.opacity > 0.0
        && inside_strokes == 1
        && layer.fill_opacity >= 1.0
        && matches!(&layer.content, photocraft_doc::LayerContent::Raster(_))
        && layer.surface().is_some_and(|s| s.format().mode == photocraft_color::ColorMode::Rgb)
}

/// How far below 1 a pixel's alpha may sit and still count as the opaque layer pixel and opaque
/// backdrop the issue measured (its document is opaque everywhere under the stroke's band).
const OPAQUE_EPS: f32 = 1.0e-6;

/// The document's [`crate::adjustment_quantum`] and its colour mode, which the stroke Overprint rule reads.
type DepthMode = (Option<f32>, photocraft_color::ColorMode);

/// Composites `content` (the layer's own pixels over `big`, alpha already
/// masked, clipped layers applied) plus its effects into `backdrop`. `quantum` is the document
/// depth's [`crate::adjustment_quantum`], which a dithered Gradient Overlay is rounded to as in the
/// committed render. `doc_mode` is the document's colour mode, which the Overprint rule reads;
/// `unaligned` is the frame of gradients not aligned with the layer ([`crate::unaligned_gradient_frame`]).
#[allow(clippy::too_many_arguments)]
pub fn composite_with_effects(
    layer: &Layer,
    content: &Buffer,
    backdrop: &mut Buffer,
    maps: &FxMaps,
    (layer_bounds, unaligned): (Rect, Option<Rect>),
    patterns: &[Pattern],
    quantum: Option<f32>,
    doc_mode: photocraft_color::ColorMode,
) {
    let prepared = PreparedPatterns::new(patterns, PREPARED_PATTERN_BYTES);
    // The same frames a document render uses ([`crate::effects_frames`]).
    let frames = ((layer_bounds, crate::gradient_overlay_frame_in(layer, layer_bounds)), unaligned);
    composite_with_effects_prepared(layer, content, backdrop, maps, frames, &prepared, (None, (quantum, doc_mode)));
}

pub(crate) fn composite_with_effects_prepared(
    layer: &Layer,
    content: &Buffer,
    backdrop: &mut Buffer,
    maps: &FxMaps,
    frames: ((Rect, Rect), Option<Rect>),
    patterns: &PreparedPatterns<'_>,
    (vstroke, depth_mode): (Option<VectorStroke<'_>>, DepthMode),
) {
    match composite_with_effects_prepared_with(layer, content, backdrop, (maps, vstroke, depth_mode, None), frames, patterns, &InfallibleBufferAlloc) {
        Ok(()) => {}
        Err(never) => match never {},
    }
}

/// `frames` are the layer's effects frame and its Gradient Overlay box
/// ([`crate::effects_frames`]), and [`crate::unaligned_gradient_frame`].
pub(crate) fn composite_with_effects_prepared_with<A: BufferAlloc>(
    layer: &Layer,
    content: &Buffer,
    backdrop: &mut Buffer,
    prepared: (&FxMaps, Option<VectorStroke<'_>>, DepthMode, Option<Rect>),
    frames: ((Rect, Rect), Option<Rect>),
    patterns: &PreparedPatterns<'_>,
    alloc: &A,
) -> Result<(), A::Error> {
    let (maps, vstroke, depth_mode, canvas) = prepared;
    let fx = alloc.effects(layer.id).unwrap_or(&layer.effects);
    let mut pass = EffectPass::new((layer, fx), maps, content.rect, frames, patterns, vstroke.as_ref(), depth_mode);
    pass.canvas = canvas;
    let big = pass.big;
    let shape = pass.effect_shape(content);
    let rect = backdrop.rect;
    let before = alloc.clone(backdrop)?;
    // Exterior effects are painted on a backdrop copy extended to `big`.
    let mut work = alloc.filled(big, [0.0; 4])?;
    for y in rect.y0.max(big.y0)..rect.y1.min(big.y1) {
        for x in rect.x0.max(big.x0)..rect.x1.min(big.x1) {
            work.px[((y - big.y0) as usize) * pass.w + (x - big.x0) as usize] = before.get(x, y);
        }
    }
    pass.paint_exterior(&mut work, &shape);

    // The layer: content at fill opacity, then interior effects. Interior effects are painted
    // relative to the layer's shape (alpha = coverage within the shape), then the shape's alpha
    // applies: a colour overlay at 100 % replaces the colour of a half-transparent edge pixel and
    // keeps its alpha, as in Photoshop.
    let gamma = crate::text_gamma(layer);
    let premerge = premerges_layer(layer);
    let mut lay = pass.layer_pixels_with(content, &shape, alloc)?;
    if premerge {
        // In the special eight, Fill joins the blend (`layer_pixels_with` left it out); elsewhere it is coverage.
        let fill = if fill_in_blend(layer) { layer.fill_opacity } else { 1.0 };
        let alpha_as_fill = !layer.advanced.transparency_shapes && psblend::fill_is_special(layer.blend);
        for (lp, wp) in lay.px.iter_mut().zip(&work.px) {
            // The final merge applies the effect shape (the mask). At this stage alpha is
            // relative to that shape, so the body's own alpha belongs inside the Fill equation.
            *lp = if alpha_as_fill && lp[3] > 0.0 {
                psblend::composite_fill(layer.blend, *wp, [lp[0], lp[1], lp[2], 1.0], 1.0, fill * lp[3], gamma)
            } else {
                psblend::composite_fill(layer.blend, *wp, *lp, 1.0, fill, gamma)
            };
        }
    }
    let strokes: Vec<&photocraft_doc::StrokeFx> = pass.items.iter().filter_map(|e| if let Effect::Stroke(s) = e { Some(s) } else { None }).collect();
    let fields = pass.stroke_fields(!strokes.is_empty());
    if stroke_under_interior(layer) {
        pass.paint_vector_stroke(&mut lay, &shape, premerge.then_some((&work, gamma)));
        pass.paint_interior(&mut lay, &shape);
    } else {
        pass.paint_interior(&mut lay, &shape);
        pass.paint_vector_stroke(&mut lay, &shape, premerge.then_some((&work, gamma)));
    }
    pass.paint_inside_strokes_with(&mut lay, (&mut work, content, premerge), &shape, &strokes, &fields, alloc)?;
    pass.paint_bevel(&mut lay, BevelPaint::Inner, Some(&shape));
    // The shape's own alpha. A premerged layer already holds the backdrop, so its final merge
    // mixes `work` towards `lay` by the shape's coverage instead of compositing over `work` again
    // (#23867).
    if !premerge {
        for (p, a) in lay.px.iter_mut().zip(&shape.v) {
            p[3] *= a.min(1.0);
        }
    }
    pass.paint_outside_strokes_with(&mut work, &lay, &shape, &strokes, &fields, alloc)?;
    pass.paint_bevel(&mut work, BevelPaint::Outer, None);

    // Layer (with interior effects) onto the exterior result, in the layer's mode.
    if premerge {
        for ((wp, lp), &a) in work.px.iter_mut().zip(&lay.px).zip(&shape.v) {
            let k = a.min(1.0);
            if k > 0.0 {
                *wp = mix_premul_gamma(*wp, *lp, k, gamma);
            }
        }
    } else {
        let mode = if layer.blend == BlendMode::PassThrough { BlendMode::Normal } else { layer.blend };
        for (wp, lp) in work.px.iter_mut().zip(&lay.px) {
            if lp[3] > 0.0 {
                *wp = psblend::composite_gamma(mode, *wp, *lp, 1.0, gamma);
            }
        }
    }
    // Emboss styles shade the composited layer (their maps cover inside and outside). Painting
    // them into the layer before its (text-gamma) composite left a type layer's lit top edges up
    // to 6/255 dark (psd-tools layer_effects Emboss: 7.8 → 5.7/255).
    pass.paint_bevel(&mut work, BevelPaint::Both, None);
    pass.write_back(backdrop, &before, &work);
    Ok(())
}

/// `true` where the effect shape covers a pixel enough for interior effects to paint.
fn inside(a: f32) -> bool {
    a > INSIDE_EPS
}

/// Coverage of an inside stroke before the layer applies its own alpha.
#[inline]
fn inside_stroke_coverage(alpha: f32, distance: f32, limit: f32) -> f32 {
    if inside(alpha) { (limit - distance).clamp(0.0, 1.0) } else { 0.0 }
}

/// A Normal stroke replaces the layer beneath its band by coverage, then adds its own paint.
/// When the layer was premerged into `bg`, replacing the layer reveals `bg` beneath the
/// translucent part of the stroke instead of dropping backdrop alpha.
#[inline]
fn replace_under_stroke(pixel: &mut [f32; 4], bg: Option<[f32; 4]>, paint: [f32; 4], coverage: f32) {
    if paint[3] <= 0.0 {
        return;
    }
    let cov = coverage.clamp(0.0, 1.0);
    let kept = pixel[3] * (1.0 - cov);
    let (bg_rgb, kept_bg) = match bg {
        Some(w) => ([w[0], w[1], w[2]], w[3] * (cov - paint[3]).max(0.0)),
        None => ([0.0; 3], 0.0),
    };
    let alpha = kept + kept_bg + paint[3];
    if alpha > 0.0 {
        *pixel = [
            (pixel[0] * kept + bg_rgb[0] * kept_bg + paint[0] * paint[3]) / alpha,
            (pixel[1] * kept + bg_rgb[1] * kept_bg + paint[1] * paint[3]) / alpha,
            (pixel[2] * kept + bg_rgb[2] * kept_bg + paint[2] * paint[3]) / alpha,
            alpha.min(1.0),
        ];
    }
}

/// An effect map as a fraction of the shape's own coverage.
fn relative_to_shape(m: Map, shape: &Map) -> Map {
    let v = m.v.iter().zip(&shape.v).map(|(m, a)| if inside(*a) { (m / a).min(1.0) } else { 0.0 }).collect();
    Map { w: m.w, h: m.h, v }
}

/// A stroke's distance fields, cropped to the render region; only the ones a stroke needs exist.
#[derive(Default)]
struct StrokeFields {
    /// Distance inside the shape.
    din: Vec<f32>,
    dout: Option<Vec<f32>>,
    dout_exact: Option<Vec<f32>>,
    vdout: Option<Vec<f32>>,
    vdout_exact: Option<Vec<f32>>,
    /// An unfilled shape's estimated edge coverage (it has no path to measure against).
    vcov: Option<Vec<f32>>,
}

/// What compositing one layer's effects shares between its stages.
struct EffectPass<'a> {
    layer: &'a Layer,
    maps: &'a FxMaps,
    patterns: &'a PreparedPatterns<'a>,
    vstroke: Option<&'a VectorStroke<'a>>,
    /// The document's colour mode (read by the stroke Overprint rule, #15000).
    doc_mode: photocraft_color::ColorMode,
    /// The region effects are painted over: the content's rect.
    big: Rect,
    w: usize,
    h: usize,
    /// Layer bounds (gradients aligned with the layer use the whole layer, independent of the
    /// render rect).
    sb: Rect,
    /// The box a Gradient Overlay aligned with the layer spans: the pixels at least half opaque
    /// of an 8- or 16-bit pixel layer, else `sb` ([`crate::gradient_overlay_frame_in`]).
    gb: Rect,
    /// The frame of a gradient with "Align with layer" off, at the render's scale ([`crate::unaligned_gradient_frame`]).
    unaligned: Option<Rect>,
    /// Linked patterns tile from the effects reference point (else the layer's top-left).
    anchor: (f64, f64),
    /// The enabled effects. Multiple instances: the first listed is on top, so paint in reverse.
    items: Vec<&'a Effect>,
    /// The document depth's levels a dithered gradient is rounded to ([`crate::adjustment_quantum`]);
    /// `None` keeps it in float.
    quantum: Option<f32>,
    /// The document's canvas, when the caller knows it: a region inside it needs no
    /// [`EffectPass::paint_inside_strokes_with`] gate for a fill layer.
    canvas: Option<Rect>,
}

impl<'a> EffectPass<'a> {
    fn new(
        (layer, effects): (&'a Layer, &'a photocraft_doc::Effects),
        maps: &'a FxMaps,
        big: Rect,
        ((sb, gb), unaligned): ((Rect, Rect), Option<Rect>),
        patterns: &'a PreparedPatterns<'a>,
        vstroke: Option<&'a VectorStroke<'a>>,
        (quantum, doc_mode): DepthMode,
    ) -> Self {
        Self {
            layer,
            maps,
            patterns,
            vstroke,
            doc_mode,
            big,
            w: big.width() as usize,
            h: big.height() as usize,
            sb,
            gb,
            unaligned,
            anchor: effects.reference.unwrap_or((f64::from(sb.x0), f64::from(sb.y0))),
            items: effects.items.iter().filter(|e| e.enabled()).collect(),
            quantum,
            canvas: None,
        }
    }

    /// The enabled effects with their indexes, last listed first.
    fn rev(&self) -> impl Iterator<Item = (usize, &'a Effect)> + '_ {
        self.items.iter().copied().enumerate().rev()
    }

    /// Effect `i`'s map `k`, cropped to the region.
    fn fx(&self, i: usize, k: usize) -> Map {
        self.maps.crop(&self.maps.per[i][k], self.big, 0.0)
    }

    /// The vector stroke's layer-mask value at pixel `i` (1 with no mask).
    fn kmask(&self, i: usize) -> f32 {
        self.vstroke.and_then(|v| v.mask).and_then(|m| m.get(i)).copied().unwrap_or(1.0)
    }

    /// Alpha `a` of pixel `i` joined with the vector stroke's.
    fn union(&self, i: usize, a: f32) -> f32 {
        self.vstroke.and_then(|v| v.stroke.px.get(i)).map_or(a, |s| self.kmask(i) * (a + s[3] * (1.0 - a)))
    }

    /// Within an outline (or a split-off vector stroke), or without Transparency Shapes Layer,
    /// the content's own transparency acts like fill opacity: the effects still cover the whole
    /// shape.
    fn relative(&self) -> bool {
        !self.layer.advanced.transparency_shapes || self.maps.outline || self.vstroke.is_some()
    }

    /// The effect shape: the content's alpha (with a split-off vector stroke, `content` is the
    /// unmasked fill and the mask applies to fill ∪ stroke), joined with a filled shape's outline.
    fn effect_shape(&self, content: &Buffer) -> Map {
        let (w, h, big) = (self.w, self.h, self.big);
        // Transparency Shapes Layer off: the shape is the whole layer (its masks, as the maps were
        // built), and the content's own transparency acts like fill opacity within it.
        if !self.layer.advanced.transparency_shapes {
            self.maps.crop(&self.maps.shape, big, 0.0)
        } else if self.maps.outline {
            let o = self.maps.crop(&self.maps.shape, big, 0.0);
            Map { w, h, v: o.v.iter().zip(&content.px).enumerate().map(|(i, (o, p))| o.max(self.union(i, p[3]))).collect() }
        } else if crate::extents::fills_past_canvas(self.layer) {
            // Past the canvas the content stops but the fill doesn't: the maps' shape goes on
            // there (#9048), so an exterior effect isn't painted along the canvas border. The maps'
            // shape is already masked and holds the stroke: joined after the union, as above.
            let o = self.maps.crop(&self.maps.shape, big, 0.0);
            Map { w, h, v: o.v.iter().zip(&content.px).enumerate().map(|(i, (o, p))| o.max(self.union(i, p[3]))).collect() }
        } else {
            Map { w, h, v: content.px.iter().enumerate().map(|(i, p)| self.union(i, p[3])).collect() }
        }
    }

    /// Paints the effects behind the layer: drop shadows, then outer glows.
    fn paint_exterior(&self, work: &mut Buffer, shape: &Map) {
        for (i, e) in self.rev() {
            if let Effect::DropShadow(s) = e {
                let mut m = if distant_drop_shadow(s) { self.maps.crop_distant_shadow(i, self.big) } else { self.fx(i, 0) };
                if s.knocks_out {
                    // The layer hides the shadow beneath it where its fill is see-through (at 100 %
                    // fill in a normal mode it covers it anyway; at 0 % the shape shows the bare
                    // backdrop), and wholly in a mode that blends with it ([`shadow_see_through`]).
                    knock_out_exterior(&mut m, shape, 1.0 - shadow_see_through(self.layer));
                }
                paint_color(work, &m, rgb(&s.color), s.common.blend, s.common.opacity);
            }
        }
        for (i, e) in self.rev() {
            if let Effect::OuterGlow(g) = e {
                let mut m = self.fx(i, 0);
                // The glow is behind the shape, not painted across its interior when Fill is 0 %.
                // Preserve the existing anti-aliased edge when the fill is fully opaque.
                knock_out_exterior(&mut m, shape, self.layer.fill_opacity);
                paint_glow(work, &m, g, self.sb, self.anchor, self.big, self.patterns, None);
            }
        }
    }

    /// Blend Interior Effects as Group: the interior effects (overlays, satin, inner glow) are
    /// combined with the content first, and fill opacity applies to the combination.
    fn interior_group(&self) -> bool {
        groups_interior(self.layer)
    }

    /// The layer's own pixels at fill opacity, with their alpha made relative to `shape`.
    fn layer_pixels_with<A: BufferAlloc>(&self, content: &Buffer, shape: &Map, alloc: &A) -> Result<Buffer, A::Error> {
        let content_fill = if self.interior_group() || fill_in_blend(self.layer) { 1.0 } else { self.layer.fill_opacity };
        let relative = self.relative();
        let lay_alpha = |i: usize, p: &[f32; 4], a: f32| {
            if !inside(a) {
                0.0
            } else if relative {
                content_fill * (self.kmask(i) * p[3] / a).min(1.0)
            } else {
                content_fill
            }
        };
        let mut lay = alloc.filled(self.big, [0.0; 4])?;
        for (i, (out, (p, a))) in lay.px.iter_mut().zip(content.px.iter().zip(&shape.v)).enumerate() {
            *out = [p[0], p[1], p[2], lay_alpha(i, p, *a)];
        }
        Ok(lay)
    }

    /// Paints the interior effects other than strokes and bevels: overlays, satin, inner glow
    /// and inner shadow.
    fn paint_interior(&self, lay: &mut Buffer, shape: &Map) {
        let (w, h, big, sb, anchor, patterns) = (self.w, self.h, self.big, self.sb, self.anchor, self.patterns);
        let full = Map { w, h, v: shape.v.iter().map(|a| if inside(*a) { 1.0 } else { 0.0 }).collect() };
        for (_, e) in self.rev() {
            if let Effect::PatternOverlay { common, name, id, scale, angle, link, phase } = e {
                paint_pattern(lay, &full, patterns, name, id, Placement::overlay(anchor, *link, *phase, *scale, *angle), big, common.blend, common.opacity);
            }
        }
        for (_, e) in self.rev() {
            if let Effect::GradientOverlay { common, gradient, dither, .. } = e {
                let frame = crate::gradient_overlay_box(gradient, self.gb, self.unaligned);
                paint_gradient_overlay(lay, &full, gradient, dither.then_some(self.quantum), frame, common.blend, common.opacity)
            }
        }
        for (_, e) in self.rev() {
            if let Effect::ColorOverlay { common, color } = e {
                paint_color(lay, &full, rgb(color), common.blend, common.opacity);
            }
        }
        for (i, e) in self.rev() {
            if let Effect::Satin(s) = e {
                let m = relative_to_shape(self.fx(i, 0), shape);
                paint_color(lay, &m, rgb(&s.color), s.common.blend, s.common.opacity);
            }
        }
        for (i, e) in self.rev() {
            if let Effect::InnerGlow(g) = e {
                paint_glow(lay, &relative_to_shape(self.fx(i, 0), shape), g, sb, anchor, big, patterns, Some(&full));
            }
        }
        if self.interior_group() {
            for p in &mut lay.px {
                p[3] *= self.layer.fill_opacity.max(0.0);
            }
        }
        for (i, e) in self.rev() {
            if let Effect::InnerShadow(s) = e {
                let m = relative_to_shape(self.fx(i, 0), shape);
                paint_color(lay, &m, rgb(&s.color), s.common.blend, s.common.opacity);
            }
        }
    }

    /// A stroked shape's vector stroke: Photoshop draws it above the fill's clipped layers and
    /// interior effects, below the stroke effect (psd-tools stroke-composite).
    ///
    /// `premerged` is the backdrop (with the exterior effects) and the text gamma when the layer
    /// merged into it before its interior effects ([`premerges_layer`]). The stroke is part of the
    /// layer's own pixels, so it then takes the layer's mode against that backdrop and covers the
    /// interior effects by its coverage; the final merge is Normal (#21901).
    fn paint_vector_stroke(&self, lay: &mut Buffer, shape: &Map, premerged: Option<(&Buffer, f32)>) {
        let Some(vs) = self.vstroke else {
            return;
        };
        // A premerged special-eight stroke takes Fill inside its blend, like the body; its coverage is then whole. At
        // Fill 0 the stroke keeps its whole blend, as without effects (`split_layer_fill`).
        let in_blend = premerged.is_some() && fill_in_blend(self.layer) && !crate::split_layer_fill(self.layer);
        let opacity = if in_blend || crate::split_layer_fill(self.layer) { 1.0 } else { self.layer.fill_opacity };
        let fill = if in_blend { self.layer.fill_opacity } else { 1.0 };
        for (i, ((p, s), a)) in lay.px.iter_mut().zip(&vs.stroke.px).zip(&shape.v).enumerate() {
            if s[3] > 0.0 && inside(*a) {
                let rgb = match premerged.and_then(|(work, gamma)| work.px.get(i).map(|w| (w, gamma))) {
                    Some((w, gamma)) => psblend::composite_fill(self.layer.blend, *w, [s[0], s[1], s[2], 1.0], 1.0, fill, gamma),
                    None => *s,
                };
                let k = (self.kmask(i) * s[3] / a).min(1.0);
                // The Fill-aware blend already holds the backdrop, as the premerged pixel under it does: the stroke
                // replaces that pixel by its coverage, so the backdrop's alpha does not count twice.
                *p = if in_blend { mix_premul(*p, rgb, k) } else { psblend::composite(BlendMode::Normal, *p, [rgb[0], rgb[1], rgb[2], opacity * k], 1.0) };
            }
        }
    }

    /// The distance fields the strokes need, cropped to the region; empty unless `ready` (the
    /// layer has a stroke).
    ///
    /// A stroke's outer edge picks the chamfer or the exact field by its width
    /// ([`stroke_outside_exact`]); both are cropped here, and only the ones a stroke needs exist.
    fn stroke_fields(&self, ready: bool) -> StrokeFields {
        if !ready {
            return StrokeFields::default();
        }
        let (maps, big) = (self.maps, self.big);
        let crop_out = |v: &Option<Vec<f32>>| v.as_ref().map(|b| maps.crop_vec(b, big, FAR));
        StrokeFields {
            din: maps.din.as_ref().map(|a| maps.crop_vec(a, big, 0.0)).unwrap_or_default(),
            dout: crop_out(&maps.dout),
            dout_exact: crop_out(&maps.dout_exact),
            vdout: crop_out(&maps.vdout),
            vdout_exact: crop_out(&maps.vdout_exact),
            vcov: maps.vcov.as_ref().map(|c| maps.crop_vec(c, big, 1.0)),
        }
    }

    /// A gradient stroke aligned with the layer spans the stroke's own extent; one that isn't
    /// spans the canvas, or the layer's effects frame on artboards, as a Gradient Overlay does.
    fn stroke_frame(&self, st: &photocraft_doc::StrokeFx) -> Rect {
        if let FxPaint::Gradient(g) = &st.paint
            && !g.align
            && let Some(frame) = self.unaligned
        {
            return frame;
        }
        self.maps.stroke_frame(st).unwrap_or(self.sb)
    }

    /// A stroke's paint over its coverage `m`, as [`paint_fx`] paints it, with the stroke's own fill
    /// settings (#16766): a gradient's Dither (as Gradient Overlay's, #14901), a pattern's Link with Layer
    /// and phase (as Pattern Overlay's).
    fn paint_stroke_fill(&self, dst: &mut Buffer, m: &Map, st: &photocraft_doc::StrokeFx, blend: BlendMode, opacity: f32) {
        match &st.paint {
            FxPaint::Gradient(g) => paint_gradient(dst, m, g, st.fill.dither.then_some(self.quantum), self.stroke_frame(st), blend, opacity),
            FxPaint::Pattern { name, id, scale } => {
                let place = Placement::anchored(self.anchor, st.fill.link, st.fill.phase, *scale, 0.0);
                paint_pattern(dst, m, self.patterns, name, id, place, self.big, blend, opacity);
            }
            FxPaint::Color(_) => paint_fx(dst, m, &st.paint, self.stroke_frame(st), self.anchor, self.big, blend, opacity, self.patterns),
        }
    }

    /// Strokes. Inside parts are painted over the layer (bottom instance first); outside parts
    /// are slid beneath it, so the first listed (top) instance is processed first.
    ///
    /// Overprint off (Photoshop's default, #15000): where the band lies on the layer's own pixels
    /// it **replaces** them, and the stroke's own blend mode and opacity work on what lies under
    /// the layer (`work`). Measured on the issue's document: Inside 10 at 50 % opacity gives
    /// 64.64.192 in the band and Inside 10 Multiply gives 0.0.128, half blue / blue multiplied
    /// with the grey Background, not with the layer's own orange, which would give 127.64.128 and
    /// 0.0.0. Overprint on paints those latter two: the stroke blends over the layer's own pixels.
    /// [`stroke_overprint_shown`] and [`OPAQUE_EPS`] hold the configurations the issue measured;
    /// every other pixel of the band keeps today's behaviour ([`EffectPass::paint_band_today`]).
    ///
    /// `under` is the backdrop under the layer (`work`), the layer's own `content` and
    /// [`crate::premerges_layer`]: where it holds, `work` already lies in `lay` and a replacement
    /// reveals the backdrop the premerged layer carries.
    fn paint_inside_strokes_with<A: BufferAlloc>(
        &self,
        lay: &mut Buffer,
        under: (&mut Buffer, &Buffer, bool),
        shape: &Map,
        strokes: &[&photocraft_doc::StrokeFx],
        fields: &StrokeFields,
        alloc: &A,
    ) -> Result<(), A::Error> {
        let (work, content, premerge) = under;
        // A fill layer (or a group holding one) renders on past the canvas, where its effect shape
        // (the maps' shape, which the distance field is built from) has ended (#16209): its inside
        // strokes stay within that shape, so the fill past the canvas keeps its colour.
        let gated;
        // Inside the canvas the shapes agree, so the gate is skipped there.
        let past_canvas = !self.canvas.is_some_and(|c| c.contains_rect(&self.big));
        let shape = if !strokes.is_empty() && past_canvas && crate::extents::shape_ends_at_canvas(self.layer) {
            let ends = self.maps.crop(&self.maps.shape, self.big, 0.0);
            gated = Map { w: shape.w, h: shape.h, v: shape.v.iter().zip(&ends.v).map(|(a, e)| a.min(*e)).collect() };
            &gated
        } else {
            shape
        };
        for st in strokes.iter().rev().copied() {
            let (in_w, _) = stroke_widths(st);
            if in_w <= 0.0 {
                continue;
            }
            // The measured Overprint configurations (#15000) take the flag's rule; every other
            // stroke keeps today's path below, unchanged.
            if stroke_overprint_shown(self.layer, st, self.doc_mode) {
                let limit = in_w + 0.5;
                let mut m = Map::new(self.w, self.h, 0.0);
                for ((cov, &a), &distance) in m.v.iter_mut().zip(&shape.v).zip(&fields.din) {
                    *cov = inside_stroke_coverage(a, distance, limit);
                }
                // Split the band: the issue measured whole pixels of it, where the layer's own pixels
                // fully cover the pixel and the backdrop beneath it is opaque. Only those take the
                // Overprint rule. A partly covered edge of the band keeps today's path: a stroke that
                // covers 75 % of a pixel replaces 75 % of the layer there, which blending 75 % of the
                // stroke into the backdrop and compositing the rest of the layer over it is not
                // (`inside_stroke_respects_partial_edge_coverage`).
                // (`lay` is no use for the opacity test: a layer merged into its backdrop before its
                // interior effects paints opaque there even with half-transparent pixels.) `shape` is
                // not enough either: with Transparency Shapes Layer off it is the whole layer, so the
                // content's own alpha decides
                // (`half_transparent_pixels_without_transparency_shapes_layer_ignore_overprint`).
                // `m`, `shown`, `rest` and `content` are all `self.w` x `self.h`, so one `i` indexes them.
                let (w, h) = (self.w, self.h);
                let (mut shown, mut rest) = (Map { w, h, v: alloc.scalar_filled(self.big, 0.0)? }, Map { w, h, v: alloc.scalar_filled(self.big, 0.0)? });
                for (i, cov) in m.v.iter().enumerate() {
                    let whole = *cov >= 1.0 - OPAQUE_EPS
                        && shape.v.get(i).is_some_and(|a| *a >= 1.0 - OPAQUE_EPS)
                        && content.px.get(i).is_some_and(|p| p[3] >= 1.0 - OPAQUE_EPS)
                        && work.px.get(i).is_some_and(|p| p[3] >= 1.0 - OPAQUE_EPS);
                    if whole {
                        shown.v[i] = *cov;
                    } else {
                        rest.v[i] = *cov;
                    }
                }
                if !shown.v.iter().any(|c| *c > 0.0) {
                    self.paint_band_today(lay, &rest, st, premerge, work, alloc)?;
                    continue;
                }
                let (frame, blend, stroke_opacity) = (self.stroke_frame(st), st.common.blend, st.common.opacity);
                if st.overprint {
                    // Overprint on: the stroke over the layer's own pixels (127.64.128 at 50 % opacity
                    // over orange, 0.0.0 in Multiply).
                    paint_fx(lay, &shown, &st.paint, frame, self.anchor, self.big, blend, stroke_opacity, self.patterns);
                } else {
                    // Overprint off: the stroke blended with what lies under the layer (0.0.128 in
                    // Multiply) replaces the layer's own pixels. `lay` carries the result: a knocked-out
                    // band would leave an inner bevel nothing to blend with, and would
                    // come back empty from a premerged layer's final merge (#23867).
                    paint_fx(work, &shown, &st.paint, frame, self.anchor, self.big, blend, stroke_opacity, self.patterns);
                    for ((lp, wp), cov) in lay.px.iter_mut().zip(&work.px).zip(&shown.v) {
                        if *cov > 0.0 {
                            *lp = *wp;
                        }
                    }
                }
                self.paint_band_today(lay, &rest, st, premerge, work, alloc)?;
                continue;
            }
            let limit = in_w + 0.5;
            let opacity = st.common.opacity;
            if let (BlendMode::Normal, FxPaint::Color(color)) = (st.common.blend, &st.paint) {
                // Solid colour is constant, so we can paint and replace in one pass.
                let [r, g, b] = rgb(color);
                for (i, ((pixel, &a), &distance)) in lay.px.iter_mut().zip(&shape.v).zip(&fields.din).enumerate() {
                    let coverage = inside_stroke_coverage(a, distance, limit);
                    let alpha = coverage * opacity;
                    if alpha <= 0.0 {
                        continue;
                    }
                    let paint = psblend::composite(BlendMode::Normal, [0.0; 4], [r, g, b, alpha], 1.0);
                    let bg = if premerge { work.px.get(i).copied() } else { None };
                    replace_under_stroke(pixel, bg, paint, coverage);
                }
                continue;
            }
            let mut m = Map::new(self.w, self.h, 0.0);
            for ((coverage, &a), &distance) in m.v.iter_mut().zip(&shape.v).zip(&fields.din) {
                *coverage = inside_stroke_coverage(a, distance, limit);
            }
            let burst = burst_gradient(st).map(|g| (g, burst_inside(st, &fields.din)));
            let paint_stroke = |dst: &mut Buffer, blend: BlendMode| match &burst {
                Some((g, t)) => paint_burst(dst, &m, g, t, st.fill.dither.then_some(self.quantum), blend, opacity),
                None => self.paint_stroke_fill(dst, &m, st, blend, opacity),
            };
            if st.common.blend == BlendMode::Normal {
                let mut stroke_px = alloc.filled(self.big, [0.0; 4])?;
                paint_stroke(&mut stroke_px, BlendMode::Normal);
                for (i, ((pixel, &paint), &coverage)) in lay.px.iter_mut().zip(&stroke_px.px).zip(&m.v).enumerate() {
                    let bg = if premerge { work.px.get(i).copied() } else { None };
                    replace_under_stroke(pixel, bg, paint, coverage);
                }
            } else {
                paint_stroke(lay, st.common.blend);
            }
        }
        Ok(())
    }

    /// The part of an Overprint-ruled band that is not a whole opaque pixel, painted by today's
    /// rule: a Normal stroke replaces the layer under it, every other mode blends over the layer's
    /// own pixels. The Overprint rule only takes solid-colour strokes, so no burst gradient is
    /// possible here. `premerge` and `work` give the backdrop a premerged layer's replacement
    /// reveals, as [`EffectPass::paint_inside_strokes_with`] does.
    fn paint_band_today<A: BufferAlloc>(
        &self,
        lay: &mut Buffer,
        m: &Map,
        st: &photocraft_doc::StrokeFx,
        premerge: bool,
        work: &Buffer,
        alloc: &A,
    ) -> Result<(), A::Error> {
        if !m.v.iter().any(|c| *c > 0.0) {
            return Ok(());
        }
        if st.common.blend == BlendMode::Normal {
            // A Normal stroke replaces the layer under it instead of blending with it
            // (Photoshop): at 50 % opacity an opaque pixel under the stroke turns into the
            // stroke colour at 50 % alpha, not a 50/50 mix. Where the layer was premerged into
            // the backdrop, replacing it reveals that backdrop beneath the translucent stroke.
            let mut stroke_px = alloc.filled(self.big, [0.0; 4])?;
            self.paint_stroke_fill(&mut stroke_px, m, st, BlendMode::Normal, st.common.opacity);
            for (i, ((p, s), cov)) in lay.px.iter_mut().zip(&stroke_px.px).zip(&m.v).enumerate() {
                if s[3] <= 0.0 {
                    continue;
                }
                let bg = if premerge { work.px.get(i).copied() } else { None };
                replace_under_stroke(p, bg, *s, *cov);
            }
        } else {
            self.paint_stroke_fill(lay, m, st, st.common.blend, st.common.opacity);
        }
        Ok(())
    }

    /// Bevel and emboss effects whose paint is `kind`. Inner ones paint into the layer relative
    /// to its `shape`; the others paint the maps as they are.
    /// Whether Stroke Emboss shades inside the outside-stroke composite instead of over the finished
    /// layer: strokes wholly outside a non-vector-outline shape (#24006). The maps are then an
    /// Outer Bevel of the shape masked to the stroke band (see `build_maps_prepared`).
    fn stroke_emboss_outside(&self) -> bool {
        if self.vector_outline() {
            return false;
        }
        let strokes: Vec<&photocraft_doc::StrokeFx> = self.items.iter().filter_map(|e| if let Effect::Stroke(st) = e { Some(st) } else { None }).collect();
        strokes_outside_only(&strokes)
    }

    fn paint_bevel(&self, target: &mut Buffer, kind: BevelPaint, shape: Option<&Map>) {
        for (i, e) in self.rev() {
            if let Effect::BevelEmboss(b) = e
                && self.maps.bevel_paint[i] == kind
                // Outside-only Stroke Emboss already shaded the stroke's colour in the outside-stroke
                // composite; painting it again over the finished layer would emboss inward (#24006).
                && !(kind == BevelPaint::Both && b.style == BevelStyle::StrokeEmboss && self.stroke_emboss_outside())
            {
                let map = |k: usize| match shape {
                    Some(shape) => relative_to_shape(self.fx(i, k), shape),
                    None => self.fx(i, k),
                };
                paint_color(target, &map(0), rgb(&b.highlight_color), b.highlight.blend, b.highlight.opacity);
                paint_color(target, &map(1), rgb(&b.shadow_color), b.shadow.blend, b.shadow.opacity);
            }
        }
    }

    /// The outside parts of the strokes, blended onto the backdrop beneath the layer with their
    /// own mode. A higher stroke covers the ones below it (Photoshop: a Multiply stroke listed
    /// above a wider Normal stroke multiplies the backdrop, not the lower stroke). Each stroke's
    /// share is its coverage × opacity not yet taken by strokes above; for Normal strokes this
    /// equals stacking them top over bottom.
    fn paint_outside_strokes_with<A: BufferAlloc>(
        &self,
        work: &mut Buffer,
        lay: &Buffer,
        shape: &Map,
        strokes: &[&photocraft_doc::StrokeFx],
        fields: &StrokeFields,
        alloc: &A,
    ) -> Result<(), A::Error> {
        if !strokes.iter().any(|st| stroke_widths(st).1 > 0.0) {
            return Ok(());
        }
        let (w, h) = (self.w, self.h);
        let base = alloc.clone(work)?;
        let mut acc = alloc.filled(self.big, [0.0; 4])?; // premultiplied Σ share·blended
        let mut cover = alloc.scalar_filled(self.big, 0.0)?;
        // Outside-only Stroke Emboss needs the band's geometric union (without stroke opacity or
        // blend): a 0 % opacity stamp still embosses its band, and duplicate transparent stamps
        // must not strengthen it. The paint cover stays separate (#24006, #24034 review). Only an
        // enabled Stroke Emboss shades the band; without one the direct merge below is enough.
        let emboss_outside = self.stroke_emboss_outside() && self.has_stroke_emboss();
        let mut band_geom = emboss_outside.then(|| alloc.scalar_filled(self.big, 0.0)).transpose()?;
        for st in strokes.iter().copied() {
            let (_, out_w) = stroke_widths(st);
            if out_w <= 0.0 {
                continue;
            }
            let share = self.outside_share(st, shape, lay, fields, (&mut cover, band_geom.as_deref_mut()), alloc)?;
            let burst = burst_gradient(st).map(|g| (g, burst_outside(st, outside_field(fields, out_w, self.vector_outline()))));
            // The stroke blended over the backdrop at full coverage.
            let mut blended = alloc.clone(&base)?;
            let mut ones = alloc.scalar_filled(self.big, 0.0)?;
            for (one, &s) in ones.iter_mut().zip(&share) {
                if s > 0.0 {
                    *one = 1.0;
                }
            }
            let ones = Map { w, h, v: ones };
            // The share already carries the Dissolve choice, so the paint itself composites as Normal.
            let paint_blend = if st.common.blend == BlendMode::Dissolve { BlendMode::Normal } else { st.common.blend };
            match &burst {
                Some((g, t)) => paint_burst(&mut blended, &ones, g, t, st.fill.dither.then_some(self.quantum), paint_blend, 1.0),
                None => self.paint_stroke_fill(&mut blended, &ones, st, paint_blend, 1.0),
            }
            for ((a, b), s) in acc.px.iter_mut().zip(&blended.px).zip(&share) {
                if *s > 0.0 {
                    for c in 0..3 {
                        a[c] += s * b[c] * b[3];
                    }
                    a[3] += s * b[3];
                }
            }
        }
        if let Some(band_geom) = band_geom {
            // Rebuild the composited stroke colour at full band coverage, shade it with the
            // outside Stroke Emboss once, then composite by the band coverage: painting into each
            // stroke's blended buffer diluted the shading by the stroke's opacity and dropped a
            // transparent or Dissolve stroke's emboss (#24034 review). The weight is the larger of
            // the geometric band and the stacked paint coverage: paint stacking can exceed the
            // geometry (two opaque stamps over one band), while duplicate transparency must not.
            let mut band = alloc.filled(self.big, [0.0; 4])?;
            for ((((out, p), a), &c), &g) in band.px.iter_mut().zip(&base.px).zip(&acc.px).zip(&cover).zip(&band_geom) {
                let b = c.max(g).min(1.0);
                if b <= 0.0 {
                    continue;
                }
                let k = (1.0 - c / b).max(0.0);
                let alpha = p[3] * k + a[3] / b;
                if alpha > 0.0 {
                    *out = [(p[0] * p[3] * k + a[0] / b) / alpha, (p[1] * p[3] * k + a[1] / b) / alpha, (p[2] * p[3] * k + a[2] / b) / alpha, alpha.min(1.0)];
                }
            }
            for (i, e) in self.rev() {
                if let Effect::BevelEmboss(b) = e
                    && b.style == BevelStyle::StrokeEmboss
                {
                    paint_color(&mut band, &self.fx(i, 0), rgb(&b.highlight_color), b.highlight.blend, b.highlight.opacity);
                    paint_color(&mut band, &self.fx(i, 1), rgb(&b.shadow_color), b.shadow.blend, b.shadow.opacity);
                }
            }
            for (((p, s), &c), &g) in work.px.iter_mut().zip(&band.px).zip(&cover).zip(&band_geom) {
                let b = c.max(g).min(1.0);
                if b <= 0.0 {
                    continue;
                }
                let k = 1.0 - b;
                let alpha = p[3] * k + s[3] * b;
                if alpha > 0.0 {
                    *p = [
                        (p[0] * p[3] * k + s[0] * s[3] * b) / alpha,
                        (p[1] * p[3] * k + s[1] * s[3] * b) / alpha,
                        (p[2] * p[3] * k + s[2] * s[3] * b) / alpha,
                        alpha.min(1.0),
                    ];
                }
            }
            return Ok(());
        }
        for ((p, a), c) in work.px.iter_mut().zip(&acc.px).zip(&cover) {
            if *c <= 0.0 {
                continue;
            }
            let k = 1.0 - c.min(1.0);
            let alpha = p[3] * k + a[3];
            if alpha > 0.0 {
                *p = [(p[0] * p[3] * k + a[0]) / alpha, (p[1] * p[3] * k + a[1]) / alpha, (p[2] * p[3] * k + a[2]) / alpha, alpha.min(1.0)];
            }
        }
        Ok(())
    }

    /// Whether an enabled Stroke Emboss will shade the outside stroke band: without one the
    /// outside-stroke pass needs no geometric band or reconstruction (#24034 review).
    fn has_stroke_emboss(&self) -> bool {
        self.items.iter().any(|e| matches!(e, Effect::BevelEmboss(b) if b.style == BevelStyle::StrokeEmboss))
    }

    /// `true` for shape layers without a filled outline, whose vector outline is stroked.
    fn vector_outline(&self) -> bool {
        matches!(self.layer.content, photocraft_doc::LayerContent::Shape(_)) && !self.maps.outline
    }

    /// The share of each pixel an outside stroke `st` (outside width `out_w`) takes: its coverage
    /// × opacity not yet taken by the strokes above, which `accum.0` accumulates. When `accum.1`
    /// is given, also accumulates the geometric band union (without stroke opacity or blend) for
    /// an outside Stroke Emboss to shade even a transparent stroke: nested bands take their
    /// widest coverage, so duplicate stamps never widen it.
    fn outside_share<A: BufferAlloc>(
        &self,
        st: &photocraft_doc::StrokeFx,
        shape: &Map,
        lay: &Buffer,
        fields: &StrokeFields,
        accum: (&mut [f32], Option<&mut [f32]>),
        alloc: &A,
    ) -> Result<Vec<f32>, A::Error> {
        let (cover, mut band) = accum;
        let (_, out_w) = stroke_widths(st);
        let (w, big) = (self.w, self.big);
        // Shape layers without a filled outline stroke their vector outline, estimated from local
        // coverage; every other layer strokes its shape. The width then picks the field.
        let vector_outline = self.vector_outline();
        // Shape layers: Photoshop strokes the vector outline (estimated from local coverage
        // for unfilled shapes); the stroke never shows through the shape's pixels. Along a
        // filled shape's outline it covers the part of each edge pixel outside the path.
        let d = outside_field(fields, out_w, vector_outline);
        let estimated = if vector_outline { fields.vcov.as_deref() } else { None };
        let mut share = alloc.scalar_filled(self.big, 0.0)?;
        let premerge = premerges_layer(self.layer);
        for (i, sh) in share.iter_mut().enumerate() {
            let coverage = (out_w + 0.5 - d[i]).clamp(0.0, 1.0);
            // An unfilled outline has no path to measure an edge pixel against: its coverage is
            // estimated from its neighbours, so the stroke fills the rest of the pixel beneath
            // the edge (a hard 0 here let the backdrop show between a line and its stroke).
            // A premerged layer already holds its backdrop: its stroke never doubles that share
            // (none beneath a vector outline, the whole band beneath a shape's own pixels).
            let geom = if inside(shape.v[i]) {
                if premerge {
                    if vector_outline { 0.0 } else { coverage }
                } else {
                    // A vector outline with no estimate (a soft fill) counts as fully covered.
                    let cov = if vector_outline { estimated.and_then(|c| c.get(i)).copied().unwrap_or(1.0) } else { shape.v[i] };
                    coverage * outline_share(cov, lay.px[i][3])
                }
            } else {
                coverage
            };
            let mut k = geom * st.common.opacity;
            if st.common.blend == BlendMode::Dissolve {
                let (x, y) = (i64::from(big.x0) + (i % w) as i64, i64::from(big.y0) + (i / w) as i64);
                k = if k > 0.0 && dissolves_in(x, y, k) { 1.0 } else { 0.0 };
            }
            if let Some(u) = band.as_deref_mut() {
                u[i] = u[i].max(geom);
            }
            *sh = k * (1.0 - cover[i]);
            cover[i] += *sh;
        }
        Ok(share)
    }

    /// Writes the finished stack `work` into `backdrop` (over `before`) at layer opacity.
    fn write_back(&self, backdrop: &mut Buffer, before: &Buffer, work: &Buffer) {
        let (big, w) = (self.big, self.w);
        let rect = backdrop.rect;
        let op = self.layer.opacity;
        for y in rect.y0..rect.y1 {
            for x in rect.x0..rect.x1 {
                let i = ((y - rect.y0) as usize) * rect.width() as usize + (x - rect.x0) as usize;
                let a = before.px[i];
                let b = if x >= big.x0 && x < big.x1 && y >= big.y0 && y < big.y1 { work.px[((y - big.y0) as usize) * w + (x - big.x0) as usize] } else { a };
                backdrop.px[i] = if self.layer.blend == BlendMode::Dissolve {
                    // Dissolve applies layer opacity to the completed interior/exterior effect
                    // stack as pixel coverage, not continuous gray interpolation (#3051).
                    if crate::dissolve_noise(x, y) < op { b } else { a }
                } else {
                    mix_premul(a, b, op)
                };
            }
        }
    }
}

/// Coverage of an outside stroke beneath a filled shape's edge pixel, for a pixel the outline
/// covers `cov` of and the layer (with its interior effects) ends at alpha `l`. Photoshop treats
/// the stroke and the shape as disjoint areas: the stroke fills the part outside the path and
/// the layer adds its own alpha (psd-tools stroke-effects: a 58 % covered edge pixel of an
/// opaque fill ends opaque, one of a faded fill at 42 % + its alpha). Composited beneath the
/// layer, `share + l (1 - share) = (1 - cov) + l`.
pub fn outline_share(cov: f32, l: f32) -> f32 {
    let outside = (1.0 - cov.clamp(0.0, 1.0)).max(0.0);
    if outside <= 1e-6 {
        return 0.0;
    }
    let rest = 1.0 - l.clamp(0.0, 1.0);
    if rest <= 1e-6 { 1.0 } else { (outside / rest).min(1.0) }
}

/// The distance field an outside stroke of width `out_w` reads (`vector_outline`: the stroked
/// vector outline's; the width picks the exact field or the chamfer one).
fn outside_field(fields: &StrokeFields, out_w: f32, vector_outline: bool) -> &[f32] {
    match (vector_outline, stroke_outside_exact(out_w)) {
        (true, true) => fields.vdout_exact.as_deref(),
        (true, false) => fields.vdout.as_deref(),
        (false, true) => fields.dout_exact.as_deref(),
        (false, false) => fields.dout.as_deref(),
    }
    .unwrap_or_default()
}

/// The gradient of a Shape Burst stroke, whose positions follow the stroke's outline.
fn burst_gradient(st: &photocraft_doc::StrokeFx) -> Option<&photocraft_doc::Gradient> {
    match &st.paint {
        FxPaint::Gradient(g) if g.style == photocraft_doc::GradientStyle::ShapeBurst => Some(g),
        _ => None,
    }
}

/// Sample Shape Burst on the inside part of the stroke, from the layer's edge or, for a
/// Center stroke, from the stroke's inner border.
fn burst_inside(st: &photocraft_doc::StrokeFx, din: &[f32]) -> impl Fn(usize) -> f32 {
    let (in_w, _) = stroke_widths(st);
    let center = st.position == StrokePosition::Center;
    let size = st.size;
    move |i| din.get(i).map_or(0.0, |&d| shape_burst_t(if center { in_w - d } else { d }, size, center))
}

/// Sample Shape Burst on the outside part, measuring from the stroke's outer border.
fn burst_outside(st: &photocraft_doc::StrokeFx, dout: &[f32]) -> impl Fn(usize) -> f32 {
    let (_, out_w) = stroke_widths(st);
    let center = st.position == StrokePosition::Center;
    let size = st.size;
    move |i| dout.get(i).map_or(0.0, |&d| shape_burst_t(out_w - d, size, center))
}

/// (inside width, outside width) of a stroke.
pub fn stroke_widths(st: &photocraft_doc::StrokeFx) -> (f32, f32) {
    match st.position {
        StrokePosition::Outside => (0.0, st.size),
        StrokePosition::Inside => (st.size, 0.0),
        StrokePosition::Center => (st.size / 2.0, st.size / 2.0),
    }
}

/// Pixel bounds of the nonempty samples in a render window.
pub(crate) fn stroke_shape_bounds(samples: &[f32], rect: Rect) -> Rect {
    let (w, h) = (rect.width() as usize, rect.height() as usize);
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0usize, 0usize);
    for y in 0..h {
        for x in 0..w {
            if samples[y * w + x] > INSIDE_EPS {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
            }
        }
    }
    if x0 == usize::MAX {
        return Rect::EMPTY;
    }
    Rect::new(rect.x0 + x0 as i32, rect.y0 + y0 as i32, rect.x0 + x1 as i32, rect.y0 + y1 as i32)
}

pub(crate) fn stroke_frame_from_bounds(shape: Rect, out_w: f32, empty: Rect) -> Rect {
    if shape.is_empty() {
        return empty;
    }
    let grow = if out_w.is_finite() { (out_w.min(MAX_REACH).ceil() as i32 - 1).max(0) } else { 0 };
    shape.inflate(grow)
}

fn stroke_frame(bounds: Rect, out_w: f32, rect: Rect) -> Rect {
    stroke_frame_from_bounds(bounds, out_w, rect)
}

/// A stroked shape's vector stroke, composited apart from its fill (which the compositor then
/// passes unmasked): the stroke's pixels over the render rect and the layer's mask values.
pub(crate) struct VectorStroke<'a> {
    pub stroke: &'a Buffer,
    pub mask: Option<&'a [f32]>,
}

/// Premultiplied linear interpolation between two straight-alpha pixels.
fn mix_premul(a: [f32; 4], b: [f32; 4], k: f32) -> [f32; 4] {
    let alpha = a[3] + (b[3] - a[3]) * k;
    if alpha <= 0.0 {
        return [0.0; 4];
    }
    let mut out = [0.0; 4];
    for c in 0..3 {
        out[c] = (a[c] * a[3] + (b[c] * b[3] - a[c] * a[3]) * k) / alpha;
    }
    out[3] = alpha;
    out
}

fn mix_premul_gamma(a: [f32; 4], b: [f32; 4], k: f32, gamma: f32) -> [f32; 4] {
    let lab = gamma == 1.0 && psblend::LAB_MIX.with(|l| l.get());
    if gamma == 1.0 && !lab {
        return mix_premul(a, b, k);
    }
    let alpha = a[3] + (b[3] - a[3]) * k;
    if alpha <= 0.0 {
        return [0.0; 4];
    }
    let wa = (1.0 - k) * a[3] / alpha;
    let wb = k * b[3] / alpha;
    if lab {
        if wa > 0.0 && wb > 0.0 {
            let la = photocraft_color::convert::srgb_to_lab([a[0], a[1], a[2]]);
            let lb = photocraft_color::convert::srgb_to_lab([b[0], b[1], b[2]]);
            let m: [f32; 3] = std::array::from_fn(|i| la[i] * wa + lb[i] * wb);
            let r = photocraft_color::convert::lab_to_srgb(m);
            return [r[0], r[1], r[2], alpha];
        }
        return mix_premul(a, b, k);
    }
    let mut out = [0.0; 4];
    for c in 0..3 {
        out[c] = psblend::text_decode(wa * psblend::text_encode(a[c], gamma) + wb * psblend::text_encode(b[c], gamma), gamma);
    }
    out[3] = alpha;
    out
}

#[cfg(test)]
mod outside_stroke_allocation_tests {
    use super::*;
    use photocraft_color::{Color, PixelFormat};
    use photocraft_doc::{FxCommon, StrokeFx};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct RejectFilled;

    impl BufferAlloc for RejectFilled {
        type Error = &'static str;

        fn filled(&self, _rect: Rect, _color: [f32; 4]) -> Result<Buffer, Self::Error> {
            Err("outside stroke accumulator")
        }

        fn clone(&self, buffer: &Buffer) -> Result<Buffer, Self::Error> {
            buffer.try_clone().map_err(|_| "clone allocation")
        }

        fn scalar_filled(&self, _rect: Rect, _value: f32) -> Result<Vec<f32>, Self::Error> {
            Err("outside stroke scalar allocation")
        }
    }

    struct FailScalarAt {
        fail_at: usize,
        attempts: AtomicUsize,
    }

    impl BufferAlloc for FailScalarAt {
        type Error = usize;

        fn filled(&self, rect: Rect, color: [f32; 4]) -> Result<Buffer, Self::Error> {
            Ok(Buffer::filled(rect, color))
        }

        fn clone(&self, buffer: &Buffer) -> Result<Buffer, Self::Error> {
            Ok(buffer.clone())
        }

        fn scalar_filled(&self, rect: Rect, value: f32) -> Result<Vec<f32>, Self::Error> {
            let attempt = self.attempts.fetch_add(1, Ordering::Relaxed) + 1;
            if attempt == self.fail_at {
                return Err(attempt);
            }
            Ok(photocraft_raster::scratch::take(rect.width() as usize * rect.height() as usize, value))
        }
    }

    #[test]
    fn enabled_outside_stroke_scalar_allocation_failures_preserve_pixels() {
        let rect = Rect::new(0, 0, 4, 4);
        let mut layer = Layer::raster("outside stroke", PixelFormat::RGBA8);
        layer.effects.items.push(Effect::Stroke(StrokeFx {
            common: FxCommon::new(BlendMode::Normal, 1.0),
            size: 1.0,
            position: StrokePosition::Outside,
            paint: FxPaint::Color(Color::rgb(0.0, 0.0, 1.0)),
            overprint: false,
            fill: Default::default(),
        }));
        let mut shape = Map::new(4, 4, 0.0);
        for (index, value) in shape.v.iter_mut().enumerate() {
            if matches!(index, 5 | 6 | 9 | 10) {
                *value = 1.0;
            }
        }
        let patterns = PreparedPatterns::new(&[], PREPARED_PATTERN_BYTES);
        let texture = TextureCtx { rect, patterns: &[], anchor: (0.0, 0.0) };
        let maps = build_maps(&layer, shape.v.clone(), rect, &GlobalLight::default(), &texture);
        let pass =
            EffectPass::new((&layer, &layer.effects), &maps, rect, ((rect, rect), Some(rect)), &patterns, None, (None, photocraft_color::ColorMode::Rgb));
        let strokes: Vec<_> = layer.effects.items.iter().filter_map(|effect| if let Effect::Stroke(stroke) = effect { Some(stroke) } else { None }).collect();
        assert!(strokes.iter().any(|stroke| stroke_widths(stroke).1 > 0.0));
        let fields = pass.stroke_fields(true);
        let mut lay = Buffer::filled(rect, [0.0; 4]);
        for (pixel, alpha) in lay.px.iter_mut().zip(&shape.v) {
            pixel[3] = *alpha;
        }
        let original = Buffer::filled(rect, [1.0; 4]);

        // The three scalar allocations are the accumulated cover, this stroke's share, and the
        // paint-coverage map. Each failure is returned before any work pixels are written back.
        for fail_at in 1..=3 {
            let allocator = FailScalarAt { fail_at, attempts: AtomicUsize::new(0) };
            let mut work = original.clone();
            assert_eq!(pass.paint_outside_strokes_with(&mut work, &lay, &shape, &strokes, &fields, &allocator), Err(fail_at),);
            assert_eq!(allocator.attempts.load(Ordering::Relaxed), fail_at);
            assert_eq!(work, original, "a rejected scalar scratch buffer cannot publish partial stroke pixels");
        }
    }

    #[test]
    fn enabled_outside_stroke_accumulator_propagates_allocation_failure_and_preserves_pixels() {
        let rect = Rect::new(0, 0, 4, 4);
        let mut layer = Layer::raster("outside stroke", PixelFormat::RGBA8);
        layer.effects.items.push(Effect::Stroke(StrokeFx {
            common: FxCommon::new(BlendMode::Normal, 1.0),
            size: 1.0,
            position: StrokePosition::Outside,
            paint: FxPaint::Color(Color::rgb(0.0, 0.0, 1.0)),
            overprint: false,
            fill: Default::default(),
        }));
        let mut shape = Map::new(4, 4, 0.0);
        for (index, value) in shape.v.iter_mut().enumerate() {
            if matches!(index, 5 | 6 | 9 | 10) {
                *value = 1.0;
            }
        }
        let patterns = PreparedPatterns::new(&[], PREPARED_PATTERN_BYTES);
        let texture = TextureCtx { rect, patterns: &[], anchor: (0.0, 0.0) };
        let maps = build_maps(&layer, shape.v.clone(), rect, &GlobalLight::default(), &texture);
        let pass =
            EffectPass::new((&layer, &layer.effects), &maps, rect, ((rect, rect), Some(rect)), &patterns, None, (None, photocraft_color::ColorMode::Rgb));
        let strokes: Vec<_> = layer.effects.items.iter().filter_map(|effect| if let Effect::Stroke(stroke) = effect { Some(stroke) } else { None }).collect();
        assert!(strokes.iter().any(|stroke| stroke_widths(stroke).1 > 0.0));
        let fields = pass.stroke_fields(true);
        let mut lay = Buffer::filled(rect, [0.0; 4]);
        for (pixel, alpha) in lay.px.iter_mut().zip(&shape.v) {
            pixel[3] = *alpha;
        }
        let original = Buffer::filled(rect, [1.0; 4]);
        let mut failed = original.clone();
        assert_eq!(pass.paint_outside_strokes_with(&mut failed, &lay, &shape, &strokes, &fields, &RejectFilled), Err("outside stroke accumulator"));
        assert_eq!(failed, original, "a rejected accumulator cannot publish partial stroke pixels");
        let mut legacy = original.clone();
        pass.paint_outside_strokes_with(&mut legacy, &lay, &shape, &strokes, &fields, &InfallibleBufferAlloc).unwrap();
        let mut fallible = original.clone();
        pass.paint_outside_strokes_with(&mut fallible, &lay, &shape, &strokes, &fields, &crate::FallibleBufferAlloc).unwrap();
        assert_ne!(legacy, original, "the enabled outside stroke must actually paint");
        assert_eq!(fallible, legacy);
    }
}

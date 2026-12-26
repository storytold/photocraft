//! Layer styles in the Free Transform live preview (#3653).
//!
//! The box previews the moving pixels as a texture on a mesh, which leaves the layer's style out:
//! Stroke, Drop Shadow and the rest would vanish while the box was open. Baking the style into
//! that texture would go wrong as soon as the box scales or turns, because a style isn't
//! transformed with its layer: it is drawn again from the layer's new shape (a stroke keeps its
//! width, a shadow its angle and distance). So a styled layer is composited instead. The
//! framework's `StyledPreview` plans the work (resolution, budget, reach), resamples the moving
//! texels through the box and keeps the result; [`LayerStyleSource`] is the compositor it asks:
//! the style is laid over the resampled texels by the CPU compositor's `composite_with_effects`
//! (the code that draws the layer once the transform is applied).
//!
//! A layer whose own blend mode reaches the layers under it (#11588: black on a Screen layer used to
//! preview black) is composited over those layers: the preview document, or only its group's own
//! layers inside a Normal group. The box then draws only what the layer changes there, since the
//! canvas shows those layers already. A Normal layer with an inside stroke that takes the
//! compositor's Overprint rule goes the same way: the rule reads what is under the layer. Otherwise the composite is drawn over transparency with
//! Normal blending, like the mesh it replaces.
//!
//! A layer with an unlinked mask goes the same way, with or without a style (#4560): its mask stays
//! where it is while the pixels move, so it can't be carried by the moving texels. [`PlacedMask`]
//! reads it in document space and clips the resampled pixels with it, as the commit will. The masks
//! of the groups around the moving layer stay in place too, linked or not, and clip the composite
//! with its style (#27058). Where such a mask lets a part of the group through (a soft edge, a
//! lowered density), the group's own layers under the moving one show through a little more than
//! after the commit, as the canvas under the box holds them with the mask applied already.

use craft::imaging::ui::transform_preview::{StylePlan, StyledContent, StyledSource};
use craft::ui::canvas::PixelRect;
use egui::{Color32, ColorImage};
use photocraft_color::{BlendMode, PixelFormat};
use photocraft_compose::Buffer;
use photocraft_compose::effects::{self, TextureCtx};
use photocraft_compose::psblend;
use photocraft_doc::{Document, Effect, Layer, LayerContent, LayerId, LayerMask, VectorMask};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use std::sync::{Arc, Mutex, PoisonError};

use crate::PhotocraftApp;

/// Rough cost of compositing one work pixel with `layer`'s style, in nanoseconds: measured per
/// effect at default settings on an Apple M3 Pro, release build. A Stroke costs the most by far
/// (two chamfer distance fields over the whole composite, 46 ns whatever its width); shadows and
/// glows build one blurred map (5 to 7 ns), Satin and Bevel & Emboss a little more (8 to 14 ns)
/// and overlays next to nothing. Resampling, laying the style on and the upload add about 12 ns,
/// and an unlinked mask that clips the pixels (copying them, a read of the mask and a multiply)
/// about 4 ns more, as the clipping group's own lookup is counted.
pub fn pixel_cost_ns(layer: &Layer) -> f64 {
    let enabled = || layer.effects.items.iter().filter(|e| layer.effects.enabled && e.enabled());
    let maps: f64 = enabled()
        .map(|e| match e {
            Effect::Stroke(_) | Effect::ColorOverlay { .. } | Effect::GradientOverlay { .. } | Effect::PatternOverlay { .. } => 1.0,
            Effect::Satin(_) | Effect::BevelEmboss(_) => 12.0,
            Effect::DropShadow(_) | Effect::InnerShadow(_) | Effect::OuterGlow(_) | Effect::InnerGlow(_) => 6.0,
        })
        .sum();
    // Every Stroke reads the same two distance fields.
    let fields = if enabled().any(|e| matches!(e, Effect::Stroke(_))) { 46.0 } else { 0.0 };
    let placed = if has_placed_mask(layer) { 4.0 } else { 0.0 };
    12.0 + maps + fields + placed
}

/// The moving layer as the compositor styles it at `scale`: its style at that scale with its
/// opacity, fill and Advanced Blending, over plain pixels (the texels are rendered already, with
/// the linked masks applied: the unlinked ones stay in place and clip them in [`PlacedMask`]).
/// Effects switched off as a whole are left out, as the compositor leaves them out
/// (`photocraft_compose::effects::has_effects`); the effects pass itself only reads each effect's
/// own switch.
pub fn work_layer(layer: &Layer, scale: f64) -> Layer {
    let mut l = layer.clone();
    if !l.effects.enabled {
        l.effects.items.clear();
    }
    l.content = LayerContent::Raster(Surface::new(PixelFormat::RGBA8));
    l.mask = None;
    l.vector_mask = None;
    l.fill_cache = None;
    l.blend = BlendMode::Normal;
    photocraft_engine::image_cmds::scale_effects_preview(&mut l.effects, scale as f32);
    l.effects.reference = l.effects.reference.map(|(x, y)| (x * scale, y * scale));
    l
}

/// The Free Transform session's moving layer as the framework's styled preview composites it.
pub struct LayerStyleSource<'a> {
    /// The document: its global light and patterns.
    doc: &'a Document,
    /// The moving layer as it is now: its style, opacity, fill and Advanced Blending, so edits
    /// made while the box is open show.
    layer: &'a Layer,
    /// Changes whenever the document or the layer's opacity, fill or blend mode does.
    revision: u64,
    /// The layers under the moving one when its blend mode or its stroke reaches them ([`blends_with_backdrop`]).
    under: Option<Under<'a>>,
    /// The document columns the commit keeps ([`committed_columns`](crate::transform_tool::committed_columns)).
    columns: Option<(f64, f64)>,
    /// Only the selected part of the layer moves: its style belongs to that part and the rest
    /// together, so the moving pixels are drawn without it.
    part: bool,
}

/// The layers a blend mode meets: the preview document (or one group of it), and the render of it
/// kept between composites.
#[derive(Clone, Copy)]
struct Under<'a> {
    doc: &'a Arc<Document>,
    backdrop: &'a Backdrop,
    /// The group whose own layers the mode meets, when the moving layer is inside one that
    /// composites its children apart.
    group: Option<LayerId>,
}

impl<'a> LayerStyleSource<'a> {
    /// The source of the open session's moving layer. `None` for a layer without a style, an
    /// unlinked mask, a masked group around it or a blend mode that reaches the layers under it
    /// (also once they are switched off while the box is open) or a hidden one: the bare pixels are
    /// drawn instead. The selected part of a layer is composited only for the groups' masks.
    pub fn new(app: &'a PhotocraftApp) -> Option<Self> {
        let (t, pv) = (app.ui.transform.as_ref()?, app.transform_preview.as_ref()?);
        let st = app.session.active().filter(|st| st.doc.id == pv.doc.id)?;
        let id = LayerId(t.layer);
        // The clipping group is looked up for a layer that moves whole only.
        let part = !pv.moves_whole();
        let scope = if part { None } else { blend_scope(&st.doc, id) };
        let layer = st.doc.layer(id).filter(|l| l.visible)?;
        let own = !part && (scope.is_some() || effects::has_effects(layer) || has_placed_mask(layer));
        if !own && !in_masked_group(&st.doc, id) {
            return None;
        }
        let under = scope.map(|group| Under { doc: &pv.doc, backdrop: pv.backdrop(), group });
        let columns = crate::transform_tool::committed_columns(app);
        Some(Self { doc: &st.doc, layer, revision: revision_of(st.revision, layer), under, columns, part })
    }
}

/// Whether `layer` has an enabled mask that is not linked to it: a mask that stays in place while
/// a transform moves the layer's pixels.
pub(crate) fn has_placed_mask(layer: &Layer) -> bool {
    layer.mask.as_ref().is_some_and(|m| m.enabled && !m.linked) || layer.vector_mask.as_ref().is_some_and(|v| v.enabled && !v.linked)
}

/// The groups holding layer `id` of `doc`, innermost first.
fn groups_around(doc: &Document, id: LayerId) -> impl Iterator<Item = &Layer> {
    let index = doc.layers.index();
    std::iter::successors(index.parent(id), move |g| index.parent(*g)).filter_map(|g| doc.layer(g))
}

/// Whether an enabled pixel mask can hide something: one never painted on (imported groups often
/// carry it) reveals everything.
fn hides(mask: &LayerMask) -> bool {
    mask.enabled && (mask.surface.tile_count() > 0 || mask.surface.default_pixel().first().is_none_or(|v| *v < 0.999))
}

/// Whether an enabled mask of a group around layer `id` hides parts of the layer.
pub(crate) fn in_masked_group(doc: &Document, id: LayerId) -> bool {
    groups_around(doc, id).any(|g| g.mask.as_ref().is_some_and(hides) || g.vector_mask.as_ref().is_some_and(|v| v.enabled))
}

/// Whether layer `id` is in a group with an enabled mask, also one that reveals everything, and a
/// group around it has effects. Those are built from what the masks leave of the group's content,
/// so the finished pixels can't be clipped instead.
pub(crate) fn in_styled_masked_group(doc: &Document, id: LayerId) -> bool {
    let masked = |g: &Layer| g.mask.as_ref().is_some_and(|m| m.enabled) || g.vector_mask.as_ref().is_some_and(|v| v.enabled);
    groups_around(doc, id).any(masked) && groups_around(doc, id).any(effects::has_effects)
}

/// Whether a group around layer `id` has a mask, switched on or not: the box then composites the
/// layer's pixels, so the mask can be switched while the box is open.
pub(crate) fn in_group_with_mask(doc: &Document, id: LayerId) -> bool {
    groups_around(doc, id).any(|g| g.mask.is_some() || g.vector_mask.is_some())
}

/// A layer's enabled unlinked masks in document space, as the compositor applies them (density,
/// feather, the vector mask and the pixel mask together): they stay where they are while the box
/// moves the pixels, and clip them there.
pub(crate) struct PlacedMask {
    surface: Surface,
    density: f32,
}

impl PlacedMask {
    /// `layer`'s enabled unlinked masks over `canvas`. With `hiding`, only those that hide the
    /// layer's style (Layer / Vector Mask Hides Effects on a styled layer), which clip the
    /// composite; else the others, which shape the pixels the style is drawn from. `None` when
    /// no such mask is there.
    pub(crate) fn of(layer: &Layer, canvas: Rect, hiding: bool) -> Option<Self> {
        let styled = effects::has_effects(layer);
        let a = &layer.advanced;
        Self::select(layer, canvas, |pixel| (styled && if pixel { a.layer_mask_hides_effects } else { a.vector_mask_hides_effects }) == hiding)
    }

    /// All of `layer`'s enabled unlinked masks over `canvas`, whatever they do to its style: Warp
    /// mode draws no composite, so its texels carry them.
    pub(crate) fn all(layer: &Layer, canvas: Rect) -> Option<Self> {
        Self::select(layer, canvas, |_| true)
    }

    /// The enabled masks of the groups around layer `id`, one per masked group. A group stays while
    /// a layer in it moves, so its masks stay too, also those linked to the group.
    pub(crate) fn around(doc: &Document, id: LayerId) -> Vec<Self> {
        let canvas = doc.bounds();
        groups_around(doc, id).filter_map(|g| Self::enabled(g, canvas, hides, |_| true)).collect()
    }

    /// `layer`'s enabled unlinked masks over `area` that `keep` takes (`true` asks for the pixel
    /// mask, `false` for the vector mask).
    fn select(layer: &Layer, area: Rect, keep: impl Fn(bool) -> bool) -> Option<Self> {
        Self::enabled(layer, area, |m| !m.linked && keep(true), |v| !v.linked && keep(false))
    }

    /// `layer`'s enabled masks over `area` that `pixel` and `vector` take.
    fn enabled(layer: &Layer, area: Rect, pixel: impl Fn(&LayerMask) -> bool, vector: impl Fn(&VectorMask) -> bool) -> Option<Self> {
        let mut only = Layer::new(layer.name.clone(), LayerContent::Raster(Surface::new(PixelFormat::RGBA8)));
        only.id = layer.id;
        only.mask = layer.mask.clone().filter(|m| m.enabled && pixel(m));
        only.vector_mask = layer.vector_mask.clone().filter(|v| v.enabled && vector(v));
        if only.mask.is_none() && only.vector_mask.is_none() {
            return None;
        }
        // A vector mask or a feather: the compositor's combined mask. A plain pixel mask: its
        // values with the density.
        if let Some(surface) = photocraft_compose::masks::combined_mask(&only, area) {
            return Some(Self { surface, density: 1.0 });
        }
        only.mask.map(|m| Self { surface: m.surface, density: m.density })
    }

    /// How much the mask lets through where it reads `value`, 0 to 1.
    fn passes(&self, value: f32) -> f32 {
        (1.0 - self.density * (1.0 - value)).clamp(0.0, 1.0)
    }

    /// Clip `px` (straight-alpha texels of `rect`, row by row, in work pixels at `scale` work
    /// pixels per document pixel) with the mask: each texel by the document pixel under its centre.
    pub(crate) fn clip(&self, px: &mut [[f32; 4]], rect: Rect, scale: f64) {
        let width = rect.width() as usize;
        if width == 0 || !(scale.is_finite() && scale > 0.0) {
            return;
        }
        let doc = |v: i32| ((f64::from(v) + 0.5) / scale).floor() as i32;
        // The document columns the rows cover: the mask is read once per row, a tile lookup per run.
        let (first, last) = (doc(rect.x0), doc(rect.x1.saturating_sub(1)));
        let Ok(columns) = usize::try_from(i64::from(last) - i64::from(first) + 1) else { return };
        // Reduced (fewer texels than columns), the texels skip columns: only those under them are read.
        let dense = columns <= width;
        bands(px, width * BAND_ROWS, |i, band| {
            let y0 = rect.y0.saturating_add((i * BAND_ROWS) as i32);
            let mut row = vec![0.0; if dense { columns } else { 0 }];
            let mut read = None;
            for (r, line) in band.chunks_mut(width).enumerate() {
                let y = doc(y0.saturating_add(r as i32));
                if !dense {
                    for (j, p) in line.iter_mut().enumerate() {
                        p[3] *= self.passes(self.surface.sample_channel(doc(rect.x0.saturating_add(j as i32)), y, 0));
                    }
                    continue;
                }
                if read != Some(y) {
                    self.surface.sample_row_strided(y, first, 1, 0, &mut row);
                    read = Some(y);
                }
                for (j, p) in line.iter_mut().enumerate() {
                    let x = doc(rect.x0.saturating_add(j as i32));
                    let value = usize::try_from(x.saturating_sub(first)).ok().and_then(|k| row.get(k)).copied().unwrap_or(1.0);
                    p[3] *= self.passes(value);
                }
            }
        });
    }

    /// Clip premultiplied `image`, whose `base_uv` extent covers the document area `area`, with the
    /// mask where it is: each texel by the document pixel under its centre.
    pub(crate) fn clip_image(&self, image: &mut ColorImage, base_uv: [f32; 2], area: Rect) {
        let [w, h] = image.size;
        if w == 0 || h == 0 || area.is_empty() {
            return;
        }
        // Document pixels per texel along each axis.
        let step = |pixels: u32, texels: usize, uv: f32| f64::from(pixels) / (texels as f64 * f64::from(uv)).max(f64::MIN_POSITIVE);
        let (sx, sy) = (step(area.width(), w, base_uv[0]), step(area.height(), h, base_uv[1]));
        let at = |origin: i32, step: f64, t: usize| origin.saturating_add(((t as f64 + 0.5) * step).floor() as i32);
        for (ty, line) in image.pixels.chunks_mut(w).enumerate() {
            let y = at(area.y0, sy, ty);
            for (tx, texel) in line.iter_mut().enumerate() {
                let keep = self.passes(self.surface.sample_channel(at(area.x0, sx, tx), y, 0));
                let [r, g, b, a] = texel.to_array();
                let scale = |c: u8| (f32::from(c) * keep).round() as u8;
                *texel = Color32::from_rgba_premultiplied(scale(r), scale(g), scale(b), scale(a));
            }
        }
    }
}

/// Whether an inside stroke of `l` takes the compositor's Overprint rule
/// ([`effects::stroke_overprint_shown`]), which holds only over an opaque backdrop: over transparency
/// the band previews in other colours than the commit gives it.
fn stroke_reads_backdrop(l: &Layer, mode: photocraft_color::ColorMode) -> bool {
    effects::has_effects(l)
        && l.effects
            .items
            .iter()
            .any(|e| matches!(e, Effect::Stroke(st) if e.enabled() && effects::stroke_widths(st).0 > 0.0 && effects::stroke_overprint_shown(l, st, mode)))
}

/// Whether layer `id` blends with the layers under it in a way the box must show ([`blend_scope`]).
pub(crate) fn blends_with_backdrop(doc: &Document, id: LayerId) -> bool {
    blend_scope(doc, id).is_some()
}

/// Where layer `id`'s blend mode meets what is under it, when the box must show that: `Some(None)`
/// for the whole preview document, `Some(Some(group))` for the layers of a group that composites its
/// children apart (anything but Pass Through), where the mode meets only the group's own layers. The
/// group then joins what is under it as plain pixels (see [`joins_plainly`]), so what the box adds
/// over the canvas is the same as over the group's own layers.
///
/// `None` for a mode that is Normal (unless a stroke reads what is under the layer, see
/// [`stroke_reads_backdrop`]) or Dissolve (which doesn't mix with what is under it), for a layer with controls the compositor applies around the
/// blend and the composite here does not (channels left out, Blend If, a knockout), in a group that doesn't join what is under it plainly (a
/// Pass Through one the compositor renders apart, below 100% Fill say, or mixes back with the
/// layers under it, below 100% Opacity or through a mask), and for layers whose pixels the canvas
/// can't give the mode's result over: under an adjustment layer (the preview document holds it, so
/// its render is adjusted already and the moving pixels blended over it would not be), which keep
/// the bare pixels, and under a layer that blends with them, where the box composites the whole
/// stack with the layer in its place instead (`transform_tool::in_place`, #27067).
fn blend_scope(doc: &Document, id: LayerId) -> Option<Option<LayerId>> {
    let blends_alone = |l: &Layer| {
        (!matches!(l.blend, BlendMode::Normal | BlendMode::PassThrough | BlendMode::Dissolve) || stroke_reads_backdrop(l, doc.mode))
            && l.excluded_channels == 0
            && !fill_split_by_masks(l)
            && !photocraft_compose::blend_if_active(l, doc.mode)
            && l.advanced.knockout == photocraft_doc::Knockout::None
    };
    if !doc.layer(id).is_some_and(blends_alone) {
        return None;
    }
    let index = doc.layers.index();
    let mut scope = None;
    let mut parent = index.parent(id);
    while let Some(group) = parent {
        let g = doc.layer(group)?;
        if !joins_plainly(doc, g) {
            return None;
        }
        if g.blend != BlendMode::PassThrough {
            scope.get_or_insert(group);
        }
        parent = index.parent(group);
    }
    // Nothing under it in its group: the mode meets transparency, which leaves the pixels as they are.
    if let Some(group) = scope
        && !doc.layer(group).is_some_and(|g| crate::transform_tool::has_visible_under(g, id))
    {
        return None;
    }
    (!crate::transform_tool::has_adjustments_over(doc, id) && !crate::transform_tool::has_uncovered_over(doc, id)).then_some(scope)
}

/// Whether the compositor splits `l`'s masks from its own transparency to blend it: one of the
/// special eight with Transparency Shapes Layer off and a mask
/// (`blend_layer_into` in `photocraft_compose`). The moving texels carry both multiplied together,
/// so the composite here can't take them apart.
fn fill_split_by_masks(l: &Layer) -> bool {
    special_fill(l) && !l.advanced.transparency_shapes && (l.mask.is_some() || l.vector_mask.is_some())
}

/// Whether Fill changes `l`'s blend instead of its coverage (`psblend::composite_fill`): one of the
/// special eight below 100% Fill, or with Transparency Shapes Layer off, where the layer's own
/// transparency is taken as Fill.
fn special_fill(l: &Layer) -> bool {
    psblend::fill_is_special(l.blend) && (l.fill_opacity < 1.0 || !l.advanced.transparency_shapes)
}

/// Whether group `g` composites over what is under it as its own pixels would: Normal or Pass
/// Through, opaque, with no mask, style, frame, Blend If, Advanced Blending or clipping, and no
/// layer clipped to it. Then a Normal group's pixels over the canvas are the same as over the
/// group's layers and the canvas under them (`over` is associative), and a Pass Through group's
/// layers composite straight onto the canvas (`photocraft_compose::composite` renders one with any
/// of those apart, or mixes it back with the layers under it).
pub(crate) fn joins_plainly(doc: &Document, g: &Layer) -> bool {
    matches!(g.blend, BlendMode::Normal | BlendMode::PassThrough)
        && g.visible
        && !g.clipped
        && g.opacity >= 1.0
        && g.fill_opacity >= 1.0
        && g.mask.is_none()
        && g.vector_mask.is_none()
        && g.frame.is_none()
        && g.excluded_channels == 0
        && g.advanced.is_default()
        && !effects::has_effects(g)
        && !photocraft_compose::blend_if_active(g, doc.mode)
        && matches!(&g.content, LayerContent::Group(group) if group.artboard.is_none() && group.frame_stroke.is_none())
        && !crate::transform_tool::has_clipped_over(&doc.layers, g.id)
}

/// The preview document rendered around the box, kept while the document, the scale and the area
/// it needs stay the same, so dragging the box does not composite the layers under it on every
/// frame.
#[derive(Default)]
pub(crate) struct Backdrop(Mutex<Option<Rendered>>);

/// The document (and group of it) rendered, the scale, and the render in work pixels at that scale.
type Rendered = (Arc<Document>, Option<LayerId>, u64, Arc<Buffer>);

impl Backdrop {
    /// `under.doc` over `shown` (work pixels at `scale`), or more of it: only `under.group` and
    /// what holds it, over transparency, when the moving layer is inside a group. Each work pixel
    /// takes the document pixel under its centre. The document is composited in bands, each
    /// sampled down as it comes, so a large document previewed small never holds a copy at its
    /// own resolution.
    fn render(&self, under: Under, shown: Rect, scale: f64) -> Arc<Buffer> {
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((doc, group, at, buf)) = kept.as_ref()
            && Arc::ptr_eq(doc, under.doc)
            && *group == under.group
            && *at == scale.to_bits()
            && buf.rect.contains_rect(&shown)
        {
            return Arc::clone(buf);
        }
        // Half the box's width and height again on every side, so small moves of the box reuse it.
        let (dx, dy) = ((shown.x1 - shown.x0) / 2, (shown.y1 - shown.y0) / 2);
        let wide = Rect::new(shown.x0.saturating_sub(dx), shown.y0.saturating_sub(dy), shown.x1.saturating_add(dx), shown.y1.saturating_add(dy));
        let in_doc = scaled_rect(under.doc.bounds(), scale);
        let wide = wide.intersect(&in_doc).union(&shown);
        let source = |v: i32| ((f64::from(v) + 0.5) / scale).floor() as i32;
        let needed = Rect::new(source(wide.x0), source(wide.y0), source(wide.x1 - 1) + 1, source(wide.y1 - 1) + 1);
        let columns: Vec<i32> = (wide.x0..wide.x1).map(source).collect();
        let width = columns.len();
        let mut out = Buffer::transparent(wide);
        let mut sample = |band: Buffer| -> Result<(), std::convert::Infallible> {
            let band_width = band.rect.width() as usize;
            for (row, y) in out.px.chunks_mut(width.max(1)).zip(wide.y0..wide.y1) {
                let sy = source(y);
                if sy < band.rect.y0 || sy >= band.rect.y1 {
                    continue;
                }
                let line = (sy - band.rect.y0) as usize * band_width;
                for (o, &sx) in row.iter_mut().zip(&columns) {
                    if sx >= band.rect.x0
                        && sx < band.rect.x1
                        && let Some(p) = band.px.get(line + (sx - band.rect.x0) as usize)
                    {
                        *o = *p;
                    }
                }
            }
            Ok(())
        };
        let sampled = match under.group {
            Some(group) => {
                let mut alone = (**under.doc).clone();
                crate::transform_tool::show_only(&mut alone.layers, &[group]);
                photocraft_compose::render_bands(&alone, needed, 0, &mut sample)
            }
            None => photocraft_compose::render_bands(under.doc, needed, 0, &mut sample),
        };
        let Ok(()) = sampled;
        let buf = Arc::new(out);
        *kept = Some((Arc::clone(under.doc), under.group, scale.to_bits(), Arc::clone(&buf)));
        buf
    }
}

/// What the box draws over `under` (as the canvas shows it) so the two give `result`, all
/// unmultiplied: transparent where the moving layer leaves `under` as it was.
fn over_part(result: [f32; 4], under: [f32; 4]) -> [f32; 4] {
    // Below half an 8-bit step, the texture holds no difference.
    const STEP: f32 = 0.5 / 255.0;
    let premultiplied = |p: [f32; 4]| [p[0] * p[3], p[1] * p[3], p[2] * p[3]];
    let (r, u) = (premultiplied(result), premultiplied(under));
    // `a` over `under` has alpha `a + under (1 - a)`; over an opaque `under` every `a` gives 1,
    // and the opaque result itself is drawn where it differs.
    let alpha = if under[3] < 1.0 - STEP {
        ((result[3] - under[3]) / (1.0 - under[3])).clamp(0.0, 1.0)
    } else if r.iter().zip(u).all(|(r, u)| (r - u).abs() < STEP) {
        0.0
    } else {
        1.0
    };
    if alpha < STEP {
        return [0.0; 4];
    }
    let c = |i: usize| ((r[i] - u[i] * (1.0 - alpha)) / alpha).clamp(0.0, 1.0);
    [c(0), c(1), c(2), alpha]
}

/// The document's `revision` mixed with what the preview shows beyond the document's pixels.
pub(crate) fn revision_of(revision: u64, layer: &Layer) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (revision, layer.id.0, layer.opacity.to_bits(), layer.fill_opacity.to_bits(), layer.blend).hash(&mut hasher);
    hasher.finish()
}

impl StyledSource for LayerStyleSource<'_> {
    fn revision(&self) -> u64 {
        self.revision
    }

    fn pixel_cost_ns(&self) -> f64 {
        // The groups' masks cost what an unlinked mask does.
        let groups = if in_masked_group(self.doc, self.layer.id) { 4.0 } else { 0.0 };
        pixel_cost_ns(self.layer) + groups
    }

    fn reach(&self, scale: f64) -> i32 {
        if self.part { 0 } else { effects::margin(&work_layer(self.layer, scale)) }
    }

    fn compose(&self, plan: &StylePlan, content: &StyledContent) -> Option<ColorImage> {
        let canvas = self.doc.bounds();
        let content_rect = rect(content.rect);
        if content.texels.len() != content_rect.width() as usize * content_rect.height() as usize {
            return None;
        }
        // The unlinked masks stay where they are: they clip the pixels in their new place.
        let mut content = keep_columns(content, self.columns, plan.scale).unwrap_or_else(|| content.clone());
        let own = if self.part { PlacedMask::all(self.layer, canvas) } else { PlacedMask::of(self.layer, canvas, false) };
        if let Some(mask) = own {
            mask.clip(&mut content.texels, content_rect, plan.scale);
        }
        let groups = PlacedMask::around(self.doc, self.layer.id);
        if self.part || (self.under.is_none() && !effects::has_effects(self.layer)) {
            // No style: the pixels as the plain mesh draws them, at the layer's opacity and fill.
            let opacity = (self.layer.opacity * self.layer.fill_opacity).clamp(0.0, 1.0);
            let mut buf = Buffer { rect: content_rect, px: content.texels };
            for p in &mut buf.px {
                p[3] *= opacity;
            }
            let mut out = crop(&buf, rect(plan.shown));
            clip_all(&groups, &mut out, plan.scale);
            return Some(image(&out));
        }
        let mut work = work_layer(self.layer, plan.scale);
        let under = self.under.map(|under| {
            work.blend = self.layer.blend;
            under.backdrop.render(under, rect(plan.shown), plan.scale)
        });
        let mut out = compose_over(self.doc, &work, plan, content, under.as_deref())?;
        if let Some(mask) = PlacedMask::of(self.layer, canvas, true) {
            let shown = out.rect;
            mask.clip(&mut out.px, shown, plan.scale);
        }
        clip_all(&groups, &mut out, plan.scale);
        Some(image(&out))
    }
}

/// Clips `out` (work pixels at `scale`) with each of `masks`.
pub(crate) fn clip_all(masks: &[PlacedMask], out: &mut Buffer, scale: f64) {
    let shown = out.rect;
    for mask in masks {
        mask.clip(&mut out.px, shown, scale);
    }
}

/// `content` without the texels outside the document columns `columns` (at `scale` work pixels per
/// document pixel), which the commit drops; `None` when it keeps them all.
pub(crate) fn keep_columns(content: &StyledContent, columns: Option<(f64, f64)>, scale: f64) -> Option<StyledContent> {
    let (left, right) = columns?;
    let (left, right) = (left * scale, right * scale);
    let width = content.rect.width().max(1) as usize;
    let mut kept = content.clone();
    for row in kept.texels.chunks_mut(width) {
        for (i, texel) in row.iter_mut().enumerate() {
            let centre = f64::from(content.rect.x0) + i as f64 + 0.5;
            if centre < left || centre > right {
                *texel = [0.0; 4];
            }
        }
    }
    Some(kept)
}

/// `r` as the compositor's rectangle.
fn rect(r: PixelRect) -> Rect {
    Rect::new(r.x0, r.y0, r.x1, r.y1)
}

/// The frame of `layer`'s gradients not aligned with it, in the preview's pixels (`scale` × document pixels), as the
/// document render has it ([`photocraft_compose::unaligned_gradient_frame`]).
fn unaligned_frame(doc: &Document, layer: &Layer, scale: f64) -> Option<Rect> {
    let c = photocraft_compose::unaligned_gradient_frame(Some(doc), layer, doc.bounds())?;
    let at = |v: i32| (f64::from(v) * scale).round() as i32;
    Some(Rect::new(at(c.x0), at(c.y0), at(c.x1), at(c.y1)))
}

/// Document edges in work pixels, rounded out to cover the same area.
pub(crate) fn scaled_rect(r: Rect, scale: f64) -> Rect {
    let low = |v: i32| (f64::from(v) * scale).floor() as i32;
    let high = |v: i32| (f64::from(v) * scale).ceil() as i32;
    Rect::new(low(r.x0), low(r.y0), high(r.x1), high(r.y1))
}

/// Composite the resampled `content` (taken, not copied) with `work`'s style over `plan.shown`, on
/// transparency.
/// `work` is [`work_layer`] at `plan.scale`; `doc` gives the global light and the patterns. `None`
/// when `content` does not fill its rectangle.
pub(crate) fn compose(doc: &Document, work: &Layer, plan: &StylePlan, content: StyledContent) -> Option<Buffer> {
    compose_over(doc, work, plan, content, None)
}

/// [`compose`], over `under` (work pixels covering `plan.shown`) when given: the result is then
/// what to draw over `under` to show the composite ([`over_part`]).
fn compose_over(doc: &Document, work: &Layer, plan: &StylePlan, content: StyledContent, under: Option<&Buffer>) -> Option<Buffer> {
    let content_rect = rect(content.rect);
    if content.texels.len() != content_rect.width() as usize * content_rect.height() as usize {
        return None;
    }
    let content = Buffer { rect: content_rect, px: content.texels };
    let bounds = rect(plan.bounds);
    let shape: Vec<f32> = content.px.iter().map(|p| p[3]).collect();
    let anchor = work.effects.reference.unwrap_or((f64::from(bounds.x0), f64::from(bounds.y0)));
    // The raster work layer represents the original group's resampled pixels, but the original
    // document still decides its gradient stroke frame.
    let stroke_frame = doc.layer(work.id).and_then(|layer| photocraft_compose::group_gradient_stroke_frame(doc, layer)).map(|r| scaled_rect(r, plan.scale));
    let maps = effects::build_maps_with_stroke_frame(
        work,
        shape,
        content_rect,
        &doc.global_light,
        &TextureCtx { rect: content_rect, patterns: &doc.patterns, anchor },
        stroke_frame,
    );
    // The maps hold what every pixel needs of its surroundings, so the style is laid over the
    // content band by band, in parallel, as the compositor does tile by tile.
    let shown = rect(plan.shown);
    let quantum = photocraft_compose::adjustment_quantum(doc.depth);
    let width = shown.width() as usize;
    // A style-free layer blends as the compositor's `blend_layer_into` does, where Fill below 100%
    // and, with Transparency Shapes Layer off, the layer's own transparency change the blend of the
    // special eight; the effects pass takes both as coverage.
    let fill_blend = under.is_some() && !effects::has_effects(work) && special_fill(work);
    let mut out = Buffer::transparent(shown);
    bands(&mut out.px, width * BAND_ROWS, |i, px| {
        let y0 = shown.y0.saturating_add((i * BAND_ROWS) as i32);
        let band = Rect::new(shown.x0, y0, shown.x1, y0.saturating_add((px.len() / width.max(1)) as i32));
        let below = under.map(|u| crop(u, band));
        let mut over = below.clone().unwrap_or_else(|| Buffer::transparent(band));
        let layer = crop(&content, band);
        let mut draw = || {
            if fill_blend {
                blend_fill(work, &layer, &mut over);
            } else {
                effects::composite_with_effects(
                    work,
                    &layer,
                    &mut over,
                    &maps,
                    (bounds, unaligned_frame(doc, work, plan.scale)),
                    &doc.patterns,
                    (quantum, doc.mode),
                );
            }
        };
        // The blend over the layers under the box takes the document's blend flags, as its
        // commit does. They are per thread, so each band sets them where it runs.
        if under.is_some() {
            in_blend_space(doc, draw)
        } else {
            draw()
        }
        // Copied, not moved out, so `over` hands its band back to the scratch pool on drop.
        match &below {
            Some(below) => {
                for ((o, p), u) in px.iter_mut().zip(over.px.iter().copied()).zip(below.px.iter().copied()) {
                    *o = over_part(p, u);
                }
            }
            None => {
                for (o, p) in px.iter_mut().zip(over.px.iter().copied()) {
                    *o = p;
                }
            }
        }
    });
    Some(out)
}

/// Runs `f` with the blend flags the compositor sets for `doc` (`photocraft_compose`'s
/// `in_blend_space`): Lab documents mix Normal in CIELAB, 32-bit ones don't clip, and 8-bit RGB
/// ones compare whole-level luminosities for Darker and Lighter Color.
fn in_blend_space<R>(doc: &Document, f: impl FnOnce() -> R) -> R {
    use photocraft_color::{ColorMode, SampleType};
    let lab = doc.mode == ColorMode::Lab;
    let hdr = doc.depth == SampleType::F32;
    let eight_bit = doc.depth == SampleType::U8 && doc.mode == ColorMode::Rgb;
    psblend::with_lab_mix(lab, || psblend::with_hdr(hdr, || psblend::with_eight_bit(eight_bit, f)))
}

/// `content` blended into `backdrop` in `work`'s mode with its Opacity and Fill, as the compositor
/// blends a layer without a style: Fill changes the blend of the special eight
/// ([`psblend::composite_fill`]). With Transparency Shapes Layer off, the content's own
/// transparency is taken as Fill too ([`blend_scope`] leaves out the masked layers where that
/// differs).
fn blend_fill(work: &Layer, content: &Buffer, backdrop: &mut Buffer) {
    for (b, s) in backdrop.px.iter_mut().zip(&content.px) {
        if s[3] <= 0.0 {
            continue;
        }
        *b = if work.advanced.transparency_shapes {
            psblend::composite_fill(work.blend, *b, *s, work.opacity, work.fill_opacity, 1.0)
        } else {
            psblend::composite_fill(work.blend, *b, [s[0], s[1], s[2], 1.0], work.opacity, work.fill_opacity * s[3], 1.0)
        };
    }
}

/// Rows composited per parallel band.
const BAND_ROWS: usize = 64;

/// `rect` of `buf` (transparent where `buf` doesn't reach).
fn crop(buf: &Buffer, rect: Rect) -> Buffer {
    let mut out = Buffer::transparent(rect);
    let part = rect.intersect(&buf.rect);
    if part.is_empty() {
        return out;
    }
    let (sw, dw, n) = (buf.rect.width() as usize, rect.width() as usize, part.width() as usize);
    for y in part.y0..part.y1 {
        let s0 = (y - buf.rect.y0) as usize * sw + (part.x0 - buf.rect.x0) as usize;
        let d0 = (y - rect.y0) as usize * dw + (part.x0 - rect.x0) as usize;
        if let (Some(src), Some(dst)) = (buf.px.get(s0..s0 + n), out.px.get_mut(d0..d0 + n)) {
            dst.copy_from_slice(src);
        }
    }
    out
}

/// `out` in chunks of `len`, each with its index, in parallel on native targets.
fn bands<T: Send>(out: &mut [T], len: usize, band: impl Fn(usize, &mut [T]) + Sync) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        use rayon::prelude::*;
        out.par_chunks_mut(len.max(1)).enumerate().for_each(|(i, o)| band(i, o));
    }
    #[cfg(target_arch = "wasm32")]
    for (i, o) in out.chunks_mut(len.max(1)).enumerate() {
        band(i, o);
    }
}

/// `buf` as premultiplied texels.
pub(crate) fn image(buf: &Buffer) -> ColorImage {
    let (w, h) = (buf.rect.width() as usize, buf.rect.height() as usize);
    let mut px = vec![Color32::TRANSPARENT; w * h];
    bands(&mut px, w, |y, row| {
        let src = buf.px.get(y * w..).unwrap_or(&[]);
        for (o, p) in row.iter_mut().zip(src) {
            let v = p.map(|c| (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
            *o = Color32::from_rgba_unmultiplied(v[0], v[1], v[2], v[3]);
        }
    });
    ColorImage::new([w, h], px)
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft::behavior::geometry::Homography;
    use craft::behavior::kurbo::Point;
    use craft::imaging::ui::transform_preview::{StyledBudget, resample};
    use photocraft_color::Color;
    use photocraft_doc::{Contour, FxCommon, FxPaint, Shadow, StrokeFx, StrokePosition};

    const BLUE: Color32 = Color32::from_rgb(0, 0, 255);

    fn stroke(size: f32) -> Effect {
        Effect::Stroke(StrokeFx {
            common: FxCommon::new(BlendMode::Normal, 1.0),
            size,
            position: StrokePosition::Outside,
            paint: FxPaint::Color(Color::rgb(1.0, 0.0, 0.0)),
            overprint: false,
            fill: Default::default(),
        })
    }

    fn shadow(distance: f32) -> Effect {
        Effect::DropShadow(Shadow {
            common: FxCommon::new(BlendMode::Normal, 1.0),
            color: Color::rgb(0.0, 1.0, 0.0),
            // Lit from the top-left: the shadow falls to the bottom-right.
            angle: 135.0,
            use_global_light: false,
            distance,
            spread: 1.0,
            size: 0.0,
            contour: Contour::Linear,
            anti_alias: false,
            noise: 0.0,
            knocks_out: true,
        })
    }

    fn styled(effects: Vec<Effect>) -> Layer {
        let mut l = Layer::raster("styled", PixelFormat::RGBA8);
        l.effects.items = effects;
        l
    }

    fn pattern_stroke_scale(l: &Layer) -> Option<f32> {
        l.effects.items.iter().find_map(|e| match e {
            Effect::Stroke(StrokeFx { paint: FxPaint::Pattern { scale, .. }, .. }) => Some(*scale),
            _ => None,
        })
    }

    /// The preview draws a pattern at the work scale exactly: the dialog's 1..1000 % range is for
    /// stored styles, so a 2 % pattern at a quarter of the size is 0.5 %, and an imported 2000 %
    /// one stays 2000 % at full size, as the committed style draws them.
    #[test]
    fn work_layer_scales_patterns_past_the_dialog_range() {
        let with_pattern = |scale: f32| {
            let Effect::Stroke(mut st) = stroke(3.0) else { panic!("a stroke") };
            st.paint = FxPaint::Pattern { name: "Bubbles".into(), id: String::new(), scale };
            styled(vec![Effect::Stroke(st)])
        };
        assert_eq!(pattern_stroke_scale(&work_layer(&with_pattern(0.02), 0.25)), Some(0.005));
        assert_eq!(pattern_stroke_scale(&work_layer(&with_pattern(20.0), 1.0)), Some(20.0));
    }

    /// A pattern stroke's phase is drawn at the work scale, as its pattern is: half the size, half the phase; the
    /// layer's own phase stays (#24408 review).
    #[test]
    fn work_layer_scales_a_pattern_strokes_phase() {
        let Effect::Stroke(mut st) = stroke(3.0) else { panic!("a stroke") };
        st.paint = FxPaint::Pattern { name: "Bubbles".into(), id: String::new(), scale: 1.0 };
        st.fill.phase = (10.0, 6.0);
        let layer = styled(vec![Effect::Stroke(st)]);
        let phase = |l: &Layer| {
            l.effects.items.iter().find_map(|e| match e {
                Effect::Stroke(st) => Some(st.fill.phase),
                _ => None,
            })
        };
        assert_eq!(phase(&work_layer(&layer, 0.5)), Some((5.0, 3.0)));
        assert_eq!(phase(&work_layer(&layer, 1.0)), Some((10.0, 6.0)), "full size keeps it");
        assert_eq!(phase(&layer), Some((10.0, 6.0)), "the layer's phase is not changed");
    }

    fn doc() -> Document {
        Document::new("t", photocraft_geom::Size::new(200, 200), photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8)
    }

    fn rect_quad(r: [f64; 4]) -> [Point; 4] {
        [Point::new(r[0], r[1]), Point::new(r[2], r[1]), Point::new(r[2], r[3]), Point::new(r[0], r[3])]
    }

    /// The plan the framework makes for `quad` and the content it resamples from `texels`.
    fn planned(source: &LayerStyleSource, texels: &ColorImage, quad: [Point; 4], zoom: f32) -> (StylePlan, StyledContent) {
        let pixels = StyledBudget::default().pixels(source.pixel_cost_ns(), false);
        let plan = StylePlan::new(quad, [200, 200], zoom, pixels, |scale| source.reach(scale)).expect("on the canvas");
        let scaled = quad.map(|p| Point::new(p.x * plan.scale, p.y * plan.scale));
        let to_unit = Homography::unit_to_quad(scaled).and_then(|h| h.inverse()).expect("invertible");
        let inside = Point::new(scaled.iter().map(|p| p.x / 4.0).sum(), scaled.iter().map(|p| p.y / 4.0).sum());
        let content = resample(texels, [1.0, 1.0], &to_unit, inside, plan.content, false);
        (plan, content)
    }

    /// The composite of a blue `w`×`h` block of texels moved onto `quad`, and its plan.
    fn composite(layer: &Layer, w: usize, h: usize, quad: [Point; 4], zoom: f32) -> (ColorImage, StylePlan) {
        let texels = ColorImage::new([w, h], vec![BLUE; w * h]);
        let doc = doc();
        let source = LayerStyleSource { doc: &doc, layer, revision: 0, under: None, columns: None, part: false };
        let (plan, content) = planned(&source, &texels, quad, zoom);
        (source.compose(&plan, &content).expect("composited"), plan)
    }

    /// The composite at a document point.
    fn at(out: &ColorImage, plan: &StylePlan, x: f64, y: f64) -> Color32 {
        let (x, y) = ((x * plan.scale).floor() as i32, (y * plan.scale).floor() as i32);
        let shown = plan.shown;
        if x < shown.x0 || x >= shown.x1 || y < shown.y0 || y >= shown.y1 {
            return Color32::TRANSPARENT;
        }
        out.pixels.get((y - shown.y0) as usize * shown.width() as usize + (x - shown.x0) as usize).copied().unwrap_or(Color32::TRANSPARENT)
    }

    fn is(p: Color32, rgb: [u8; 3]) -> bool {
        p.a() == 255 && p.to_array().iter().zip(rgb).all(|(a, b)| a.abs_diff(b) <= 5)
    }

    const RED: [u8; 3] = [255, 0, 0];
    const GREEN: [u8; 3] = [0, 255, 0];
    const FILL: [u8; 3] = [0, 0, 255];

    #[test]
    fn a_stroke_keeps_its_width_when_the_box_is_enlarged() {
        // The 20×20 block enlarged four times: the stroke stays 4 px wide, not 16.
        let l = styled(vec![stroke(4.0)]);
        let (out, plan) = composite(&l, 20, 20, rect_quad([60.0, 60.0, 140.0, 140.0]), 1.0);
        assert!(is(at(&out, &plan, 100.0, 100.0), FILL));
        assert!(is(at(&out, &plan, 57.0, 100.0), RED) && is(at(&out, &plan, 142.0, 100.0), RED));
        assert_eq!(at(&out, &plan, 53.0, 100.0).a(), 0, "{:?}", at(&out, &plan, 53.0, 100.0));
        assert_eq!(at(&out, &plan, 146.0, 100.0).a(), 0);
    }

    #[test]
    fn a_shadow_keeps_its_direction_when_the_box_is_turned() {
        // Turned a half turn (the quad's corners swapped round): the shadow still falls to the
        // bottom-right of the block, not to the top-left with the pixels.
        let l = styled(vec![shadow(10.0)]);
        let upright = rect_quad([80.0, 80.0, 120.0, 120.0]);
        let turned = [upright[2], upright[3], upright[0], upright[1]];
        for quad in [upright, turned] {
            let (out, plan) = composite(&l, 40, 40, quad, 1.0);
            assert!(is(at(&out, &plan, 100.0, 100.0), FILL));
            assert!(is(at(&out, &plan, 124.0, 124.0), GREEN), "{:?}", at(&out, &plan, 124.0, 124.0));
            assert_eq!(at(&out, &plan, 76.0, 76.0).a(), 0, "no shadow on the lit side");
        }
    }

    /// #15000 review round 2: composited over transparency, where the box can't use the layers
    /// under it ([`blend_scope`]), the "opaque backdrop under the layer" condition the issue
    /// measured never holds: an Inside stroke at 50 % opacity with Overprint on previews today's
    /// replace path (the band pixel carries the stroke's own alpha over nothing), and the flag
    /// moves nothing. Over the layers under it, the preview matches the document
    /// (`an_inside_stroke_with_overprint_previews_as_the_commit_draws_it`).
    #[test]
    fn an_inside_stroke_with_overprint_previews_today_s_rule_on_transparency() {
        let inside = |overprint: bool| {
            Effect::Stroke(StrokeFx {
                common: FxCommon::new(BlendMode::Normal, 0.5),
                size: 4.0,
                position: StrokePosition::Inside,
                paint: FxPaint::Color(Color::rgb(1.0, 0.0, 0.0)),
                overprint,
                fill: Default::default(),
            })
        };
        let quad = rect_quad([60.0, 60.0, 140.0, 140.0]);
        let (off, plan) = composite(&styled(vec![inside(false)]), 20, 20, quad, 1.0);
        let (on, _) = composite(&styled(vec![inside(true)]), 20, 20, quad, 1.0);
        assert_eq!(off.pixels, on.pixels, "the preview composites over transparency: the flag must not move it");
        // In the document this band (2 px inside a 4 px inside stroke) is 127.0.127.5 over the
        // blue layer; the preview keeps today's rule: the stroke over nothing - measured at this
        // head: the band pixel is 128.0.0 with the stroke's own 50 % alpha.
        let p = at(&on, &plan, 62.0, 100.0);
        assert!(p.r() == 128 && p.g() == 0 && p.b() == 0 && (p.a() as i32 - 128).abs() <= 2, "band pixel {p:?}");
        // Past the band the block's own colour is untouched.
        assert!(is(at(&on, &plan, 100.0, 100.0), FILL));
    }

    /// The style is laid on in parallel bands: the result is the one a single pass gives.
    #[test]
    fn bands_join_without_a_seam() {
        let l = styled(vec![stroke(5.0), shadow(12.0)]);
        let quad = [Point::new(40.0, 20.0), Point::new(150.0, 40.0), Point::new(130.0, 180.0), Point::new(20.0, 150.0)];
        let texels = ColorImage::new([30, 40], (0..1200).map(|i| if i % 7 == 0 { Color32::TRANSPARENT } else { BLUE }).collect());
        let doc = doc();
        let source = LayerStyleSource { doc: &doc, layer: &l, revision: 0, under: None, columns: None, part: false };
        let (plan, content) = planned(&source, &texels, quad, 1.0);
        assert!(plan.shown.height() as usize > 2 * BAND_ROWS, "{:?}", plan.shown);
        let banded = source.compose(&plan, &content).expect("composited");
        // The same in one pass.
        let work = work_layer(&l, plan.scale);
        let content_rect = rect(content.rect);
        let content = Buffer { rect: content_rect, px: content.texels };
        let shape = content.px.iter().map(|p| p[3]).collect();
        let (bounds, shown) = (rect(plan.bounds), rect(plan.shown));
        let anchor = (f64::from(bounds.x0), f64::from(bounds.y0));
        let maps = effects::build_maps(&work, shape, content_rect, &doc.global_light, &TextureCtx { rect: content_rect, patterns: &doc.patterns, anchor });
        let mut whole = Buffer::transparent(shown);
        effects::composite_with_effects(
            &work,
            &crop(&content, shown),
            &mut whole,
            &maps,
            (bounds, unaligned_frame(&doc, &work, plan.scale)),
            &doc.patterns,
            (photocraft_compose::adjustment_quantum(doc.depth), doc.mode),
        );
        assert!(banded.pixels == image(&whole).pixels, "banded and whole composites differ");
        assert!(banded.pixels.iter().any(|p| is(*p, RED)) && banded.pixels.iter().any(|p| is(*p, GREEN)) && banded.pixels.iter().any(|p| is(*p, FILL)));
    }
}

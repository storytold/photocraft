//! Moving content previewed in its place in the layer stack (#17296).
//!
//! Most boxes draw the moving pixels as one texture over the document without them, which is what
//! the commit shows as long as those pixels are drawn over whatever is under them. Three boxes need
//! more. A Pass Through group whose children blend with (or adjust) the layers under the group is
//! no single picture: flattened, it previews isolated. A layer in a masked group with effects
//! (#27058) changes the shape those effects are built from. And Content-Aware Scale's result keeps the
//! layer's blend mode, masks, style and the layers over it. For those the document itself is
//! composited with the content moved, by the compositor that draws the canvas, and drawn over the
//! canvas through the framework's styled preview, which keeps it until the box or the document
//! changes and lowers its resolution to stay within the time a drag allows.
//!
//! The composite is drawn over the document under the box with Normal blending. Where that
//! document is partly transparent, a change of its colours alone (an adjustment in the group) can't
//! be drawn that way and shows after the commit only. The scaled pixels are the preview's 8-bit
//! texels, so 32-bit values over 1.0 meet the layers under them as 1.0 until the commit.

use std::sync::{Arc, Mutex, PoisonError};

use craft::behavior::kurbo::Point;
use craft::draw::ui::transform::Interpolation;
use craft::imaging::ui::transform_preview::{PreviewTextures, StylePlan, StyledContent, StyledPreview, StyledSource};
use egui::ColorImage;
use photocraft_algo::transform::Homography;
use photocraft_color::{BlendMode, ColorMode};
use photocraft_doc::{Document, Effect, Layer, LayerContent, LayerId};
use photocraft_geom::{Affine, Rect};
use photocraft_raster::Surface;

use super::begin::rect_to_quad_affine;
use super::preview::{SourcePixels, composite_at, has_rendered_smart_filters, hide_ids, over_under, par_rows, plain};
use crate::PhotocraftApp;
use crate::state::FreeTransform;

/// The rows [`write_scaled`] samples before it writes them.
const BAND_ROWS: i32 = 256;

/// What a box keeps to composite its content in place.
pub(super) struct InPlace {
    /// The canvas's composite, and the Navigator's at its own scale.
    pub(super) canvas: StyledPreview,
    pub(super) navigator: StyledPreview,
    /// The documents the composites are made from, for the canvas's scale and the Navigator's.
    stacks: Mutex<Vec<Arc<Stack>>>,
    /// Whether the commit refuses the box, for the box it was last asked for.
    too_large: Mutex<Option<(u64, bool)>>,
    /// The same of the group with its smart objects' unfiltered pixels, which only the preview moves.
    sources_too_large: Mutex<Option<(u64, bool)>>,
}

impl InPlace {
    pub(super) fn new(session: u64) -> Self {
        Self {
            canvas: StyledPreview::new(format!("transform-{session}-in-place")),
            navigator: StyledPreview::new(format!("transform-{session}-in-place-navigator")),
            stacks: Mutex::default(),
            too_large: Mutex::default(),
            sources_too_large: Mutex::default(),
        }
    }

    /// Whether the commit refuses to move group `id` from `rect` to `quad` for its size, which has to
    /// be asked of the full-size document. `key` stands for the document and the box.
    fn too_large(&self, key: u64, doc: &Document, id: LayerId, rect: [f64; 4], quad: [[f64; 2]; 4]) -> bool {
        once(&self.too_large, key, || refuses(doc, id, rect, quad))
    }

    /// [`Self::too_large`] of the group showing `unfiltered`: a filter can leave far fewer pixels than its source has.
    fn sources_too_large(&self, key: u64, doc: &Document, id: LayerId, unfiltered: &[SourcePixels], rect: [f64; 4], quad: [[f64; 2]; 4]) -> bool {
        once(&self.sources_too_large, key, || {
            let mut doc = doc.clone();
            if let Some(group) = doc.layer_mut(id) {
                super::preview::show_unfiltered(group, unfiltered);
                // As the composite moves it: a hidden layer has no pixels in it.
                as_pixels(group, false);
            }
            refuses(&doc, id, rect, quad)
        })
    }
}

/// The answer `kept` has for `key`, else `ask`'s, which it then keeps.
fn once(kept: &Mutex<Option<(u64, bool)>>, key: u64, ask: impl FnOnce() -> bool) -> bool {
    let mut kept = kept.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, answer)) = kept.filter(|(k, _)| *k == key) {
        return answer;
    }
    let answer = ask();
    *kept = Some((key, answer));
    answer
}

/// Whether a transform of layer `id` from `rect` to `quad` is refused for its size.
fn refuses(doc: &Document, id: LayerId, rect: [f64; 4], quad: [[f64; 2]; 4]) -> bool {
    Homography::rect_to_quad(rect, quad).is_some_and(|h| photocraft_engine::transform_cmds::transform_too_large(doc, id, &h, rect_to_quad_affine(rect, quad)))
}

/// The document a composite is made from, `k` times smaller than the real one.
struct Stack {
    revision: u64,
    /// Whether the group's smart objects show without their smart filters.
    unfiltered: bool,
    k: u32,
    /// Whether the document can be reduced; one that can't is kept at full size for every scale.
    reducible: bool,
    /// The document with the content where it was: a group as it is, a scaled layer without the
    /// area Content-Aware Scale vacates. The layers drawn over the box are left out.
    doc: Document,
    /// What the canvas shows under the box.
    under: Document,
}

/// How the box changes its content.
enum Change<'a> {
    /// A Pass Through group, or a layer in a masked group with effects, moved whole from the box's
    /// rectangle to its quad.
    Group { rect: [f64; 4], quad: [[f64; 2]; 4], nearest: bool },
    /// Content-Aware Scale's result (`textures`) written over `to`.
    Scaled { textures: &'a PreviewTextures, to: Rect },
}

/// The open box's content in its place, as the framework's styled preview composites it.
pub(super) struct InPlaceSource<'a> {
    pub(super) kept: &'a InPlace,
    /// The document as it is now, so edits made while the box is open show.
    doc: &'a Document,
    /// The document under the box.
    under: &'a Document,
    /// The covering layers, drawn over the composite.
    covering: &'a [LayerId],
    layer: LayerId,
    /// [`super::OpenPreview::unfiltered`]: the group's smart objects without their smart filters.
    /// Empty while they are too large for the box: the group then follows it with its filters.
    unfiltered: &'a [SourcePixels],
    change: Change<'a>,
    /// The document area the box changes; empty when none of it is on the canvas.
    area: Rect,
    doc_revision: u64,
    revision: u64,
}

impl<'a> InPlaceSource<'a> {
    /// The source of the open box, when its content has to be composited in place.
    pub(super) fn new(app: &'a PhotocraftApp) -> Option<Self> {
        use std::hash::{Hash, Hasher};
        let (t, pv) = (app.ui.transform.as_ref()?, app.transform_preview.as_ref()?);
        if !pv.ready() || t.selection || t.target.is_some() || t.path.is_some() || !t.layers.is_empty() || t.session.warp().is_some() {
            return None;
        }
        let st = app.session.active().filter(|st| st.doc.id == pv.doc.id)?;
        let id = LayerId(t.layer);
        let layer = st.doc.layer(id).filter(|l| l.visible)?;
        let (rect, mut quad) = box_map(t)?;
        let (mut x0, mut y0, mut x1, mut y1) =
            quad.iter().fold((f64::MAX, f64::MAX, f64::MIN, f64::MIN), |(x0, y0, x1, y1), [x, y]| (x0.min(*x), y0.min(*y), x1.max(*x), y1.max(*y)));
        if ![x0, y0, x1, y1].iter().all(|v| v.is_finite()) {
            return None;
        }
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        // The budget (Memory Usage) decides what the commit refuses, and can change while the box is open.
        (st.revision, pv.session, photocraft_engine::transform_cmds::budget()).hash(&mut hasher);
        let mut unfiltered = pv.unfiltered.as_slice();
        let (change, everywhere) = if let Some(live) = &pv.content_aware {
            if scaled_pixels_draw_alone(&st.doc, id) {
                return None;
            }
            // Where the command writes its result (`cas_transform::params`).
            let to = Rect::from_xywh(x0.round() as i32, y0.round() as i32, (x1 - x0).round().max(1.0) as u32, (y1 - y0).round().max(1.0) as u32);
            let scaled = live.shown(t).map(|(textures, _)| textures);
            scaled.and(live.shown_serial()).hash(&mut hasher);
            (Change::Scaled { textures: scaled.unwrap_or(&pv.textures), to }, false)
        } else {
            // A held warp and the selected part of a layer are not moved by the box's map alone, and a
            // Smart Object's box shows it without its Smart Filters.
            let filtered = matches!(&layer.content, LayerContent::Smart(smart) if has_rendered_smart_filters(smart));
            let in_styled_group = pv.moves_whole() && pv.held.is_none() && !filtered && crate::transform_fx::in_styled_masked_group(&st.doc, id);
            if !(blends_through(layer, st.doc.mode) || in_styled_group) || pv.clip.as_ref().is_some_and(super::clip::ClipPreview::grouped) {
                return None;
            }
            let nearest = t.session.interpolation() == Interpolation::NearestNeighbor;
            nearest.hash(&mut hasher);
            let mut key = hasher.clone();
            quad.map(|p| p.map(f64::to_bits)).hash(&mut key);
            // What the commit refuses stays where it is.
            let refused = pv.in_place.too_large(key.finish(), &st.doc, id, rect, quad);
            if !refused && !unfiltered.is_empty() && pv.in_place.sources_too_large(key.finish(), &st.doc, id, unfiltered, rect, quad) {
                unfiltered = &[];
            }
            if refused {
                quad = corners(rect);
                [x0, y0, x1, y1] = rect;
            } else if rect_to_quad_affine(rect, quad).is_none() {
                // A frame in the group can't take perspective: then the group stays too.
                (x0, y0, x1, y1) = (x0.min(rect[0]), y0.min(rect[1]), x1.max(rect[2]), y1.max(rect[3]));
            }
            // Smart objects without their filters can reach past the box, where they are and where it puts them,
            // those shown since it opened too.
            let sources = super::preview::unfiltered_bounds(layer, unfiltered);
            if !sources.is_empty() {
                let still = corners([sources.x0, sources.y0, sources.x1, sources.y1].map(f64::from));
                let map = t.session.homography();
                let moved = still.map(|[x, y]| map.as_ref().map_or(Point::new(x, y), |h| h.apply(Point::new(x, y)))).map(|p| [p.x, p.y]);
                for [x, y] in still.into_iter().chain(moved) {
                    if x.is_finite() && y.is_finite() {
                        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
                    }
                }
            }
            (Change::Group { rect, quad, nearest }, draws_everywhere(layer))
        };
        quad.map(|p| p.map(f64::to_bits)).hash(&mut hasher);
        let canvas = st.doc.bounds();
        let area = if everywhere || photocraft_compose::filter_layer::has_filter_layers(&st.doc) {
            canvas
        } else {
            // A style draws past the content, and resampling can add a pixel around it.
            let box_area = Rect::new(x0.floor() as i32, y0.floor() as i32, x1.ceil() as i32, y1.ceil() as i32);
            box_area.inflate(super::style_reach(&st.doc, &[id]).saturating_add(2)).intersect(&canvas)
        };
        Some(Self {
            kept: &pv.in_place,
            doc: &st.doc,
            under: &pv.doc,
            covering: pv.above.as_ref().map_or(&[][..], |a| a.ids.as_slice()),
            layer: id,
            unfiltered,
            change,
            area,
            doc_revision: st.revision,
            revision: hasher.finish(),
        })
    }

    /// The document area to composite, as the quad the styled preview takes; `None` when the box
    /// changes nothing on the canvas.
    pub(super) fn quad(&self) -> Option<[Point; 4]> {
        let (r, at) = (self.area, |x: i32, y: i32| Point::new(f64::from(x), f64::from(y)));
        (!r.is_empty()).then(|| [at(r.x0, r.y0), at(r.x1, r.y0), at(r.x1, r.y1), at(r.x0, r.y1)])
    }

    /// The documents to composite at `scale` work pixels per document pixel.
    fn stack(&self, scale: f64) -> Arc<Stack> {
        let k = if scale.is_finite() && scale > 0.0 { (1.0 / scale + 1e-6).floor().clamp(1.0, 4096.0) as u32 } else { 1 };
        let mut stacks = self.kept.stacks.lock().unwrap_or_else(PoisonError::into_inner);
        stacks.retain(|s| s.revision == self.doc_revision);
        let unfiltered = !self.unfiltered.is_empty();
        if let Some(s) = stacks.iter().find(|s| s.unfiltered == unfiltered && (s.k == k || !s.reducible)) {
            return Arc::clone(s);
        }
        let mut doc = match &self.change {
            // The preview document holds the layer without the area the box scales.
            Change::Scaled { .. } => self.under.clone(),
            Change::Group { .. } => {
                let mut doc = self.doc.clone();
                hide_ids(self.covering, &mut doc.layers);
                doc
            }
        };
        // Reduced, shapes are drawn from their pixels: the path would draw them at full size.
        let reducible = crate::canvas::channel_view::proxy_matches(&doc) && !has_path_drawn_shape(&doc.layers);
        let reduced = reducible && k > 1;
        if let (Change::Group { .. }, Some(group)) = (&self.change, doc.layer_mut(self.layer)) {
            super::preview::show_unfiltered(group, self.unfiltered);
            as_pixels(group, reduced);
        }
        let mut under = doc.clone();
        if let (Change::Group { .. }, Some(group)) = (&self.change, under.layer_mut(self.layer)) {
            group.visible = false;
        }
        if reduced {
            doc = photocraft_compose::proxy::proxy_document(&doc, k);
            under = photocraft_compose::proxy::proxy_document(&under, k);
        }
        let stack = Arc::new(Stack { revision: self.doc_revision, unfiltered, k: if reduced { k } else { 1 }, reducible, doc, under });
        // The canvas's scale changes between a drag and rest, and the Navigator has its own.
        if stacks.len() >= 3 {
            stacks.remove(0);
        }
        stacks.push(Arc::clone(&stack));
        stack
    }

    /// `doc` (`k` times reduced) with the box's change, where it shows in `shown` (reduced pixels).
    fn changed(&self, stack: &Stack, shown: Rect) -> Document {
        let mut doc = stack.doc.clone();
        let k = f64::from(stack.k);
        match &self.change {
            Change::Group { rect, quad, nearest } => {
                let still = *quad == corners(*rect);
                if let Some(h) = Homography::rect_to_quad(*rect, *quad).filter(|_| !still) {
                    let [a, b, c, d, e, f, g, i, w] = h.0;
                    let h = Homography([a, b, c / k, d, e, f / k, g * k, i * k, w]);
                    let affine = rect_to_quad_affine(*rect, *quad).map(|Affine { m: [a, b, c, d, x, y] }| Affine { m: [a, b, c, d, x / k, y / k] });
                    // What the commit refuses (a frame in perspective) stays where it is.
                    if photocraft_engine::transform_cmds::preview_transform(&mut doc, self.layer, &h, affine, *nearest).is_err() {
                        doc = stack.doc.clone();
                    }
                }
            }
            Change::Scaled { textures, to } => {
                let reach = super::style_reach(&doc, &[self.layer]).saturating_mul(2);
                if let Some(s) = doc.layer_mut(self.layer).and_then(Layer::surface_mut) {
                    write_scaled(s, textures, *to, k, shown.inflate(reach));
                }
            }
        }
        doc
    }
}

impl StyledSource for InPlaceSource<'_> {
    fn revision(&self) -> u64 {
        self.revision
    }

    fn pixel_cost_ns(&self) -> f64 {
        // Every layer is composited again, and the group's own are resampled first.
        12.0 + 4.0 * (self.doc.layer_count() as f64)
    }

    fn reach(&self, _: f64) -> i32 {
        // The area has the style's reach in it.
        0
    }

    fn compose(&self, plan: &StylePlan, _: &StyledContent) -> Option<ColorImage> {
        let shown = plan.shown;
        let size = [u32::try_from(shown.width()).ok()?, u32::try_from(shown.height()).ok()?];
        let stack = self.stack(plan.scale);
        // Work pixels per pixel of the reduced document.
        let scale = plan.scale * f64::from(stack.k);
        // A zoom of 1/3 is a rounding error off a whole step (it gives 1.00000003): full size.
        let scale = if (scale - 1.0).abs() < 1e-6 { 1.0 } else { scale };
        let edge = |v: i32, up: bool| {
            let v = f64::from(v) / scale;
            (if up { (v - 1e-6).ceil() } else { (v + 1e-6).floor() }) as i32
        };
        let r = Rect::new(edge(shown.x0, false), edge(shown.y0, false), edge(shown.x1, true), edge(shown.y1, true));
        let full = composite_at(&self.changed(&stack, r), r, size, scale)?;
        let out = if full.px.iter().all(|p| p[3] >= 1.0) { full } else { over_under(full, &composite_at(&stack.under, r, size, scale)?) };
        Some(crate::transform_fx::image(&out))
    }
}

/// The document rect the box moves and the quad it takes it to, as the commit maps them: a Smart
/// Object's box is over its source, so its pixels move by what the box did since it opened. `None`
/// when that box is degenerate.
fn box_map(t: &FreeTransform) -> Option<([f64; 4], [[f64; 2]; 4])> {
    let Some(p) = t.placed else { return Some((t.rect_array(), t.quad_array())) };
    let rect = [p.frame.x0, p.frame.y0, p.frame.x1, p.frame.y1];
    if t.untouched() {
        return Some((rect, corners(rect)));
    }
    let map = t.doc_map()?;
    Some((rect, corners(rect).map(|[x, y]| map.apply(Point::new(x, y))).map(|p| [p.x, p.y])))
}

/// Whether `layer` is a Pass Through group whose content composites differently over the layers
/// under it than on its own: something in it takes them into account.
pub(super) fn blends_through(layer: &Layer, mode: ColorMode) -> bool {
    layer.blend == BlendMode::PassThrough && matches!(&layer.content, LayerContent::Group(g) if g.children.iter().any(|c| meets_layers_below(c, mode)))
}

/// Whether `layer` or something in it depends on what is under it: a blend mode, an adjustment,
/// Blend If, advanced blending (a knockout, restricted channels), or an effect in a mode other
/// than Normal (a shadow or glow is drawn into what is under the layer). A filter layer counts too:
/// it filters the group's own pixels, by a size in document pixels that doesn't scale with the box.
fn meets_layers_below(layer: &Layer, mode: ColorMode) -> bool {
    layer.visible
        && (!plain(layer)
            || layer.excluded_channels != 0
            || !layer.advanced.is_default()
            || effect_blends(layer)
            || photocraft_compose::blend_if_active(layer, mode)
            || match &layer.content {
                LayerContent::Filter(_) => true,
                LayerContent::Group(g) => g.children.iter().any(|c| meets_layers_below(c, mode)),
                _ => false,
            })
}

/// Whether an enabled effect of `layer` blends in a mode other than Normal (Bevel & Emboss: its
/// highlight or its shadow). The compositor draws the effects into the backdrop, which in a Pass
/// Through group holds the layers under the group.
fn effect_blends(layer: &Layer) -> bool {
    let other = |m: BlendMode| m != BlendMode::Normal;
    layer.effects.enabled
        && layer.effects.items.iter().filter(|e| e.enabled()).any(|e| match e {
            Effect::DropShadow(s) | Effect::InnerShadow(s) => other(s.common.blend),
            Effect::OuterGlow(g) | Effect::InnerGlow(g) => other(g.common.blend),
            Effect::Stroke(s) => other(s.common.blend),
            Effect::ColorOverlay { common, .. } | Effect::GradientOverlay { common, .. } | Effect::PatternOverlay { common, .. } => other(common.blend),
            Effect::Satin(s) => other(s.common.blend),
            Effect::BevelEmboss(b) => other(b.highlight.blend) || other(b.shadow.blend),
        })
}

/// Whether Content-Aware Scale's result drawn over the document without the scaled area, under the
/// covering layers, is what the commit shows: a Normal layer with nothing of its own around it.
fn scaled_pixels_draw_alone(doc: &Document, id: LayerId) -> bool {
    let index = doc.layers.index();
    let mut parent = index.parent(id);
    while let Some(group) = parent {
        if !doc.layer(group).is_some_and(|g| crate::transform_fx::joins_plainly(doc, g)) {
            return false;
        }
        parent = index.parent(group);
    }
    doc.layer(id).is_some_and(|l| {
        l.blend == BlendMode::Normal
            && !l.clipped
            && l.mask.is_none()
            && l.vector_mask.is_none()
            && l.excluded_channels == 0
            && l.advanced.is_default()
            && !photocraft_compose::effects::has_effects(l)
            && !photocraft_compose::blend_if_active(l, doc.mode)
    }) && !super::has_clipped_over(&doc.layers, id)
        && !super::has_adjustments_over(doc, id)
        && !super::has_uncovered_over(doc, id)
}

/// Whether something visible in `layer` draws past its pixels: an adjustment, a fill, a filter
/// layer or a shape that is not opaque outside its path.
fn draws_everywhere(layer: &Layer) -> bool {
    layer.visible
        && match &layer.content {
            LayerContent::Adjustment(_) | LayerContent::Fill(_) | LayerContent::Filter(_) => true,
            LayerContent::Shape(s) => s.has_soft_mask(),
            LayerContent::Group(g) => g.children.iter().any(draws_everywhere),
            _ => false,
        }
}

/// The corners of `rect` (`[x0, y0, x1, y1]`), as a box's quad lists them.
fn corners([x0, y0, x1, y1]: [f64; 4]) -> [[f64; 2]; 4] {
    [[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
}

/// Whether a visible shape in `layers` is drawn from its path, which a reduced document keeps at full
/// size: its pixels leave out a density or feather, and its fill and stroke are drawn apart when the
/// Fill opacity is lowered or a layer is clipped to it.
fn has_path_drawn_shape(layers: &[Layer]) -> bool {
    layers.iter().enumerate().filter(|(_, l)| l.visible).any(|(i, l)| match &l.content {
        LayerContent::Shape(s) => {
            let clipped_to = || layers.iter().skip(i + 1).take_while(|c| c.clipped).any(|c| c.visible);
            s.has_soft_mask() || (s.stroke.is_some() && (l.fill_opacity < 1.0 || clipped_to()))
        }
        LayerContent::Group(g) => has_path_drawn_shape(&g.children),
        _ => false,
    })
}

/// `layer` and its children with type and smart objects as the pixels they show (setting type or
/// rendering a smart object again on every move of the box is too slow), shapes too with `shapes`.
/// Hidden layers lose their content, so moving them costs nothing.
fn as_pixels(layer: &mut Layer, shapes: bool) {
    // A generative layer's other variations are not shown.
    layer.generative = None;
    let flat = match &layer.content {
        _ if !layer.visible => Some(Surface::new(photocraft_color::PixelFormat::RGBA8)),
        LayerContent::Text(_) | LayerContent::Smart(_) => layer.surface().cloned(),
        LayerContent::Shape(_) if shapes => layer.surface().cloned(),
        _ => None,
    };
    if let Some(surface) = flat {
        layer.content = LayerContent::Raster(surface);
    }
    for child in layer.children_mut().into_iter().flatten() {
        as_pixels(child, shapes);
    }
}

/// Writes Content-Aware Scale's result over `to` (document pixels) into `surface`, a layer reduced
/// `k` times: every pixel in `to` replaced, as the command does, as far as `within` (reduced pixels).
fn write_scaled(surface: &mut Surface, textures: &PreviewTextures, to: Rect, k: f64, within: Rect) {
    let edge = |v: i32| (f64::from(v) / k).round() as i32;
    let r = Rect::new(edge(to.x0), edge(to.y0), edge(to.x1), edge(to.y1)).intersect(&within);
    let texel = f64::from(to.width()) / textures.size()[0].max(1) as f64;
    let level = PreviewTextures::choose((1.0 / k) as f32, texel as f32, false).level;
    let Some((image, uv)) = textures.level_image(level) else { return };
    let [iw, ih] = image.size;
    if r.is_empty() || iw == 0 || ih == 0 {
        return;
    }
    let format = surface.format();
    let n = format.channels();
    // The texel positions across `to`, the edge texels held at its border.
    let at = |v: i32, origin: i32, side: u32, texels: usize, uv: f32| {
        let t = ((f64::from(v) + 0.5) * k - f64::from(origin)) / f64::from(side) * texels as f64 * f64::from(uv) - 0.5;
        let t = t.clamp(0.0, (texels - 1) as f64);
        (t.floor() as usize, (t.floor() as usize + 1).min(texels - 1), t.fract() as f32)
    };
    let width = r.width() as usize;
    let columns: Vec<_> = (r.x0..r.x1).map(|x| at(x, to.x0, to.width(), iw, uv[0])).collect();
    // In bands: a document that can't be reduced is written at full size.
    let mut top = r.y0;
    while top < r.y1 {
        let band = Rect::new(r.x0, top, r.x1, top.saturating_add(BAND_ROWS).min(r.y1));
        let mut out = vec![0.0f32; width * band.height() as usize * n];
        par_rows(&mut out, width * n, |row, line| {
            let (y0, y1, fy) = at(band.y0 + row as i32, to.y0, to.height(), ih, uv[1]);
            for (px, &(x0, x1, fx)) in line.chunks_exact_mut(n).zip(&columns) {
                let texel = |x: usize, y: usize| image.pixels.get(y * iw + x).map_or([0.0; 4], |c| c.to_array().map(|v| f32::from(v) / 255.0));
                let (a, b, c, d) = (texel(x0, y0), texel(x1, y0), texel(x0, y1), texel(x1, y1));
                let p = [0, 1, 2, 3].map(|i| {
                    let (top, bottom) = (a[i] + (b[i] - a[i]) * fx, c[i] + (d[i] - c[i]) * fx);
                    top + (bottom - top) * fy
                });
                let straight = |v: f32| if p[3] > 0.0 { (v / p[3]).clamp(0.0, 1.0) } else { 0.0 };
                let mut encoded = [0.0f32; 8];
                photocraft_raster::from_rgba_into(&format, [straight(p[0]), straight(p[1]), straight(p[2]), p[3]], &mut encoded);
                for (o, v) in px.iter_mut().zip(encoded) {
                    *o = v;
                }
            }
        });
        surface.write_region(band, &out);
        top = band.y1;
    }
}

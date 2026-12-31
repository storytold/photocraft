//! Moving content previewed in its place in the layer stack (#17296).
//!
//! Most boxes draw the moving pixels as one texture over the document without them, which is what
//! the commit shows as long as those pixels are drawn over whatever is under them. Four boxes need
//! more. A Pass Through group whose children blend with (or adjust) the layers under the group is
//! no single picture: flattened, it previews isolated. A layer in a masked group with effects
//! (#27058) changes the shape those effects are built from. Content-Aware Scale's result keeps the
//! layer's blend mode, masks, style and the layers over it. And a layer under one that blends with it
//! (#27067) would hide that one, drawn over the document. In a clipping group a blend mode meets the
//! base, or the layers under the group (#27073). For those the document itself is
//! composited with the content moved, by the compositor that draws the canvas, and drawn over the
//! canvas through the framework's styled preview, which keeps it until the box or the document
//! changes and lowers its resolution to stay within the time a drag allows.
//!
//! The composite is drawn over the document under the box with Normal blending. Where that
//! document is partly transparent, a change of its colours alone (an adjustment in the group, a layer
//! clipped to a see-through base) shows a little more solid than after the commit ([`over_under`]). The scaled pixels are the preview's 8-bit
//! texels, so 32-bit values over 1.0 meet the layers under them as 1.0 until the commit; so are the
//! pixels of a layer under one that blends with it.
//!
//! A tiled smart object needs its place too: its copies cover the canvas around the box, from the same source at the
//! scale of the composite, so they turn and scale with the object while it is dragged.

use std::sync::{Arc, Mutex, PoisonError};

use craft::behavior::kurbo::Point;
use craft::imaging::ui::transform_preview::{PreviewMap, PreviewMesh, PreviewTextures, StylePlan, StyledContent, StyledPreview, StyledSource, resample};
use craft::ui::canvas::PixelRect;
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
use crate::state::SessionWarp;

/// The rows [`write_scaled`] samples before it writes them.
const BAND_ROWS: i32 = 256;

/// The most pixels [`mark_reach`] samples at once.
const REACH_PIXELS: u64 = 1 << 20;

/// The alphas from which an 8-bit pixel counts for the two boxes the compositor lays effects out in: the pixels
/// there are at all, and the half opaque ones (a Gradient Overlay's).
const REACH_ALPHAS: [f32; 2] = [0.5 / 255.0, 127.5 / 255.0];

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
    /// What else the documents were made for ([`InPlaceSource::stack_kind`]).
    kind: StackKind,
    k: u32,
    /// Whether the document can be reduced; one that can't is kept at full size for every scale.
    reducible: bool,
    /// The document with the content where it was: a group as it is, a scaled layer without the
    /// area Content-Aware Scale vacates. The layers drawn over the box are left out.
    doc: Document,
    /// What the canvas shows under the box.
    under: Document,
}

/// What a [`Stack`] is made for besides the document's revision and scale.
#[derive(Clone, Copy, PartialEq, Eq)]
struct StackKind {
    /// Whether the group's smart objects show without their smart filters.
    unfiltered: bool,
    /// For [`Change::Moved`], whose stack holds no content of the layer: its `masked`.
    moved: Option<bool>,
    /// The colours shown so far where a part of the Background was: `under` holds the last one.
    vacated: u64,
    /// For [`Change::Group`] in perspective: its tiled smart objects show without their copies.
    bent: bool,
}

/// How the box changes its content.
enum Change<'a> {
    /// A Pass Through group, or a layer in a masked group with effects, moved whole from the box's
    /// rectangle to its quad.
    Group { rect: [f64; 4], quad: [[f64; 2]; 4], nearest: bool },
    /// A tiled smart object moved from the box's rectangle to its quad, with its copies.
    Tiled { rect: [f64; 4], quad: [[f64; 2]; 4], nearest: bool },
    /// Content-Aware Scale's result (`textures`) written over `to`.
    Scaled { textures: &'a PreviewTextures, to: Rect },
    /// A layer's moving texels (`textures`), where `place` puts them.
    Moved {
        textures: &'a PreviewTextures,
        place: Place,
        nearest: bool,
        /// Whether the texels have all of the layer's masks in them, not only the linked ones.
        masked: bool,
        /// The document columns the commit keeps ([`super::committed_columns`]).
        columns: Option<(f64, f64)>,
    },
}

/// Where the box puts the moving texels.
enum Place {
    Quad([Point; 4]),
    /// A warp: its mesh over the whole texture.
    Mesh(PreviewMesh),
}

impl Place {
    fn points(&self) -> &[Point] {
        match self {
            Self::Quad(quad) => quad,
            Self::Mesh(mesh) => &mesh.points,
        }
    }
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
    /// [`StackKind::vacated`].
    vacated: u64,
    revision: u64,
}

impl<'a> InPlaceSource<'a> {
    /// The source of the open box, when its content has to be composited in place.
    pub(super) fn new(app: &'a PhotocraftApp) -> Option<Self> {
        use std::hash::{Hash, Hasher};
        let (t, pv) = (app.ui.transform.as_ref()?, app.transform_preview.as_ref()?);
        if !pv.ready() || t.selection || t.target.is_some() || t.path.is_some() || !t.layers.is_empty() {
            return None;
        }
        let st = app.session.active().filter(|st| st.doc.id == pv.doc.id)?;
        let id = LayerId(t.layer);
        let layer = st.doc.layer(id).filter(|l| l.visible)?;
        let map = box_map(t);
        let (rect, mut quad) = map.unwrap_or_else(|| (t.rect_array(), t.quad_array()));
        let (mut x0, mut y0, mut x1, mut y1) =
            quad.iter().fold((f64::MAX, f64::MAX, f64::MIN, f64::MIN), |(x0, y0, x1, y1), [x, y]| (x0.min(*x), y0.min(*y), x1.max(*x), y1.max(*y)));
        if ![x0, y0, x1, y1].iter().all(|v| v.is_finite()) {
            return None;
        }
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        // The budget (Memory Usage) decides what the commit refuses, and can change while the box is open.
        let vacated = pv.vacated.as_ref().map_or(0, |v| v.changes);
        (st.revision, pv.session, vacated, photocraft_engine::transform_cmds::budget()).hash(&mut hasher);
        let mut unfiltered = pv.unfiltered.as_slice();
        let in_place = needed(&st.doc, id);
        let copies = holds_copies(layer);
        // A held warp and the selected part of a layer are not moved by the box's map alone, and a Smart Object's box
        // shows it without its Smart Filters. Where it needs its place in the stack, the moving texels are composited.
        let filtered = matches!(&layer.content, LayerContent::Smart(smart) if has_rendered_smart_filters(smart));
        let in_styled_group =
            map.is_some() && !in_place && pv.moves_whole() && pv.held.is_none() && !filtered && crate::transform_fx::in_styled_masked_group(&st.doc, id);
        let (change, everywhere) = if let Some(live) = &pv.content_aware {
            if scaled_pixels_draw_alone(&st.doc, id) {
                return None;
            }
            // Where the command writes its result (`cas_transform::params`).
            let to = Rect::from_xywh(x0.round() as i32, y0.round() as i32, (x1 - x0).round().max(1.0) as u32, (y1 - y0).round().max(1.0) as u32);
            let scaled = live.shown(t).map(|(textures, _)| textures);
            scaled.and(live.shown_serial()).hash(&mut hasher);
            (Change::Scaled { textures: scaled.unwrap_or(&pv.textures), to }, false)
        } else if tiled(layer) && t.session.warp().is_none() && pv.held.is_none() && map.is_some() && rect_to_quad_affine(rect, quad).is_some() {
            unfiltered = &[];
            let nearest = super::draw::preview_nearest(app, t);
            nearest.hash(&mut hasher);
            let mut key = hasher.clone();
            quad.map(|p| p.map(f64::to_bits)).hash(&mut key);
            // What the commit refuses stays where it is.
            if pv.in_place.too_large(key.finish(), &st.doc, id, rect, quad) {
                quad = corners(rect);
                [x0, y0, x1, y1] = rect;
            }
            (Change::Tiled { rect, quad, nearest }, true)
        } else if t.session.warp().is_some()
            || !(blends_through(layer, st.doc.mode) || in_styled_group || (copies && matches!(layer.content, LayerContent::Group(_))))
            || pv.clip.as_ref().is_some_and(super::clip::ClipPreview::grouped)
        {
            if !in_place {
                return None;
            }
            unfiltered = &[];
            let nearest = super::draw::preview_nearest(app, t);
            let mesh = |w: &SessionWarp, frame| Place::Mesh(PreviewMap::mesh(&w.mesh, frame).build(1.0, [1.0, 1.0]));
            // As the box draws the texels on their own (`draw::show_preview`).
            let (place, textures, warped) = if let Some(w) = t.session.warp() {
                (mesh(w, t.session.rect()), &pv.textures, true)
            } else if let Some(w) = super::held_warp(t, pv) {
                let b = w.bounds;
                let place = mesh(&SessionWarp::new(w, false), craft::behavior::kurbo::Rect::new(b[0], b[1], b[2], b[3]));
                (place, pv.other_texels.as_ref().filter(|o| !o.stored_warp).map_or(&pv.textures, |o| &o.texture), true)
            } else {
                (Place::Quad(super::draw::texture_quad(t, pv)), &pv.textures, false)
            };
            let columns = if warped { None } else { super::committed_columns(app) };
            (x0, y0, x1, y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
            for p in place.points() {
                if !p.x.is_finite() || !p.y.is_finite() {
                    return None;
                }
                (x0, y0, x1, y1) = (x0.min(p.x), y0.min(p.y), x1.max(p.x), y1.max(p.y));
                (p.x.to_bits(), p.y.to_bits()).hash(&mut hasher);
            }
            (nearest, textures.size()).hash(&mut hasher);
            // Warp's texels of a flattened layer carry its unlinked masks as well.
            let masked = warped && !matches!(layer.content, LayerContent::Raster(_));
            (Change::Moved { textures, place, nearest, masked, columns }, false)
        } else {
            let nearest = super::draw::preview_nearest(app, t);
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
            // those shown since it opened too. So can a paragraph's letters past its text box.
            let sources = super::preview::unfiltered_bounds(layer, unfiltered).union(&pv.texture_rect.unwrap_or(Rect::EMPTY));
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
            (Change::Group { rect, quad, nearest }, copies || draws_everywhere(layer))
        };
        quad.map(|p| p.map(f64::to_bits)).hash(&mut hasher);
        let canvas = st.doc.bounds();
        let area = if everywhere || photocraft_compose::filter_layer::has_filter_layers(&st.doc) {
            canvas
        } else {
            // A style draws past the content, and resampling can add a pixel around it.
            let mut box_area = Rect::new(x0.floor() as i32, y0.floor() as i32, x1.ceil() as i32, y1.ceil() as i32);
            // Effects laid out over a frame the moved pixels are part of show anew on what stays in it too.
            let stays = frame_stays(&pv.doc, id);
            if !stays.is_empty() {
                box_area = box_area.union(&stays);
            }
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
            vacated,
            revision: hasher.finish(),
        })
    }

    /// The document area to composite, as the quad the styled preview takes; `None` when the box
    /// changes nothing on the canvas.
    pub(super) fn quad(&self) -> Option<[Point; 4]> {
        let (r, at) = (self.area, |x: i32, y: i32| Point::new(f64::from(x), f64::from(y)));
        (!r.is_empty()).then(|| [at(r.x0, r.y0), at(r.x1, r.y0), at(r.x1, r.y1), at(r.x0, r.y1)])
    }

    fn stack_kind(&self) -> StackKind {
        let moved = if let Change::Moved { masked, .. } = self.change { Some(masked) } else { None };
        let bent = matches!(&self.change, Change::Group { rect, quad, .. } if rect_to_quad_affine(*rect, *quad).is_none());
        StackKind { unfiltered: !self.unfiltered.is_empty(), moved, vacated: self.vacated, bent }
    }

    /// The documents to composite at `scale` work pixels per document pixel.
    fn stack(&self, scale: f64) -> Arc<Stack> {
        let k = reduction(scale);
        let mut stacks = self.kept.stacks.lock().unwrap_or_else(PoisonError::into_inner);
        stacks.retain(|s| s.revision == self.doc_revision);
        let kind = self.stack_kind();
        if let Some(s) = stacks.iter().find(|s| s.kind == kind && (s.k == k || !s.reducible)) {
            return Arc::clone(s);
        }
        let mut doc = match &self.change {
            // The preview document holds the layer without the area the box scales.
            Change::Scaled { .. } => self.under.clone(),
            Change::Group { .. } | Change::Tiled { .. } => {
                let mut doc = self.doc.clone();
                hide_ids(self.covering, &mut doc.layers);
                doc
            }
            Change::Moved { masked, .. } => {
                let mut doc = self.doc.clone();
                hide_ids(self.covering, &mut doc.layers);
                // The document under the box shows what a selection leaves of the layer, else hides it.
                let rest = self.under.layer(self.layer).filter(|l| l.visible).and_then(Layer::surface);
                if let Some(l) = doc.layer_mut(self.layer) {
                    clear_for_moved(l, rest, *masked);
                }
                doc
            }
        };
        // Reduced, shapes are drawn from their pixels: the path would draw them at full size.
        let reducible = reducible(&doc);
        let reduced = reducible && k > 1;
        if let (Change::Group { .. }, Some(group)) = (&self.change, doc.layer_mut(self.layer)) {
            super::preview::show_unfiltered(group, self.unfiltered);
            if kind.bent {
                without_copies(self.doc, group);
            }
        }
        if let (Change::Group { .. } | Change::Tiled { .. }, Some(l)) = (&self.change, doc.layer_mut(self.layer)) {
            as_moving_pixels(l, reduced);
        }
        // A moved layer's stay as they are, with the layers clipped to it, which show only on it.
        let mut under = if matches!(self.change, Change::Moved { .. }) { self.under.clone() } else { doc.clone() };
        if let (Change::Group { .. } | Change::Tiled { .. }, Some(group)) = (&self.change, under.layer_mut(self.layer)) {
            group.visible = false;
        }
        if reduced {
            doc = photocraft_compose::proxy::proxy_document(&doc, k);
            under = photocraft_compose::proxy::proxy_document(&under, k);
        }
        let stack = Arc::new(Stack { revision: self.doc_revision, kind, k: if reduced { k } else { 1 }, reducible, doc, under });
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
            Change::Group { rect, quad, nearest } | Change::Tiled { rect, quad, nearest } => {
                let mut map = Affine::IDENTITY;
                let still = *quad == corners(*rect);
                if let Some(h) = Homography::rect_to_quad(*rect, *quad).filter(|_| !still) {
                    // Where the commit puts it, asked before the box is reduced.
                    let (h, affine) = match photocraft_engine::transform_cmds::landing_move(self.doc, self.layer, &h) {
                        Some((h, affine)) => (h, Some(affine)),
                        None => (h, rect_to_quad_affine(*rect, *quad)),
                    };
                    map = affine.unwrap_or(map);
                    // What the commit refuses (a frame in perspective) stays where it is.
                    if !move_reduced(&mut doc, self.layer, &h, affine, k, *nearest) {
                        doc = stack.doc.clone();
                        map = Affine::IDENTITY;
                    }
                }
                if !stack.kind.bent && !put_copies(self.doc, self.layer, &mut doc, &map, stack.k, shown, *nearest) {
                    // What can't be drawn stays where it is, as the commit is refused.
                    doc = stack.doc.clone();
                    put_copies(self.doc, self.layer, &mut doc, &Affine::IDENTITY, stack.k, shown, *nearest);
                }
            }
            Change::Scaled { textures, to } => {
                let reach = super::style_reach(&doc, &[self.layer]).saturating_mul(2);
                if let Some(s) = doc.layer_mut(self.layer).and_then(Layer::surface_mut) {
                    write_scaled(s, textures, *to, k, shown.inflate(reach));
                }
            }
            Change::Moved { textures, place, nearest, columns, .. } => {
                let reach = super::style_reach(&doc, &[self.layer]).saturating_mul(2);
                let spans = spans_frame(self.doc, self.layer);
                let moved = moved_pixels(textures, place, *nearest, *columns, k, shown.inflate(reach), spans);
                if let Some(l) = doc.layer_mut(self.layer) {
                    put_moved(l, moved);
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
        let (scale, r) = reduced_area(shown, plan.scale, stack.k);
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

/// Whether the moving pixels of layer `id` have to be composited in the layer's place: under a layer that
/// blends with them (#27067), or in a clipping group that blends (#27073). So does a tiled smart object, and a group
/// holding one: the copies show around the box.
pub(super) fn needed(doc: &Document, id: LayerId) -> bool {
    super::has_uncovered_over(doc, id) || super::clip::blends(doc, id) || doc.layer(id).is_some_and(holds_copies)
}

/// The tiled smart objects shown in `layer`, itself included.
fn tiled_in(layer: &Layer) -> Vec<LayerId> {
    super::preview::shown_within(layer).filter(|l| tiled(l)).map(|l| l.id).collect()
}

/// Whether copies of a tiled smart object show in `layer`.
pub(super) fn holds_copies(layer: &Layer) -> bool {
    super::preview::shown_within(layer).any(tiled)
}

/// Moves layer `id` of `doc`, which is `k` times reduced, by `h` (and `affine` when it is affine), maps of the document at
/// full size. False when the commit refuses it.
pub(super) fn move_reduced(doc: &mut Document, id: LayerId, h: &Homography, affine: Option<Affine>, k: f64, nearest: bool) -> bool {
    let [a, b, c, d, e, f, g, i, w] = h.0;
    let h = Homography([a, b, c / k, d, e, f / k, g * k, i * k, w]);
    let affine = affine.map(|Affine { m: [a, b, c, d, x, y] }| Affine { m: [a, b, c, d, x / k, y / k] });
    photocraft_engine::transform_cmds::preview_transform(doc, id, &h, affine, nearest).is_ok()
}

/// `layer` for a stack whose pixels move: smart objects and type as pixels, tiled objects with none, which
/// [`put_copies`] draws for every composite.
pub(super) fn as_moving_pixels(layer: &mut Layer, shapes: bool) {
    let copies = tiled_in(layer);
    as_pixels(layer, shapes);
    for id in copies {
        if let Some(l) = within_mut(layer, id) {
            l.content = LayerContent::Raster(Surface::new(photocraft_color::PixelFormat::RGBA8));
        }
    }
}

/// Shows the tiled smart objects in `layer` of `real` without their copies, as a bent one is.
pub(super) fn without_copies(real: &Document, layer: &mut Layer) {
    for id in tiled_in(layer) {
        if let Some(l) = within_mut(layer, id)
            && let Some((own, _)) = photocraft_engine::smart_cmds::tiling::own_pixels(real, l)
            && let LayerContent::Smart(sm) = &mut l.content
        {
            (sm.cache, sm.tiling) = (Some(own), None);
        }
    }
}

fn within_mut(layer: &mut Layer, id: LayerId) -> Option<&mut Layer> {
    if layer.id == id {
        return Some(layer);
    }
    layer.children_mut()?.iter_mut().find_map(|child| within_mut(child, id))
}

/// Draws the copies of the tiled smart objects in layer `root` of `real`, moved by `map`, into their layers in `doc`, which
/// is `k` times reduced, where they show in `shown`. An object at rest that can't be drawn gets the pixels it has. False
/// when one that moves can't be drawn.
pub(super) fn put_copies(real: &Document, root: LayerId, doc: &mut Document, map: &Affine, k: u32, shown: Rect, nearest: bool) -> bool {
    let copies = real.layer(root).map(tiled_in).unwrap_or_default();
    if copies.is_empty() {
        return true;
    }
    // An effect laid out over the layer's frame needs all of it.
    let reach = super::style_reach(doc, &[root]).saturating_mul(2);
    let whole = copies.iter().any(|id| spans_frame(real, *id));
    let area = if whole { doc.bounds() } else { shown.inflate(reach).intersect(&doc.bounds()) };
    for id in copies {
        let drawn = photocraft_engine::smart_cmds::tiling::preview(real, id, map, f64::from(k), area, nearest);
        let pixels = match drawn {
            Some(pixels) => pixels,
            None if *map == Affine::IDENTITY => stored_pixels(real, id, k),
            None => return false,
        };
        if let Some(l) = doc.layer_mut(id) {
            l.content = LayerContent::Raster(pixels);
        }
    }
    true
}

/// The pixels layer `id` has in `doc`, `k` times reduced.
fn stored_pixels(doc: &Document, id: LayerId, k: u32) -> Surface {
    let mut stored = doc.clone();
    if let Some(l) = stored.layer_mut(id) {
        as_pixels(l, false);
    }
    let stored = if k > 1 { photocraft_compose::proxy::proxy_document(&stored, k) } else { stored };
    stored.layer(id).and_then(Layer::surface).cloned().unwrap_or_else(|| Surface::new(doc.pixel_format()))
}

fn tiled(layer: &Layer) -> bool {
    matches!(&layer.content, LayerContent::Smart(sm) if sm.tiled().is_some())
}

/// The whole step a document can be reduced by for a composite of `scale` work pixels per document pixel.
pub(super) fn reduction(scale: f64) -> u32 {
    if scale.is_finite() && scale > 0.0 { (1.0 / scale + 1e-6).floor().clamp(1.0, 4096.0) as u32 } else { 1 }
}

/// For a composite of `scale` work pixels per document pixel made from a document reduced `k` times: the work
/// pixels per pixel of that document, and its pixels that `shown` (work pixels) covers.
pub(super) fn reduced_area(shown: PixelRect, scale: f64, k: u32) -> (f64, Rect) {
    let scale = scale * f64::from(k);
    // A zoom of 1/3 is a rounding error off a whole step (it gives 1.00000003): full size.
    let scale = if (scale - 1.0).abs() < 1e-6 { 1.0 } else { scale };
    let edge = |v: i32, up: bool| {
        let v = f64::from(v) / scale;
        (if up { (v - 1e-6).ceil() } else { (v + 1e-6).floor() }) as i32
    };
    (scale, Rect::new(edge(shown.x0, false), edge(shown.y0, false), edge(shown.x1, true), edge(shown.y1, true)))
}

/// Whether a reduced copy of `doc` composites as `doc` does.
pub(super) fn reducible(doc: &Document) -> bool {
    crate::canvas::channel_view::proxy_matches(doc) && !has_path_drawn_shape(&doc.layers)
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

/// Empties the moving layer `l` for its moved pixels, which carry its linked masks (and the others when
/// `masked`); the rest of its look stays on it. `rest`, what a selection leaves of it, becomes its one
/// child, with the linked masks.
pub(super) fn clear_for_moved(l: &mut Layer, rest: Option<&Surface>, masked: bool) {
    let empty = || LayerContent::Raster(Surface::new(photocraft_color::PixelFormat::RGBA8));
    let linked = (l.mask.take_if(|m| masked || m.linked), l.vector_mask.take_if(|v| masked || v.linked));
    l.content = match rest {
        Some(surface) => {
            let mut rest = Layer::new(l.name.clone(), LayerContent::Raster(surface.clone()));
            (rest.mask, rest.vector_mask) = linked;
            Layer::group(l.name.clone(), vec![rest]).content
        }
        None => empty(),
    };
    l.fill_cache = None;
    l.frame = None;
    l.video = None;
    l.generative = None;
    if l.blend == BlendMode::PassThrough {
        l.blend = BlendMode::Normal;
    }
}

/// Gives `l`, emptied by [`clear_for_moved`], its moved pixels: over what a selection leaves of it, the two as a
/// group that takes the look `l` has.
pub(super) fn put_moved(l: &mut Layer, moved: Surface) {
    let rest = l.children_mut().and_then(|c| (!c.is_empty()).then(|| c.remove(0)));
    l.content = match rest {
        Some(rest) => {
            // A mask that hides nothing lays a group's effects out over the canvas, but not a pixel layer's.
            l.mask.take_if(|m| m.surface.tile_count() == 0 && m.surface.default_pixel().first().is_some_and(|v| *v >= 0.999));
            Layer::group(l.name.clone(), vec![rest, Layer::new(l.name.clone(), LayerContent::Raster(moved))]).content
        }
        None => LayerContent::Raster(moved),
    };
}

/// Whether layer `id` of `doc`, or a group holding it, has effects laid out over its frame
/// ([`photocraft_compose::effects::spans_frame`]): the compositor takes that frame from the pixels the layers
/// have, so how far the moved ones reach has to be kept ([`mark_reach`]).
pub(super) fn spans_frame(doc: &Document, id: LayerId) -> bool {
    doc.path_of(id)
        .is_some_and(|path| (1..=path.len()).any(|n| path.get(..n).and_then(|p| doc.layer_at(p)).is_some_and(photocraft_compose::effects::spans_frame)))
}

/// The area `under`, the document under the box, shows of the frames layer `id`'s moved pixels are part of: what a
/// selection leaves of the layer, and the rest of a group holding it, where that one's effects span it, with the
/// styles drawn around them. Empty
/// without such effects.
pub(super) fn frame_stays(under: &Document, id: LayerId) -> Rect {
    let Some(path) = under.path_of(id) else { return Rect::EMPTY };
    (1..=path.len())
        .filter_map(|n| under.layer_at(path.get(..n)?))
        .filter(|l| l.visible && photocraft_compose::effects::spans_frame(l))
        .map(|l| (l, photocraft_compose::layer_bounds(l, under.bounds())))
        .filter(|(_, r)| !r.is_empty())
        // What changes with the frame reaches as far as the styles on and in it draw.
        .map(|(l, r)| r.inflate(super::style_reach(under, &[l.id])))
        .fold(Rect::EMPTY, |all, r| if all.is_empty() { r } else { all.union(&r) })
}

/// Adds to `surface`, which holds the moved pixels in `shown`, the few past it that mark how far all of them
/// (inside `whole`) reach, so effects laid out over the layer's frame (a gradient) span what the commit's do,
/// however large the box is. `sample(cells, step)` gives the straight texels of the moved pixels, one for every
/// `step` × `step` of them, over `cells` (in those steps). The markers lie outside `shown`: they don't show.
pub(super) fn mark_reach(surface: &mut Surface, whole: Rect, shown: Rect, sample: impl Fn(Rect, i32) -> Option<Vec<[f32; 4]>>) {
    if whole.is_empty() || whole.intersect(&shown) == whole {
        return;
    }
    // A thin area has a cell for each step of its long side, however small its area: that bounds the cells too.
    let step_for = |r: Rect| {
        let by_area = (r.size().area() as f64 / REACH_PIXELS as f64).sqrt().ceil();
        let by_side = (f64::from(r.width().max(r.height())) / REACH_PIXELS as f64).ceil();
        by_area.max(by_side).max(1.0) as i32
    };
    let scan = |r: Rect, step: i32| {
        let up = |v: i32| v.saturating_add(step - 1).div_euclid(step);
        let cells = Rect::new(r.x0.div_euclid(step), r.y0.div_euclid(step), up(r.x1), up(r.y1));
        sample(cells, step).map(|texels| (cells, texels))
    };
    // All of them coarsely, then each side's outermost ones again, finer.
    let coarsest = step_for(whole);
    let Some(first) = scan(whole, coarsest) else { return };
    for alpha in REACH_ALPHAS {
        // The left, top, right and bottom sides.
        for side in 0..4 {
            let outermost = |(cells, texels): &(Rect, Vec<[f32; 4]>)| {
                let width = cells.width().max(1) as usize;
                texels
                    .iter()
                    .enumerate()
                    .filter(|(_, t)| t[3] >= alpha)
                    .map(|(i, t)| (cells.x0 + (i % width) as i32, cells.y0 + (i / width) as i32, *t))
                    .min_by_key(|&(x, y, _)| match side {
                        0 => i64::from(x),
                        1 => i64::from(y),
                        2 => -i64::from(x),
                        _ => -i64::from(y),
                    })
            };
            let Some(mut found) = outermost(&first) else { continue };
            let (mut step, mut search) = (coarsest, whole);
            while step > 1 {
                let (x, y, _) = found;
                // The cell found and one to either side of it, all along `search`.
                let near = |c: i32| (c.saturating_sub(1).saturating_mul(step), c.saturating_add(2).saturating_mul(step));
                let strip = if side % 2 == 0 {
                    let (x0, x1) = near(x);
                    Rect::new(x0, search.y0, x1, search.y1)
                } else {
                    let (y0, y1) = near(y);
                    Rect::new(search.x0, y0, search.x1, y1)
                };
                search = strip.intersect(&search);
                let finer = step_for(search);
                // A side too long to look at any finer keeps the coarse cell.
                if finer >= step {
                    break;
                }
                let Some(hit) = scan(search, finer).as_ref().and_then(outermost) else { break };
                (found, step) = (hit, finer);
            }
            let (x, y, texel) = found;
            let at = |v: i32| v.saturating_mul(step).saturating_add(step / 2);
            let (x, y) = (at(x), at(y));
            if !shown.contains(x, y) {
                surface.write_region(Rect::new(x, y, x.saturating_add(1), y.saturating_add(1)), &texel);
            }
        }
    }
}

/// The moving texels where `place` (document pixels) puts them, in pixels `k` times larger, as far as `within`; and,
/// when the layer's effects `span` its frame, the markers of how far the rest reach ([`mark_reach`]).
fn moved_pixels(textures: &PreviewTextures, place: &Place, nearest: bool, columns: Option<(f64, f64)>, k: f64, within: Rect, span: bool) -> Surface {
    let mut surface = Surface::new(photocraft_color::PixelFormat::RGBA8);
    let source_scale = match place {
        Place::Quad(quad) => PreviewMap::quad(*quad).source_scale(textures.size()),
        Place::Mesh(_) => 1.0,
    };
    let points = |k: f64| -> Vec<Point> { place.points().iter().map(|p| Point::new(p.x / k, p.y / k)).collect() };
    // The moved pixels over `r`, in pixels `step` times larger than the surface's.
    let sample = |r: Rect, step: i32| -> Option<Vec<[f32; 4]>> {
        let k = k * f64::from(step);
        let level = PreviewTextures::choose((1.0 / k) as f32, source_scale, nearest).level;
        let (image, uv) = textures.level_image(level).filter(|_| !r.is_empty())?;
        let at = points(k);
        let mut texels = match (place, at.as_slice()) {
            (Place::Quad(_), &[a, b, c, d]) => {
                let quad = [a, b, c, d];
                let to_unit = craft::behavior::geometry::Homography::unit_to_quad(quad).and_then(|h| h.inverse())?;
                let inside = Point::new(quad.iter().map(|p| p.x / 4.0).sum(), quad.iter().map(|p| p.y / 4.0).sum());
                resample(&image, uv, &to_unit, inside, PixelRect::new(r.x0, r.y0, r.x1, r.y1), nearest).texels
            }
            (Place::Mesh(mesh), _) => mesh_texels(&image, uv, mesh, &at, r, nearest),
            _ => return None,
        };
        if let Some((left, right)) = columns {
            for row in texels.chunks_mut(r.width().max(1) as usize) {
                for (i, texel) in row.iter_mut().enumerate() {
                    let centre = (f64::from(r.x0) + i as f64 + 0.5) * k;
                    if centre < left || centre > right {
                        *texel = [0.0; 4];
                    }
                }
            }
        }
        Some(texels)
    };
    let (x0, y0, x1, y1) =
        points(k).iter().fold((f64::MAX, f64::MAX, f64::MIN, f64::MIN), |(x0, y0, x1, y1), p| (x0.min(p.x), y0.min(p.y), x1.max(p.x), y1.max(p.y)));
    // A smooth edge fades over half a texel outside it.
    let whole = Rect::new(x0.floor() as i32, y0.floor() as i32, x1.ceil() as i32, y1.ceil() as i32).inflate(1);
    let r = whole.intersect(&within);
    if let Some(texels) = sample(r, 1) {
        surface.write_region(r, texels.as_flattened());
    }
    if span {
        mark_reach(&mut surface, whole, within, sample);
    }
    surface
}

/// `image` (premultiplied, of which `uv` covers the source) drawn over `r` through the triangles of `mesh`
/// with its vertices at `points`, in drawing order, a fold's parts over each other: straight texels, row by row.
fn mesh_texels(image: &ColorImage, uv: [f32; 2], mesh: &PreviewMesh, points: &[Point], r: Rect, nearest: bool) -> Vec<[f32; 4]> {
    let (width, [iw, ih]) = (r.width() as usize, image.size);
    let mut out = vec![[0.0f32; 4]; width * r.height() as usize];
    if iw == 0 || ih == 0 {
        return out;
    }
    let texel = |x: f64, y: f64| {
        let (x, y) = (x.clamp(0.0, (iw - 1) as f64) as usize, y.clamp(0.0, (ih - 1) as f64) as usize);
        image.pixels.get(y * iw + x).map_or([0.0; 4], |c| c.to_array().map(f32::from))
    };
    for &[a, b, c] in mesh.indices.as_chunks::<3>().0 {
        let corner = |i: u32| Some((*points.get(i as usize)?, *mesh.uv.get(i as usize)?));
        let (Some((a, ta)), Some((b, tb)), Some((c, tc))) = (corner(a), corner(b), corner(c)) else { continue };
        let area = (b - a).cross(c - a);
        if !area.is_finite() || area == 0.0 {
            continue;
        }
        // Counter-clockwise, so two triangles beside each other run their shared edge in opposite directions.
        let ([b, c], [tb, tc], area) = if area < 0.0 { ([c, b], [tc, tb], -area) } else { ([b, c], [tb, tc], area) };
        let span = |p: [f64; 3], from: i32, to: i32| {
            let (lo, hi) = (p[0].min(p[1]).min(p[2]), p[0].max(p[1]).max(p[2]));
            ((lo - 0.5).ceil().max(f64::from(from)) as i32, (hi - 0.5).floor().min(f64::from(to - 1)) as i32)
        };
        let ((x0, x1), (y0, y1)) = (span([a.x, b.x, c.x], r.x0, r.x1), span([a.y, b.y, c.y], r.y0, r.y1));
        for y in y0..=y1 {
            for x in x0..=x1 {
                let p = Point::new(f64::from(x) + 0.5, f64::from(y) + 0.5);
                let (Some(u), Some(v), Some(w)) = (inside_edge(b, c, p), inside_edge(c, a, p), inside_edge(a, b, p)) else { continue };
                let (u, v, w) = (u / area, v / area, w / area);
                let s = |i: usize, side: usize| (u * f64::from(ta[i]) + v * f64::from(tb[i]) + w * f64::from(tc[i])) * f64::from(uv[i]) * side as f64;
                let (tx, ty) = (s(0, iw), s(1, ih));
                let premultiplied = if nearest {
                    texel(tx, ty)
                } else {
                    let (tx, ty) = (tx - 0.5, ty - 0.5);
                    let (fx, fy) = ((tx - tx.floor()) as f32, (ty - ty.floor()) as f32);
                    let (tx, ty) = (tx.floor(), ty.floor());
                    let (p, q, s, t) = (texel(tx, ty), texel(tx + 1.0, ty), texel(tx, ty + 1.0), texel(tx + 1.0, ty + 1.0));
                    [0, 1, 2, 3].map(|i| {
                        let (top, bottom) = (p[i] + (q[i] - p[i]) * fx, s[i] + (t[i] - s[i]) * fx);
                        top + (bottom - top) * fy
                    })
                };
                let alpha = premultiplied[3];
                // A fold's transparent part leaves what is under it.
                if alpha <= 0.0 {
                    continue;
                }
                let Some(o) = out.get_mut((y - r.y0) as usize * width + (x - r.x0) as usize) else { continue };
                let keep = 1.0 - (alpha / 255.0).clamp(0.0, 1.0);
                *o = [0, 1, 2, 3].map(|i| premultiplied[i] / 255.0 + o[i] * keep);
            }
        }
    }
    for [r, g, b, a] in &mut out {
        if *a > 0.0 {
            [*r, *g, *b] = [*r, *g, *b].map(|v| (v / *a).clamp(0.0, 1.0));
            *a = a.min(1.0);
        }
    }
    out
}

/// Twice the area of `from`, `to` and `p` when `p` is on the inner side of that edge of a counter-clockwise
/// triangle. A point on the edge belongs to one of the two triangles that share it, so a see-through pixel
/// there isn't drawn twice: the edge is measured from the same end for both.
fn inside_edge(from: Point, to: Point, p: Point) -> Option<f64> {
    let first = (from.y, from.x) < (to.y, to.x);
    let (a, b) = if first { (from, to) } else { (to, from) };
    let side = (b - a).cross(p - a);
    let side = if first { side } else { -side };
    (side > 0.0 || (side == 0.0 && first)).then_some(side.abs())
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

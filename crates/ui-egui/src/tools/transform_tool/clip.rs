//! Clipping masks in the Free Transform live preview (#6700).
//!
//! The box draws the moving layer on its own, over the document without it. A layer clipped to a
//! base that stays would show whole, and the layers clipped to a moving base would vanish with
//! the base hidden under the box. So a layer in a clipping group is composited through the styled
//! preview's hook ([`StyledSource`]), rebuilt whenever the box or the layers change and drawn from
//! its cache otherwise, as the commit will draw it: a moving clipped layer shows only through its
//! base's pixels, and a moving base carries the layers clipped to it, which stay in place and show
//! through it where it now is.
//!
//! The composite is drawn over the canvas with Normal blending. A group whose blend modes meet
//! what is under the moving layer ([`blends`]) is composited in its place in the document instead
//! (#27073, [`super::in_place`]). A moving clipped layer is drawn over its base, which stays in the document under the
//! box, rather than inside it: exact where the base is opaque, while where the base is partly
//! transparent the base and what is under it show through a little more than after the commit.

use craft::imaging::ui::transform_preview::{StylePlan, StyledContent, StyledSource};
use egui::ColorImage;
use photocraft_color::{BlendMode, ColorMode, PixelFormat};
use photocraft_compose::effects;
use photocraft_doc::{BlendIf, Document, FillCache, Layer, LayerContent, LayerId, LayerMask, VectorMask};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use super::preview::{composite_image, solo_layer, unmask_groups};
use crate::PhotocraftApp;
use crate::transform_fx::{self, PlacedMask};

/// The clipping group of a layer that moves whole, kept up to date with edits made while the box
/// is open ([`Self::follow`]).
pub(crate) struct ClipPreview {
    group: Option<Group>,
    /// The group's members and how they looked when `group` rendered them.
    key: Option<(Members, Vec<Look>)>,
    max_side: usize,
    /// The rectangle the moving texels cover, to prepare them again ([`Self::frame`]).
    frame: Rect,
}

/// The clipping group a moving layer previews with.
enum Group {
    /// The moving layer is clipped to `base`, which stays: `shape` is the base's pixels.
    Clipped { base: LayerId, shape: Rendered },
    /// The moving layer is a clipping base: the layers clipped to it, from the bottom up, with
    /// their pixels. An adjustment layer has none of its own: its masks' coverage, `None` without
    /// a mask.
    Base { clipped: Vec<(LayerId, Option<Rendered>)> },
}

/// Which layers a clipping group holds besides the moving one.
#[derive(PartialEq)]
enum Members {
    /// Clipped to this base.
    Clipped(LayerId),
    /// The base of these, from the bottom up.
    Base(Vec<LayerId>),
}

/// What a member's prepared pixels hold of it: an edit to any of these renders them again.
#[derive(PartialEq)]
struct Look {
    content: LayerContent,
    mask: Option<LayerMask>,
    vector_mask: Option<VectorMask>,
    blend_if: BlendIf,
    fill_cache: Option<FillCache>,
}

/// A layer rendered on its own: its pixels with its masks, without its style, opacity, fill or
/// blend mode (the work layer applies those live). Premultiplied texels over `rect`, of which
/// `uv` covers it, reduced like the moving texels when the layer is larger than a texture.
pub(crate) struct Rendered {
    rect: Rect,
    image: ColorImage,
    uv: [f32; 2],
}

impl ClipPreview {
    /// The clipping group the layer `id` of `doc` moves in, when it moves whole; its texels cover
    /// `frame`.
    pub(super) fn of(doc: &Document, id: LayerId, frame: Rect, max_side: usize) -> Self {
        Self { group: Group::of(doc, id, max_side), key: key(doc, id), max_side, frame }
    }

    /// The rectangle the moving texels cover and their largest side.
    pub(super) fn frame(&self) -> (Rect, usize) {
        (self.frame, self.max_side)
    }

    /// Whether the moving layer is in a clipping group: the preview composites it.
    pub(super) fn grouped(&self) -> bool {
        self.group.is_some()
    }

    /// Follows an edit made while the box is open: the moving layer `id` clipped, released or
    /// given other layers clipped to it in `doc`, or a layer of its group given other pixels or
    /// masks, renders its group again.
    pub(super) fn follow(&mut self, doc: &Document, id: LayerId) {
        let now = key(doc, id);
        if now != self.key {
            self.group = Group::of(doc, id, self.max_side);
            self.key = now;
        }
    }

    /// The pixels preparing this preview renders for the layer `id` of `doc`, so a large group
    /// prepares in the background with the rest.
    pub(super) fn area(doc: &Document, id: LayerId) -> u64 {
        let canvas = doc.bounds();
        // Whether the layers are a still base's shape rather than layers clipped to a moving base.
        let (ids, shape) = match members(doc, id) {
            Some(Members::Clipped(base)) => (vec![base], true),
            Some(Members::Base(ids)) => (ids, false),
            None => (Vec::new(), false),
        };
        ids.iter()
            .filter_map(|l| doc.layer(*l))
            .map(|l| {
                if is_adjustment(l) {
                    // Rendered over the whole canvas for its masks' coverage; with no mask, a
                    // clipped one is not rendered at all.
                    return if shape || is_masked(l) { canvas.size().area() } else { 0 };
                }
                photocraft_compose::composite_bounds(l, canvas).unwrap_or(canvas).intersect(&canvas).size().area()
            })
            .fold(0, u64::saturating_add)
    }

    /// Hide in `doc` (the document under the box) the layers this preview draws over the box.
    pub(super) fn hide_in(&self, doc: &mut Document) {
        for id in self.drawn() {
            if let Some(l) = doc.layer_mut(id) {
                l.visible = false;
            }
        }
    }

    /// The layers drawn over the box besides the moving one.
    pub(super) fn drawn(&self) -> impl Iterator<Item = LayerId> + '_ {
        let ids: &[(LayerId, Option<Rendered>)] = match &self.group {
            Some(Group::Base { clipped }) => clipped,
            _ => &[],
        };
        ids.iter().map(|(id, _)| *id)
    }
}

/// The layers in the clipping group of the layer `id` of `doc`: `None` for a layer in none.
fn members(doc: &Document, id: LayerId) -> Option<Members> {
    let path = doc.path_of(id)?;
    let (k, parent) = path.split_last()?;
    let siblings: &[Layer] = if parent.is_empty() {
        &doc.layers
    } else {
        match &doc.layer_at(parent)?.content {
            LayerContent::Group(g) => &g.children,
            _ => return None,
        }
    };
    if siblings.get(*k)?.clipped {
        return Some(Members::Clipped(siblings.get(..*k)?.iter().rev().find(|l| !l.clipped)?.id));
    }
    let clipped: Vec<_> = siblings.get(k + 1..)?.iter().take_while(|l| l.clipped).map(|l| l.id).collect();
    (!clipped.is_empty()).then_some(Members::Base(clipped))
}

/// Whether a blend mode in the clipping group of the layer `id` of `doc` meets pixels this preview's own
/// composite does not have. For a moving clipped layer that is any mode in the group: its own meets the
/// base, the base's the layers under the group, and a layer's clipped above it meets the moving pixels.
/// For a moving base it is its own mode, or one of the layers clipped to it when they blend one by one.
/// Normal and Dissolve don't mix with what is under them.
pub(super) fn blends(doc: &Document, id: LayerId) -> bool {
    let mixes = |l: &Layer| l.visible && !matches!(l.blend, BlendMode::Normal | BlendMode::PassThrough | BlendMode::Dissolve);
    let any = |ids: &[LayerId]| ids.iter().filter_map(|l| doc.layer(*l)).any(mixes);
    let Some(moving) = doc.layer(id) else { return false };
    match members(doc, id) {
        Some(Members::Clipped(base)) => {
            let Some(Members::Base(clipped)) = members(doc, base) else { return false };
            any(&[base]) || any(&clipped)
        }
        Some(Members::Base(clipped)) => mixes(moving) || (!moving.advanced.blend_clipped && any(&clipped)),
        None => false,
    }
}

/// The members of the layer `id`'s clipping group in `doc` and how they look.
fn key(doc: &Document, id: LayerId) -> Option<(Members, Vec<Look>)> {
    let members = members(doc, id)?;
    let ids = match &members {
        Members::Clipped(base) => std::slice::from_ref(base),
        Members::Base(ids) => ids.as_slice(),
    };
    let looks = ids
        .iter()
        .filter_map(|l| doc.layer(*l))
        .map(|l| Look {
            content: l.content.clone(),
            mask: l.mask.clone(),
            vector_mask: l.vector_mask.clone(),
            blend_if: l.blend_if.clone(),
            fill_cache: l.fill_cache.clone(),
        })
        .collect();
    Some((members, looks))
}

/// The layer `id` of `doc` and the groups that hold it; `None` when `doc` has no such layer.
fn path_ids(doc: &Document, id: LayerId) -> Option<Vec<LayerId>> {
    let path = doc.path_of(id)?;
    (1..=path.len()).map(|n| doc.layer_at(&path[..n]).map(|l| l.id)).collect()
}

/// Shows the layer `id` of `doc` and the groups it is in, so it renders while any is hidden.
pub(super) fn show_with_ancestors(doc: &mut Document, id: LayerId) {
    let Some(path) = doc.path_of(id) else { return };
    for n in 1..=path.len() {
        if let Some(l) = doc.layer_at_mut(&path[..n]) {
            l.visible = true;
        }
    }
}

fn is_adjustment(layer: &Layer) -> bool {
    matches!(layer.content, LayerContent::Adjustment(_))
}

fn is_masked(layer: &Layer) -> bool {
    layer.mask.as_ref().is_some_and(|m| m.enabled) || layer.vector_mask.as_ref().is_some_and(|v| v.enabled)
}

impl Group {
    fn of(doc: &Document, id: LayerId, max_side: usize) -> Option<Self> {
        Some(match members(doc, id)? {
            Members::Clipped(base) => {
                // An adjustment base has no pixels: what is clipped to it shows where its masks do.
                let prep = if doc.layer(base).is_some_and(is_adjustment) { Prep::Coverage } else { Prep::Shape };
                Self::Clipped { base, shape: Rendered::of(doc, base, max_side, prep)? }
            }
            Members::Base(ids) => Self::Base {
                clipped: ids
                    .into_iter()
                    .map(|l| {
                        let layer = doc.layer(l);
                        let adjustment = layer.is_some_and(is_adjustment);
                        let masked = layer.is_some_and(is_masked);
                        let prep = if adjustment { Prep::Coverage } else { Prep::Member };
                        (l, (!adjustment || masked).then(|| Rendered::of(doc, l, max_side, prep)).flatten())
                    })
                    .collect(),
            },
        })
    }
}

/// What a layer is rendered for.
#[derive(Clone, Copy, PartialEq)]
enum Prep {
    /// The shape of a still base: its pixels after its Blend If.
    Shape,
    /// A layer clipped to a moving base: the group applies its Blend If live.
    Member,
    /// An adjustment clipped to a moving base: its masks' coverage.
    Coverage,
}

impl Rendered {
    /// Composited at most `max_side` on a side, in bands or reduced: a large layer never takes a
    /// full-size float copy. [`Prep::Coverage`] renders white in place of the layer's content, so
    /// the alpha is its masks' coverage: an adjustment layer's, which has no pixels of its own.
    /// The groups it is in add nothing: the moving layer is drawn without their opacity, fill and
    /// style too, and their masks clip the composite as a whole ([`ClipSource::compose`]). The
    /// cache key follows none of them.
    fn of(doc: &Document, id: LayerId, max_side: usize, prep: Prep) -> Option<Self> {
        let coverage = prep == Prep::Coverage;
        let layer = doc.layer(id)?;
        let canvas = doc.bounds();
        // An adjustment has no bounds of its own: it covers the canvas where its masks let it.
        let bounds = if coverage { None } else { photocraft_compose::composite_bounds(layer, canvas) };
        let rect = bounds.unwrap_or(canvas).intersect(&canvas);
        if rect.is_empty() {
            return Some(Self { rect, image: ColorImage::new([1, 1], vec![egui::Color32::TRANSPARENT]), uv: [1.0, 1.0] });
        }
        let mut solo = doc.clone();
        solo_layer(&mut solo.layers, id);
        show_with_ancestors(&mut solo, id);
        if let Some(path) = solo.path_of(id) {
            for n in 1..path.len() {
                if let Some(g) = solo.layer_at_mut(&path[..n]) {
                    g.opacity = 1.0;
                    g.fill_opacity = 1.0;
                    g.effects.enabled = false;
                }
            }
        }
        unmask_groups(&mut solo, id);
        let l = solo.layer_mut(id)?;
        l.effects.enabled = false;
        l.opacity = 1.0;
        l.fill_opacity = 1.0;
        l.blend = BlendMode::Normal;
        if coverage {
            l.content = LayerContent::Raster(Surface::with_default(PixelFormat::RGBA8, &[1.0; 4]));
        }
        if prep != Prep::Shape {
            // The group applies the member's Blend If live, and for an adjustment it judges the
            // result, not the placeholder.
            l.blend_if = Default::default();
        }
        let (image, uv) = composite_image(&solo, rect, max_side);
        Some(Self { rect, image, uv })
    }

    /// The straight `[r, g, b, a]` at the document point `(x, y)`, transparent outside.
    fn at(&self, x: f64, y: f64) -> [f32; 4] {
        let r = self.rect;
        let (w, h) = (f64::from(r.width()), f64::from(r.height()));
        let (u, v) = ((x - f64::from(r.x0)) / w, (y - f64::from(r.y0)) / h);
        if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
            return [0.0; 4];
        }
        let [iw, ih] = self.image.size;
        let tx = ((u * f64::from(self.uv[0]) * iw as f64) as usize).min(iw.saturating_sub(1));
        let ty = ((v * f64::from(self.uv[1]) * ih as f64) as usize).min(ih.saturating_sub(1));
        self.image.pixels.get(ty * iw + tx).map_or([0.0; 4], |c| c.to_srgba_unmultiplied().map(|v| f32::from(v) / 255.0))
    }

    /// These pixels over the work rectangle `area` at `scale` work pixels per document pixel, as
    /// a layer's surface in `format`: RGBA, or one channel for their alpha (a mask).
    fn work_surface(&self, area: Rect, scale: f64, format: PixelFormat) -> Surface {
        let mut s = Surface::new(format);
        let r = self.rect;
        let edge = |v: i32, up: bool| {
            let v = f64::from(v) * scale;
            (if up { v.ceil() } else { v.floor() }) as i32
        };
        let area = area.intersect(&Rect::new(edge(r.x0, false), edge(r.y0, false), edge(r.x1, true), edge(r.y1, true)));
        if area.is_empty() {
            return s;
        }
        let alpha = format.channels() == 1;
        let mut flat = Vec::with_capacity(area.width() as usize * area.height() as usize * format.channels());
        for y in area.y0..area.y1 {
            for x in area.x0..area.x1 {
                let p = self.at((f64::from(x) + 0.5) / scale, (f64::from(y) + 0.5) / scale);
                flat.extend(if alpha { &p[3..] } else { &p[..] });
            }
        }
        s.write_region(area, &flat);
        s
    }
}

/// The open session's moving layer in its clipping group, as the framework's styled preview
/// composites it.
pub struct ClipSource<'a> {
    /// The document as it is now: the layers' opacity, fill, style and visibility, so edits made
    /// while the box is open show.
    doc: &'a Document,
    layer: &'a Layer,
    clip: &'a Group,
    revision: u64,
    /// Under View › Show Active Layer Only: the layers the view draws, which the active layer's path holds. A layer
    /// clipped to the moving base that is not among them is hidden there, so it is left out here too.
    shown: Option<Vec<LayerId>>,
    /// The document columns the commit keeps ([`super::committed_columns`]).
    columns: Option<(f64, f64)>,
}

impl<'a> ClipSource<'a> {
    /// The source of the open session's moving layer. `None` for a layer in no clipping group or
    /// a hidden one.
    pub fn new(app: &'a PhotocraftApp) -> Option<Self> {
        let (t, pv) = (app.ui.transform.as_ref()?, app.transform_preview.as_ref()?);
        let clip = pv.clip.as_ref()?.group.as_ref()?;
        let st = app.session.active().filter(|st| st.doc.id == pv.doc.id)?;
        let layer = st.doc.layer(LayerId(t.layer)).filter(|l| l.visible)?;
        let view = super::preview::view_of(st);
        // The view's layer is in the revision, so turning the view on or off, or another layer shown, composites again.
        let revision = transform_fx::revision_of(st.revision, layer).wrapping_add(view.map_or(0, |l| l.0.wrapping_add(1).wrapping_mul(0x9e37_79b9_7f4a_7c15)));
        let shown = view.and_then(|active| path_ids(&st.doc, active));
        let columns = super::committed_columns(app);
        Some(Self { doc: &st.doc, layer, clip, revision, shown, columns })
    }

    /// The still layers of the group as they are now.
    fn clipped(&self) -> impl Iterator<Item = (&'a Layer, Option<&'a Rendered>)> + '_ {
        let ids: &'a [(LayerId, Option<Rendered>)] = match self.clip {
            Group::Base { clipped } => clipped,
            Group::Clipped { .. } => &[],
        };
        ids.iter().filter(|(id, _)| self.shown.as_ref().is_none_or(|shown| shown.contains(id))).filter_map(|(id, px)| Some((self.doc.layer(*id)?, px.as_ref())))
    }
}

impl StyledSource for ClipSource<'_> {
    fn revision(&self) -> u64 {
        self.revision
    }

    fn pixel_cost_ns(&self) -> f64 {
        // The clip itself is one lookup per pixel; each clipped layer is composited again.
        self.clipped().fold(transform_fx::pixel_cost_ns(self.layer) + 4.0, |c, (l, _)| c + transform_fx::pixel_cost_ns(l))
    }

    fn reach(&self, scale: f64) -> i32 {
        // What is clipped stays inside the base: only the moving layer's own style reaches out.
        effects::margin(&transform_fx::work_layer(self.layer, scale))
    }

    fn compose(&self, plan: &StylePlan, content: &StyledContent) -> Option<ColorImage> {
        let kept = transform_fx::keep_columns(content, self.columns, plan.scale);
        let content = kept.as_ref().unwrap_or(content);
        let work = transform_fx::work_layer(self.layer, plan.scale);
        // The unlinked masks stay where they are: they clip the moving pixels in their new place,
        // and those that hide the style clip what is drawn from them (#4560).
        let canvas = self.doc.bounds();
        let mut placed = content.clone();
        if let Some(mask) = PlacedMask::of(self.layer, canvas, false) {
            let area = Rect::new(content.rect.x0, content.rect.y0, content.rect.x1, content.rect.y1);
            mask.clip(&mut placed.texels, area, plan.scale);
        }
        let hiding = PlacedMask::of(self.layer, canvas, true);
        // The masks of the groups around the clipping group stay in place as well (#27058).
        let groups = PlacedMask::around(self.doc, self.layer.id);
        match self.clip {
            Group::Clipped { base, shape } => {
                let mut buf = transform_fx::compose(self.doc, &work, plan, placed)?;
                if let Some(mask) = &hiding {
                    let shown = buf.rect;
                    mask.clip(&mut buf.px, shown, plan.scale);
                }
                // The base shows its clipped layers at its opacity and fill; hidden, it hides them.
                let opacity = self.doc.layer(*base).map_or(0.0, |b| if b.visible { b.opacity * b.fill_opacity } else { 0.0 });
                let (s, w) = (plan.scale, buf.rect.width().max(1) as usize);
                let (x0, y0) = (buf.rect.x0, buf.rect.y0);
                for (i, p) in buf.px.iter_mut().enumerate() {
                    let (x, y) = (x0 + (i % w) as i32, y0 + (i / w) as i32);
                    p[3] *= shape.at((f64::from(x) + 0.5) / s, (f64::from(y) + 0.5) / s)[3] * opacity;
                }
                transform_fx::clip_all(&groups, &mut buf, plan.scale);
                Some(transform_fx::image(&buf))
            }
            Group::Base { .. } => self.compose_group(work, plan, &placed, hiding.as_ref(), &groups),
        }
    }
}

impl ClipSource<'_> {
    /// The moving base (`work`, with `content` as its pixels) and the layers clipped to it,
    /// composited at `plan.scale` over `plan.shown` by the compositor that draws the document.
    /// `hiding` and `groups` are the masks that clip the result.
    fn compose_group(
        &self,
        mut work: Layer,
        plan: &StylePlan,
        content: &StyledContent,
        hiding: Option<&PlacedMask>,
        groups: &[PlacedMask],
    ) -> Option<ColorImage> {
        let area = Rect::new(content.rect.x0, content.rect.y0, content.rect.x1, content.rect.y1);
        if content.texels.len() != area.width() as usize * area.height() as usize {
            return None;
        }
        let flat: Vec<f32> = content.texels.iter().flat_map(|p| *p).collect();
        if let Some(s) = work.surface_mut() {
            s.write_region(area, &flat);
        }
        work.clipped = false;
        let s = plan.scale;
        let mut layers = vec![work];
        for (l, px) in self.clipped() {
            let mut c = l.clone();
            c.clipped = true;
            // The prepared pixels carry the masks; an adjustment's carry only its masks' coverage.
            c.mask = None;
            c.vector_mask = None;
            c.fill_cache = None;
            match px {
                Some(px) if matches!(c.content, LayerContent::Adjustment(_)) => {
                    c.mask = Some(LayerMask { surface: px.work_surface(area, s, PixelFormat::GRAY8), ..LayerMask::reveal_all() });
                }
                Some(px) => c.content = LayerContent::Raster(px.work_surface(area, s, PixelFormat::RGBA8)),
                None => {}
            }
            photocraft_engine::image_cmds::scale_effects_preview(&mut c.effects, s as f32);
            c.effects.reference = c.effects.reference.map(|(x, y)| (x * s, y * s));
            layers.push(c);
        }
        let shown = Rect::new(plan.shown.x0, plan.shown.y0, plan.shown.x1, plan.shown.y1);
        let size = photocraft_geom::Size::new(shown.x1.max(1) as u32, shown.y1.max(1) as u32);
        // At the document's depth: 32-bit documents blend in linear light.
        let mut group = Document::new("", size, ColorMode::Rgb, self.doc.depth);
        group.global_light = self.doc.global_light;
        group.patterns = self.doc.patterns.clone();
        let ids: Vec<_> = layers.iter().map(|l| l.id).collect();
        group.layers = layers.into();
        group.mark_from_artboard(self.doc, ids);
        // The base and clipped members are raster proxies. Plain groups still lay their gradient
        // strokes over the original canvas, not the scratch document's visible rectangle.
        let gradient_groups: Vec<_> = std::iter::once(self.layer)
            .chain(self.clipped().map(|(layer, _)| layer))
            .filter(|layer| photocraft_compose::group_gradient_stroke_frame(self.doc, layer).is_some())
            .map(|layer| layer.id)
            .collect();
        let canvas = transform_fx::scaled_rect(self.doc.bounds(), s);
        let mut out = photocraft_compose::render_with_proxy_group_strokes(&group, shown, &gradient_groups, canvas);
        if let Some(mask) = hiding {
            let rect = out.rect;
            mask.clip(&mut out.px, rect, s);
        }
        transform_fx::clip_all(groups, &mut out, s);
        Some(transform_fx::image(&out))
    }
}

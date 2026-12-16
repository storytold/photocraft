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
//! A layer whose blend mode meets the layers under it ([`blends_with_backdrop`]: a mode other than
//! Normal and Pass Through, in no group that composites its members on their own) is composited the
//! same way, also without a style (#19869): over the layers under the box, in its mode, as the
//! commit draws it. The canvas already shows those layers, so what is drawn is only what the layer
//! changes ([`lift`]). Other layers are drawn over transparency with Normal blending, like the mesh
//! they replace: also a layer in a clipping group (a base or a clipped layer, which the clipping
//! group's own source composites, always in Normal), and a layer the preview cannot blend as the
//! commit does (adjustment layers over it, Blend If, channel restrictions or a knockout).

use craft::imaging::ui::transform_preview::{StylePlan, StyledBudget, StyledContent, StyledSource};
use craft::ui::canvas::PixelRect;
use egui::{Color32, ColorImage};
use photocraft_color::{BlendMode, PixelFormat};
use photocraft_compose::Buffer;
use photocraft_compose::effects::{self, TextureCtx};
use photocraft_doc::{Document, Effect, Knockout, Layer, LayerContent, LayerId};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use crate::PhotocraftApp;

/// Rough cost of compositing one work pixel with `layer`'s style, in nanoseconds: measured per
/// effect at default settings on an Apple M3 Pro, release build. A Stroke costs the most by far
/// (two chamfer distance fields over the whole composite, 46 ns whatever its width); shadows and
/// glows build one blurred map (5 to 7 ns), Satin and Bevel & Emboss a little more (8 to 14 ns)
/// and overlays next to nothing. Resampling, laying the style on and the upload add about 12 ns.
pub fn pixel_cost_ns(layer: &Layer) -> f64 {
    let enabled = || layer.effects.items.iter().filter(|e| e.enabled());
    let maps: f64 = enabled()
        .map(|e| match e {
            Effect::Stroke(_) | Effect::ColorOverlay { .. } | Effect::GradientOverlay { .. } | Effect::PatternOverlay { .. } => 1.0,
            Effect::Satin(_) | Effect::BevelEmboss(_) => 12.0,
            Effect::DropShadow(_) | Effect::InnerShadow(_) | Effect::OuterGlow(_) | Effect::InnerGlow(_) => 6.0,
        })
        .sum();
    // Every Stroke reads the same two distance fields.
    let fields = if enabled().any(|e| matches!(e, Effect::Stroke(_))) { 46.0 } else { 0.0 };
    12.0 + maps + fields
}

/// The moving layer as the compositor styles it at `scale`: its style at that scale with its
/// opacity, fill and Advanced Blending, over plain pixels (the texels are rendered already, with
/// the masks applied).
pub fn work_layer(layer: &Layer, scale: f64) -> Layer {
    let mut l = layer.clone();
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
    /// The moving layer as it is now: its style, opacity, fill, blend mode and Advanced Blending,
    /// so edits made while the box is open show.
    layer: &'a Layer,
    /// Changes whenever the document or the layer's opacity, fill or blend mode does.
    revision: u64,
    /// The layers under the box, for a layer whose blend mode meets them
    /// ([`blends_with_backdrop`]); `None` composites over transparency.
    backdrop: Option<Backdrop<'a>>,
}

impl<'a> LayerStyleSource<'a> {
    /// The source of the open session's moving layer. `None` for a layer without a style or a
    /// blend mode that meets the layers under it (also once that is switched off while the box is
    /// open) or a hidden one: the bare pixels are drawn instead.
    pub fn new(app: &'a PhotocraftApp) -> Option<Self> {
        let (t, pv) = (app.ui.transform.as_ref()?, app.transform_preview.as_ref()?);
        let st = app.session.active().filter(|st| st.doc.id == pv.doc.id)?;
        let layer = st.doc.layer(LayerId(t.layer)).filter(|l| l.visible)?;
        let blends = blends_with_backdrop(&st.doc, layer);
        if !blends && !effects::has_effects(layer) {
            return None;
        }
        let backdrop = blends.then(|| Backdrop {
            doc: &pv.doc,
            kept: &pv.backdrop,
            revision: st.revision,
            budget: StyledBudget::default().pixels(pixel_cost_ns(layer), false),
        });
        Some(Self { doc: &st.doc, layer, revision: revision_of(st.revision, layer), backdrop })
    }
}

/// The document's `revision` mixed with what the preview shows beyond the document's pixels.
pub(crate) fn revision_of(revision: u64, layer: &Layer) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (revision, layer.id.0, layer.opacity.to_bits(), layer.fill_opacity.to_bits(), layer.blend).hash(&mut hasher);
    hasher.finish()
}

/// Whether `layer`'s blend mode meets the layers under it in `doc`, and the preview can show how:
/// a mode other than Normal (or Pass Through), in no group that the compositor renders on its own
/// ([`passes_through`]). Such a group composites its members first, so a mode inside it meets only
/// the group's other members, which the preview does not have. The preview also leaves out what
/// the commit applies around the blend: Blend If, channel restrictions and a knockout, and the
/// adjustment layers over the layer, which adjust the blended result, not the layer's pixels. Those
/// layers keep the plain preview.
pub(crate) fn blends_with_backdrop(doc: &Document, layer: &Layer) -> bool {
    if matches!(layer.blend, BlendMode::Normal | BlendMode::PassThrough) {
        return false;
    }
    let mode = doc.mode;
    if photocraft_compose::blend_if_active(layer, mode)
        || photocraft_compose::channel_weights(layer, mode).is_some()
        || layer.advanced.knockout != Knockout::None
        || crate::transform_tool::adjusted_by_layers(doc, layer.id)
    {
        return false;
    }
    let index = doc.layers.index();
    let mut child = layer.id;
    while let Some(id) = index.parent(child) {
        if !doc.layer(id).is_some_and(|group| passes_through(doc, group)) {
            return false;
        }
        child = id;
    }
    true
}

/// Whether the compositor passes group `group` of `doc` through to the layers under it: Pass
/// Through, with no frame, a fill of 100 %, no effects, no Blend If, and not the base of a
/// clipping group while holding an adjustment layer (`photocraft_compose`'s `composite`).
/// Otherwise it renders the group on its own.
fn passes_through(doc: &Document, group: &Layer) -> bool {
    let LayerContent::Group(g) = &group.content else { return false };
    let index = doc.layers.index();
    let siblings = match index.parent(group.id) {
        Some(parent) => doc.layer(parent).and_then(Layer::children),
        None => Some(doc.layers.as_slice()),
    };
    let clipped_over =
        siblings.and_then(|s| s.get(s.iter().position(|l| l.id == group.id)? + 1..)).unwrap_or_default().iter().take_while(|l| l.clipped).any(|l| l.visible);
    let holds_adjustment = g.children.iter().any(|c| c.visible && matches!(c.content, LayerContent::Adjustment(_)));
    group.blend == BlendMode::PassThrough
        && group.frame.is_none()
        && group.fill_opacity >= 1.0
        && !effects::has_effects(group)
        && !(clipped_over && holds_adjustment)
        && !photocraft_compose::blend_if_active(group, doc.mode)
}

/// The layers under the box: the session's preview document (the moving layer hidden, the layers
/// over it left out) and where its render at the work scale is kept.
struct Backdrop<'a> {
    doc: &'a Arc<Document>,
    kept: &'a BackdropCache,
    /// The document's revision.
    revision: u64,
    /// The most work pixels the render may cover beyond the box itself: the plan's own budget at
    /// rest, which bounds what the compositor is asked to work over everywhere else.
    budget: f64,
}

/// The preview document's last render at a work scale, kept while the box moves, so a box turned
/// or dragged a little does not render the layers under it again.
#[derive(Default)]
pub(crate) struct BackdropCache(Mutex<Option<KeptBackdrop>>);

struct KeptBackdrop {
    /// The preview document it is a render of (a weak pointer keeps the address from being reused).
    doc: Weak<Document>,
    /// The document's revision and the work scale's bits.
    key: (u64, u64),
    /// Work pixels over a rectangle round the box.
    pixels: Buffer,
}

impl Backdrop<'_> {
    /// The layers under the box over `plan.shown` at `plan.scale`, straight alpha. `None` when they
    /// cannot be rendered there.
    fn over(&self, plan: &StylePlan) -> Option<Buffer> {
        let shown = rect(plan.shown);
        let key = (self.revision, plan.scale.to_bits());
        let mut kept = self.kept.0.lock().unwrap_or_else(PoisonError::into_inner);
        let fresh = kept.as_ref().is_some_and(|k| k.key == key && Weak::ptr_eq(&k.doc, &Arc::downgrade(self.doc)) && k.pixels.rect.contains_rect(&shown));
        if !fresh {
            // Up to half the box's size round it, inside the canvas, so a box turned about its
            // middle stays inside; less when the area would pass the budget (never less than the box).
            let canvas = Rect::new(0, 0, work_edge(self.doc.size.width, plan.scale), work_edge(self.doc.size.height, plan.scale));
            let pixels = |r: &Rect| f64::from(r.width()) * f64::from(r.height());
            let mut reach = (shown.width().max(shown.height()) / 2).min(i32::MAX as u32) as i32;
            let mut area = shown.inflate(reach).intersect(&canvas).union(&shown);
            while reach > 0 && pixels(&area) > self.budget {
                reach /= 2;
                area = shown.inflate(reach).intersect(&canvas).union(&shown);
            }
            *kept = Some(KeptBackdrop { doc: Arc::downgrade(self.doc), key, pixels: render_at(self.doc, area, plan.scale)? });
        }
        kept.as_ref().map(|k| crop(&k.pixels, shown))
    }
}

/// `pixels` document pixels in work pixels at `scale`, rounded up, as the plan's canvas is.
fn work_edge(pixels: u32, scale: f64) -> i32 {
    (f64::from(pixels) * scale).ceil().min(f64::from(i32::MAX)) as i32
}

/// The composite of `doc` over the work rectangle `area` at `scale` (at most 1): each work pixel
/// the area average of the document pixels under it.
fn render_at(doc: &Document, area: Rect, scale: f64) -> Option<Buffer> {
    if area.is_empty() || scale.is_nan() || scale <= 0.0 || scale > 1.0 {
        return None;
    }
    let edge = |v: i32, up: bool| {
        let v = f64::from(v) / scale;
        (if up { v.ceil() } else { v.floor() }).clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32
    };
    let source = Rect::new(edge(area.x0, false), edge(area.y0, false), edge(area.x1, true), edge(area.y1, true));
    let mut buf = photocraft_compose::render_reduced_rect(doc, source, area.width(), area.height());
    if buf.px.len() != area.width() as usize * area.height() as usize {
        return None;
    }
    buf.rect = area;
    Some(buf)
}

/// What to draw over `under` (straight alpha) so the canvas shows `result` there: `result` is
/// `under` with the layer composited over it in its mode, and the canvas draws the layers under
/// the box already. Transparent where the layer changes nothing.
fn lift(result: [f32; 4], under: [f32; 4]) -> [f32; 4] {
    // About a quarter of one 8-bit step: the composite of an 8-bit document is exact to well within it.
    const EPS: f32 = 1.0 / 1024.0;
    let premultiplied = |p: [f32; 4]| [p[0] * p[3], p[1] * p[3], p[2] * p[3]];
    let (r, u) = (premultiplied(result), premultiplied(under));
    // Drawn over `under` with alpha `a`, the canvas shows `drawn + under × (1 - a)`, premultiplied:
    // `result`'s alpha fixes `a` over a translucent backdrop, any `a` will do over an opaque one.
    let alpha = if under[3] < 1.0 - EPS {
        ((result[3] - under[3]) / (1.0 - under[3])).clamp(0.0, 1.0)
    } else if (result[3] - under[3]).abs() <= EPS && r.iter().zip(u).all(|(r, u)| (r - u).abs() <= EPS) {
        0.0
    } else {
        1.0
    };
    if alpha <= EPS {
        return [0.0; 4];
    }
    let channel = |i: usize| ((r[i] - u[i] * (1.0 - alpha)) / alpha).clamp(0.0, 1.0);
    [channel(0), channel(1), channel(2), alpha]
}

impl StyledSource for LayerStyleSource<'_> {
    fn revision(&self) -> u64 {
        self.revision
    }

    fn pixel_cost_ns(&self) -> f64 {
        pixel_cost_ns(self.layer)
    }

    fn reach(&self, scale: f64) -> i32 {
        effects::margin(&work_layer(self.layer, scale))
    }

    fn compose(&self, plan: &StylePlan, content: &StyledContent) -> Option<ColorImage> {
        let mut work = work_layer(self.layer, plan.scale);
        let Some(backdrop) = &self.backdrop else {
            return compose(self.doc, &work, plan, content).map(|buf| image(&buf));
        };
        work.blend = self.layer.blend;
        let under = backdrop.over(plan)?;
        compose_on(self.doc, &work, plan, content, Some(&under)).map(|buf| image(&buf))
    }
}

/// `r` as the compositor's rectangle.
fn rect(r: PixelRect) -> Rect {
    Rect::new(r.x0, r.y0, r.x1, r.y1)
}

/// Composite the resampled `content` with `work`'s style over `plan.shown`, on transparency.
/// `work` is [`work_layer`] at `plan.scale`; `doc` gives the global light and the patterns. `None`
/// when `content` does not fill its rectangle.
pub(crate) fn compose(doc: &Document, work: &Layer, plan: &StylePlan, content: &StyledContent) -> Option<Buffer> {
    compose_on(doc, work, plan, content, None)
}

/// [`compose`] over `under` (covering `plan.shown`) in `work`'s blend mode, or over transparency.
/// Over `under`, the result is what to draw over it ([`lift`]), band by band with the composite.
fn compose_on(doc: &Document, work: &Layer, plan: &StylePlan, content: &StyledContent, under: Option<&Buffer>) -> Option<Buffer> {
    let content_rect = rect(content.rect);
    if content.texels.len() != content_rect.width() as usize * content_rect.height() as usize {
        return None;
    }
    let content = Buffer { rect: content_rect, px: content.texels.clone() };
    let bounds = rect(plan.bounds);
    let shape: Vec<f32> = content.px.iter().map(|p| p[3]).collect();
    let anchor = work.effects.reference.unwrap_or((f64::from(bounds.x0), f64::from(bounds.y0)));
    let maps = effects::build_maps(work, shape, content_rect, &doc.global_light, &TextureCtx { rect: content_rect, patterns: &doc.patterns, anchor });
    // The maps hold what every pixel needs of its surroundings, so the style is laid over the
    // content band by band, in parallel, as the compositor does tile by tile.
    let shown = rect(plan.shown);
    let quantum = photocraft_compose::adjustment_quantum(doc.depth);
    let width = shown.width() as usize;
    let mut out = Buffer::transparent(shown);
    bands(&mut out.px, width * BAND_ROWS, |i, px| {
        let y0 = shown.y0.saturating_add((i * BAND_ROWS) as i32);
        let band = Rect::new(shown.x0, y0, shown.x1, y0.saturating_add((px.len() / width.max(1)) as i32));
        let below = under.map(|under| crop(under, band));
        let mut over = match &below {
            Some(below) => Buffer { rect: band, px: below.px.clone() },
            None => Buffer::transparent(band),
        };
        effects::composite_with_effects(work, &crop(&content, band), &mut over, &maps, bounds, &doc.patterns, quantum);
        // Copied, not moved out, so `over` hands its band back to the scratch pool on drop.
        match &below {
            Some(below) => {
                for ((o, p), u) in px.iter_mut().zip(over.px.iter().copied()).zip(&below.px) {
                    *o = lift(p, *u);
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
        let source = LayerStyleSource { doc: &doc, layer, revision: 0, backdrop: None };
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

    /// Straight `top` over straight `under`, straight.
    fn over(top: [f32; 4], under: [f32; 4]) -> [f32; 4] {
        let a = top[3] + under[3] * (1.0 - top[3]);
        if a <= 0.0 {
            return [0.0; 4];
        }
        let c = |i: usize| (top[i] * top[3] + under[i] * under[3] * (1.0 - top[3])) / a;
        [c(0), c(1), c(2), a]
    }

    /// The canvas draws [`lift`]'s pixel over the layers under the box: that shows the composite,
    /// over opaque, translucent and transparent backdrops; where the composite is the backdrop,
    /// nothing is drawn.
    #[test]
    fn a_lifted_pixel_over_its_backdrop_is_the_composite() {
        for under in [[0.2, 0.6, 0.9, 1.0], [0.2, 0.6, 0.9, 0.4], [0.0; 4]] {
            assert_eq!(lift(under, under)[3], 0.0, "{under:?}");
            for layer in [[1.0, 0.0, 0.0, 1.0], [0.1, 0.9, 0.3, 0.5], [0.0, 0.0, 0.0, 0.25]] {
                let result = over(layer, under);
                let shown = over(lift(result, under), under);
                assert!(shown.iter().zip(result).all(|(a, b)| (a - b).abs() < 1e-4), "{layer:?} over {under:?}: {shown:?}, not {result:?}");
            }
        }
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

    /// The style is laid on in parallel bands: the result is the one a single pass gives.
    #[test]
    fn bands_join_without_a_seam() {
        let l = styled(vec![stroke(5.0), shadow(12.0)]);
        let quad = [Point::new(40.0, 20.0), Point::new(150.0, 40.0), Point::new(130.0, 180.0), Point::new(20.0, 150.0)];
        let texels = ColorImage::new([30, 40], (0..1200).map(|i| if i % 7 == 0 { Color32::TRANSPARENT } else { BLUE }).collect());
        let doc = doc();
        let source = LayerStyleSource { doc: &doc, layer: &l, revision: 0, backdrop: None };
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
            bounds,
            &doc.patterns,
            photocraft_compose::adjustment_quantum(doc.depth),
        );
        assert!(banded.pixels == image(&whole).pixels, "banded and whole composites differ");
        assert!(banded.pixels.iter().any(|p| is(*p, RED)) && banded.pixels.iter().any(|p| is(*p, GREEN)) && banded.pixels.iter().any(|p| is(*p, FILL)));
    }
}

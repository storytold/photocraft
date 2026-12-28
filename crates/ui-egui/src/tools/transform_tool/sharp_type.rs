//! Editable type scaled up in the Free Transform box (#5901): the preview's texels are read once,
//! when the box opens, at the document's resolution, so a box scaled up stretches them and the
//! letters look blocky until the commit sets the type again at its new size. Once the gesture that
//! scaled the box ends, the type is set again at the box's scale and its texels replace the
//! stretched ones, as the commit will show it. Setting and compositing large type takes long, so
//! it runs as a background job (#25135): the stretched texels stay on screen until it lands.

use std::sync::Arc;

use craft::imaging::ui::transform_preview::{PreviewPixels, PreviewTextures};
use photocraft_doc::{Document, Layer, LayerContent, LayerId};

use super::PhotocraftApp;
use super::preview::PendingPreview;
use crate::state::FreeTransform;

/// The most texels a sharpened texture holds (4096 × 4096): enough for the scales a box reaches on
/// screen, without a texture far larger than the canvas shows.
const MAX_TEXELS: f64 = 4096.0 * 4096.0;

/// The moving texels a job renders: the image and its used share of the texture.
type Texels = (egui::ColorImage, [f32; 2]);

/// The type set again at one scale, running or failed: its result replaces the moving texels when
/// it lands, as long as the box still wants that scale over that area of that document.
pub(super) struct Sharpening {
    /// `None` once the job failed: the stretched texels stay, and the same scale is not tried again.
    job: Option<PendingPreview<Texels>>,
    want: Want,
}

/// What a sharpening job renders, and what it was rendered from.
#[derive(Clone)]
struct Want {
    id: LayerId,
    /// The whole scale the type is set at.
    scale: f64,
    /// The document area the moving texels cover.
    area: photocraft_geom::Rect,
    /// The document as it is now, and its revision.
    live: Arc<Document>,
    revision: u64,
    /// The preview's document, which holds the moving content.
    moving: Arc<Document>,
    /// How the box reads its texels now ([`super::OpenPreview::bare`]): without the layer's style and the
    /// adjustments over it under a composite that lays them on itself.
    bare: bool,
    /// Whether the texels go back into the layer's place in the live document ([`super::preview::Flat::in_place`]).
    in_place: bool,
    /// The layer View › Show Active Layer Only shows ([`super::preview::view_of`]).
    view: Option<LayerId>,
}

impl Want {
    fn same(&self, other: &Want) -> bool {
        self.id == other.id
            && self.scale == other.scale
            && self.area == other.area
            && self.revision == other.revision
            && Arc::ptr_eq(&self.live, &other.live)
            && Arc::ptr_eq(&self.moving, &other.moving)
            && self.bare == other.bare
            && self.in_place == other.in_place
            && self.view == other.view
    }
}

/// Sets the moving type again at the open box's scale when the box is larger than its texels
/// (see the module docs), in the background, and shows the result once it lands. Only a lone
/// editable type layer with nothing composited onto its texels that would not scale with it: no
/// mask, style, clipping group, adjustment over it or warp. A layer over it that blends with it
/// does not stop it: the box composites the sharpened texels in the type's place (#27067).
pub fn sharpen_type(app: &mut PhotocraftApp) {
    let max_side = max_side(app);
    let want = wanted(app, max_side);
    let ctx = app.ctx().clone();
    let Some(pv) = app.transform_preview.as_mut() else { return };
    let Some(want) = want else {
        // A gesture, an edit or a closed box: what a running job renders is no longer wanted.
        pv.sharpening = None;
        return;
    };
    if pv.sharpening.as_ref().is_some_and(|running| running.want.same(&want)) {
        poll(app, &ctx);
        return;
    }
    let job = {
        let want = want.clone();
        PendingPreview::new(app, &ctx, want.revision, move |canceled| render(&want, max_side, canceled))
    };
    if let Some(pv) = app.transform_preview.as_mut() {
        pv.sharpening = Some(Sharpening { job: Some(job), want });
    }
}

/// Shows a finished sharpening job's texels, or keeps the stretched ones when it failed. Runs every
/// frame (`poll_preview`), not only when the canvas is drawn again: the canvas is not drawn again
/// until something it shows changes, and the job's texels landing is what changes it.
pub(super) fn poll(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if app.transform_preview.as_ref().is_none_or(|pv| pv.sharpening.is_none()) {
        return;
    }
    let want = wanted(app, max_side(app));
    let Some(pv) = app.transform_preview.as_mut() else { return };
    let Some(running) = pv.sharpening.as_mut() else { return };
    if !want.is_some_and(|want| running.want.same(&want)) {
        // A gesture, an edit or a closed box: its texels are no longer wanted.
        pv.sharpening = None;
        return;
    }
    let Some(job) = running.job.as_mut() else { return };
    match job.take(ctx, false) {
        None => {}
        Some(Ok((image, uv))) => {
            pv.textures = PreviewTextures::new(&mut app.texture_serials, format!("transform-{}", pv.session), PreviewPixels::new(image, uv));
            pv.sharpening = None;
        }
        Some(Err(_)) => running.job = None,
    }
}

/// Waits for a running sharpening job and shows its texels, for tests that need them now.
#[cfg(test)]
pub(super) fn land(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    let Some(pv) = app.transform_preview.as_mut() else { return };
    let Some(job) = pv.sharpening.as_mut().and_then(|s| s.job.as_mut()) else { return };
    if let Some(Ok((image, uv))) = job.take(&ctx, true) {
        pv.textures = PreviewTextures::new(&mut app.texture_serials, format!("transform-{}", pv.session), PreviewPixels::new(image, uv));
    }
    pv.sharpening = None;
}

/// Sets the type again for what the open box wants now, on this thread, asking `canceled` as a
/// job does. `None` when the box wants nothing set again.
#[cfg(test)]
pub(super) fn render_now(app: &PhotocraftApp, canceled: &dyn Fn() -> bool) -> Option<Result<Texels, String>> {
    let max_side = max_side(app);
    wanted(app, max_side).map(|want| render(&want, max_side, canceled))
}

/// Whether a sharpening job is running for the open box.
#[cfg(test)]
pub(super) fn running(app: &PhotocraftApp) -> bool {
    app.transform_preview.as_ref().is_some_and(|pv| pv.sharpening.as_ref().is_some_and(|s| s.job.is_some()))
}

/// The longest texture side the canvas can show.
fn max_side(app: &PhotocraftApp) -> usize {
    app.ctx().input(|i| i.max_texture_side).max(app.gpu.as_ref().map_or(1, |g| g.max_texture_side()))
}

/// The scale and area the moving type should be set at now, when the box shows it larger than its
/// texels hold it and nothing in the way.
fn wanted(app: &PhotocraftApp, max_side: usize) -> Option<Want> {
    let (Some(t), Some(pv), Some(st)) = (&app.ui.transform, app.transform_preview.as_ref(), app.session.active()) else { return None };
    if st.doc.id != pv.doc.id
        || !pv.ready()
        // Styled for a layer over it that blends with it alone: the composite takes the texels at any size.
        || (pv.styled.is_some() && crate::transform_fx::blends_with_backdrop(&st.doc, LayerId(t.layer)))
        || pv.clip.as_ref().is_some_and(super::clip::ClipPreview::grouped)
        || pv.several.is_some()
        || pv.other_texels.is_some()
        || pv.content_aware.is_some()
        || pv.texture_frame.is_some()
        || pv.committing.is_some()
        || !plain_box(t)
    {
        return None;
    }
    let id = LayerId(t.layer);
    // The moving content is the session's; everything else is the document as it is now.
    let (Some(live), Some(moving)) = (st.doc.layer(id), pv.doc.layer(id)) else { return None };
    if !sharpens(&st.doc, live) || !sharpens(&st.doc, moving) {
        return None;
    }
    let frame = t.session.rect();
    let area = pv
        .texture_rect
        .unwrap_or_else(|| photocraft_geom::Rect::new(frame.x0.floor() as i32, frame.y0.floor() as i32, frame.x1.ceil() as i32, frame.y1.ceil() as i32));
    if area.is_empty() {
        return None;
    }
    let [tw, th] = pv.textures.size();
    let density = (tw as f64 / f64::from(area.width())).min(th as f64 / f64::from(area.height()));
    let scale = box_scale(t)?;
    // A box a little larger than the texels still looks sharp; past that, the next whole scale,
    // so the scaled area stays on whole pixels and the texels keep covering exactly `area`.
    if scale <= density * 1.1 {
        return None;
    }
    let long = f64::from(area.width().max(area.height()));
    let cap = (max_side as f64 / long).min((MAX_TEXELS / (f64::from(area.width()) * f64::from(area.height()))).sqrt()).floor();
    let k = scale.ceil().min(cap);
    if k < 2.0 || k <= density {
        return None;
    }
    let in_place = super::in_place::needed(&st.doc, id);
    Some(Want {
        id,
        scale: k,
        area,
        live: st.doc.clone(),
        revision: st.revision,
        moving: pv.doc.clone(),
        bare: pv.bare,
        in_place,
        view: super::preview::view_of(st),
    })
}

/// The moving type set again at `want.scale`, its texels covering `want.area` scaled by it. Runs
/// off the UI thread. Type set in a font the system lacks is not set again: the commit keeps its
/// texels.
fn render(want: &Want, max_side: usize, canceled: &dyn Fn() -> bool) -> Result<Texels, String> {
    // Asks the shared text engine, which a render holds while it sets type: here, not in the
    // frame, so a frame never waits for a render (#25135).
    let own_fonts = |doc: &Document| {
        doc.layer(want.id)
            .is_some_and(|l| matches!(&l.content, LayerContent::Text(t) if photocraft_engine::type_extra_cmds::missing_fonts_in_layer(t).is_empty()))
    };
    if !own_fonts(&want.live) || !own_fonts(&want.moving) {
        return Err("missing fonts".into());
    }
    // The font checks may have waited for the engine while a gesture dropped the job: a dropped
    // job does not copy the document or set the type again.
    if canceled() {
        return Err("canceled".into());
    }
    let moving = want.moving.layer(want.id).ok_or("no layer")?.content.clone();
    let mut scaled = (*want.live).clone();
    let l = scaled.layer_mut(want.id).ok_or("no layer")?;
    l.content = moving;
    let LayerContent::Text(text) = &mut l.content else { return Err("not type".into()) };
    text.transform = photocraft_geom::Affine::scale(want.scale).mul(&text.transform);
    photocraft_engine::type_cmds::refresh(&want.live, text);
    if canceled() {
        return Err("canceled".into());
    }
    // Hidden now, the layer or its groups may be shown again: the visibility hides the preview.
    super::clip::show_with_ancestors(&mut scaled, want.id);
    let k = want.scale as i32;
    let a = want.area;
    let at = photocraft_geom::Rect::new(a.x0 * k, a.y0 * k, a.x1 * k, a.y1 * k);
    // As the box reads its texels now: without the opacity and fill, which the composite or the canvas's tint lays on,
    // and bare under a composite that lays the style on itself. Under View › Show Active Layer Only only the adjustments
    // it draws reach them.
    let flat = super::preview::Flat::box_phase(want.bare).in_place(want.in_place);
    let how = super::preview::Texels { view: want.view, ..super::preview::Texels::flat(flat) };
    let ((image, uv), _) = super::preview::moving_preview_image(&scaled, want.id, None, at, max_side, how, &[]);
    Ok((image, uv))
}

/// A box over one layer's content as a whole, in the box phase, with no gesture running.
fn plain_box(t: &FreeTransform) -> bool {
    t.layers.is_empty()
        && !t.selection
        && t.target.is_none()
        && t.path.is_none()
        && t.placed.is_none()
        && t.content_aware.is_none()
        && t.session.warp().is_none()
        && !t.session.dragging()
        && !crate::frame_tool::frame_transform(t)
}

/// Editable type the commit sets again at its new size, with nothing over or under its texels at
/// the document's scale. Its fonts are checked in [`render`], off the frame.
fn sharpens(doc: &Document, l: &Layer) -> bool {
    let LayerContent::Text(text) = &l.content else { return false };
    text.warp.is_none()
        && l.mask.is_none()
        && l.vector_mask.is_none()
        && !l.clipped
        && !photocraft_compose::effects::has_effects(l)
        && plain_ancestors(&doc.layers, l.id)
        && !super::preview::adjusts(doc, l.id)
}

/// Whether every group holding `id` passes its pixels on as they are scaled: no mask, style or
/// artboard, which would stay at the document's scale.
fn plain_ancestors(layers: &[Layer], id: LayerId) -> bool {
    for l in layers {
        if l.id == id {
            return true;
        }
        if let LayerContent::Group(g) = &l.content
            && super::preview::contains(l, id)
        {
            return l.mask.is_none()
                && l.vector_mask.is_none()
                && !photocraft_compose::effects::has_effects(l)
                && g.artboard.is_none()
                && plain_ancestors(&g.children, id);
        }
    }
    false
}

/// How much the box enlarges the source frame along its longer-scaled side, from the box as the
/// last gesture left it. `None` for an empty frame.
fn box_scale(t: &FreeTransform) -> Option<f64> {
    let frame = t.session.rect();
    let [p0, p1, _, p3] = t.session.applied_state().quad;
    let (w, h) = (frame.width(), frame.height());
    if !(w > 0.0 && h > 0.0) {
        return None;
    }
    let sx = (p1 - p0).hypot() / w;
    let sy = (p3 - p0).hypot() / h;
    Some(sx.max(sy)).filter(|s| s.is_finite())
}

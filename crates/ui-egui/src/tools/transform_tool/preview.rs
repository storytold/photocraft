use craft::behavior::PixelSize;
use craft::behavior::geometry::Homography;
use craft::behavior::kurbo::Point;
use craft::imaging::ui::transform_preview::{
    PreviewMap, PreviewMask, PreviewPixels, PreviewTextures, StylePlan, StyledContent, StyledPreview, StyledSource, resample,
};
use craft::ui::canvas::{PixelRect, RasterSource};
use craft::ui::primitives::Revision;
use photocraft_color::convert::{CmykSpace, with_cmyk_space};

use super::begin::{Entry, selected_now};
use super::{Arc, Color32, Document, Follow, LayerContent, LayerId, OpenPreview, PhotocraftApp, Several, VacatedPart, cancel, json};
use crate::state::FreeTransform;

/// The two halves of the same snapshot: display the document without the moving pixels only
/// once the texture to draw in their place is ready.
pub(crate) struct Prepared {
    doc: Arc<Document>,
    pixels: PreviewPixels,
    above: Option<Above>,
    several: Option<Several>,
    hidden: Vec<LayerId>,
    area: Option<photocraft_geom::Rect>,
    opacity: f32,
    styled: bool,
    /// [`super::OpenPreview::bare`].
    bare: bool,
    /// [`super::OpenPreview::in_place_texels`].
    in_place_texels: bool,
    clip: Option<super::clip::ClipPreview>,
    /// [`super::OpenPreview::texture_rect`]: the area `pixels` cover when it is more than the frame.
    texture_rect: Option<photocraft_geom::Rect>,
    texture_frame: Option<craft::behavior::kurbo::Rect>,
    source_authorize: Option<crate::services::AutomationAuthorizeFn>,
    /// [`super::OpenPreview::unfiltered`].
    unfiltered: Unfiltered,
    /// [`super::OpenPreview::vacated`].
    vacated: Option<VacatedPart>,
    /// The moving values of a lone layer mask, previewed through its layer ([`super::live_mask`]).
    live_mask: Option<photocraft_raster::Surface>,
    /// The layer View › Show Active Layer Only showed when the covering layers were planned ([`covers_of`]).
    view: Option<LayerId>,
}

impl Prepared {
    pub(super) fn with_view(mut self, view: Option<LayerId>) -> Self {
        self.view = view;
        self
    }

    /// An overset paragraph's box: its frame moves without lifting pixels from the canvas, so the document
    /// is shown as it is and the texture is one transparent texel.
    pub(super) fn paragraph_frame(doc: Arc<Document>) -> Self {
        Self {
            doc,
            pixels: PreviewPixels::new(egui::ColorImage::new([1, 1], vec![Color32::TRANSPARENT]), [1.0, 1.0]),
            above: None,
            several: None,
            hidden: Vec::new(),
            area: Some(photocraft_geom::Rect::EMPTY),
            opacity: 1.0,
            styled: false,
            bare: false,
            in_place_texels: false,
            clip: None,
            texture_rect: None,
            texture_frame: None,
            source_authorize: None,
            unfiltered: Unfiltered::new(),
            vacated: None,
            live_mask: None,
            view: None,
        }
    }

    pub(super) fn with_authorization(mut self, authorize: Option<crate::services::AutomationAuthorizeFn>) -> Self {
        self.source_authorize = authorize;
        self
    }

    pub(super) fn several_frame(&self) -> Option<photocraft_geom::Rect> {
        self.several.as_ref().map(|s| s.frame)
    }

    pub(super) fn install(self, app: &mut PhotocraftApp, session: u64, revision: u64, selected: Option<Vec<LayerId>>) {
        app.transform_area = self.area.map(|area| super::OpenArea { doc: self.doc.id, key: super::preview_key(session), revision, area });
        let textures = PreviewTextures::new(&mut app.texture_serials, format!("transform-{session}"), self.pixels);
        let mut preview = match app.transform_preview.take().filter(|p| p.session == session) {
            Some(mut preview) => {
                preview.doc = self.doc;
                preview.textures = textures;
                preview.preparation = Preparation::Ready;
                preview
            }
            None => OpenPreview::new(session, self.doc, textures, app.ui.tool),
        };
        preview.opacity = self.opacity;
        preview.source_authorize = self.source_authorize;
        if let Some(frame) = self.texture_frame {
            if let Some(placed) = app.ui.transform.as_mut().and_then(|t| t.placed.as_mut()) {
                placed.frame = frame;
            } else {
                super::begin::frame_empty_box(app, frame);
                // `texture_rect` tells where the pixels are when they cover more than the new box.
                preview.texture_frame = self.texture_rect.is_none().then_some(frame);
            }
        }
        preview.above = self.above;
        preview.several = self.several;
        preview.styled = self.styled.then(|| StyledPreview::new(format!("transform-{session}-styled")));
        preview.navigator_styled = Default::default();
        preview.bare = self.bare;
        preview.in_place_texels = self.in_place_texels;
        preview.clip = self.clip;
        preview.texture_rect = self.texture_rect;
        preview.unfiltered = self.unfiltered;
        preview.vacated = self.vacated;
        preview.live_mask = self.live_mask.map(|lifted| super::live_mask::LiveMask::new(lifted, revision));
        preview.follow = selected.map(|ids| Follow { revision, hidden: self.hidden, selected: Some(ids), view: self.view });
        app.transform_preview = Some(preview);
    }
}

type PreviewResult<T = Prepared> = Result<T, String>;

pub(super) enum Preparation {
    Pending(PendingPreview),
    Ready,
    Failed,
}

/// The session owns both its cancellation flag and its result. A result from a closed
/// box therefore cannot be installed in the next one, even on the same document and layer.
/// Also the sharpened type texels' job (sharp_type.rs), which builds a `T` other than [`Prepared`].
pub(super) struct PendingPreview<T = Prepared> {
    result: std::sync::mpsc::Receiver<PreviewResult<T>>,
    inline: Option<Box<dyn FnOnce() + Send>>,
    cancel: craft::host::queue::Cancel,
    frame: u64,
    pub(super) revision: u64,
}

/// Whether a [`PendingPreview`] builds on a worker. The web build has none: there it runs inside a frame.
pub(super) fn builds_off_thread(app: &PhotocraftApp) -> bool {
    !app.session.cooperative_jobs() && !cfg!(target_arch = "wasm32")
}

impl<T: Send + 'static> PendingPreview<T> {
    pub(super) fn new(
        app: &PhotocraftApp,
        ctx: &egui::Context,
        revision: u64,
        prepare: impl FnOnce(&(dyn Fn() -> bool + Sync)) -> PreviewResult<T> + Send + 'static,
    ) -> Self {
        let (tx, result) = std::sync::mpsc::sync_channel(1);
        let cancel = craft::host::queue::Cancel::new();
        let token = cancel.clone();
        let repaint = ctx.clone();
        let build: Box<dyn FnOnce() + Send> = Box::new(move || {
            if !token.is_cancelled() {
                let prepared = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| prepare(&|| token.is_cancelled())))
                    .unwrap_or_else(|_| Err("Free Transform preview failed".into()));
                let _ = tx.send(prepared);
                repaint.request_repaint();
            }
        });
        let inline = if builds_off_thread(app) {
            app.framework.host().jobs().spawn("transform-preview", build);
            None
        } else {
            Some(build)
        };
        ctx.request_repaint();
        Self { result, inline, cancel, revision, frame: ctx.cumulative_frame_nr() }
    }

    pub(super) fn take(&mut self, ctx: &egui::Context, wait: bool) -> Option<PreviewResult<T>> {
        let frame = ctx.cumulative_frame_nr();
        if !wait && self.frame == frame {
            return None;
        }
        self.frame = frame;
        if let Some(build) = self.inline.take() {
            build();
        }
        if wait {
            return Some(self.result.recv().unwrap_or_else(|_| Err("Free Transform preview stopped".into())));
        }
        match self.result.try_recv() {
            Ok(result) => Some(result),
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err("Free Transform preview stopped".into())),
        }
    }
}

impl<T> Drop for PendingPreview<T> {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

/// Open the controls' session before its first gesture update. Commands that need their
/// prepared preview immediately use the same snapshot builder inline.
pub(super) fn open_preview(
    app: &mut PhotocraftApp,
    ctx: &egui::Context,
    entry: Entry,
    transform: FreeTransform,
    doc: Arc<Document>,
    prepare: impl FnOnce(&dyn Fn() -> bool) -> PreviewResult + Send + 'static,
) -> Result<(), String> {
    if entry == Entry::Controls {
        return open_pending_preview(app, ctx, transform, doc, prepare);
    }
    let revision = app.session.active().ok_or("no document")?.revision;
    let selected = if transform.target.is_none() || crate::frame_tool::frame_transform(&transform) { selected_now(app) } else { None };
    let session = transform.id;
    let prepared = prepare(&|| false)?;
    app.ui.transform = Some(transform);
    prepared.install(app, session, revision, selected);
    Ok(())
}

/// Open the box while its preview is prepared in the background. The Frame tool uses this only
/// for large or uncertain press-started transforms, so geometry and drag can respond before compositing.
pub(super) fn open_pending_preview(
    app: &mut PhotocraftApp,
    ctx: &egui::Context,
    transform: FreeTransform,
    doc: Arc<Document>,
    prepare: impl FnOnce(&dyn Fn() -> bool) -> PreviewResult + Send + 'static,
) -> Result<(), String> {
    let revision = app.session.active().ok_or("no document")?.revision;
    let selected = if transform.target.is_none() || crate::frame_tool::frame_transform(&transform) { selected_now(app) } else { None };
    let session = transform.id;
    let pending = PendingPreview::new(app, ctx, revision, move |canceled| prepare(canceled));
    let textures = PreviewTextures::new(
        &mut app.texture_serials,
        format!("transform-{session}-pending"),
        PreviewPixels::new(egui::ColorImage::new([1, 1], vec![Color32::TRANSPARENT]), [1.0, 1.0]),
    );
    let mut preview = OpenPreview::new(session, doc, textures, app.ui.tool);
    preview.preparation = Preparation::Pending(pending);
    let view = app.session.active().and_then(view_of);
    preview.follow = selected.map(|ids| Follow { revision, hidden: Vec::new(), selected: Some(ids), view });
    app.transform_preview = Some(preview);
    app.ui.transform = Some(transform);
    Ok(())
}

pub(crate) fn poll_preview(app: &mut PhotocraftApp, ctx: &egui::Context) {
    finish_preview(app, ctx, false);
    super::sharp_type::poll(app, ctx);
    super::live_mask::poll(app, ctx);
}

/// Publish the prepared snapshot and its moving pixels together. An explicit switch to Warp
/// needs the original texels before it can replace them with their unwarped version.
pub(super) fn finish_preview(app: &mut PhotocraftApp, ctx: &egui::Context, wait: bool) {
    let Some(pv) = app.transform_preview.as_mut() else { return };
    let Preparation::Pending(pending) = &mut pv.preparation else { return };
    let Some(result) = pending.take(ctx, wait) else { return };
    let (revision, session) = (pending.revision, pv.session);
    let selected = pv.follow.as_mut().and_then(|f| f.selected.take());
    match result {
        Ok(prepared) => prepared.install(app, session, revision, selected),
        Err(error) => {
            pv.preparation = Preparation::Failed;
            if pv.committing.is_none() {
                cancel(app);
            }
            crate::notices::error(app, error);
        }
    }
}

fn check_cancel(canceled: &dyn Fn() -> bool) -> Result<(), String> {
    if canceled() { Err("Free Transform preview canceled".into()) } else { Ok(()) }
}

pub(super) enum LayerPreview {
    Frame,
    /// The layer's own pixels. On the Background, the colour its selected pixels leave behind
    /// ([`photocraft_engine::transform_cmds::Vacated`]).
    Cached(Option<photocraft_engine::transform_cmds::Vacated>),
    Unfiltered,
}

pub(super) fn prepare_layer(
    doc: &Arc<Document>,
    id: LayerId,
    b: photocraft_geom::Rect,
    max_side: usize,
    mode: LayerPreview,
    plan: AbovePlan,
    canceled: &dyn Fn() -> bool,
) -> Result<Prepared, String> {
    let frame_only = matches!(mode, LayerPreview::Frame);
    let view = plan.view;
    let fill = if let LayerPreview::Cached(fill) = mode { fill } else { None };
    let layer = doc.layer(id).ok_or("no layer")?;
    // Preview document: the moving pixels removed (layer hidden, or the selection lifted out).
    let mut pd = (**doc).clone();
    let mut lifted = None;
    // Type, shapes and smart objects move whole, selection or not (#2630): only pixels are lifted.
    if let Some(sel) = doc.selection.clone().filter(|_| !photocraft_engine::transform_cmds::moves_whole(layer) && layer.surface().is_some()) {
        if let Some(surf) = pd.layer_mut(id).and_then(|l| l.surface_mut()) {
            let (l, rest) = match fill {
                Some(fill) => fill.split(surf, &sel),
                None => photocraft_engine::transform_cmds::split_selected(surf, &sel),
            }
            .map_err(|e| e.to_string())?;
            *surf = rest;
            lifted = Some(l);
        }
    } else if let Some(l) = pd.layer_mut(id) {
        l.visible = false;
    }
    plan.hide_in(&mut pd.layers);
    // A layer moving whole in a clipping group previews with the group (#6700); the layers
    // clipped to a moving base are drawn over the box with it.
    let clip = (lifted.is_none() && !frame_only).then(|| super::clip::ClipPreview::of(doc, id, b, max_side));
    check_cancel(canceled)?;
    if let Some(c) = &clip {
        c.hide_in(&mut pd);
    }
    // What the preview document changes: the moving layer and the covering layers it leaves
    // out, so the canvas redraws only there (`transform_tool::damage`), not the whole document.
    let canvas = doc.bounds();
    let area = std::iter::once(id)
        .chain(plan.ids.iter().copied())
        .chain(clip.iter().flat_map(|c| c.drawn()))
        .map(|l| doc.layer(l).map_or(Some(canvas), |l| photocraft_compose::change_bounds(l, canvas)))
        .try_fold(photocraft_geom::Rect::EMPTY, |r, b| {
            let b = b?;
            Some(if r.is_empty() {
                b
            } else if b.is_empty() {
                r
            } else {
                r.union(&b)
            })
        });
    let whole = lifted.is_none();
    // Texels read bare (no style, no adjustments over them) for the composite that lays the style on itself.
    let bare = whole && bare_texels(doc, id, clip.as_ref());
    // Composited in its place, the adjustments over the layer apply there: its texels go without them.
    let in_place = !frame_only && super::in_place::needed(doc, id);
    // An unlinked mask stays in place while the layer moves: the composite clips the moved
    // pixels with it in document space (#4560). So do the masks of the groups around the layer,
    // also for the selected part of it (#27058).
    let styled = bare || (whole && crate::transform_fx::has_placed_mask(layer)) || crate::transform_fx::in_group_with_mask(doc, id);
    check_cancel(canceled)?;
    let above = plan.image(max_side);
    check_cancel(canceled)?;
    // A paragraph's frame is its text box, but its letters can draw outside it (descenders,
    // accents): the image covers both, and the frame's transform carries that area (`texture_quad`).
    // So can a video layer's strokes past the canvas its Move controls frame.
    let texture = if matches!(layer.content, LayerContent::Text(_)) || layer.video.is_some() {
        b.union(&photocraft_engine::transform_cmds::content_frame(doc, layer))
    } else {
        b
    };
    let mut unfiltered = Unfiltered::new();
    if matches!(mode, LayerPreview::Unfiltered) {
        render_unfiltered(doc, layer, &mut unfiltered);
    }
    // A group's box stays on what it framed, as in the reference, and its texture covers the sources reaching
    // past that too, with the styles in the group drawn around them. A group that framed nothing opens its
    // box on the sources.
    let sources = if matches!(layer.content, LayerContent::Group(_)) { unfiltered_bounds(layer, &unfiltered) } else { photocraft_geom::Rect::EMPTY };
    let styled_sources = sources.inflate(super::style_reach(doc, &[id]));
    let texture = match (sources.is_empty(), b.is_empty()) {
        (true, _) => texture,
        (false, true) => styled_sources,
        (false, false) => texture.union(&styled_sources),
    };
    check_cancel(canceled)?;
    let flat = Flat::box_phase(bare || in_place).in_place(in_place);
    let how = Texels { view, ..Texels::flat(flat) };
    let ((image, uv), bounds) = moving_preview_image(doc, id, lifted.as_ref(), texture, max_side, how, &unfiltered);
    if bounds.is_empty() {
        return Err("Could not transform: the layer is empty".into());
    }
    // An unfiltered smart object moves the texture off `texture`.
    let frame = if b.is_empty() && !sources.is_empty() { Some(sources) } else { (bounds != texture).then_some(bounds) };
    let texture_frame = frame.map(|r| craft::behavior::kurbo::Rect::new(f64::from(r.x0), f64::from(r.y0), f64::from(r.x1), f64::from(r.y1)));
    Ok(Prepared {
        texture_frame,
        source_authorize: None,
        view: None,
        doc: if frame_only { doc.clone() } else { Arc::new(pd) },
        pixels: PreviewPixels::new(image, uv),
        above: (!frame_only).then(|| Above::from_plan(max_side, plan, above)),
        hidden: (whole && !frame_only).then_some(id).into_iter().collect(),
        area,
        styled: styled && !frame_only,
        bare: (bare || in_place) && !frame_only,
        in_place_texels: in_place,
        opacity: layer.opacity * layer.fill_opacity,
        several: None,
        clip,
        texture_rect: (texture != b).then_some(texture),
        unfiltered,
        vacated: fill.map(|fill| VacatedPart { source: doc.clone(), layer: id, mask: false, fill, failed: None, changes: 0 }),
        live_mask: None,
    })
}

/// The document the layers covering the moving one are planned from ([`AbovePlan`], [`Above`]): `doc` as the canvas
/// draws it, so under View › Show Active Layer Only the layers the view hides don't come back over the box (#9705).
pub(super) fn covers_of(st: &photocraft_engine::DocState, doc: &Arc<Document>) -> Arc<Document> {
    view_of(st).and_then(|layer| photocraft_engine::select_extra_cmds::active_layer_only(doc, doc, layer)).map_or_else(|| doc.clone(), Arc::new)
}

/// The layer View › Show Active Layer Only shows of `st`'s document; `None` while the view is off. The box's covering
/// layers and its clipping group follow it ([`covers_of`], `follow_edits`).
pub(super) fn view_of(st: &photocraft_engine::DocState) -> Option<LayerId> {
    st.active_layer.filter(|_| st.active_layer_only)
}

/// `doc` as View › Show Active Layer Only draws it while it shows `view`, `doc` itself while the view is off: the Warp
/// texels read from it take only the adjustments the view draws ([`warp_preview_image`]).
pub(super) fn drawn_in(doc: &Document, view: Option<LayerId>) -> std::borrow::Cow<'_, Document> {
    view.and_then(|layer| photocraft_engine::select_extra_cmds::active_layer_only(doc, doc, layer))
        .map_or(std::borrow::Cow::Borrowed(doc), std::borrow::Cow::Owned)
}

pub(super) fn prepare_several(
    doc: &Document,
    covers: &Document,
    ids: Vec<LayerId>,
    b: photocraft_geom::Rect,
    session: u64,
    max_side: usize,
    canceled: &dyn Fn() -> bool,
) -> PreviewResult {
    use photocraft_engine::transform_cmds as tc;
    // The topmost of the moving layers: the layers over it cover the box.
    let top = *ids.last().ok_or("no layer")?;
    // `under`: the canvas under the box, without the moving pixels. `moving`: those pixels alone.
    let mut under = doc.clone();
    let mut lifted = Vec::new();
    let mut hidden = Vec::new();
    for &id in &ids {
        check_cancel(canceled)?;
        let Some(l) = doc.layer(id) else { continue };
        match (doc.selection.as_ref().filter(|_| !tc::moves_whole(l)), l.surface()) {
            (Some(sel), Some(surf)) => {
                let (part, rest) = tc::split_selected(surf, sel).map_err(|e| e.to_string())?;
                if let Some(s) = under.layer_mut(id).and_then(|l| l.surface_mut()) {
                    *s = rest;
                }
                lifted.push((id, part));
            }
            _ => {
                if let Some(l) = under.layer_mut(id) {
                    l.visible = false;
                }
                hidden.push(id);
            }
        }
    }

    check_cancel(canceled)?;
    let above = Above::new(covers, top, max_side);
    above.hide_in(&mut under.layers);
    // A shown layer between two moving ones keeps its place (#17842): the moving layers are kept
    // one by one too, and the stack is composited with them where the box puts them. Not with a
    // selection (part of a layer moves, part stays): not measured, so the box keeps its one texture.
    // A layer over them that blends with them needs the stack in any case (#27067).
    let stack = (has_uncovered_over(doc, top) || (lifted.is_empty() && stays_between(doc, &ids))).then(Vec::new);
    let styled = stack.is_some();
    // Opacity, fill, masks and styles are in the composite already.
    let mut unfiltered = Unfiltered::new();
    let moving = Several::shown(covers, &ids, &lifted, &mut unfiltered);
    let name = format!("transform-{session}");
    let mut several = Several { name, max_side, moving, unfiltered, lifted, ids, frame: b, rect: b, stack, reduced: Default::default() };
    check_cancel(canceled)?;
    if b.is_empty() {
        // The edit moves every target, also those View › Show Active Layer Only leaves out of the moving pixels: their
        // bounds come from the document, not from what the view draws.
        several.frame = Several::unfiltered_bounds(&Several::shown(doc, &several.ids, &several.lifted, &mut Unfiltered::new()), &several.ids);
        if several.frame.is_empty() {
            return Err("Could not transform: the layers are empty".into());
        }
    }
    let pixels = several.pixels();
    Ok(Prepared {
        texture_frame: None,
        source_authorize: None,
        view: None,
        doc: Arc::new(under),
        pixels,
        above: Some(above),
        hidden,
        area: None,
        styled,
        bare: false,
        in_place_texels: false,
        opacity: 1.0,
        several: Some(several),
        clip: None,
        texture_rect: None,
        unfiltered: Unfiltered::new(),
        vacated: None,
        live_mask: None,
    })
}

/// Whether the picture includes the layer: it, every group around it and the layers these are
/// clipped to are visible.
fn layer_drawn(doc: &Document, layer: LayerId) -> bool {
    let Some(path) = doc.path_of(layer) else { return false };
    let mut siblings = &doc.layers[..];
    for i in path {
        let Some(l) = siblings.get(i) else { return false };
        let base = siblings.iter().take(i + 1).rfind(|l| !l.clipped);
        if !l.visible || base.is_some_and(|b| !b.visible) {
            return false;
        }
        siblings = l.children().unwrap_or(&[]);
    }
    true
}

/// Whether the layer's mask changes the picture: not a disabled one, nor one of a layer that isn't drawn.
pub(super) fn mask_shows(doc: &Document, layer: LayerId) -> bool {
    doc.layer(layer).and_then(|l| l.mask.as_ref()).is_some_and(|m| m.enabled) && layer_drawn(doc, layer)
}

/// Whether the box over the layer's mask previews live through the layer. A linked mask of a layer with pixels
/// that is transformed by itself (a part of it selected) keeps the grey preview: what the reference does there
/// is not measured (#27065).
fn previews_live(doc: &Document, layer: LayerId) -> bool {
    let Some(l) = doc.layer(layer) else { return false };
    let linked = l.mask.as_ref().is_some_and(|m| m.linked);
    !linked || matches!(l.content, LayerContent::Adjustment(_) | LayerContent::Fill(_))
}

/// The mask, alpha channel or Quick Mask a box moves by itself.
pub(super) struct Lone {
    pub(super) surf: photocraft_raster::Surface,
    pub(super) target: serde_json::Value,
    /// The layer whose mask it is.
    pub(super) layer: LayerId,
    /// The colour a selected part of a mask leaves.
    pub(super) vacated: Option<photocraft_engine::transform_cmds::Vacated>,
}

pub(super) fn prepare_lone(doc: &Arc<Document>, lone: &Lone, b: photocraft_geom::Rect, max_side: usize, canceled: &dyn Fn() -> bool) -> PreviewResult {
    let Lone { surf, target, layer, vacated } = lone;
    let (layer, vacated) = (*layer, *vacated);
    use photocraft_engine::transform_cmds as tc;
    let whole;
    let sel = match &doc.selection {
        Some(s) => s,
        None => {
            let mut s = photocraft_raster::Surface::new(photocraft_color::PixelFormat::GRAY8);
            s.fill_rect(b, &[1.0]);
            whole = s;
            &whole
        }
    };
    let (lifted, rest) = tc::split_gray_selected(surf, sel, vacated).map_err(|e| e.to_string())?.ok_or("this channel can't be transformed")?;
    check_cancel(canceled)?;
    let mut pd = (**doc).clone();
    // Alpha channels and the Quick Mask change nothing in the picture: they keep the grey preview. A mask
    // that isn't shown now (disabled, or its layer not drawn) keeps its live state: it may show later.
    let shows_through_layer = *target == json!("mask") && previews_live(doc, layer);
    let tp = json!({ "target": target });
    if let Ok(Some(s)) = tc::lone_target_mut(&mut pd, Some(layer), &tp) {
        *s = rest;
    }
    Ok(Prepared {
        texture_frame: None,
        source_authorize: None,
        view: None,
        doc: Arc::new(pd),
        pixels: read_surface(&lifted, b, max_side, photocraft_compose::cmyk_space(doc).as_ref()),
        above: None,
        hidden: Vec::new(),
        area: None,
        styled: false,
        bare: false,
        in_place_texels: false,
        opacity: 0.6,
        several: None,
        clip: None,
        texture_rect: None,
        unfiltered: Unfiltered::new(),
        vacated: vacated.map(|fill| VacatedPart { source: doc.clone(), layer, mask: true, fill, failed: None, changes: 0 }),
        live_mask: shows_through_layer.then_some(lifted),
    })
}

/// How a source rectangle is read into texels: the integer factor `k` that brings its long side
/// within the GPU's texture limit, and the texel counts that follow. The pixels and a mask of the
/// same rectangle use one `Reduction`, so the mask has one value per texel.
struct Reduction {
    /// Source pixels wide and high.
    size: [usize; 2],
    /// Source pixels per texel along each axis.
    k: usize,
    /// Texels wide and high.
    texels: [usize; 2],
}

impl Reduction {
    /// `None` for an empty rectangle.
    fn of(b: photocraft_geom::Rect, max_side: usize) -> Option<Self> {
        let (w, h) = (b.width() as usize, b.height() as usize);
        if w == 0 || h == 0 {
            return None;
        }
        let k = w.max(h).div_ceil(max_side.max(1)).max(1);
        Some(Self { size: [w, h], k, texels: [w.div_ceil(k), h.div_ceil(k)] })
    }

    /// The uv extent of the texels that covers the source.
    fn uv(&self) -> [f32; 2] {
        [self.size[0] as f32 / (self.texels[0] * self.k) as f32, self.size[1] as f32 / (self.texels[1] * self.k) as f32]
    }
}

/// `out` in rows of `len` texels, each with its row index, in parallel on native targets.
pub(super) fn par_rows<T: Send>(out: &mut [T], len: usize, row: impl Fn(usize, &mut [T]) + Sync) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        use rayon::prelude::*;
        out.par_chunks_mut(len.max(1)).enumerate().for_each(|(i, o)| row(i, o));
    }
    #[cfg(target_arch = "wasm32")]
    for (i, o) in out.chunks_mut(len.max(1)).enumerate() {
        row(i, o);
    }
}

/// Reads `bounds` (`[x0, y0, x1, y1]` in document space) of `surf` covering `render_rect`, sampling
/// at each output texel centre so fractional bounds align with mesh coordinates without a
/// half-pixel offset: bilinearly, or at the source pixel holding the point when `nearest`, as the
/// mesh draws the texels under nearest-neighbour interpolation. Each texel averages one tap per
/// source pixel it covers along each axis (at most `k`), as [`read_surface`] averages them. The surface is read in bands
/// of output rows, so the staging stays bounded for any preview size.
fn read_surface_bounds(
    surf: &photocraft_raster::Surface,
    render_rect: photocraft_geom::Rect,
    bounds: [f64; 4],
    [tw, th]: [usize; 2],
    k: usize,
    nearest: bool,
    cmyk: Option<&Arc<CmykSpace>>,
) -> PreviewPixels {
    let rw_i = render_rect.width().max(1) as usize;
    let rh_i = render_rect.height().max(1) as usize;
    let (step_x, step_y) = ((bounds[2] - bounds[0]) / tw as f64, (bounds[3] - bounds[1]) / th as f64);
    // One tap per source pixel a texel covers along each axis, at most `k`: a box one pixel high
    // needs one row of taps however wide it is.
    let taps = |step: f64| (step.ceil() as usize).clamp(1, k.max(1));
    let (sub_x, sub_y) = (taps(step_x), taps(step_y));
    let inv_sub = 1.0 / (sub_x * sub_y) as f32;
    // Document y of the tap `sy` of texel row `ty`, and its row in the render window.
    let tap_y = |ty: usize, sy: usize| bounds[1] + (ty as f64 + (sy as f64 + 0.5) / sub_y as f64) * step_y;
    let window_y = |dy: f64| dy - 0.5 - render_rect.y0 as f64;
    let row_of = |fy: f64| (fy.floor() as isize).clamp(0, rh_i as isize - 1) as usize;
    // Bound the staging to 1 MiB of source pixels per band, unless one output row already needs more.
    let source_rows_per_batch = 16.min((1024 * 1024 / size_of::<[u8; 4]>()) / rw_i);
    let output_rows_per_batch = (source_rows_per_batch / sub_y).clamp(1, th);
    let mut px = vec![Color32::TRANSPARENT; tw * th];
    par_rows(&mut px, tw * output_rows_per_batch, |batch, out| {
        let first = batch * output_rows_per_batch;
        let last = first + out.len() / tw - 1;
        // The window rows every tap of these output rows reads: the row below a tap's too, for bilinear.
        let lo = row_of(window_y(tap_y(first, 0)));
        let hi = (row_of(window_y(tap_y(last, sub_y - 1))) + 1).min(rh_i - 1);
        let rows = hi - lo + 1;
        let band = photocraft_geom::Rect::new(render_rect.x0, render_rect.y0 + lo as i32, render_rect.x1, render_rect.y0 + hi as i32 + 1);
        let mut raw = vec![[0u8; 4]; rw_i * rows];
        // The space is per thread, so each band job enters it.
        with_cmyk_space(cmyk, || surf.read_rgba8_into(band, &mut raw));
        let premul: Vec<[f32; 4]> = raw
            .into_iter()
            .map(|p| {
                let c = if p[3] == 255 { Color32::from_rgb(p[0], p[1], p[2]) } else { Color32::from_rgba_unmultiplied(p[0], p[1], p[2], p[3]) };
                c.to_array().map(f32::from)
            })
            .collect();
        let at = |x: usize, y: usize| premul[(y - lo) * rw_i + x];
        let sample = |dx: f64, dy: f64| -> [f32; 4] {
            if nearest {
                let x = ((dx - render_rect.x0 as f64).floor() as isize).clamp(0, rw_i as isize - 1) as usize;
                let y = ((dy - render_rect.y0 as f64).floor() as isize).clamp(lo as isize, hi as isize) as usize;
                return at(x, y);
            }
            let fx = dx - 0.5 - render_rect.x0 as f64;
            let fy = window_y(dy);
            let x0 = (fx.floor() as isize).clamp(0, rw_i as isize - 1) as usize;
            let y0 = row_of(fy);
            let x1 = (x0 + 1).min(rw_i - 1);
            let y1 = (y0 + 1).min(rh_i - 1);
            let tx = (fx - fx.floor()).clamp(0.0, 1.0) as f32;
            let ty = (fy - fy.floor()).clamp(0.0, 1.0) as f32;
            let (p00, p10) = (at(x0, y0), at(x1, y0));
            let (p01, p11) = (at(x0, y1), at(x1, y1));
            let mut out = [0.0f32; 4];
            for i in 0..4 {
                let top = p00[i] + (p10[i] - p00[i]) * tx;
                let bot = p01[i] + (p11[i] - p01[i]) * tx;
                out[i] = top + (bot - top) * ty;
            }
            out
        };
        for (row, out_row) in out.chunks_mut(tw).enumerate() {
            let ty = first + row;
            for (tx, o) in out_row.iter_mut().enumerate() {
                let mut acc = [0.0f32; 4];
                for sy in 0..sub_y {
                    let dy = tap_y(ty, sy);
                    for sx in 0..sub_x {
                        let dx = bounds[0] + (tx as f64 + (sx as f64 + 0.5) / sub_x as f64) * step_x;
                        let s = sample(dx, dy);
                        for (a, v) in acc.iter_mut().zip(s) {
                            *a += v;
                        }
                    }
                }
                let v = acc.map(|a| (a * inv_sub).round().clamp(0.0, 255.0) as u8);
                *o = Color32::from_rgba_premultiplied(v[0], v[1], v[2], v[3]);
            }
        }
    });
    PreviewPixels::new(egui::ColorImage::new([tw, th], px), [1.0, 1.0])
}

/// Reads `b` of `surf` as premultiplied texels, at full resolution when it fits in `max_side`
/// (else box-filtered down by the smallest integer factor that fits), with the uv extent of them
/// that covers `b`. The layer's masks are [`read_mask`]'s, applied with `PreviewPixels::masked`.
/// `cmyk` is the document's `photocraft_compose::cmyk_space`, which the canvas shows its inks through.
pub(crate) fn read_surface(surf: &photocraft_raster::Surface, b: photocraft_geom::Rect, max_side: usize, cmyk: Option<&Arc<CmykSpace>>) -> PreviewPixels {
    let Some(r) = Reduction::of(b, max_side) else {
        return PreviewPixels::new(egui::ColorImage::new([1, 1], vec![Color32::TRANSPARENT]), [1.0, 1.0]);
    };
    let (w, k, [tw, th]) = (r.size[0], r.k, r.texels);
    let mut px = vec![Color32::TRANSPARENT; tw * th];
    // Read several output rows at once, so a tile read guard covers a band instead of one row.
    // Limit staging to 16 source rows and 1 MiB per batch, unless one output row already needs more.
    let source_rows_per_batch = 16.min((1024 * 1024 / size_of::<[u8; 4]>()) / w);
    let output_rows_per_batch = (source_rows_per_batch / k).clamp(1, th);
    par_rows(&mut px, tw * output_rows_per_batch, |batch, out| {
        let first_row = batch * output_rows_per_batch * k;
        let rows = (out.len() / tw * k).min(r.size[1] - first_row);
        let y0 = b.y0 + first_row as i32;
        let y1 = y0 + rows as i32;
        let mut buf = vec![[0u8; 4]; w * rows];
        // The space is per thread, so each row job enters it.
        with_cmyk_space(cmyk, || surf.read_rgba8_into(photocraft_geom::Rect::new(b.x0, y0, b.x1, y1), &mut buf));
        if k == 1 {
            for (o, p) in out.iter_mut().zip(&buf) {
                *o = if p[3] == 255 { Color32::from_rgb(p[0], p[1], p[2]) } else { Color32::from_rgba_unmultiplied(p[0], p[1], p[2], p[3]) };
            }
            return;
        }
        for (source_rows, output_row) in buf.chunks(w * k).zip(out.chunks_mut(tw)) {
            for (tx, o) in output_row.iter_mut().enumerate() {
                let (x0, x1) = (tx * k, ((tx + 1) * k).min(w));
                let mut acc = [0u32; 4];
                let mut n = 0u32;
                for row in source_rows.chunks_exact(w) {
                    for p in &row[x0..x1] {
                        let c = Color32::from_rgba_unmultiplied(p[0], p[1], p[2], p[3]);
                        for (a, v) in acc.iter_mut().zip(c.to_array()) {
                            *a += u32::from(v);
                        }
                        n += 1;
                    }
                }
                let n = n.max(1);
                let v = acc.map(|a| ((a + n / 2) / n) as u8);
                *o = Color32::from_rgba_premultiplied(v[0], v[1], v[2], v[3]);
            }
        }
    });
    PreviewPixels::new(egui::ColorImage::new([tw, th], px), r.uv())
}

/// The mask `surface` over `b` at the factor [`read_surface`] reads `b` with: one value per texel
/// (the mean of the source pixels it covers), 0 hiding and 255 showing, at `density`.
pub(crate) fn read_mask(surface: &photocraft_raster::Surface, b: photocraft_geom::Rect, max_side: usize, density: f32) -> PreviewMask {
    let Some(r) = Reduction::of(b, max_side) else { return PreviewMask::new(vec![255], density) };
    let (w, k, [tw, th]) = (r.size[0], r.k, r.texels);
    let channels = surface.channels().max(1);
    let mut values = vec![255u8; tw * th];
    par_rows(&mut values, tw, |ty, out| {
        let y0 = b.y0 + (ty * k) as i32;
        let y1 = (y0 + k as i32).min(b.y1);
        let rows = (y1 - y0).max(0) as usize;
        let read = surface.read_region(photocraft_geom::Rect::new(b.x0, y0, b.x1, y1));
        let at = |x: usize, row: usize| read.get((row * w + x) * channels).copied().unwrap_or(1.0);
        for (tx, o) in out.iter_mut().enumerate() {
            let (x0, x1) = (tx * k, ((tx + 1) * k).min(w));
            let (mut sum, mut n) = (0.0f32, 0u32);
            for row in 0..rows {
                for x in x0..x1 {
                    sum += at(x, row);
                    n += 1;
                }
            }
            *o = ((sum / n.max(1) as f32).clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    });
    PreviewMask::new(values, density)
}

pub(super) fn has_rendered_smart_filters(smart: &photocraft_doc::SmartObject) -> bool {
    smart.filters_enabled && smart.smart_filters.iter().any(|filter| filter.visible)
}

/// A moving smart object's pixels without its smart filters.
pub(super) struct SourcePixels {
    id: LayerId,
    /// The object as it was when its pixels were rendered: an edit to it renders them again.
    of: photocraft_doc::SmartObject,
    pub(super) pixels: photocraft_raster::Surface,
}

/// The pixels of the moving smart objects that show smart filters, each rendered once.
pub(super) type Unfiltered = Vec<SourcePixels>;

/// The pixels in `unfiltered` for `layer`, when it is a smart object that shows smart filters.
fn source_pixels<'a>(layer: &photocraft_doc::Layer, unfiltered: &'a [SourcePixels]) -> Option<&'a photocraft_raster::Surface> {
    let LayerContent::Smart(smart) = &layer.content else { return None };
    unfiltered.iter().find(|s| s.id == layer.id && has_rendered_smart_filters(smart)).map(|s| &s.pixels)
}

/// `layer` and, when it is a group, the visible layers in it, however deep. Only `layer`'s own visibility
/// is left to the caller.
pub(super) fn shown_within(layer: &photocraft_doc::Layer) -> impl Iterator<Item = &photocraft_doc::Layer> {
    // An explicit stack rather than recursion: documents can nest deeply.
    let mut stack = vec![layer];
    std::iter::from_fn(move || {
        let layer = stack.pop()?;
        if let LayerContent::Group(g) = &layer.content {
            stack.extend(g.children.iter().filter(|c| c.visible));
        }
        Some(layer)
    })
}

/// Whether moving `layer` moves a smart object that shows smart filters: itself, or one in the group it is.
pub(super) fn shows_smart_filters(layer: &photocraft_doc::Layer) -> bool {
    shown_within(layer).any(|l| matches!(&l.content, LayerContent::Smart(smart) if has_rendered_smart_filters(smart)))
}

/// Where the pixels in `unfiltered` of the smart objects showing in `layer` are; empty when it has none.
pub(super) fn unfiltered_bounds(layer: &photocraft_doc::Layer, unfiltered: &[SourcePixels]) -> photocraft_geom::Rect {
    shown_within(layer)
        .filter_map(|shown| source_pixels(shown, unfiltered))
        .map(photocraft_raster::Surface::content_bounds)
        .filter(|bounds| !bounds.is_empty())
        .fold(photocraft_geom::Rect::EMPTY, |rect, bounds| rect.union(&bounds))
}

/// Adds to `unfiltered` the pixels, without their smart filters, of the smart objects moving `layer` moves.
/// Those already in it are rendered again only when the object changed.
pub(super) fn render_unfiltered(doc: &Document, layer: &photocraft_doc::Layer, unfiltered: &mut Unfiltered) {
    for l in shown_within(layer) {
        let LayerContent::Smart(smart) = &l.content else { continue };
        if !has_rendered_smart_filters(smart) || unfiltered.iter().any(|s| s.id == l.id && s.of == *smart) {
            continue;
        }
        unfiltered.retain(|s| s.id != l.id);
        // A missing linked source can still have a usable cached image. Keep that cache if there
        // are no source pixels to preview, without changing the live document or its filter stack.
        if let Ok(Some(pixels)) = photocraft_engine::smart_cmds::render_below_filter(doc, smart, 0) {
            unfiltered.push(SourcePixels { id: l.id, of: smart.clone(), pixels });
        }
    }
}

/// Replace the smart-filter results in `layer` and the layers in it, only in a temporary document drawn
/// by Free Transform.
pub(super) fn show_unfiltered(layer: &mut photocraft_doc::Layer, unfiltered: &[SourcePixels]) {
    if unfiltered.is_empty() {
        return;
    }
    let mut stack = vec![layer];
    while let Some(layer) = stack.pop() {
        let pixels = source_pixels(layer, unfiltered);
        match &mut layer.content {
            LayerContent::Group(g) => stack.extend(g.children.iter_mut()),
            LayerContent::Smart(smart) => {
                if let Some(surface) = pixels {
                    smart.cache = Some(surface.clone());
                    smart.filters_enabled = false;
                    smart.filter_mask = None;
                }
            }
            _ => {}
        }
    }
}

/// Whether the layer's texels are read without its own style and the adjustments over it, for a
/// composite that draws the box (a style, a blend mode that reaches the layers under the box, a
/// clipping group the layer moves with, or a layer over it that blends with it).
pub(super) fn bare_texels(doc: &Document, id: LayerId, clip: Option<&super::clip::ClipPreview>) -> bool {
    doc.layer(id).is_some_and(photocraft_compose::effects::has_effects)
        || crate::transform_fx::blends_with_backdrop(doc, id)
        || super::in_place::needed(doc, id)
        || clip.is_some_and(super::clip::ClipPreview::grouped)
}

/// How a flattened render of a non-raster layer is read for its texels. It never holds the layer's
/// opacity and fill: what draws the texels lays them on once, the box's and Warp's mesh as a tint
/// ([`super::OpenPreview::opacity`]) and a composite on its own.
#[derive(Clone, Copy)]
pub(super) struct Flat {
    /// Leaves the layer's own style out (and the adjustments over it).
    bare: bool,
    /// Keeps the unlinked masks and those of the groups around the layer in the render. The box's
    /// composite applies them in place (#4560, #27058), so its texels leave them out; Warp draws the
    /// texels through a mesh with no composite, so
    /// the mask moves with the pixels there.
    placed_masks: bool,
    /// The texels go back into the layer's own place in the live document ([`super::in_place`]),
    /// where the groups around it and its Blend If apply to them: the render leaves those out.
    /// The other composites ([`super::clip`], [`super::LayerStyleSource`]) draw the texels apart from
    /// the groups, so theirs stay in.
    in_place: bool,
}

impl Flat {
    /// The box's texels: `bare` as [`Self::bare`].
    pub(super) fn box_phase(bare: bool) -> Self {
        Self { bare, placed_masks: false, in_place: false }
    }

    /// These texels as the in-place composite draws them (`in_place` as [`Self::in_place`]).
    pub(super) fn in_place(mut self, in_place: bool) -> Self {
        self.in_place = in_place;
        self
    }
}

/// The pixels the selection lifts out of layer `id`, as the box took them when it opened.
pub(super) fn lifted_pixels(doc: &Document, id: LayerId) -> Option<photocraft_raster::Surface> {
    use photocraft_engine::transform_cmds as tc;
    let (surf, sel) = (doc.layer(id)?.surface()?, doc.selection.as_ref()?);
    // The Background's area counts whole; the colour it leaves is not in the lifted pixels.
    let split = match tc::Vacated::of(doc, id, [0.0; 4]) {
        Some(fill) => fill.split(surf, sel),
        None => tc::split_selected(surf, sel),
    };
    split.ok().map(|(lifted, _)| lifted)
}

/// Texels of the moving pixels over `b`: full resolution unless the long side exceeds the GPU's
/// `max_side` (#91: this used to be capped at 2048 px, so big layers previewed blurry), plus the
/// uv extent covering `b`. A flattened render leaves the layer's opacity and fill out, and `bare`
/// its own style too: the styled preview applies it to the moved pixels itself. The box's
/// composite applies the unlinked masks; [`warp_preview_image`] is for the Warp mode's.
/// `unfiltered` as [`moving_preview_image`] takes it.
pub(super) fn preview_image(
    doc: &Document,
    id: LayerId,
    lifted: Option<&photocraft_raster::Surface>,
    b: photocraft_geom::Rect,
    max_side: usize,
    bare: bool,
    unfiltered: &[SourcePixels],
) -> (egui::ColorImage, [f32; 2]) {
    moving_preview_image(doc, id, lifted, b, max_side, Texels::flat(Flat::box_phase(bare)), unfiltered).0
}

/// [`moving_preview_image`] for the Warp mode, which draws the texels through its mesh without the box's
/// composite: a flattened render keeps the unlinked masks, which warp with the pixels. `bare` as the
/// box's texels were read ([`Flat::box_phase`]), so both modes' texels agree.
pub(super) fn warp_preview_image(doc: &Document, id: LayerId, b: photocraft_geom::Rect, max_side: usize, bare: bool) -> (egui::ColorImage, [f32; 2]) {
    // Warp's mesh is drawn by the in-place composite as well when that is needed.
    let flat = Flat { bare, placed_masks: true, in_place: super::in_place::needed(doc, id) };
    moving_preview_image(doc, id, None, b, max_side, Texels::flat(flat), &[]).0
}

/// [`warp_preview_image`] over exact document bounds `[x0, y0, x1, y1]`, sampling bilinearly when
/// any bound is fractional so the preview texels align with the warp mesh (`#29294`); `nearest` picks
/// the source pixel under each texel centre, as the mesh draws them under nearest-neighbour interpolation.
pub(super) fn warp_preview_image_bounds(
    doc: &Document,
    id: LayerId,
    bounds: [f64; 4],
    max_side: usize,
    bare: bool,
    nearest: bool,
) -> (egui::ColorImage, [f32; 2]) {
    if !(bounds[2] > bounds[0] && bounds[3] > bounds[1]) {
        return (egui::ColorImage::new([1, 1], vec![Color32::TRANSPARENT]), [1.0, 1.0]);
    }
    if bounds.iter().all(|v| (*v - v.round()).abs() < 1e-6) {
        let b = photocraft_geom::Rect::new(bounds[0].round() as i32, bounds[1].round() as i32, bounds[2].round() as i32, bounds[3].round() as i32);
        return warp_preview_image(doc, id, b, max_side, bare);
    }
    let flat = Flat { bare, placed_masks: true, in_place: super::in_place::needed(doc, id) };
    let render_rect = photocraft_geom::Rect::new(
        (bounds[0] - 0.5).floor() as i32,
        (bounds[1] - 0.5).floor() as i32,
        (bounds[2] + 0.5).ceil() as i32,
        (bounds[3] + 0.5).ceil() as i32,
    );
    let w = ((bounds[2] - bounds[0]).ceil() as usize).max(1);
    let h = ((bounds[3] - bounds[1]).ceil() as usize).max(1);
    let max_side = max_side.max(1);
    let k = w.max(h).div_ceil(max_side).max(1);
    let texels = [w.div_ceil(k).max(1), h.div_ceil(k).max(1)];
    let (rendered, _) = render_moving_solo(doc, id, render_rect, flat, &[]);
    let pixels = read_surface_bounds(&rendered, render_rect, bounds, texels, k, nearest, photocraft_compose::cmyk_space(doc).as_ref());
    let approx = photocraft_geom::Rect::new(
        bounds[0].round() as i32,
        bounds[1].round() as i32,
        bounds[0].round() as i32 + w as i32,
        bounds[1].round() as i32 + h as i32,
    );
    let image = if bare { pixels.image } else { adjusted(doc, id, approx, Some(bounds), pixels.image) };
    (image, pixels.base_uv)
}

/// Renders layer `id` in isolation onto `b` according to `flat` and `unfiltered`, returning the
/// rendered RGBA8 surface and the (possibly updated) document bounds.
fn render_moving_solo(
    doc: &Document,
    id: LayerId,
    mut b: photocraft_geom::Rect,
    flat: Flat,
    unfiltered: &[SourcePixels],
) -> (photocraft_raster::Surface, photocraft_geom::Rect) {
    let layer = doc.layer(id);
    let mut solo = doc.clone();
    if layer.is_some() {
        solo_layer(&mut solo.layers, id);
        // The groups around the layer stay in the live document the texels go back into.
        if flat.in_place {
            reset_groups_around(&mut solo, id);
        }
    } else {
        // Keep the previous fallback for an invalid id: render the document, with only
        // top-level clipping disabled. Production callers get ids from this document.
        for l in &mut solo.layers {
            l.clipped = false;
        }
    }
    if let Some(l) = solo.layer_mut(id) {
        let bounds = unfiltered_bounds(l, unfiltered);
        if !bounds.is_empty() && !matches!(l.content, LayerContent::Group(_)) {
            b = bounds;
        }
        show_unfiltered(l, unfiltered);
        if flat.bare {
            l.effects.enabled = false;
        }
        l.opacity = 1.0;
        l.fill_opacity = 1.0;
        // The composite applies the layer's Blend If to the moved pixels; a render keeps it.
        if flat.in_place {
            l.blend_if = Default::default();
        }
        // An unlinked mask stays in place while the pixels move, so the box's moving texels
        // leave it out (#4560), as they do a raster layer's.
        if !flat.placed_masks {
            if l.mask.as_ref().is_some_and(|m| !m.linked) {
                l.mask = None;
            }
            if l.vector_mask.as_ref().is_some_and(|v| !v.linked) {
                l.vector_mask = None;
            }
        }
    }
    if !flat.placed_masks {
        unmask_groups(&mut solo, id);
    }
    let buf = photocraft_compose::render(&solo, b);
    let mut s = photocraft_raster::Surface::new(photocraft_color::PixelFormat::RGBA8);
    let flat_px: Vec<f32> = buf.px.iter().flat_map(|p| *p).collect();
    s.write_region(b, &flat_px);
    (s, b)
}

/// How [`moving_preview_image`] reads the moving texels: `flat` for a flattened render; under View › Show Active Layer
/// Only, `view` is the layer it shows, and only the adjustments it draws reach the texels (#9705).
#[derive(Clone, Copy)]
pub(super) struct Texels {
    pub(super) flat: Flat,
    pub(super) view: Option<LayerId>,
}

impl Texels {
    /// The texels read as `flat` says, nothing else.
    pub(super) fn flat(flat: Flat) -> Self {
        Self { flat, view: None }
    }
}

/// A placed object can keep its transform box while its preview texture covers a different area: its
/// pixels in `unfiltered` cover their own bounds. A group keeps the area `b`.
pub(super) fn moving_preview_image(
    doc: &Document,
    id: LayerId,
    lifted: Option<&photocraft_raster::Surface>,
    mut b: photocraft_geom::Rect,
    max_side: usize,
    how: Texels,
    unfiltered: &[SourcePixels],
) -> ((egui::ColorImage, [f32; 2]), photocraft_geom::Rect) {
    let Texels { flat, view } = how;
    let layer = doc.layer(id);
    // Groups and type/fill layers preview from a flattened render of just that layer.
    let rendered;
    let surf: Option<&photocraft_raster::Surface> = match (lifted, layer.and_then(|l| l.surface())) {
        (Some(s), _) => Some(s),
        (None, Some(s)) if layer.is_some_and(|l| matches!(l.content, LayerContent::Raster(_))) => Some(s),
        _ => {
            let (s, rendered_b) = render_moving_solo(doc, id, b, flat, unfiltered);
            b = rendered_b;
            rendered = s;
            Some(&rendered)
        }
    };
    let Some(surf) = surf else { return ((egui::ColorImage::new([1, 1], vec![Color32::TRANSPARENT]), [1.0, 1.0]), b) };
    let pixels = read_surface(surf, b, max_side, photocraft_compose::cmyk_space(doc).as_ref());
    // A flattened render already has the linked masks applied; linked masks move with the pixels
    // of a raster layer, so its moving texels carry them (#205). Unlinked masks are left to the
    // composite (`transform_fx::PlacedMask`).
    let raw = lifted.is_some() || layer.is_some_and(|l| matches!(l.content, LayerContent::Raster(_)));
    let pixels = match layer.filter(|_| raw).and_then(|l| preview_mask(l, b, max_side)) {
        Some(mask) => pixels.masked(&mask),
        None => pixels,
    };
    // The styled preview draws the style over the bare pixels, so the adjustments can't go under it.
    // Under View › Show Active Layer Only, the adjustments over the layer that the view hides don't reach it.
    let shown = view.and_then(|active| photocraft_engine::select_extra_cmds::active_layer_only(doc, doc, active));
    let image = if flat.bare { pixels.image } else { adjusted(shown.as_ref().unwrap_or(doc), id, b, None, pixels.image) };
    ((image, pixels.base_uv), b)
}

/// Takes the masks off the groups holding layer `id` of `doc`: they stay in place while the layer
/// moves, so they can't be in its texels.
pub(super) fn unmask_groups(doc: &mut Document, id: LayerId) {
    let Some(path) = doc.path_of(id) else { return };
    for n in 1..path.len() {
        if let Some(g) = path.get(..n).and_then(|p| doc.layer_at_mut(p)) {
            g.mask = None;
            g.vector_mask = None;
        }
    }
}

/// `image` (texels of `b`) with the adjustment layers over layer `id` applied, as the canvas
/// applies them to the layer (#11486): the moving pixels are drawn over the document under the
/// box, so the adjustments that stay in it would not reach them. Each adjustment's mask is read
/// where the texels were, before the box moved them. Documents other than RGB are left as they are.
fn adjusted(doc: &Document, id: LayerId, b: photocraft_geom::Rect, exact: Option<[f64; 4]>, image: egui::ColorImage) -> egui::ColorImage {
    let mut adjustments = Vec::new();
    adjustments_over(&doc.layers, id, doc.mode, &mut adjustments);
    let [tw, th] = image.size;
    if adjustments.is_empty() || doc.mode != photocraft_color::ColorMode::Rgb || tw == 0 || th == 0 {
        return image;
    }
    let k = (b.width() as usize).div_ceil(tw).max((b.height() as usize).div_ceil(th)).max(1);
    let texels = photocraft_geom::Rect::new(0, 0, tw as i32, th as i32);
    let mut flat = photocraft_doc::Document::new("", photocraft_geom::Size { width: tw as u32, height: th as u32 }, doc.mode, doc.depth);
    flat.icc_profile = doc.icc_profile.clone();
    let mut moving = photocraft_doc::Layer::raster("", photocraft_color::PixelFormat::RGBA8);
    if let Some(s) = moving.surface_mut() {
        let px: Vec<f32> = image.pixels.iter().flat_map(|c| c.to_srgba_unmultiplied().map(|v| f32::from(v) / 255.0)).collect();
        s.write_region(texels, &px);
    }
    flat.layers.push(moving);
    let canvas = doc.bounds();
    for mut a in adjustments {
        at_texels(&mut a, canvas, Footprint { b, exact, k }, [tw, th]);
        flat.layers.push(a);
    }
    let rgba = photocraft_compose::render(&flat, texels).to_rgba8();
    let px: Vec<Color32> = rgba.pixels.as_chunks::<4>().0.iter().map(|p| Color32::from_rgba_unmultiplied(p[0], p[1], p[2], p[3])).collect();
    if px.len() != tw * th {
        return image;
    }
    egui::ColorImage::new([tw, th], px)
}

/// Whether [`adjusted`] changes the moving texels of layer `id`: an adjustment over it in an RGB
/// document.
pub(super) fn adjusts(doc: &Document, id: LayerId) -> bool {
    let mut adjustments = Vec::new();
    adjustments_over(&doc.layers, id, doc.mode, &mut adjustments);
    !adjustments.is_empty() && doc.mode == photocraft_color::ColorMode::Rgb
}

/// Layer `l` (an adjustment, or a Pass Through group of them) and its children unclipped, with
/// their masks read at texel scale ([`texel_mask`]); an artboard's board becomes part of its mask.
fn at_texels(l: &mut photocraft_doc::Layer, canvas: photocraft_geom::Rect, at: Footprint, texels: [usize; 2]) {
    l.mask = texel_mask(l, canvas, at, texels);
    l.vector_mask = None;
    l.clipped = false;
    if let LayerContent::Group(g) = &mut l.content
        && let Some(board) = g.artboard.take().map(|ab| ab.rect)
    {
        let mask = l.mask.get_or_insert_with(photocraft_doc::LayerMask::reveal_all);
        let [tw, th] = texels;
        let r = photocraft_geom::Rect::new(0, 0, tw as i32, th as i32);
        let mut values = mask.surface.read_region(r);
        for (i, v) in values.iter_mut().enumerate() {
            let (x, y) = at.centre(texels, i % tw, i / tw);
            if !board.contains(x, y) {
                *v = 0.0;
            }
        }
        mask.surface.write_region(r, &values);
    }
    for c in l.children_mut().into_iter().flatten() {
        at_texels(c, canvas, at, texels);
    }
}

/// Layer `l`'s enabled masks (density and feather applied) at texel scale: one value
/// per texel of `b`, read at the centre of the source pixels the texel averages (those inside `b`).
/// `None` without a mask.
fn texel_mask(l: &photocraft_doc::Layer, canvas: photocraft_geom::Rect, at: Footprint, texels @ [tw, th]: [usize; 2]) -> Option<photocraft_doc::LayerMask> {
    let combined = photocraft_compose::masks::combined_mask(l, canvas);
    let pixel = l.mask.as_ref().filter(|m| m.enabled);
    let (surface, density) = match (&combined, pixel) {
        (Some(s), _) => (s, 1.0),
        (None, Some(m)) => (&m.surface, m.density),
        (None, None) => return None,
    };
    let mut values = Vec::with_capacity(tw * th);
    for ty in 0..th {
        for tx in 0..tw {
            let (x, y) = at.centre(texels, tx, ty);
            values.push(1.0 - density * (1.0 - surface.sample_channel(x, y, 0)));
        }
    }
    let mut mask = photocraft_doc::LayerMask::reveal_all();
    mask.surface.write_region(photocraft_geom::Rect::new(0, 0, tw as i32, th as i32), &values);
    Some(mask)
}

/// The canvas pixel at the centre of the source pixels texel `(tx, ty)` of `b` averages (those
/// inside `b`) at reduction `k`.
/// Where the texels of an image lie in the document: `k` source pixels per texel over `b`, or, for the
/// fractional bounds `exact` (`[x0, y0, x1, y1]`) that `b` only rounds, over those bounds.
#[derive(Clone, Copy)]
struct Footprint {
    b: photocraft_geom::Rect,
    exact: Option<[f64; 4]>,
    k: usize,
}

impl Footprint {
    /// The source pixel at the centre of texel `(tx, ty)` of an image of `texels`.
    fn centre(self, [tw, th]: [usize; 2], tx: usize, ty: usize) -> (i32, i32) {
        if let Some(e) = self.exact {
            let at = |lo: f64, hi: f64, n: usize, t: usize| (lo + (t as f64 + 0.5) * (hi - lo) / n.max(1) as f64).floor() as i32;
            return (at(e[0], e[2], tw, tx), at(e[1], e[3], th, ty));
        }
        texel_centre(self.b, self.k, tx, ty)
    }
}

fn texel_centre(b: photocraft_geom::Rect, k: usize, tx: usize, ty: usize) -> (i32, i32) {
    let centre = |t: usize, side: usize| (t * k + ((t + 1) * k).min(side).max(t * k + 1) - 1) / 2;
    (b.x0 + centre(tx, b.width() as usize) as i32, b.y0 + centre(ty, b.height() as usize) as i32)
}

/// Whether any adjustment layer over layer `id` adjusts it ([`adjustments_over`]).
pub(crate) fn has_adjustments_over(doc: &Document, id: LayerId) -> bool {
    let mut adjustments = Vec::new();
    adjustments_over(&doc.layers, id, doc.mode, &mut adjustments);
    !adjustments.is_empty()
}

/// Whether a visible layer over layer `id` stays in the preview document under the box: one that is
/// not [`covering`] (a blend mode, say) and not an adjustment or a layer clipped to the moving one.
/// Drawn over that document, the moving pixels would hide it, so the box composites them in their
/// place under it instead (#27067: [`super::in_place`], [`StackSource`] for several layers).
pub(crate) fn has_uncovered_over(doc: &Document, id: LayerId) -> bool {
    let (mut covers, mut applied) = (Vec::new(), Vec::new());
    covering(&doc.layers, id, &mut covers, &mut applied);
    uncovered_over(&doc.layers, id, &covers)
}

/// [`has_uncovered_over`] in `layers` and the stacks holding `id`.
fn uncovered_over(layers: &[photocraft_doc::Layer], id: LayerId, covers: &[LayerId]) -> bool {
    let Some(at) = layers.iter().position(|l| contains(l, id)) else { return false };
    if let Some(LayerContent::Group(g)) = layers.get(at).filter(|l| l.id != id).map(|l| &l.content)
        && uncovered_over(&g.children, id, covers)
    {
        return true;
    }
    let mut clipped_to_it = true;
    layers.iter().skip(at + 1).any(|l| {
        clipped_to_it &= l.clipped;
        !clipped_to_it && l.visible && !covers.contains(&l.id) && !only_adjusts(l)
    })
}

/// Whether `l` draws no pixels of its own: an adjustment, or a group of nothing else. Those over the
/// moving layer are in its texels already ([`adjusted`]).
fn only_adjusts(l: &photocraft_doc::Layer) -> bool {
    !l.visible
        || match &l.content {
            LayerContent::Adjustment(_) => true,
            LayerContent::Group(g) => g.artboard.is_none() && g.children.iter().all(only_adjusts),
            _ => false,
        }
}

/// Whether a visible layer lies under layer `id` inside `group` (in its stack and the stacks of
/// the groups between).
pub(crate) fn has_visible_under(group: &photocraft_doc::Layer, id: LayerId) -> bool {
    fn walk(layers: &[photocraft_doc::Layer], id: LayerId, found: &mut bool) -> bool {
        for l in layers {
            if l.id != id
                && contains(l, id)
                && let LayerContent::Group(g) = &l.content
            {
                walk(&g.children, id, found);
                return true;
            }
            if l.id == id {
                return true;
            }
            *found |= l.visible;
        }
        false
    }
    let mut found = false;
    if let LayerContent::Group(g) = &group.content {
        walk(&g.children, id, &mut found);
    }
    found
}

/// Whether a visible layer is clipped to layer `id` (to its base), in the stack holding it.
pub(crate) fn has_clipped_over(layers: &[photocraft_doc::Layer], id: LayerId) -> bool {
    if let Some(at) = layers.iter().position(|l| l.id == id) {
        return layers.iter().skip(at + 1).take_while(|l| l.clipped).any(|l| l.visible);
    }
    layers.iter().any(|l| matches!(&l.content, LayerContent::Group(g) if has_clipped_over(&g.children, id)))
}

/// The visible adjustment layers over layer `id` in `layers` (bottom to top) that adjust it: the
/// ones clipped to it or to a group holding it, the unclipped ones over it in its stack and in every
/// stack holding it, and those in Pass Through groups there (kept in their groups, for the groups'
/// opacity and masks). Adjustments clipped to another layer adjust only that one.
fn adjustments_over(layers: &[photocraft_doc::Layer], id: LayerId, mode: photocraft_color::ColorMode, out: &mut Vec<photocraft_doc::Layer>) {
    let Some(at) = layers.iter().position(|l| contains(l, id)) else { return };
    if let Some(LayerContent::Group(g)) = layers.get(at).filter(|l| l.id != id).map(|l| &l.content) {
        adjustments_over(&g.children, id, mode, out);
    }
    // The layers clipped to the one holding `id` adjust it too.
    let mut clipped_to_it = true;
    for (i, l) in layers.iter().enumerate().skip(at + 1) {
        clipped_to_it &= l.clipped;
        if !l.visible || (l.clipped && !clipped_to_it) {
            continue;
        }
        match &l.content {
            LayerContent::Adjustment(_) => out.push(l.clone()),
            LayerContent::Group(_) if !l.clipped => out.extend(pass_through(layers, i, mode)),
            _ => {}
        }
    }
}

/// Group `layers[i]` holding only the adjustments it applies to what is under it, with its opacity
/// and masks. `None` when it holds none, or when the compositor renders it isolated: not Pass
/// Through, below full fill, with effects or Blend If, a frame, or holding an adjustment while a
/// visible layer is clipped to it (`photocraft_compose::composite`).
fn pass_through(layers: &[photocraft_doc::Layer], i: usize, mode: photocraft_color::ColorMode) -> Option<photocraft_doc::Layer> {
    let l = layers.get(i)?;
    let LayerContent::Group(g) = &l.content else { return None };
    let clipped_over = layers.get(i + 1..).unwrap_or_default().iter().take_while(|c| c.clipped).any(|c| c.visible);
    let holds_adjustment = g.children.iter().any(|c| c.visible && matches!(c.content, LayerContent::Adjustment(_)));
    if l.frame.is_some()
        || l.blend != photocraft_color::BlendMode::PassThrough
        || l.fill_opacity < 1.0
        || photocraft_compose::effects::has_effects(l)
        || (clipped_over && holds_adjustment)
        || photocraft_compose::blend_if_active(l, mode)
    {
        return None;
    }
    let children: Vec<_> = g
        .children
        .iter()
        .enumerate()
        .filter(|(_, c)| c.visible && !c.clipped)
        .filter_map(|(j, c)| match &c.content {
            LayerContent::Adjustment(_) => Some(c.clone()),
            LayerContent::Group(_) => pass_through(&g.children, j, mode),
            _ => None,
        })
        .collect();
    if children.is_empty() {
        return None;
    }
    let mut group = photocraft_doc::Layer::group(l.name.clone(), children);
    group.opacity = l.opacity;
    group.excluded_channels = l.excluded_channels;
    // An artboard confines its adjustments to the board ([`at_texels`] folds it into the mask);
    // its background is a covering layer, not part of the adjustment.
    if let (LayerContent::Group(new), Some(ab)) = (&mut group.content, &g.artboard) {
        new.artboard = Some(photocraft_doc::Artboard { background: photocraft_doc::ArtboardBackground::Transparent, ..ab.clone() });
    }
    group.mask.clone_from(&l.mask);
    group.vector_mask.clone_from(&l.vector_mask);
    Some(group)
}

/// The layer's masks as the moving texels carry them: its enabled linked masks (the vector mask and
/// feathering folded in as the compositor applies them). The unlinked ones stay in place and clip
/// the moved pixels in the composite (`transform_fx::PlacedMask`). `None` when no enabled mask
/// moves with the pixels.
fn preview_mask(l: &photocraft_doc::Layer, b: photocraft_geom::Rect, max_side: usize) -> Option<PreviewMask> {
    let mut linked = photocraft_doc::Layer::new(l.name.clone(), LayerContent::Raster(photocraft_raster::Surface::new(photocraft_color::PixelFormat::RGBA8)));
    linked.id = l.id;
    linked.mask = l.mask.clone().filter(|m| m.enabled && m.linked);
    linked.vector_mask = l.vector_mask.clone().filter(|v| v.enabled && v.linked);
    if let Some(surface) = photocraft_compose::masks::combined_mask(&linked, b) {
        return Some(read_mask(&surface, b, max_side, 1.0));
    }
    linked.mask.map(|m| read_mask(&m.surface, b, max_side, m.density))
}

/// Whether a shown layer that stays lies between two of the moving layers `ids` in `doc`'s paint
/// order (#17842): one texture of them all, drawn over the document, would put it under every
/// one of them. A layer in a moving group or holding a moving layer is not between, and nothing is
/// when one moving layer holds another (the group carries its child).
pub(super) fn stays_between(doc: &Document, ids: &[LayerId]) -> bool {
    let mut paths: Vec<Vec<usize>> = ids.iter().filter_map(|id| doc.path_of(*id)).collect();
    paths.sort();
    // Sorted, a moving group comes right before the first moving layer in it.
    if paths.windows(2).any(|w| w[1].starts_with(&w[0])) {
        return false;
    }
    let (Some(low), Some(high)) = (paths.first(), paths.last()) else { return false };
    doc.walk().into_iter().any(|(path, _, l)| {
        &path > low && &path < high && !matches!(l.content, LayerContent::Group(_)) && !paths.iter().any(|p| path.starts_with(p)) && doc.shown_at(&path)
    })
}

/// `moving` (the moving layers alone, [`Several::shown`]) showing only the layer `id`, as the
/// stack composite puts it in the layer's place ([`StackSource`]): with its own masks, style,
/// opacity and fill, but not its blend mode (the stack blends it), nor the masks, opacity or
/// style of the groups around it, which stay in the stack and apply there. Of a layer that is `lifted` (only its
/// selected pixels move) the stack also applies its look, once to those pixels and what stays: here
/// they have only its linked masks, which move with them.
pub(super) fn alone(moving: &Document, id: LayerId, lifted: bool) -> Document {
    let mut d = moving.clone();
    solo_layer(&mut d.layers, id);
    reset_groups_around(&mut d, id);
    if let Some(l) = d.layer_mut(id) {
        l.blend = photocraft_color::BlendMode::Normal;
        if lifted {
            (l.opacity, l.fill_opacity) = (1.0, 1.0);
            l.effects.enabled = false;
            l.mask.take_if(|m| !m.linked);
            l.vector_mask.take_if(|v| !v.linked);
            l.blend_if = Default::default();
            l.advanced = Default::default();
        }
    }
    d
}

/// Resets the opacity, fill, style, masks and Blend If of the groups around layer `id` in `d`, which
/// a composite that keeps those groups in place applies itself: a render of the layer alone (the
/// texels the composite puts back into them) must not apply them as well.
fn reset_groups_around(d: &mut Document, id: LayerId) {
    let Some(path) = d.path_of(id) else { return };
    for n in 1..path.len() {
        if let Some(g) = path.get(..n).and_then(|p| d.layer_at_mut(p)) {
            g.opacity = 1.0;
            g.fill_opacity = 1.0;
            g.effects.enabled = false;
            g.mask = None;
            g.vector_mask = None;
            g.blend_if = Default::default();
        }
    }
}

/// The stack of a box over several layers with a shown layer between them (#17842), or one over them
/// that blends with them (#27067), as the
/// framework's styled preview composites it, again whenever the box changes: the document up to
/// the covering layers ([`Above`], drawn over it), with each moving layer's pixels
/// ([`Several::stack`]) where the box puts them, by the compositor that draws the document. So a
/// layer between stays over the moving layers under it and under those over it, and blends with
/// them as after the commit. Moving layers keep their styles as the box opened (as the one
/// texture of several layers does): the styles turn and scale with them. Like the composite of one
/// layer in its place ([`super::in_place`]), it is made from documents reduced by a whole step where
/// the plan's scale allows, so that the work follows the size shown and not the document's.
pub(crate) struct StackSource<'a> {
    /// The document as it is now, so edits made while the box is open show.
    doc: &'a Document,
    /// The document under the box: the composite is drawn over it.
    under: &'a Arc<Document>,
    /// The covering layers, drawn over the composite.
    covering: &'a [LayerId],
    layers: &'a [(LayerId, PreviewTextures)],
    /// The layers of which only the selected pixels move: `under` holds what stays of them.
    lifted: &'a [(LayerId, photocraft_raster::Surface)],
    /// Where the box puts the moving layers' rectangle (`Several::rect`).
    quad: [Point; 4],
    nearest: bool,
    /// The layer View › Show Active Layer Only shows, while it is on: the stack and the document under it are composited
    /// as the view draws them (#9705).
    view: Option<LayerId>,
    /// What stays in a frame the moved pixels are part of, where effects span it ([`super::in_place::frame_stays`]).
    stays: photocraft_geom::Rect,
    doc_revision: u64,
    /// [`super::Several::reduced`].
    kept: &'a std::sync::Mutex<Vec<Arc<Reduced>>>,
    revision: u64,
}

/// The documents a stack is composited from, `k` times smaller than the real ones.
pub(super) struct Reduced {
    revision: u64,
    /// The document under the box they were made from: an edit while the box is open makes another.
    from: Arc<Document>,
    k: u32,
    /// Whether the document can be reduced; one that can't is kept at full size for every scale.
    reducible: bool,
    /// The layer View › Show Active Layer Only showed in them ([`StackSource::view`]).
    view: Option<LayerId>,
    /// The document without the covering layers, its moving layers emptied for their moved pixels.
    doc: Document,
    /// The document under the box.
    under: Document,
}

impl<'a> StackSource<'a> {
    /// The source of the open box, when it is over several layers that need their stack ([`Several::stack`]).
    pub(crate) fn new(app: &'a PhotocraftApp) -> Option<Self> {
        use std::hash::{Hash, Hasher};
        let (t, pv) = (app.ui.transform.as_ref()?, app.transform_preview.as_ref()?);
        let several = pv.several.as_ref()?;
        let layers = several.stack.as_deref()?;
        let st = app.session.active().filter(|st| st.doc.id == pv.doc.id)?;
        let quad = super::draw::texture_quad(t, pv);
        let stays = several
            .ids
            .iter()
            .map(|id| super::in_place::frame_stays(&pv.doc, *id))
            .filter(|r| !r.is_empty())
            .fold(photocraft_geom::Rect::EMPTY, |all, r| if all.is_empty() { r } else { all.union(&r) });
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        let view = view_of(st);
        (st.revision, pv.session, view).hash(&mut hasher);
        // Where what stays reaches past the box, the area composited can keep still while the box moves.
        quad.map(|p| (p.x.to_bits(), p.y.to_bits())).hash(&mut hasher);
        Some(Self {
            view,
            doc: &st.doc,
            under: &pv.doc,
            covering: pv.above.as_ref().map_or(&[][..], |a| a.ids.as_slice()),
            layers,
            lifted: &several.lifted,
            quad,
            nearest: t.session.interpolation() == craft::draw::ui::transform::Interpolation::NearestNeighbor,
            stays,
            doc_revision: st.revision,
            kept: &several.reduced,
            revision: hasher.finish(),
        })
    }

    /// The documents to composite at `scale` work pixels per document pixel.
    fn reduced(&self, scale: f64) -> Arc<Reduced> {
        let k = super::in_place::reduction(scale);
        let mut kept = self.kept.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        kept.retain(|r| r.revision == self.doc_revision && r.view == self.view && Arc::ptr_eq(&r.from, self.under));
        if let Some(r) = kept.iter().find(|r| r.k == k || !r.reducible) {
            return Arc::clone(r);
        }
        // The documents as the canvas draws them: under the view, the layers it hides stay out of the composite.
        let viewed = |doc: &Document| self.view.and_then(|layer| photocraft_engine::select_extra_cmds::active_layer_only(doc, self.doc, layer));
        let mut doc = viewed(self.doc).unwrap_or_else(|| self.doc.clone());
        hide_ids(self.covering, &mut doc.layers);
        for (id, _) in self.layers {
            let lifted = self.lifted.iter().any(|(l, _)| l == id);
            if let Some(l) = doc.layer_mut(*id) {
                if lifted {
                    super::in_place::clear_for_moved(l, self.under.layer(*id).and_then(photocraft_doc::Layer::surface), false);
                } else {
                    in_place(l, photocraft_raster::Surface::new(photocraft_color::PixelFormat::RGBA8));
                }
            }
        }
        let reducible = super::in_place::reducible(&doc);
        let k = if reducible { k } else { 1 };
        let mut under = viewed(self.under).unwrap_or_else(|| (**self.under).clone());
        if k > 1 {
            doc = photocraft_compose::proxy::proxy_document(&doc, k);
            under = photocraft_compose::proxy::proxy_document(&under, k);
        }
        let reduced = Arc::new(Reduced { revision: self.doc_revision, from: Arc::clone(self.under), k, reducible, view: self.view, doc, under });
        // The canvas's scale changes between a drag and rest, and the Navigator has its own.
        if kept.len() >= 3 {
            kept.remove(0);
        }
        kept.push(Arc::clone(&reduced));
        reduced
    }

    /// The documents for `scale`, theirs with each moving layer's pixels where the box puts them over `shown`
    /// (work pixels); the work pixels per pixel of those documents, and the area of theirs that `shown` covers.
    pub(super) fn placed(&self, scale: f64, shown: PixelRect) -> Option<(Arc<Reduced>, Document, f64, photocraft_geom::Rect)> {
        let reduced = self.reduced(scale);
        let (scale, r) = super::in_place::reduced_area(shown, scale, reduced.k);
        let k = f64::from(reduced.k);
        let whole = bounds_of(self.quad.map(|p| Point::new(p.x / k, p.y / k))).inflate(1);
        let mut d = reduced.doc.clone();
        for (id, textures) in self.layers {
            let lifted = self.lifted.iter().any(|(l, _)| l == id);
            let source_scale = PreviewMap::quad(self.quad).source_scale(textures.size());
            // The moved pixels over `cells`, in pixels `step` times larger than the documents'.
            let sample = |cells: photocraft_geom::Rect, step: i32| -> Option<Vec<[f32; 4]>> {
                let by = k * f64::from(step);
                let quad = self.quad.map(|p| Point::new(p.x / by, p.y / by));
                let to_unit = Homography::unit_to_quad(quad)?.inverse()?;
                let inside = Point::new(quad.iter().map(|p| p.x / 4.0).sum(), quad.iter().map(|p| p.y / 4.0).sum());
                let level = PreviewTextures::choose((1.0 / by) as f32, source_scale, self.nearest).level;
                let (image, uv) = textures.level_image(level)?;
                Some(resample(&image, uv, &to_unit, inside, PixelRect::new(cells.x0, cells.y0, cells.x1, cells.y1), self.nearest).texels)
            };
            // Styles drawn here show in the area also from pixels past it.
            let reach = u32::try_from(self.drawn_reach(*id)).unwrap_or(0).div_ceil(reduced.k);
            let within = r.inflate(i32::try_from(reach).unwrap_or(i32::MAX));
            let mut surface = photocraft_raster::Surface::new(photocraft_color::PixelFormat::RGBA8);
            surface.write_region(within, sample(within, 1)?.as_flattened());
            // Effects laid out over a frame these pixels are part of (a gradient) take it from all of them.
            if super::in_place::spans_frame(self.doc, *id) {
                super::in_place::mark_reach(&mut surface, whole, within, sample);
            }
            if let Some(l) = d.layer_mut(*id) {
                if lifted {
                    super::in_place::put_moved(l, surface);
                } else {
                    l.content = LayerContent::Raster(surface);
                }
            }
        }
        Some((reduced, d, scale, r))
    }

    /// How far past layer `id`'s moved pixels the stack draws styles, at their own size however small the box gets.
    /// A layer moving whole has its own style in its pixels, and the stack draws those of the groups around it; of a
    /// lifted layer it draws both.
    fn drawn_reach(&self, id: LayerId) -> i32 {
        if self.lifted.iter().any(|(l, _)| *l == id) { super::style_reach(self.doc, &[id]) } else { super::style_reach_around(self.doc, id) }
    }

    /// The area to composite when it is more than the box: what stays of a moving layer, or of a group holding one,
    /// past the box shows effects spanning its frame anew. `None` when the box's own rectangle covers it.
    pub(crate) fn widened(&self) -> Option<[Point; 4]> {
        let boxed = bounds_of(self.quad);
        if self.stays.is_empty() || boxed.union(&self.stays) == boxed {
            return None;
        }
        let r = boxed.union(&self.stays);
        let at = |x: i32, y: i32| Point::new(f64::from(x), f64::from(y));
        Some([at(r.x0, r.y0), at(r.x1, r.y0), at(r.x1, r.y1), at(r.x0, r.y1)])
    }
}

/// The whole pixels around `quad`.
fn bounds_of(quad: [Point; 4]) -> photocraft_geom::Rect {
    let (x0, y0, x1, y1) =
        quad.iter().fold((f64::MAX, f64::MAX, f64::MIN, f64::MIN), |(x0, y0, x1, y1), p| (x0.min(p.x), y0.min(p.y), x1.max(p.x), y1.max(p.y)));
    photocraft_geom::Rect::new(x0.floor() as i32, y0.floor() as i32, x1.ceil() as i32, y1.ceil() as i32)
}

impl StyledSource for StackSource<'_> {
    fn revision(&self) -> u64 {
        self.revision
    }

    fn pixel_cost_ns(&self) -> f64 {
        // Each layer of the stack is composited again, and each moving one resampled first.
        12.0 + 4.0 * (self.doc.layer_count() + self.layers.len()) as f64
    }

    fn reach(&self, scale: f64) -> i32 {
        let reach = self.layers.iter().map(|(id, _)| self.drawn_reach(*id)).max().unwrap_or(0);
        (f64::from(reach) * scale).ceil() as i32
    }

    fn compose(&self, plan: &StylePlan, _: &StyledContent) -> Option<egui::ColorImage> {
        let shown = plan.shown;
        let size = [u32::try_from(shown.width()).ok()?, u32::try_from(shown.height()).ok()?];
        let (reduced, d, scale, r) = self.placed(plan.scale, shown)?;
        let full = composite_at(&d, r, size, scale)?;
        // Drawn over the document under the box, which holds the layers that stay: where that is
        // not opaque, only what the stack adds to it.
        let out = if full.px.iter().all(|p| p[3] >= 1.0) { full } else { over_under(full, &composite_at(&reduced.under, r, size, scale)?) };
        Some(crate::transform_fx::image(&out))
    }
}

/// The moving layer `l` holding only `pixels`, already moved (or empty, until they are), with its look in them: its blend
/// mode, visibility and clipping stay, as do the groups around it.
fn in_place(l: &mut photocraft_doc::Layer, pixels: photocraft_raster::Surface) {
    l.content = LayerContent::Raster(pixels);
    l.mask = None;
    l.vector_mask = None;
    l.effects.enabled = false;
    l.opacity = 1.0;
    l.fill_opacity = 1.0;
    l.fill_cache = None;
    l.frame = None;
    l.video = None;
    l.blend_if = Default::default();
    l.advanced = Default::default();
    if l.blend == photocraft_color::BlendMode::PassThrough {
        l.blend = photocraft_color::BlendMode::Normal;
    }
}

/// `doc` over `r` (document pixels) as `size` work texels: at full size, or reduced to them.
pub(super) fn composite_at(doc: &Document, r: photocraft_geom::Rect, size: [u32; 2], scale: f64) -> Option<photocraft_compose::Buffer> {
    let buf = if scale >= 1.0 { photocraft_compose::render(doc, r) } else { photocraft_compose::render_reduced_rect(doc, r, size[0], size[1]) };
    (buf.px.len() == size[0] as usize * size[1] as usize).then_some(buf)
}

/// What, drawn over `under` with Normal blending, gives `full` (straight alpha, pixel by pixel):
/// nothing where `full` adds nothing, `full` itself where `under` is opaque. Where `under` is partly
/// transparent, drawing over it can't change its colours without adding to its alpha: a change of the
/// colours alone is drawn as solid as it is large, so it shows, a little more solid than `full`.
pub(super) fn over_under(mut full: photocraft_compose::Buffer, under: &photocraft_compose::Buffer) -> photocraft_compose::Buffer {
    for (f, u) in full.px.iter_mut().zip(&under.px) {
        let (af, au) = (f[3], u[3]);
        if au >= 1.0 {
            continue;
        }
        // Below half an 8-bit step, a texture holds nothing.
        const STEP: f32 = 0.5 / 255.0;
        let mut a = ((af - au) / (1.0 - au)).clamp(0.0, 1.0);
        if a < STEP {
            let change = f.iter().zip(u).take(3).map(|(fc, uc)| (fc - uc).abs()).fold(0.0, f32::max);
            a = af.min(1.0) * change.min(1.0);
        }
        if a < STEP {
            *f = [0.0; 4];
            continue;
        }
        // The alpha the two give together: `af`, unless only the colours change.
        let both = a + au * (1.0 - a);
        let mut x = [0.0, 0.0, 0.0, a];
        for ((o, fc), uc) in x.iter_mut().zip(&*f).zip(u).take(3) {
            *o = (fc * both - uc * au * (1.0 - a)).clamp(0.0, a) / a;
        }
        *f = x;
    }
    full
}

/// The layers covering the moving one ([`covering`]), composited on their own and drawn over its
/// preview, so the layer keeps its place in the stack while the box is open (#2439): they cover
/// it, as in Photoshop, instead of the moving pixels covering the whole document. The canvas
/// under the box leaves them out ([`Above::hide_in`]). Built when the session starts and again
/// when an edit changes the document; the box itself moves without re-compositing.
pub(super) struct Above {
    pub(super) max_side: usize,
    /// The covering layers (whole layers or groups, at any depth).
    pub(super) ids: Vec<LayerId>,
    /// Their composite (premultiplied texels) and the canvas area it covers; `None` when nothing
    /// visible covers the layer.
    pub(super) shown: Option<(egui::ColorImage, photocraft_geom::Rect)>,
    /// Counts the composites made, for the raster display's texture cache.
    revision: u64,
}

/// What covers a layer ([`covering`]) and the document to composite it from: the cheap half of
/// [`Above`], so the composite ([`AbovePlan::image`]) can run off the UI thread.
pub(super) struct AbovePlan {
    pub(super) ids: Vec<LayerId>,
    up: Document,
    rect: photocraft_geom::Rect,
    /// The layer View › Show Active Layer Only showed when the plan was made from what it draws ([`covers_of`]): the
    /// moving texels take only the adjustments it draws (#9705).
    view: Option<LayerId>,
}

impl AbovePlan {
    pub(super) fn new(doc: &Document, id: LayerId) -> Self {
        let (mut ids, mut applied) = (Vec::new(), Vec::new());
        covering(&doc.layers, id, &mut ids, &mut applied);
        let mut up = doc.clone();
        let mut covers = doc.clone();
        show_only(&mut covers.layers, &ids);
        // Adjustment layers over the covering ones (`applied`) stay in the document under the box
        // as well, and are composited with the covering layers so those keep the adjustment.
        let keep: Vec<LayerId> = ids.iter().chain(&applied).copied().collect();
        show_only(&mut up.layers, &keep);
        let canvas = up.bounds();
        // An adjustment touches only pixels the covering layers have, so they alone bound the composite.
        let rect = covers
            .layers
            .iter()
            .filter(|l| l.visible)
            .fold(photocraft_geom::Rect::EMPTY, |r, l| r.union(&photocraft_compose::composite_bounds(l, canvas).unwrap_or(canvas)))
            .intersect(&canvas);
        Self { ids, up, rect, view: None }
    }

    /// The plan made from `doc` as View › Show Active Layer Only draws it while it shows `view` ([`covers_of`]).
    pub(super) fn in_view(self, view: Option<LayerId>) -> Self {
        Self { view, ..self }
    }

    /// How many canvas pixels the covering composite spans.
    pub(super) fn area(&self) -> u64 {
        self.rect.size().area()
    }

    /// The covering layers' composite (the heavy part; any thread). `None` when nothing covers.
    pub(super) fn image(&self, max_side: usize) -> Option<(egui::ColorImage, [f32; 2])> {
        (!self.rect.is_empty()).then(|| composite_image(&self.up, self.rect, max_side))
    }

    /// Leave the covering layers out of `layers` (the document under the box).
    pub(super) fn hide_in(&self, layers: &mut [photocraft_doc::Layer]) {
        hide_ids(&self.ids, layers);
    }
}

pub(super) fn hide_ids(ids: &[LayerId], layers: &mut [photocraft_doc::Layer]) {
    for l in layers.iter_mut() {
        if ids.contains(&l.id) {
            l.visible = false;
        } else if let LayerContent::Group(g) = &mut l.content {
            hide_ids(ids, &mut g.children);
        }
    }
}

impl Above {
    // PLAN: `new` and `from_plan` lost their `ctx` and `name` arguments (the composite is a
    // `RasterSource`, not an uploaded texture); the callers in begin.rs (tools-w27) pass neither.
    pub(super) fn new(doc: &Document, id: LayerId, max_side: usize) -> Self {
        let plan = AbovePlan::new(doc, id);
        let image = plan.image(max_side);
        Self::from_plan(max_side, plan, image)
    }

    /// An `Above` from its plan and the composite made from it.
    pub(super) fn from_plan(max_side: usize, plan: AbovePlan, image: Option<(egui::ColorImage, [f32; 2])>) -> Self {
        Self { max_side, ids: plan.ids, shown: image.map(|(image, _)| (image, plan.rect)), revision: 0 }
    }

    /// Composite what covers layer `id` of `doc` (the live document) again.
    pub(super) fn rebuild(&mut self, doc: &Document, id: LayerId) {
        let plan = AbovePlan::new(doc, id);
        let image = plan.image(self.max_side);
        let revision = self.revision + 1;
        *self = Self::from_plan(self.max_side, plan, image);
        self.revision = revision;
    }

    /// Leave the covering layers out of `layers` (the document under the box).
    pub(super) fn hide_in(&self, layers: &mut [photocraft_doc::Layer]) {
        hide_ids(&self.ids, layers);
    }

    /// The longest side of a texture the GPU takes.
    pub(super) fn max_side(&self) -> usize {
        self.max_side
    }

    /// How many composites were made, which changes whenever the texels do.
    pub(super) fn composites(&self) -> u64 {
        self.revision
    }

    /// The map that places the composite's unit square on the canvas area it covers; `None` when
    /// nothing covers the layer.
    pub(super) fn frame(&self) -> Option<Homography> {
        let (_, r) = self.shown.as_ref()?;
        let at = |x: i32, y: i32| Point::new(f64::from(x), f64::from(y));
        Homography::unit_to_quad([at(r.x0, r.y0), at(r.x1, r.y0), at(r.x1, r.y1), at(r.x0, r.y1)])
    }
}

/// The composite as a raster source: the texels as they are, at the composite's own size (it can
/// be smaller than the area it covers when the area was reduced to fit the texture limit; the
/// display's [frame](Above::frame) scales it).
impl RasterSource for Above {
    fn size(&self) -> PixelSize {
        self.shown.as_ref().map_or(PixelSize::new(0, 0), |(image, _)| PixelSize::new(image.size[0] as u32, image.size[1] as u32))
    }

    fn revision(&self) -> Revision {
        Revision::new(self.revision)
    }

    fn damage(&self, since: Revision) -> Option<PixelRect> {
        // A new composite replaces every texel, so only an unchanged revision has no damage.
        (since == self.revision()).then(PixelRect::default)
    }

    fn read(&self, region: PixelRect, factor: u32, out: &mut egui::ColorImage) {
        let Some((image, _)) = &self.shown else { return };
        let factor = factor.max(1) as i64;
        let [width, height] = image.size;
        let [out_width, out_height] = out.size;
        for y in 0..out_height {
            for x in 0..out_width {
                let sx = i64::from(region.x0) + x as i64 * factor;
                let sy = i64::from(region.y0) + y as i64 * factor;
                let inside = sx >= 0 && sy >= 0 && (sx as usize) < width && (sy as usize) < height;
                let texel = if inside { image.pixels.get(sy as usize * width + sx as usize).copied() } else { None };
                if let Some(o) = out.pixels.get_mut(y * out_width + x) {
                    *o = texel.unwrap_or(Color32::TRANSPARENT);
                }
            }
        }
    }
}

/// `rect` of `doc`'s composite as premultiplied texels: full resolution when it fits in
/// `max_side`, composited in bands (no full-size float copy), else area-averaged down to fit.
pub(super) fn composite_image(doc: &Document, rect: photocraft_geom::Rect, max_side: usize) -> (egui::ColorImage, [f32; 2]) {
    let (w, h) = (rect.width() as usize, rect.height() as usize);
    let to_color = |p: &[u8; 4]| Color32::from_rgba_unmultiplied(p[0], p[1], p[2], p[3]);
    if w.max(h) <= max_side.max(1) {
        let mut px = Vec::with_capacity(w * h);
        let _ = photocraft_compose::render_bands(doc, rect, 0, |band| {
            px.extend(band.to_rgba8().pixels.as_chunks::<4>().0.iter().map(to_color));
            Ok::<(), ()>(())
        });
        px.resize(w * h, Color32::TRANSPARENT);
        return (egui::ColorImage::new([w, h], px), [1.0, 1.0]);
    }
    let k = w.max(h).div_ceil(max_side.max(1));
    let (tw, th) = (w.div_ceil(k).max(1), h.div_ceil(k).max(1));
    let buf = photocraft_compose::render_reduced_rect(doc, rect, tw as u32, th as u32);
    let px: Vec<Color32> = buf.to_rgba8().pixels.as_chunks::<4>().0.iter().map(to_color).collect();
    let [bw, bh] = [buf.rect.width() as usize, buf.rect.height() as usize];
    if px.len() != bw * bh || bw == 0 || bh == 0 {
        return (egui::ColorImage::new([1, 1], vec![Color32::TRANSPARENT]), [1.0, 1.0]);
    }
    (egui::ColorImage::new([bw, bh], px), [1.0, 1.0])
}

/// A layer that composites over anything the same as over transparency, so it can be drawn over
/// the moving pixels on its own: a Normal layer that isn't an adjustment, or a Normal or Pass
/// Through group of such layers (hidden layers count, they draw nothing). Adjustment layers and
/// the other blend modes depend on what is under them.
pub(super) fn plain(l: &photocraft_doc::Layer) -> bool {
    use photocraft_color::BlendMode;
    !l.visible
        || match &l.content {
            LayerContent::Adjustment(_) => false,
            LayerContent::Group(g) => matches!(l.blend, BlendMode::Normal | BlendMode::PassThrough) && g.children.iter().all(plain),
            _ => l.blend == BlendMode::Normal,
        }
}

/// The layers over `id` in `layers` (bottom to top, groups holding `id` searched too) that cover
/// it in the preview, into `out`: every [`plain`] one, from the top down to the first layer that
/// blends with what is under it. That one can't be drawn on its own, and it blends with the plain
/// layers under it too, so all of those are composited with the moving layer in its place
/// ([`has_uncovered_over`], #27067). An adjustment layer or a group of them is passed over (#9387); one over covering
/// layers goes to `applied`: it stays under the box and is composited with them as well, so they
/// keep its adjustment. A clipping group goes as a whole, and the layers clipped to `id` (or to the
/// group holding it) stay with it.
pub(super) fn covering(layers: &[photocraft_doc::Layer], id: LayerId, out: &mut Vec<LayerId>, applied: &mut Vec<LayerId>) {
    // Adjustments met since the last covering layer: they count once one lies under them.
    let mut pending: Vec<LayerId> = Vec::new();
    let mut end = layers.len();
    while end > 0 {
        // The clipping group ending at `end`: its base and the layers clipped to it.
        let mut start = end - 1;
        while start > 0 && layers.get(start).is_some_and(|l| l.clipped) {
            start -= 1;
        }
        let unit = layers.get(start..end).unwrap_or_default();
        if unit.iter().any(|l| contains(l, id)) {
            // A group holding `id` with nothing clipped to it: go on inside it.
            if let [g] = unit
                && g.id != id
                && let LayerContent::Group(group) = &g.content
                && matches!(g.blend, photocraft_color::BlendMode::Normal | photocraft_color::BlendMode::PassThrough)
            {
                let before = out.len();
                covering(&group.children, id, out, applied);
                if out.len() > before {
                    applied.append(&mut pending);
                }
            }
            return;
        }
        if unit.iter().all(plain) {
            out.extend(unit.iter().map(|l| l.id));
            if unit.iter().any(|l| l.visible) {
                applied.append(&mut pending);
            }
        } else if unit.iter().all(only_adjusts) {
            pending.extend(unit.iter().filter(|l| l.visible).map(|l| l.id));
        } else {
            return;
        }
        end = start;
    }
}

/// Hide everything in `layers` but the `keep` layers and the groups holding them.
pub(crate) fn show_only(layers: &mut [photocraft_doc::Layer], keep: &[LayerId]) {
    for l in layers.iter_mut() {
        if keep.contains(&l.id) {
            continue;
        }
        match &mut l.content {
            LayerContent::Group(g) if g.children.iter().any(|c| keep.iter().any(|k| contains(c, *k))) => {
                // This ancestor only clips the covering children. Its background is already
                // on the base canvas; drawing it again would cover the moving layer in white.
                if let Some(board) = &mut g.artboard {
                    board.background = photocraft_doc::ArtboardBackground::Transparent;
                }
                show_only(&mut g.children, keep);
            }
            _ => l.visible = false,
        }
    }
}

/// Detach clipped layers whose clipping base is not moving (`keep` holds neither the base nor a
/// descendant of it), so hiding an unmoving base does not hide the moving layers (#5239), while
/// clipping groups whose base moves with them stay clipped (#22617). A base that only lifts its
/// selected pixels (`lifted`) leaves the rest on the canvas, so the layers clipped to it that move
/// whole are detached too: clipped to the lifted part alone they would vanish over the rest.
pub(super) fn detach_unkept_clips(layers: &mut [photocraft_doc::Layer], keep: &[LayerId], lifted: &[LayerId]) {
    let mut i = 0;
    while let Some(base) = layers.get(i) {
        let base_clipped = base.clipped;
        let mut base_kept = keep.contains(&base.id) || group_moves_whole(base, keep);
        let base_lifted = lifted.iter().any(|k| contains(base, *k));
        let mut j = i + 1;
        while !base_clipped && layers.get(j).is_some_and(|l| l.clipped) {
            j += 1;
        }
        if base_lifted && layers.get(i + 1..j).is_some_and(|run| run.iter().any(|l| keep.iter().any(|k| !lifted.contains(k) && contains(l, *k)))) {
            base_kept = false;
        }
        if !base_clipped
            && !base_kept
            && let Some(clipped) = layers.get_mut(i + 1..j)
        {
            for l in clipped {
                l.clipped = false;
            }
        }
        if let Some(unit) = layers.get_mut(i..j) {
            for l in unit {
                if !keep.contains(&l.id)
                    && let LayerContent::Group(g) = &mut l.content
                    && g.children.iter().any(|c| keep.iter().any(|k| contains(c, *k)))
                {
                    detach_unkept_clips(&mut g.children, keep, lifted);
                }
            }
        }
        i = j;
    }
}

/// Whether `l` is a group that moves in full without being in `keep` itself: every visible child
/// moves. A group that moves only some of its children shows only those in the moving image, so
/// layers clipped to it would vanish over the children left on the canvas.
fn group_moves_whole(l: &photocraft_doc::Layer, keep: &[LayerId]) -> bool {
    let LayerContent::Group(g) = &l.content else { return false };
    g.children.iter().any(|c| c.visible) && g.children.iter().all(|c| !c.visible || keep.contains(&c.id) || group_moves_whole(c, keep))
}

/// Leave only `id`, its descendants and the groups holding it visible. Every layer on that path
/// is detached from its clipping base because the base is hidden in this isolated render (#5239).
/// Hide every layer but `id` and the groups holding it, and unclip those, so a render shows that
/// layer alone (the Free Transform preview, Liquify's one-layer backdrop).
pub(crate) fn solo_layer(layers: &mut [photocraft_doc::Layer], id: LayerId) {
    for l in layers {
        if l.id == id {
            l.clipped = false;
            continue;
        }
        match &mut l.content {
            LayerContent::Group(g) if g.children.iter().any(|c| contains(c, id)) => {
                l.clipped = false;
                // Isolate the child, not the artboard's paper. Keep the board for clipping.
                if let Some(board) = &mut g.artboard {
                    board.background = photocraft_doc::ArtboardBackground::Transparent;
                }
                solo_layer(&mut g.children, id);
            }
            _ => l.visible = false,
        }
    }
}

pub(super) fn contains(l: &photocraft_doc::Layer, id: LayerId) -> bool {
    l.id == id || matches!(&l.content, LayerContent::Group(g) if g.children.iter().any(|c| contains(c, id)))
}

#[cfg(test)]
#[path = "blend_above_preview_tests.rs"]
mod blend_above_preview_tests;

#[cfg(test)]
#[path = "clip_blend_preview_tests.rs"]
mod clip_blend_preview_tests;

#[cfg(test)]
#[path = "cmyk_profile_preview_tests.rs"]
mod cmyk_profile_preview_tests;

#[cfg(test)]
#[path = "group_mask_preview_tests.rs"]
mod group_mask_preview_tests;

#[cfg(test)]
#[path = "in_place_preview_tests.rs"]
mod in_place_preview_tests;

#[cfg(test)]
#[path = "several_preview_stack_order_tests.rs"]
mod several_preview_stack_order_tests;

use craft::behavior::geometry::BoxAllow;
use craft::behavior::kurbo::Rect;
use craft::draw::ui::transform::{TransformEdit, TransformSession};
use craft::imaging::ui::transform_preview::{PreviewPixels, PreviewTextures, StyledPreview};

use super::commit::{cancel, commit};
#[cfg(test)]
use super::draw::texture_quad;
use super::preview::{Above, AbovePlan, preview_image};
use super::{
    Arc, BezierMesh, CAS_ONLY_SCALES, Color32, DocId, Document, Follow, Homography, LOCKED, LayerContent, LayerId, MadeLayer, OpenPreview, OtherTexels,
    PhotocraftApp, Several, Warp, WarpStyle, default_interpolation, json, settings, swap_mode_texels,
};
use crate::state::{FreeTransform, SessionWarp};

/// The source frame `r` (`[x0, y0, x1, y1]`) as the session's frame.
fn frame_of(r: [f64; 4]) -> Rect {
    Rect::new(r[0], r[1], r[2], r[3])
}

/// What the content allows: editable type refuses distort and perspective, everything else allows all.
fn type_allow(typed: bool) -> BoxAllow {
    if typed { BoxAllow::new(true, true, false) } else { BoxAllow::default() }
}

/// The session over the source frame `rect`: the stored settings, the interpolation default and the nudge pause.
/// `warp_ok` is false where the content cannot warp (a lone mask or channel, several layers, a group, Content-Aware Scale).
fn open_session(app: &PhotocraftApp, rect: [f64; 4], allow: BoxAllow, warp_ok: bool) -> TransformSession<SessionWarp> {
    TransformSession::new(frame_of(rect))
        .allow(allow.with_warp(warp_ok))
        .settings(&settings(app), default_interpolation(app))
        .nudge_pause(crate::nudge_bundle::pause(app))
}

/// The Frame tool's entry: [`begin`] with the session marked to commit when the press that opened it is released.
pub fn begin_from_frame(app: &mut PhotocraftApp, ctx: &egui::Context) -> Result<(), String> {
    begin(app, ctx)?;
    app.ui.frame_tool.auto_transform = true;
    Ok(())
}

/// Start Free Transform on the active layer (or its selected pixels), or on the targeted unlinked
/// layer mask, alpha channel or Quick Mask.
pub fn begin(app: &mut PhotocraftApp, ctx: &egui::Context) -> Result<(), String> {
    begin_with(app, ctx, Entry::Command)
}

pub(crate) fn begin_from_controls(app: &mut PhotocraftApp, ctx: &egui::Context) -> Result<(), String> {
    begin_with(app, ctx, Entry::Controls)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Entry {
    Command,
    Controls,
}

fn begin_with(app: &mut PhotocraftApp, ctx: &egui::Context, entry: Entry) -> Result<(), String> {
    if app.transform_preparing.is_some() {
        return Err("Free Transform is still preparing the layer".into());
    }
    if let Some((params, path)) = crate::vector_ui::free_transform_path(app) {
        return begin_path(app, params, path);
    }
    if crate::canvas::multiple_color_target(app) {
        return Err("Move and transforms on several colour channels are not implemented yet".into());
    }
    if app.session.active().is_some_and(|st| photocraft_engine::float_cmds::floating(st).is_some()) {
        app.run("select.drop", json!({}))?;
    }
    let target = crate::canvas::paint_target(app);
    let st = app.session.active().ok_or("no document")?;
    let doc = st.doc.clone();
    let lone = photocraft_engine::transform_cmds::lone_target(&doc, st.active_layer, &json!({ "target": target })).map_err(|e| e.to_string())?.cloned();
    if let Some(surf) = lone {
        return begin_lone(app, ctx, doc, surf, target, entry);
    }
    let id = st.active_layer.ok_or("no active layer")?;
    // Several layers selected: one box moves them all, as in Photoshop (#6501).
    let targets = photocraft_engine::transform_cmds::selection_targets(st);
    // The selection takes its linked layers along, as `edit.transform` does: in Photoshop the box
    // over one linked layer frames and moves the whole link group (#11217), but not a linked
    // Background (`box_targets`). Unlinked, unchanged.
    let targets = photocraft_engine::transform_cmds::box_targets(&doc, &targets);
    if targets != [id] {
        return begin_several(app, ctx, doc, id, targets, entry);
    }
    let layer = doc.layer(id).ok_or("no layer")?;
    let frame_only =
        app.ui.tool == crate::state::Tool::Frame && layer.frame.is_some() && crate::frame_tool::target(app, layer) == crate::frame_tool::Target::Frame;
    if photocraft_engine::transform_cmds::locked_for_transform(&doc, id) {
        // Photoshop refuses before the box opens rather than when it is committed (#2585).
        crate::dialogs::alerts::alert(app, tl!(LOCKED));
        return Err(LOCKED.into());
    }
    if matches!(layer.content, LayerContent::Adjustment(_)) && layer.mask.is_none() {
        return Err("Adjustment layers have nothing to transform".into());
    }
    // With a selection the box is the selection's (#5297).
    let b = photocraft_engine::transform_cmds::transform_frame(&doc, layer);
    if b.is_empty() {
        return Err("Could not transform: the layer is empty".into());
    }
    crate::type_tool::commit(app);
    let rect = [b.x0 as f64, b.y0 as f64, b.x1 as f64, b.y1 as f64];
    let session = app.ui.alloc_id();
    let allow = type_allow(matches!(layer.content, LayerContent::Text(_)));
    let warp_ok = !frame_only && !matches!(layer.content, LayerContent::Group(_));
    let transform = FreeTransform {
        session: open_session(app, rect, allow, warp_ok),
        id: session,
        layer: id.0,
        layers: Vec::new(),
        selection: false,
        target: frame_only.then(|| json!({"frame": id.0})),
        path: None,
        made: None,
        content_aware: None,
        free_transform_warp: false,
    };
    let max_side = texture_limit(app, ctx);
    let source = doc.clone();
    // Keyboard entry keeps the large-layer job and its progress window. A handle already owns
    // a gesture, so it opens the session immediately and prepares the pixels independently.
    let plan = (entry == Entry::Command).then(|| AbovePlan::new(&doc, id));
    let big = plan.as_ref().is_some_and(|p| p.area().saturating_add(b.size().area()) >= PREPARE_IN_BACKGROUND_PX);
    let prepare = move |canceled: &dyn Fn() -> bool| {
        if canceled() {
            return Err("Free Transform preview canceled".into());
        }
        let plan = plan.unwrap_or_else(|| AbovePlan::new(&source, id));
        prepare_layer(&source, id, b, max_side, frame_only, plan, canceled)
    };
    if entry == Entry::Controls || !big || !app.background_jobs {
        return open_preview(app, ctx, entry, transform, doc, prepare);
    }
    let doc_id = doc.id;
    let selected = selected_now(app);
    let finish = move |app: &mut PhotocraftApp, prepared: Prepared| -> Result<(), String> {
        let Some(revision) = app.session.active().filter(|st| Arc::ptr_eq(&st.doc, &doc) && st.active_layer == Some(id)).map(|st| st.revision) else {
            return Err("Free Transform: the document changed while it was preparing".into());
        };
        if selected_now(app) != selected {
            return Err("Free Transform: the layer selection changed while it was preparing".into());
        }
        prepared.install(app, session, revision, selected);
        app.ui.transform = Some(transform);
        Ok(())
    };
    let out = std::sync::Arc::new(std::sync::Mutex::new(None));
    let slot = out.clone();
    let started = app
        .session
        .start_job(
            "edit.freeTransform",
            json!({}),
            tl!("Preparing Free Transform"),
            true,
            move |job| {
                job.progress(0.0, "Reading the layer");
                let prepared = prepare(&|| job.cancelled()).map_err(photocraft_engine::EngineError::Other)?;
                job.check()?;
                if let Ok(mut s) = slot.lock() {
                    *s = Some(prepared);
                }
                Ok(())
            },
            |_, ()| Ok(json!({})),
        )
        .map_err(|e| e.to_string())?;
    match started {
        photocraft_engine::jobs::Started::Job(job) => {
            app.transform_preparing = Some(super::Preparing { job, out, finish: Box::new(finish), layer: (doc_id, id), made: None });
            Ok(())
        }
        // Ran inline after all (a session without workers).
        photocraft_engine::jobs::Started::Done(_) => {
            let prepared = out.lock().ok().and_then(|mut o| o.take()).ok_or("Free Transform: nothing was prepared")?;
            finish(app, prepared)
        }
    }
}

/// A layer box whose moving and covering pixels add up to this many prepares in the background
/// (16 MP: about a 4096 × 4096 layer, a few tenths of a second to read and composite).
const PREPARE_IN_BACKGROUND_PX: u64 = 16 << 20;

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
}

impl Prepared {
    fn install(self, app: &mut PhotocraftApp, session: u64, revision: u64, selected: Option<Vec<LayerId>>) {
        app.transform_area = self.area.map(|area| super::OpenArea { doc: self.doc.id, key: super::preview_key(session), revision, area });
        let textures = PreviewTextures::new(&mut app.texture_serials, format!("transform-{session}"), self.pixels);
        let mut preview = OpenPreview::new(session, self.doc, textures, app.ui.tool);
        if let Some(previous) = app.transform_preview.take().filter(|p| p.session == session) {
            preview.tool = previous.tool;
            preview.committing = previous.committing;
        }
        preview.opacity = self.opacity;
        preview.above = self.above;
        preview.several = self.several;
        preview.styled = self.styled.then(|| StyledPreview::new(format!("transform-{session}-styled")));
        preview.follow = selected.map(|ids| Follow { revision, hidden: self.hidden, selected: Some(ids) });
        app.transform_preview = Some(preview);
    }
}

type PreviewResult = Result<Prepared, String>;

enum PreviewWork {
    Inline(Option<Box<dyn FnOnce() -> PreviewResult>>),
    #[cfg(not(target_arch = "wasm32"))]
    Worker(std::sync::mpsc::Receiver<PreviewResult>),
}

pub(super) struct PendingPreview {
    work: PreviewWork,
    frame: u64,
    revision: u64,
    // Dropping this session cancels its worker at the next preparation boundary.
    _alive: Arc<()>,
}

fn open_preview(
    app: &mut PhotocraftApp,
    ctx: &egui::Context,
    entry: Entry,
    transform: FreeTransform,
    doc: Arc<Document>,
    prepare: impl FnOnce(&dyn Fn() -> bool) -> PreviewResult + Send + 'static,
) -> Result<(), String> {
    let revision = app.session.active().ok_or("no document")?.revision;
    let selected = if transform.target.is_none() || crate::frame_tool::frame_transform(&transform) { selected_now(app) } else { None };
    let session = transform.id;
    if entry == Entry::Command {
        prepare(&|| false)?.install(app, session, revision, selected);
    } else {
        let alive = Arc::new(());
        let token = Arc::downgrade(&alive);
        let compute = move || prepare(&|| token.strong_count() == 0);
        #[cfg(not(target_arch = "wasm32"))]
        let work = if !app.session.cooperative_jobs() {
            let (tx, rx) = std::sync::mpsc::sync_channel(1);
            let repaint = ctx.clone();
            std::thread::Builder::new()
                .name("transform-preview".into())
                .spawn(move || {
                    let _ = tx.send(compute());
                    repaint.request_repaint();
                })
                .map_err(|e| e.to_string())?;
            PreviewWork::Worker(rx)
        } else {
            PreviewWork::Inline(Some(Box::new(compute)))
        };
        #[cfg(target_arch = "wasm32")]
        let work = PreviewWork::Inline(Some(Box::new(compute)));
        let textures = PreviewTextures::new(
            &mut app.texture_serials,
            format!("transform-{session}-pending"),
            PreviewPixels::new(egui::ColorImage::new([1, 1], vec![Color32::TRANSPARENT]), [1.0, 1.0]),
        );
        let mut preview = OpenPreview::new(session, doc, textures, app.ui.tool);
        preview.pending = Some(PendingPreview { work, frame: ctx.cumulative_frame_nr(), revision, _alive: alive });
        preview.follow = selected.map(|ids| Follow { revision, hidden: Vec::new(), selected: Some(ids) });
        app.transform_preview = Some(preview);
        ctx.request_repaint();
    }
    app.ui.transform = Some(transform);
    Ok(())
}

pub(crate) fn poll_preview(app: &mut PhotocraftApp) {
    finish_preview(app, false);
}

/// Publish the prepared snapshot and its moving pixels together. An explicit switch to Warp
/// needs the original texels before it can replace them with their unwarped version.
fn finish_preview(app: &mut PhotocraftApp, wait: bool) {
    if app.transform_preview.as_ref().is_none_or(|pv| pv.ready()) {
        return;
    }
    let frame = app.ctx().cumulative_frame_nr();
    let Some(pv) = app.transform_preview.as_mut() else { return };
    let Some(pending) = pv.pending.as_mut() else { return };
    if !wait && pending.frame == frame {
        return;
    }
    pending.frame = frame;
    let result = match &mut pending.work {
        #[cfg(not(target_arch = "wasm32"))]
        PreviewWork::Worker(rx) if wait => rx.recv().unwrap_or_else(|_| Err("Free Transform preview stopped".into())),
        #[cfg(not(target_arch = "wasm32"))]
        PreviewWork::Worker(rx) => match rx.try_recv() {
            Ok(result) => result,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Err("Free Transform preview stopped".into()),
        },
        PreviewWork::Inline(work) => {
            let Some(build) = work.take() else { return };
            build()
        }
    };
    let (revision, session) = (pending.revision, pv.session);
    let selected = pv.follow.as_mut().and_then(|f| f.selected.take());
    match result {
        Ok(prepared) => prepared.install(app, session, revision, selected),
        Err(error) => {
            if let Some(pv) = app.transform_preview.as_mut() {
                pv.pending = None;
            }
            cancel(app);
            crate::notices::error(app, error);
        }
    }
}

fn texture_limit(app: &PhotocraftApp, ctx: &egui::Context) -> usize {
    ctx.input(|i| i.max_texture_side).max(app.gpu.as_ref().map_or(1, |g| g.max_texture_side()))
}

fn prepare_layer(
    doc: &Arc<Document>,
    id: LayerId,
    b: photocraft_geom::Rect,
    max_side: usize,
    frame_only: bool,
    plan: AbovePlan,
    canceled: &dyn Fn() -> bool,
) -> Result<Prepared, String> {
    let layer = doc.layer(id).ok_or("no layer")?;
    // Preview document: the moving pixels removed (layer hidden, or the selection lifted out).
    let mut pd = (**doc).clone();
    let mut lifted = None;
    // Type, shapes and smart objects move whole, selection or not (#2630): only pixels are lifted.
    if let Some(sel) = doc.selection.clone().filter(|_| !photocraft_engine::transform_cmds::moves_whole(layer) && layer.surface().is_some()) {
        if let Some(surf) = pd.layer_mut(id).and_then(|l| l.surface_mut()) {
            let (l, rest) = photocraft_engine::transform_cmds::split_selected(surf, &sel).map_err(|e| e.to_string())?;
            *surf = rest;
            lifted = Some(l);
        }
    } else if let Some(l) = pd.layer_mut(id) {
        l.visible = false;
    }
    plan.hide_in(&mut pd.layers);
    // What the preview document changes: the moving layer and the covering layers it leaves
    // out, so the canvas redraws only there (`transform_tool::damage`), not the whole document.
    let canvas = doc.bounds();
    let area = std::iter::once(id)
        .chain(plan.ids.iter().copied())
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
    let styled = whole && photocraft_compose::effects::has_effects(layer);
    let above = plan.image(max_side);
    if canceled() {
        return Err("Free Transform preview canceled".into());
    }
    let (image, uv) = preview_image(doc, id, lifted.as_ref(), b, max_side, styled);
    Ok(Prepared {
        doc: if frame_only { doc.clone() } else { Arc::new(pd) },
        pixels: PreviewPixels::new(image, uv),
        above: (!frame_only).then(|| Above::from_plan(max_side, plan, above)),
        hidden: (whole && !frame_only).then_some(id).into_iter().collect(),
        area,
        styled: styled && !frame_only,
        opacity: layer.opacity * layer.fill_opacity,
        several: None,
    })
}

/// The preparing job of a large layer's box ended: open the box, or drop it (canceled, failed).
/// `true` when the event was that job's.
pub(crate) fn on_prepared(app: &mut PhotocraftApp, e: &photocraft_engine::jobs::JobEvent) -> bool {
    if app.transform_preparing.as_ref().is_none_or(|p| p.job != e.id) {
        return false;
    }
    let Some(p) = app.transform_preparing.take() else { return true };
    let (made, (document, layer)) = (p.made, p.layer);
    let prepared = if matches!(e.outcome, photocraft_engine::jobs::JobOutcome::Done(_)) { p.out.lock().ok().and_then(|mut o| o.take()) } else { None };
    let opened = match prepared.map(|prepared| (p.finish)(app, prepared)) {
        Some(Ok(())) => true,
        Some(Err(err)) => {
            crate::notices::error(app, err);
            false
        }
        None => false,
    };
    // As `mark_made` would have done at once, had the box opened inline.
    if let Some(made) = made {
        if opened && let Some(t) = app.ui.transform.as_mut() {
            t.made = Some(made);
        } else {
            take_back_made(app, document, layer);
        }
    }
    true
}

/// Mark the box `begin` opened, or the one it is still preparing, as made for `made`.
fn mark_made(app: &mut PhotocraftApp, made: MadeLayer) {
    if let Some(t) = app.ui.transform.as_mut() {
        t.made = Some(made);
    } else if let Some(p) = app.transform_preparing.as_mut() {
        p.made = Some(made);
    }
}

/// Free Transform of the selected layers `ids` together (#6501): the box frames them all, and the
/// preview moves their composite, drawn over the layers they cover. `active` stays the session's
/// `layer`, so picking another layer still applies the box. The selected pixels of each pixel
/// layer move when there is a selection; type, shapes, smart objects and groups move whole.
fn begin_several(app: &mut PhotocraftApp, ctx: &egui::Context, doc: Arc<Document>, active: LayerId, ids: Vec<LayerId>, entry: Entry) -> Result<(), String> {
    use photocraft_engine::transform_cmds as tc;
    // The Background among them refuses the same way, rather than being left out (#11101).
    if tc::background_among(&doc, &ids).is_some() || ids.iter().any(|id| tc::locked_for_transform(&doc, *id)) {
        crate::dialogs::alerts::alert(app, tl!(LOCKED));
        return Err(LOCKED.into());
    }
    let b = tc::transform_frame_of(&doc, &ids);
    let top = *ids.last().ok_or("no layer")?;
    if b.is_empty() {
        return Err("Could not transform: the layers are empty".into());
    }
    crate::type_tool::commit(app);
    let rect = [b.x0 as f64, b.y0 as f64, b.x1 as f64, b.y1 as f64];
    let session = app.ui.alloc_id();
    let typed = ids.iter().any(|id| doc.layer(*id).is_some_and(|l| matches!(l.content, LayerContent::Text(_))));
    // One box over several layers doesn't warp (#6501).
    let transform = FreeTransform {
        session: open_session(app, rect, type_allow(typed), false),
        id: session,
        layer: active.0,
        layers: ids.iter().map(|id| id.0).collect(),
        selection: false,
        target: None,
        path: None,
        made: None,
        content_aware: None,
        free_transform_warp: false,
    };
    let max_side = texture_limit(app, ctx);
    let source = doc.clone();
    open_preview(app, ctx, entry, transform, doc, move |canceled| {
        let doc = source;
        // `under`: the canvas under the box, without the moving pixels. `moving`: those pixels alone.
        let mut under = (*doc).clone();
        let mut lifted = Vec::new();
        let mut hidden = Vec::new();
        for &id in &ids {
            if canceled() {
                return Err("Free Transform preview canceled".into());
            }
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

        if canceled() {
            return Err("Free Transform preview canceled".into());
        }
        let above = Above::new(&doc, top, max_side);
        above.hide_in(&mut under.layers);
        // Opacity, fill, masks and styles are in the composite already.
        let mut several = Several {
            name: format!("transform-{session}"),
            max_side,
            moving: Several::shown(&doc, &ids, &lifted),
            lifted,
            ids: ids.clone(),
            frame: b,
            rect: b,
        };
        if canceled() {
            return Err("Free Transform preview canceled".into());
        }
        let pixels = several.pixels();
        Ok(Prepared { doc: Arc::new(under), pixels, above: Some(above), hidden, area: None, styled: false, opacity: 1.0, several: Some(several) })
    })
}

/// The moving texture's texel at document point `p` as the box opened (full resolution), and
/// where the texture's corners are drawn now: what a test of a box over several layers sees.
#[cfg(test)]
pub(crate) fn moving_texel(app: &PhotocraftApp, p: [i32; 2]) -> (Option<Color32>, [[f64; 2]; 4]) {
    let (Some(t), Some(pv)) = (&app.ui.transform, &app.transform_preview) else { return (None, [[0.0; 2]; 4]) };
    let a = t.rect_array();
    let r = pv.several.as_ref().map_or(photocraft_geom::Rect::new(a[0] as i32, a[1] as i32, a[2] as i32, a[3] as i32), |sv| sv.rect);
    let texel = pv.textures.level_image(0).and_then(|(image, _)| {
        let (x, y) = (usize::try_from(p[0] - r.x0).ok()?, usize::try_from(p[1] - r.y0).ok()?);
        (x < image.size[0] && y < image.size[1]).then(|| image.pixels[y * image.size[0] + x])
    });
    (texel, texture_quad(t, pv).map(|p| [p.x, p.y]))
}

/// The Layers panel's selection, sorted, as a layer's box records it when it opens (#11101).
pub(super) fn selected_now(app: &PhotocraftApp) -> Option<Vec<LayerId>> {
    let mut ids = app.session.active()?.selected_layers().to_vec();
    ids.sort_unstable();
    Some(ids)
}

/// The layers the box moves: every layer of a several-layer session (#6501), else its one layer.
pub(crate) fn moving_layers(t: &FreeTransform) -> Vec<LayerId> {
    if t.layers.is_empty() { vec![LayerId(t.layer)] } else { t.layers.iter().copied().map(LayerId).collect() }
}

/// Is any of the layers the box moves of this kind?
pub(super) fn moves_kind(app: &PhotocraftApp, t: &FreeTransform, kind: fn(&LayerContent) -> bool) -> bool {
    app.session.active().is_some_and(|st| moving_layers(t).iter().any(|id| st.doc.layer(*id).is_some_and(|l| kind(&l.content))))
}

/// Does the box move a group as one layer (not its mask, a path or a selection outline)?
pub(super) fn moves_group(app: &PhotocraftApp, t: &FreeTransform) -> bool {
    t.layers.is_empty() && !t.selection && t.target.is_none() && t.path.is_none() && moves_kind(app, t, |c| matches!(c, LayerContent::Group(_)))
}

/// Why Warp refuses with several layers selected.
pub const WARP_ONE_LAYER: &str = "Warp works on one layer at a time: select a single layer";

/// Why Warp refuses on a group (#16731).
pub const WARP_GROUP: &str = "Warp doesn't work on a group";

/// Why the open box can't warp: several layers (#6501) or a group (#16731).
fn warp_refusal(app: &PhotocraftApp) -> Option<&'static str> {
    let t = app.ui.transform.as_ref()?;
    if !t.layers.is_empty() { Some(WARP_ONE_LAYER) } else { moves_group(app, t).then_some(WARP_GROUP) }
}

/// Would [`begin`] box the active group as one layer? Asked before it runs: a large layer's box
/// opens only when its preparing job lands, too late for [`warp_refusal`].
fn opens_group_box(app: &PhotocraftApp) -> bool {
    if crate::vector_ui::free_transform_path(app).is_some() {
        return false;
    }
    let target = crate::canvas::paint_target(app);
    let Some(st) = app.session.active() else { return false };
    let Some(id) = st.active_layer else { return false };
    let targets = photocraft_engine::transform_cmds::box_targets(&st.doc, &photocraft_engine::transform_cmds::selection_targets(st));
    targets == [id]
        && photocraft_engine::transform_cmds::lone_target(&st.doc, Some(id), &json!({ "target": target })).is_ok_and(|t| t.is_none())
        && st.doc.layer(id).is_some_and(|l| matches!(l.content, LayerContent::Group(_)))
}

/// Free Transform on a copy (⌥⌘T, no menu item): duplicates the active layer (with a selection,
/// its selected pixels, as Layer via Copy) and transforms the copy (#352).
pub fn begin_copy(app: &mut PhotocraftApp, ctx: &egui::Context) -> Result<(), String> {
    let selection = app.session.active().is_some_and(|d| d.doc.selection.is_some());
    // A linked layer without a selection: the reference application makes no copy and frames the
    // whole link group, as Free Transform does (measured, #11217). Unlinked layers get the copy,
    // and so does a targeted mask (a lone target).
    let target = crate::canvas::paint_target(app);
    let linked = !selection
        && app.session.active().is_some_and(|st| {
            let lone = photocraft_engine::transform_cmds::lone_target(&st.doc, st.active_layer, &json!({ "target": target }));
            let targets = photocraft_engine::transform_cmds::selection_targets(st);
            matches!(lone, Ok(None)) && photocraft_engine::transform_cmds::box_targets(&st.doc, &targets) != targets
        });
    if linked {
        return begin(app, ctx);
    }
    let params = if selection { json!({}) } else { json!({"inPlace": true}) };
    app.run(if selection { "layer.new.layerViaCopy" } else { "layer.duplicate" }, params)?;
    let made = app.session.active().and_then(|st| st.active_layer.map(|layer| (st.doc.id, layer)));
    if let Err(e) = begin(app, ctx) {
        if let Some((document, layer)) = made {
            take_back_made(app, document, layer);
        }
        return Err(e);
    }
    mark_made(app, MadeLayer::Copy);
    Ok(())
}

/// Free Transform on the layer a file dropped on the canvas just placed, like the reference app's
/// Place: Esc takes the place back, ↩ makes the place and the transform one Place Embedded step.
/// With Preferences ▸ General ▸ Skip Transform when Placing on, the place stands as it is.
pub fn begin_placed(app: &mut PhotocraftApp, ctx: &egui::Context) -> Result<(), String> {
    if app.session.prefs().general.skip_transform_when_placing {
        return Ok(());
    }
    begin(app, ctx)?;
    mark_made(app, MadeLayer::Place);
    Ok(())
}

/// Edit › Content-Aware Scale (#3096): a scale-only box over `region` of the active pixel layer
/// (the selection's bounds, else the layer's content), cleared under the box as the command
/// clears it. OK runs `edit.contentAwareScale` (cas_transform.rs) instead of `edit.transform`.
pub(crate) fn begin_content_aware(
    app: &mut PhotocraftApp,
    ctx: &egui::Context,
    region: photocraft_geom::Rect,
    live: crate::cas_transform::Live,
) -> Result<(), String> {
    let st = app.session.active().ok_or("no document")?;
    let (doc, revision) = (st.doc.clone(), st.revision);
    let id = st.active_layer.ok_or("no active layer")?;
    let layer = doc.layer(id).ok_or("no layer")?;
    let surf = layer.surface().ok_or("Content-Aware Scale needs a pixel layer")?;
    if region.is_empty() {
        return Err("Could not scale: the layer is empty".into());
    }
    crate::type_tool::commit(app);
    let rect = [region.x0 as f64, region.y0 as f64, region.x1 as f64, region.y1 as f64];
    let session = app.ui.alloc_id();
    // The command vacates the area before writing the result, as Delete does: transparent, or on
    // the Background the background colour (a layer without transparency otherwise keeps it).
    let background = doc.is_background(id).then_some(app.session.tools.background);
    let mut pd = (*doc).clone();
    if let Some(s) = pd.layer_mut(id).and_then(|l| l.surface_mut()).filter(|s| background.is_some() || s.format().alpha) {
        let fmt = s.format();
        let mut fill = vec![0.0; fmt.channels()];
        if let Some([r, g, b, _]) = background {
            let mut enc = [0.0f32; 8];
            let n = photocraft_raster::from_rgba_into(&fmt, [r, g, b, 1.0], &mut enc);
            if let (Some(dst), Some(src)) = (fill.get_mut(..n), enc.get(..n)) {
                dst.copy_from_slice(src);
            }
        }
        s.fill_rect(region, &fill);
        s.prune();
    }
    let max_side = ctx.input(|i| i.max_texture_side).max(app.gpu.as_ref().map_or(1, |g| g.max_texture_side()));
    let above = Above::new(&doc, id, max_side);
    above.hide_in(&mut pd.layers);
    let textures = PreviewTextures::new(&mut app.texture_serials, format!("transform-{session}"), super::preview::read_surface(surf, region, max_side));
    app.transform_preview = Some(OpenPreview {
        opacity: layer.opacity * layer.fill_opacity,
        above: Some(above),
        follow: Some(Follow { revision, hidden: Vec::new(), selected: None }),
        content_aware: Some(live),
        ..OpenPreview::new(session, Arc::new(pd), textures, app.ui.tool)
    });
    // Content-Aware Scale only scales: no rotating, skewing, distorting or warping.
    app.ui.transform = Some(FreeTransform {
        session: open_session(app, rect, BoxAllow::new(false, false, false), false),
        id: session,
        layer: id.0,
        layers: Vec::new(),
        selection: false,
        target: None,
        path: None,
        made: None,
        content_aware: Some(Default::default()),
        free_transform_warp: false,
    });
    Ok(())
}

/// Undoes the layer a cancelled or failed session made (⌥⌘T's copy, a placed file), leaving
/// nothing to redo.
pub(super) fn take_back_made(app: &mut PhotocraftApp, document: DocId, layer: LayerId) {
    // Tabs can move or close while transforming. Only undo the creation in its own document,
    // and only while it is still the latest step (it may already have been undone).
    let Some(index) = app.session.documents().iter().position(|st| {
        st.doc.id == document
            && st.doc.layer(layer).is_some()
            && st
                .history
                .recorded_before()
                .or_else(|| st.history.past_len().checked_sub(1).and_then(|i| st.history.state(i)))
                .is_some_and(|before| before.layer(layer).is_none())
    }) else {
        return;
    };
    let active = app.session.active_index();
    app.session.set_active(index);
    // Exactly, also in non-linear history (where an undo would land on a later state).
    app.session.rollback();
    if let Some(active) = active {
        app.session.set_active(active);
    }
    app.sync_views();
}

/// After the transform: the step that made the layer and the transform become one history step,
/// the transform's for a copy and Place Embedded for a placed file.
pub(super) fn fold_made(app: &mut PhotocraftApp, document: DocId, layer: LayerId, made: MadeLayer) {
    // A background commit lands in its own document, which need not be the active one by then.
    let Some(index) = app.session.documents().iter().position(|st| st.doc.id == document) else { return };
    let active = app.session.active_index();
    app.session.set_active(index);
    // Only when the step before the transform made the layer: a step taken while the box was
    // open (New Layer, which also ends the box, #5667) stays its own, as does the made layer's.
    if let Some(st) = app.session.active_mut()
        && st.history.past_len().checked_sub(2).and_then(|i| st.history.state(i)).is_some_and(|before| before.layer(layer).is_none())
    {
        st.history.purge_last();
        if made == MadeLayer::Place {
            st.history.set_current_label(photocraft_engine::file_cmds::PLACE_EMBEDDED);
        }
    }
    if let Some(active) = active {
        app.session.set_active(active);
    }
}

/// Free Transform of a targeted unlinked layer mask, alpha channel or Quick Mask by itself: the
/// box frames its content (or the selection) and previews the moving values in grey over the
/// document with them vacated.
fn begin_lone(
    app: &mut PhotocraftApp,
    ctx: &egui::Context,
    doc: Arc<Document>,
    surf: photocraft_raster::Surface,
    target: serde_json::Value,
    entry: Entry,
) -> Result<(), String> {
    use photocraft_engine::transform_cmds as tc;
    let b = tc::target_frame(&doc, &surf);
    if b.is_empty() {
        return Err("Could not transform: nothing is selected".into());
    }
    crate::type_tool::commit(app);
    let layer = app.session.active().and_then(|st| st.active_layer).map_or(0, |l| l.0);
    let rect = [b.x0 as f64, b.y0 as f64, b.x1 as f64, b.y1 as f64];
    let session = app.ui.alloc_id();
    // A lone mask or channel keeps the box: it does not warp.
    let transform = FreeTransform {
        session: open_session(app, rect, BoxAllow::default(), false),
        id: session,
        layer,
        layers: Vec::new(),
        selection: false,
        target: Some(target.clone()),
        path: None,
        made: None,
        content_aware: None,
        free_transform_warp: false,
    };
    let max_side = texture_limit(app, ctx);
    let source = doc.clone();
    open_preview(app, ctx, entry, transform, doc, move |_| {
        let doc = source;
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
        let (lifted, rest) = tc::split_gray_selected(&surf, sel).map_err(|e| e.to_string())?.ok_or("this channel can't be transformed")?;
        let mut pd = (*doc).clone();
        let tp = json!({ "target": target });
        if let Ok(Some(s)) = tc::lone_target_mut(&mut pd, Some(LayerId(layer)), &tp) {
            *s = rest;
        }
        Ok(Prepared {
            doc: Arc::new(pd),
            pixels: super::preview::read_surface(&lifted, b, max_side),
            above: None,
            hidden: Vec::new(),
            area: None,
            styled: false,
            opacity: 0.6,
            several: None,
        })
    })
}

/// Edit › Free Transform Path: the box frames the path's anchors and handles and draws the
/// path through it; OK commits one `path.transform` step.
///
/// Free Transform Points (#13209): the params can name anchors, in which case the box frames those
/// anchors and OK transforms only them.
fn begin_path(app: &mut PhotocraftApp, params: serde_json::Value, path: photocraft_doc::vector::Path) -> Result<(), String> {
    let (x0, y0, x1, y1) =
        crate::vector_ui::free_transform_point_bounds(&params, &path).or_else(|| path.control_bounds()).ok_or("the path has no points to transform")?;
    let st = app.session.active().ok_or("no document")?;
    let doc = st.doc.clone();
    let layer = st.active_layer.or_else(|| doc.layers.first().map(|l| l.id)).ok_or("no layer")?;
    crate::type_tool::commit(app);
    // A straight horizontal or vertical path still gets a box to turn.
    let rect = [x0, y0, x1.max(x0 + 1.0), y1.max(y0 + 1.0)];
    let session = app.ui.alloc_id();
    let textures = PreviewTextures::new(
        &mut app.texture_serials,
        format!("transform-{session}"),
        PreviewPixels::new(egui::ColorImage::new([1, 1], vec![Color32::TRANSPARENT]), [1.0, 1.0]),
    );
    app.transform_preview = Some(OpenPreview {
        path: Some(path),
        path_points: crate::vector_ui::free_transform_point_anchors(&params),
        ..OpenPreview::new(session, doc, textures, app.ui.tool)
    });
    app.ui.transform = Some(FreeTransform {
        session: open_session(app, rect, BoxAllow::default(), true),
        id: session,
        layer: layer.0,
        layers: Vec::new(),
        selection: false,
        target: None,
        path: Some(params),
        made: None,
        content_aware: None,
        free_transform_warp: false,
    });
    Ok(())
}

/// The affine map taking `rect`'s corners to `quad`'s; `None` when the box was distorted out of a
/// parallelogram (Distort, Perspective): the path then goes as a `quad`.
pub(super) fn rect_to_quad_affine(r: [f64; 4], q: [[f64; 2]; 4]) -> Option<photocraft_geom::Affine> {
    let (w, h) = (r[2] - r[0], r[3] - r[1]);
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let tol = 1e-3 * (1.0 + w.max(h));
    if (q[0][0] + q[2][0] - q[1][0] - q[3][0]).abs() > tol || (q[0][1] + q[2][1] - q[1][1] - q[3][1]).abs() > tol {
        return None;
    }
    let (a, b) = ((q[1][0] - q[0][0]) / w, (q[1][1] - q[0][1]) / w);
    let (c, d) = ((q[3][0] - q[0][0]) / h, (q[3][1] - q[0][1]) / h);
    let m = [a, b, c, d, q[0][0] - a * r[0] - c * r[1], q[0][1] - b * r[0] - d * r[1]];
    m.iter().all(|v| v.is_finite()).then_some(photocraft_geom::Affine { m })
}

/// Start Select › Transform Selection: the same box over the selection's bounds, previewing the
/// selection mask (the marching ants are hidden meanwhile); commits `select.transformSelection`.
pub fn begin_selection(app: &mut PhotocraftApp, _ctx: &egui::Context) -> Result<(), String> {
    let st = app.session.active().ok_or("no document")?;
    let doc = st.doc.clone();
    let sel = doc.selection.clone().ok_or("no selection")?;
    let b = sel.content_bounds();
    if b.is_empty() {
        return Err("no selection".into());
    }
    let layer = st.active_layer.or_else(|| doc.layers.first().map(|l| l.id)).ok_or("no layer")?;
    crate::type_tool::commit(app);
    let rect = [b.x0 as f64, b.y0 as f64, b.x1 as f64, b.y1 as f64];
    let session = app.ui.alloc_id();
    let (w, h) = (b.width() as usize, b.height() as usize);
    let k = w.max(h).div_ceil(2048).max(1);
    let (tw, th) = (w.div_ceil(k), h.div_ceil(k));
    let mut px = vec![Color32::TRANSPARENT; tw * th];
    for ty in 0..th {
        for tx in 0..tw {
            let m = sel.sample_channel(b.x0 + (tx * k) as i32, b.y0 + (ty * k) as i32, 0).clamp(0.0, 1.0);
            px[ty * tw + tx] = Color32::from_rgba_unmultiplied(120, 170, 255, (m * 110.0) as u8);
        }
    }
    let uv = [w as f32 / (tw * k) as f32, h as f32 / (th * k) as f32];
    let textures = PreviewTextures::new(&mut app.texture_serials, format!("transform-{session}"), PreviewPixels::new(egui::ColorImage::new([tw, th], px), uv));
    let mut pd = (*doc).clone();
    pd.selection = None;
    app.transform_preview = Some(OpenPreview::new(session, Arc::new(pd), textures, app.ui.tool));
    app.ui.transform = Some(FreeTransform {
        session: open_session(app, rect, BoxAllow::default(), true),
        id: session,
        layer: layer.0,
        layers: Vec::new(),
        selection: true,
        target: None,
        path: None,
        made: None,
        content_aware: None,
        free_transform_warp: false,
    });
    Ok(())
}

/// Reports `warp` to the open session: it enters the Warp phase as one undo step with the box. The session reads
/// `now` only for a box nudge, so the app's latest frame time is the one clock.
fn report_warp(app: &mut PhotocraftApp, warp: Warp, on_type: bool, stored: bool) {
    let now = app.nudge_bundle.now;
    if let Some(t) = app.ui.transform.as_mut() {
        let warp = SessionWarp::new(warp, on_type);
        t.session.apply(TransformEdit::Warp(if stored { warp.stored() } else { warp }), now);
    }
}

/// Start (or switch an active Free Transform into) Warp mode.
pub fn begin_warp(app: &mut PhotocraftApp, ctx: &egui::Context) -> Result<(), String> {
    if app.ui.transform.as_ref().is_some_and(|t| t.content_aware.is_some()) {
        return Err(CAS_ONLY_SCALES.into());
    }
    if let Some(why) = warp_refusal(app) {
        return Err(why.into());
    }
    if app.ui.transform.is_none() {
        if opens_group_box(app) {
            return Err(WARP_GROUP.into());
        }
        begin(app, ctx)?;
        if let Some(why) = warp_refusal(app) {
            cancel(app);
            return Err(why.into());
        }
    }
    enter_warp(app, ctx);
    // Edit › Transform › Warp commits as "Warp", also when it switches an open box into Warp mode.
    if let Some(t) = app.ui.transform.as_mut() {
        t.free_transform_warp = false;
    }
    Ok(())
}

/// Switch to Warp mode: a smart object's existing warp (when the box is untouched), else a
/// custom mesh following the current box (so a transform made first carries over). Editable type
/// gets its own Warp Text style instead ([`enter_type_warp`]). This answers
/// `TransformRequest::NeedWarp` of the session's `WarpRequested`.
pub fn enter_warp(app: &mut PhotocraftApp, ctx: &egui::Context) {
    finish_preview(app, true);
    let Some(t) = app.ui.transform.as_ref() else { return };
    // Warp moves layers and paths (#3027): a lone mask or channel keeps the box, and so do
    // several layers (#6501) and Content-Aware Scale; their content allows no warp.
    if !t.session.allows().warp || t.session.warp().is_some() {
        return;
    }
    let (layer, untouched) = (t.layer, t.session.is_untouched() && !t.selection && t.path.is_none());
    if warps_type(app) {
        return enter_type_warp(app, ctx);
    }
    let existing = app.session.active().and_then(|d| d.doc.layer(LayerId(layer)).and_then(photocraft_engine::warp_cmds::smart_warp_doc_space));
    // Back into Warp mode after leaving it: the texels it showed are kept.
    if untouched
        && let Some(w) = &existing
        && app.transform_preview.as_ref().is_some_and(|pv| pv.other_texels.is_some())
    {
        if let Some(pv) = app.transform_preview.as_mut() {
            swap_mode_texels(pv);
        }
        report_warp(app, w.clone(), false, true);
        return;
    }
    // The stored warp is edited only when the source can be previewed without it: the texels
    // the box opened with have the warp in them, and the mesh would warp them again.
    if untouched
        && let Some(w) = existing
        && preview_without_smart_warp(app, ctx, w.bounds)
    {
        report_warp(app, w, false, true);
        return;
    }
    let Some(t) = app.ui.transform.as_ref() else { return };
    let (rect, quad) = (t.rect_array(), t.quad_array());
    let h = Homography::rect_to_quad(rect, quad).unwrap_or(Homography::IDENTITY);
    let mesh = BezierMesh::identity(rect, 1, 1).map_points(|p| {
        let (x, y) = h.apply(p[0], p[1]);
        [x, y]
    });
    report_warp(app, Warp::custom(mesh, rect), false, false);
    // The warp toggle of an untouched Free Transform box: the commit is a Free Transform step
    // (#17579). Edit › Transform › Warp clears it again ([`begin_warp`]).
    if let Some(t) = app.ui.transform.as_mut() {
        t.free_transform_warp = untouched;
    }
}

/// Whether the active layer is warped: a Warp box is open on it, or it is a smart object with a
/// stored warp, which Edit › Transform › Warp then opens for editing (its menu item is checked).
pub fn warps_active_layer(app: &PhotocraftApp) -> bool {
    if app.ui.transform.as_ref().is_some_and(|t| t.session.warp().is_some()) {
        return true;
    }
    let Some(st) = app.session.active() else { return false };
    st.active_layer
        .and_then(|id| st.doc.layer(id))
        .is_some_and(|l| matches!(&l.content, LayerContent::Smart(sm) if sm.warp.as_ref().is_some_and(|w| !w.is_identity())))
}

/// The preview texels for editing a smart object's stored warp: its source placed without the
/// warp, over the warp box `r`, so the box's mesh warps it once. The texels read when the box
/// opened are the layer's render, which already has the warp: warping that again drew the
/// picture well inside the grid (#9798). Those texels are kept as the other mode's
/// ([`OtherTexels`]), for leaving Warp mode. False when the source can't be re-rendered (a
/// missing linked file): the texels keep the warp, so the caller must not adopt it.
fn preview_without_smart_warp(app: &mut PhotocraftApp, ctx: &egui::Context, r: [f64; 4]) -> bool {
    let (Some(t), Some(st)) = (app.ui.transform.as_ref(), app.session.active()) else { return false };
    let (id, session) = (LayerId(t.layer), t.id);
    let doc = st.doc.clone();
    let Some(LayerContent::Smart(sm)) = doc.layer(id).map(|l| &l.content) else { return false };
    let mut flat = sm.clone();
    flat.warp = None;
    let Ok(Some(surface)) = photocraft_engine::smart_cmds::render(&doc, &flat) else { return false };
    flat.cache = Some(surface);
    let mut plain = (*doc).clone();
    if let Some(l) = plain.layer_mut(id) {
        l.content = LayerContent::Smart(flat);
    }
    let b = photocraft_geom::Rect::new(r[0].round() as i32, r[1].round() as i32, r[2].round() as i32, r[3].round() as i32);
    if b.is_empty() {
        return false;
    }
    let max_side = ctx.input(|i| i.max_texture_side).max(app.gpu.as_ref().map_or(1, |g| g.max_texture_side()));
    let Some(pv) = app.transform_preview.as_mut() else { return false };
    let (image, uv) = preview_image(&plain, id, None, b, max_side, pv.styled.is_some());
    let unwarped = PreviewTextures::new(&mut app.texture_serials, format!("transform-{session}-unwarped"), PreviewPixels::new(image, uv));
    pv.other_texels = Some(OtherTexels { texture: std::mem::replace(&mut pv.textures, unwarped) });
    true
}

/// The open transform moves an editable type layer as a whole (not a lone mask, channel, path or
/// the selection). Its Warp is Warp Text: only the styles, and the type stays editable (#3004).
pub fn warps_type(app: &PhotocraftApp) -> bool {
    let Some(t) = &app.ui.transform else { return false };
    if t.selection || t.target.is_some() || t.path.is_some() {
        return false;
    }
    app.session.active().and_then(|st| st.doc.layer(LayerId(t.layer))).is_some_and(|l| matches!(l.content, LayerContent::Text(_)))
}

/// Warp on editable type, as in Photoshop: no rasterizing, no mesh to drag, just the warp styles
/// of the options bar (Warp Text's). A box scaled or rotated first is applied first (that keeps
/// type editable). The preview shows the type without its current Warp Text, under that style.
fn enter_type_warp(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if app.ui.transform.as_ref().is_some_and(|t| !t.session.is_untouched()) {
        commit(app);
        if app.ui.transform.is_some() {
            return; // refused: the box stays as it was
        }
        if let Err(e) = begin(app, ctx) {
            app.ui.status = e;
            return;
        }
    }
    let (Some(t), Some(st)) = (app.ui.transform.as_ref(), app.session.active()) else { return };
    let (id, session) = (LayerId(t.layer), t.id);
    let doc = st.doc.clone();
    let Some(LayerContent::Text(text)) = doc.layer(id).map(|l| &l.content) else { return };
    let current = text.warp.clone();
    let mut plain = (*doc).clone();
    if let Some(LayerContent::Text(tt)) = plain.layer_mut(id).map(|l| &mut l.content)
        && current.is_some()
    {
        tt.warp = None;
        photocraft_engine::type_cmds::refresh(&doc, tt);
    }
    let Some(b) = plain.layer(id).map(|l| photocraft_engine::transform_cmds::transform_bounds(&plain, l)).filter(|b| !b.is_empty()) else { return };
    let rect = [b.x0 as f64, b.y0 as f64, b.x1 as f64, b.y1 as f64];
    if current.is_some()
        && let Some(pv) = app.transform_preview.as_mut()
    {
        let max_side = ctx.input(|i| i.max_texture_side).max(app.gpu.as_ref().map_or(1, |g| g.max_texture_side()));
        // Read as the session's texels were: without the style when the box draws it itself.
        let (image, uv) = preview_image(&plain, id, None, b, max_side, pv.styled.is_some());
        pv.textures = PreviewTextures::new(&mut app.texture_serials, format!("transform-{session}"), PreviewPixels::new(image, uv));
    }
    // Unwarped type opens as Arc at Bend 0, H 0, V 0, as the reference does (#12499).
    let unwarped = Warp { style: WarpStyle::Arc, ..Warp::none(rect) };
    let warp = current.as_ref().and_then(|w| WarpStyle::parse(&w.style).filter(|s| s.is_preset()).map(|s| (w, s))).map_or(unwarped, |(w, style)| Warp {
        style,
        bend: f64::from(w.value),
        h_distort: f64::from(w.horizontal_distortion),
        v_distort: f64::from(w.vertical_distortion),
        vertical: !w.horizontal,
        ..Warp::none(rect)
    });
    // PLAN: the session's frame stays the box's; the warp's bounds carry the frame without the old Warp Text, and
    // the preview and the commit read `warp.bounds`.
    report_warp(app, warp, true, false);
}

/// Leave Warp mode (back to the box; warp edits are dropped, like Photoshop's mode toggle on an
/// untouched warp).
pub fn leave_warp(app: &mut PhotocraftApp) {
    let now = app.nudge_bundle.now;
    if let Some(t) = app.ui.transform.as_mut()
        && t.session.warp().is_some()
    {
        t.session.apply(TransformEdit::LeaveWarp, now);
        // A stored warp's edit showed the source without it: the box shows the render with it.
        if let Some(pv) = app.transform_preview.as_mut() {
            swap_mode_texels(pv);
        }
    }
    if let Some(pv) = app.transform_preview.as_mut() {
        pv.split = None;
    }
}

#[cfg(test)]
#[path = "warp_smart_style_tests.rs"]
mod warp_smart_style_tests;

//! The live preview of a lone layer mask (#9650, #27065): while its box is open the canvas shows the
//! document with the mask where the box puts it, so the layer (its pixels, adjustment or fill) shows
//! through it as the commit will leave it, instead of the mask's values in grey over the picture.

use std::collections::VecDeque;

use craft::draw::ui::transform::TransformPhase;
use photocraft_algo::transform::Interp;
use photocraft_engine::transform_cmds::free_transform_raster_interpolation;

use super::preview::{PendingPreview, builds_off_thread, mask_shows};
use super::{Arc, DocId, Document, Homography, LayerContent, LayerId, PhotocraftApp, json, preview_key};

/// Preview keys of the live frames: `LIVE_MASK_BASE | id`.
const LIVE_MASK_BASE: u64 = 1 << 43;

/// A mask moving at most this many pixels builds its live frames on the UI thread, in a few
/// milliseconds; a larger one builds frames in a background job. Without workers
/// (the web build) a larger one keeps the grey preview, whose drag builds nothing.
const LIVE_MASK_SYNC_PIXELS: u64 = 1 << 20;

/// How many frames' areas are kept for [`live_mask_damage`]: a canvas further behind redraws whole.
const KEPT_AREAS: usize = 128;

/// A live frame's box and native sampling method.
type LiveBox = ([[f64; 2]; 4], Interp);

pub(super) struct LiveMask {
    /// The moving values, grey + alpha (`split_gray_selected`).
    lifted: photocraft_raster::Surface,
    /// The revision of the document the preview's document is taken from: the one the session began
    /// from, then each edit made while the box is open ([`follow`]).
    revision: u64,
    /// The box the latest frame was built for, and that frame (`None` when it couldn't be).
    pub(super) built: Option<LiveBox>,
    shown: Option<(Arc<Document>, u64)>,
    /// The app frame the canvas was last handed `shown` in. A preview that takes the canvas over
    /// (a blend mode hovered in the Layers panel) leaves it behind: the canvas then draws
    /// the grey values again, so the moving mask stays visible.
    drawn: u64,
    /// Where each frame shown so far differs from the preview's document (the values vacated), by key.
    areas: VecDeque<(u64, photocraft_geom::Rect)>,
    /// A large mask's frame on its way, for this box; `shown` stays on screen until it lands.
    /// Closing the box drops it, which cancels the job.
    pub(super) running: Option<(LiveBox, PendingPreview<photocraft_raster::Surface>)>,
    /// [`LIVE_MASK_SYNC_PIXELS`], lowered by tests.
    pub(super) sync_limit: u64,
}

impl LiveMask {
    pub(super) fn new(lifted: photocraft_raster::Surface, revision: u64) -> Self {
        Self { lifted, revision, built: None, shown: None, drawn: 0, areas: VecDeque::new(), running: None, sync_limit: LIVE_MASK_SYNC_PIXELS }
    }
}

/// The layer compositor previews lone masks in the composite view. The isolated channel
/// preview handles channel eyes, mask views and the Warp modes.
pub(crate) fn uses_live_mask(app: &PhotocraftApp) -> bool {
    let (Some(t), Some(pv), Some(st)) = (&app.ui.transform, &app.transform_preview, app.session.active()) else {
        return false;
    };
    pv.live_mask.is_some() && st.doc.id == pv.doc.id && t.session.phase() == TransformPhase::Box && pv.held.is_none() && composite_view(st)
}

/// A disabled mask, or one under a hidden layer or group, can still be moved
/// by its grey values in the ordinary composite (#29102).
pub(crate) fn grey_mask_preview(st: &photocraft_engine::DocState, target: &serde_json::Value) -> bool {
    target == "mask" && st.active_layer.is_some_and(|id| super::preview::previews_live(&st.doc, id)) && composite_view(st)
}

fn composite_view(st: &photocraft_engine::DocState) -> bool {
    let view = &st.channel_view;
    let colors = photocraft_engine::channel_cmds::color_count(&st.doc);
    view.layer_mask.is_none()
        && st.doc.quick_mask.is_none()
        && view.visible_colors(colors) == colors
        && (0..st.doc.channels.len()).all(|i| !view.alpha_shown(i))
}

/// The document to show while a lone layer mask's box is open, built again only when the box or the
/// interpolation changes. `None` for other sessions, or when the frame can't be built (past
/// the transform budget, a degenerate box, a large mask without workers): the canvas then shows the mask vacated under its grey values.
/// A mask disabled, or its layer hidden, at open or while the box is open changes nothing in the
/// picture: the document as it is now shows under the grey values. Edits made while the box is open (another
/// layer hidden, the mask shown again) rebuild the frame from the document as it is then ([`follow`]).
pub(crate) fn live_mask_doc(app: &mut PhotocraftApp) -> Option<(Arc<Document>, u64)> {
    if !uses_live_mask(app) {
        return None;
    }
    let frame = app.frame;
    app.transform_preview.as_mut()?.live_mask.as_mut()?.drawn = frame;
    let (t, pv) = (app.ui.transform.as_ref()?, app.transform_preview.as_ref()?);
    let st = app.session.documents().iter().find(|st| st.doc.id == pv.doc.id)?;
    if !mask_shows(&st.doc, LayerId(t.layer)) {
        let now = (st.doc.clone(), pv.key());
        let live = app.transform_preview.as_mut()?.live_mask.as_mut()?;
        (live.built, live.shown, live.running) = (None, None, None);
        return Some(now);
    }
    if pv.live_mask.as_ref()?.revision != st.revision {
        follow(&st.doc, st.revision, LayerId(t.layer), t.target.as_ref()?, app.transform_preview.as_mut()?);
    }
    let pv = app.transform_preview.as_ref()?;
    let live = pv.live_mask.as_ref()?;
    let interpolation = free_transform_raster_interpolation(&st.doc, Interp::parse_all(t.session.interpolation().id()));
    let want = (t.quad_array(), interpolation);
    // The frame for this box is shown, or one is on its way: the latest box follows when it lands.
    if live.built == Some(want) || live.running.is_some() {
        return live.shown.clone();
    }
    let params = json!({ "target": t.target.clone()? });
    // An untouched box commits nothing. Laying the values back over the vacated mask would not give
    // the mask itself where the selection is partial, so its own values show.
    let h = Homography::rect_to_quad(t.rect_array(), want.0).map(|h| photocraft_engine::transform_cmds::channel_landing(h, 1));
    if t.untouched() || h.is_some_and(|h| h.is_identity()) {
        let whole = photocraft_engine::transform_cmds::lone_target(&st.doc, Some(LayerId(t.layer)), &params).ok()??.clone();
        show(app, want, Some(whole));
        return app.transform_preview.as_ref()?.live_mask.as_ref()?.shown.clone();
    }
    let rest = photocraft_engine::transform_cmds::lone_target(&pv.doc, Some(LayerId(t.layer)), &params).ok()??.clone();
    let lifted = live.lifted.clone();
    // Use the commit's sampler so scaling does not soften mask edges while the box is open.
    let interp = want.1;
    let build = move |canceled: &(dyn Fn() -> bool + Sync)| {
        let h = h.ok_or("this box can't be previewed")?;
        photocraft_engine::transform_cmds::moved_gray(&rest, &lifted, &h, interp, canceled).map_err(|e| e.to_string())
    };
    let (lo, hi) = quad_bounds(&want.0);
    let pixels = |w: f64, h: f64| if (w * h).is_finite() { (w * h).max(0.0) as u64 } else { u64::MAX };
    let src = live.lifted.content_bounds();
    let cost = pixels(f64::from(src.width()), f64::from(src.height())).max(pixels(hi[0] - lo[0], hi[1] - lo[1]));
    if cost <= live.sync_limit {
        let moved = build(&|| false).ok();
        show(app, want, moved);
    } else if !builds_off_thread(app) {
        show(app, want, None);
    } else {
        let ctx = app.ctx().clone();
        let job = PendingPreview::new(app, &ctx, live.revision, build);
        if let Some(live) = app.transform_preview.as_mut().and_then(|pv| pv.live_mask.as_mut()) {
            live.running = Some((want, job));
        }
    }
    app.transform_preview.as_ref()?.live_mask.as_ref()?.shown.clone()
}

/// Brings the preview's document up to `doc`, the document after an edit made while the box is open:
/// it keeps the mask vacated of the moving values and takes the rest from `doc`. The frame shown and the one
/// on its way are of the old document, so they go; the next one is built from the new.
fn follow(doc: &Document, revision: u64, layer: LayerId, target: &serde_json::Value, pv: &mut super::OpenPreview) {
    let params = json!({ "target": target });
    let rest = photocraft_engine::transform_cmds::lone_target(&pv.doc, Some(layer), &params).ok().flatten().cloned();
    let Some(live) = pv.live_mask.as_mut() else { return };
    (live.revision, live.built, live.shown, live.running) = (revision, None, None, None);
    live.areas.clear();
    let mut next = doc.clone();
    if let Some(rest) = rest
        && photocraft_engine::channel_transform::write_plane(&mut next, Some(layer), &params, rest).is_ok()
    {
        pv.doc = Arc::new(next);
    }
}

/// Shows a finished background frame. Runs every frame, as the canvas is not drawn again until
/// something it shows changes ([`live_mask_key`]).
pub(super) fn poll(app: &mut PhotocraftApp, ctx: &egui::Context) {
    land(app, ctx, false);
}

/// Shows the background frame if it has finished, or once it has with `wait`.
pub(super) fn land(app: &mut PhotocraftApp, ctx: &egui::Context, wait: bool) {
    let Some(live) = app.transform_preview.as_mut().and_then(|pv| pv.live_mask.as_mut()) else { return };
    let Some((quad, job)) = live.running.as_mut() else { return };
    let quad = *quad;
    let Some(moved) = job.take(ctx, wait) else { return };
    live.running = None;
    show(app, quad, moved.ok());
}

/// What the canvas and the Navigator draw again for: the shown frame, and whether one landed or failed.
pub(crate) fn live_mask_key(app: &PhotocraftApp) -> Option<(Option<u64>, bool)> {
    let live = app.transform_preview.as_ref()?.live_mask.as_ref()?;
    Some((live.shown.as_ref().map(|(_, key)| *key), live.running.is_some()))
}

/// The corners' bounding box.
fn quad_bounds(q: &[[f64; 2]; 4]) -> ([f64; 2], [f64; 2]) {
    q.iter().fold(([f64::MAX; 2], [f64::MIN; 2]), |(lo, hi), q| ([lo[0].min(q[0]), lo[1].min(q[1])], [hi[0].max(q[0]), hi[1].max(q[1])]))
}

/// Shows the live frame `moved` (the mask moved through `quad`; `None` when it couldn't be built).
fn show(app: &mut PhotocraftApp, quad: LiveBox, moved: Option<photocraft_raster::Surface>) {
    let key = LIVE_MASK_BASE | (app.ui.alloc_id() & (LIVE_MASK_BASE - 1));
    let Some((layer, Some(target))) = app.ui.transform.as_ref().map(|t| (LayerId(t.layer), t.target.clone())) else { return };
    let Some(pv) = app.transform_preview.as_mut() else { return };
    let Some(live) = pv.live_mask.as_mut() else { return };
    live.built = Some(quad);
    live.shown = None;
    let Some(moved) = moved else { return };
    let mut doc = (*pv.doc).clone();
    // A feathered mask blurs the moved values past the box: the canvas redraws that far too.
    let feather = doc.layer(layer).and_then(|l| l.mask.as_ref()).map_or(0.0, |m| photocraft_vector::feather::feather_sigma(m.feather));
    if photocraft_engine::channel_transform::write_plane(&mut doc, Some(layer), &json!({ "target": target }), moved).is_err() {
        return;
    }
    let (min, max) = quad_bounds(&quad.0);
    let edge = |v: f64| v.clamp(-1e9, 1e9) as i32;
    let area = photocraft_geom::Rect::new(edge(min[0].floor()), edge(min[1].floor()), edge(max[0].ceil()), edge(max[1].ceil())).inflate(2);
    let area = if feather > 0.0 { photocraft_vector::feather::grow(area, feather) } else { area };
    // A gradient or pattern fill is laid out in its mask's bounds: when those change, all of it does.
    let area = if fill_layout(&doc, layer) == fill_layout(&pv.doc, layer) { area } else { area.union(&doc.bounds()) };
    if live.areas.len() >= KEPT_AREAS {
        live.areas.pop_front();
    }
    live.areas.push_back((key, area));
    live.shown = Some((Arc::new(doc), key));
}

/// The frame a gradient or pattern fill layer is laid out in; `None` for other layers.
fn fill_layout(doc: &Document, layer: LayerId) -> Option<photocraft_geom::Rect> {
    let l = doc.layer(layer)?;
    matches!(&l.content, LayerContent::Fill(f) if !matches!(f, photocraft_doc::Fill::Solid(_))).then(|| photocraft_compose::fill_frame(l, doc.bounds()))
}

/// The canvas already drew the live mask through its layer in this frame, so the grey overlay is redundant.
pub(crate) fn live_mask_drawn(app: &PhotocraftApp) -> bool {
    app.transform_preview.as_ref().and_then(|pv| pv.live_mask.as_ref()).is_some_and(|live| live.shown.is_some() && live.drawn == app.frame)
}

/// What changed between preview keys `seen` and `now` of document `doc` at `revision` while a lone
/// layer mask's box is open: where the moving values are in either frame, also past the canvas (the
/// layer's effects can reach back into it). `None` when either key isn't one of this session's (the
/// canvas then recomposites everything).
pub(crate) fn live_mask_damage(app: &PhotocraftApp, doc: DocId, revision: u64, seen: u64, now: u64) -> Option<photocraft_geom::Rect> {
    let pv = app.transform_preview.as_ref().filter(|pv| pv.doc.id == doc)?;
    let live = pv.live_mask.as_ref().filter(|l| l.revision == revision)?;
    let area = |key: u64| {
        if key == preview_key(pv.session) { Some(photocraft_geom::Rect::EMPTY) } else { live.areas.iter().find(|(k, _)| *k == key).map(|(_, r)| *r) }
    };
    let (a, b) = (area(seen)?, area(now)?);
    Some(if a.is_empty() {
        b
    } else if b.is_empty() {
        a
    } else {
        a.union(&b)
    })
}

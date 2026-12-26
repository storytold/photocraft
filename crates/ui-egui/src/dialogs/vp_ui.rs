//! Filter › Vanishing Point on the hosted workspace.
//!
//! The editor, its history and its bar are the framework's [`VanishingPointWorkspace`]. This module is the app's side
//! of it: the perspective scene over `photocraft_algo::vanishing` ([`PcVanishingScene`]), the pictures the workspace
//! shows ([`PcVanishingSource`]), the clone strokes painted onto a copy of the layer ([`Preview`]), and the answer to
//! OK, which runs `filter.vanishingPoint` with the workspace's command so the whole session is one history step.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use web_time::Instant;

use craft::behavior::geometry::quad::Homography;
use craft::behavior::kurbo::Point;
use craft::behavior::{EditEvent, PixelSize};
use craft::imaging::ui::vanishing_point::{
    PlaneCheck, PlaneEdge, StampLimits, StampStroke, TornPlane, VanishingPlane, VanishingPointCommand, VanishingPointEvent, VanishingPointOpen,
    VanishingPointSession, VanishingPointSettings, VanishingPointSource, VanishingPointWorkspace, VanishingPreviewRequest, VanishingScene,
};
use craft::imaging::ui::wide_angle::PreviewDone;
use craft::theme::variant::Tone;
use craft::ui::canvas::{PixelRect, RasterSource};
use craft::ui::dialog::{DialogId, HostedWorkspace};
use craft::ui::primitives::Revision;
use craft::ui::runtime::pending::Job;
use egui::{Color32, ColorImage};
use photocraft_algo::vanishing::{Edge, PlaneCheck as AlgoCheck, Scene, VpPlane, clone_dabs_from, clone_source};
use photocraft_doc::{DocId, Document, Layer, LayerContent, LayerId};
use photocraft_engine::jobs::{JobEvent, JobId, JobOutcome};
use photocraft_engine::layer_place::{Place, insert_new};
use photocraft_engine::vp_cmds::{MAX_CLONE_DABS, MAX_CLONE_STROKES, VP, copy_changed, keep_unselected, over, paste_onto, visible_image};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::shared_picture::fresh_revision;
use crate::distort_ui::surface_image;

#[cfg(test)]
mod tests;

/// A picture the UI thread edits while the workspace's canvas reads it: the raster behind the paste and the stamp preview.
struct SharedPicture {
    inner: Mutex<Picture>,
}

/// The pixels, their revision and the one region the edits since `changed.0` touched.
struct Picture {
    image: ColorImage,
    revision: u64,
    changed: Option<(u64, PixelRect)>,
}

impl SharedPicture {
    fn new(image: ColorImage) -> Self {
        SharedPicture { inner: Mutex::new(Picture { image, revision: fresh_revision(), changed: None }) }
    }

    /// Swaps the whole picture; a reader then reads everything.
    fn replace(&self, image: ColorImage) {
        let mut p = locked(&self.inner);
        p.image = image;
        p.revision = fresh_revision();
        p.changed = None;
    }

    /// Lets `edit` change the pixels inside `area`; a reader at the revision before the first edit since the last
    /// replace reads only the union of the edited areas.
    fn edit(&self, area: PixelRect, edit: impl FnOnce(&mut ColorImage)) {
        let mut p = locked(&self.inner);
        edit(&mut p.image);
        p.changed = Some(match p.changed {
            Some((from, r)) => (from, PixelRect::new(r.x0.min(area.x0), r.y0.min(area.y0), r.x1.max(area.x1), r.y1.max(area.y1))),
            None => (p.revision, area),
        });
        p.revision = fresh_revision();
    }
}

impl RasterSource for SharedPicture {
    fn size(&self) -> PixelSize {
        let [w, h] = locked(&self.inner).image.size;
        PixelSize::new(u32::try_from(w).unwrap_or(u32::MAX), u32::try_from(h).unwrap_or(u32::MAX))
    }

    fn revision(&self) -> Revision {
        Revision::new(locked(&self.inner).revision)
    }

    fn damage(&self, since: Revision) -> Option<PixelRect> {
        let p = locked(&self.inner);
        if since == Revision::new(p.revision) {
            return Some(PixelRect::new(0, 0, 0, 0));
        }
        match p.changed {
            Some((from, area)) if Revision::new(from) == since => Some(area),
            _ => None,
        }
    }

    fn read(&self, region: PixelRect, factor: u32, out: &mut ColorImage) {
        let p = locked(&self.inner);
        let factor = i64::from(factor.max(1));
        let [w, h] = p.image.size;
        let [out_w, out_h] = out.size;
        for oy in 0..out_h {
            for ox in 0..out_w {
                let sx = i64::from(region.x0) + ox as i64 * factor;
                let sy = i64::from(region.y0) + oy as i64 * factor;
                let px = match (usize::try_from(sx), usize::try_from(sy)) {
                    (Ok(x), Ok(y)) if x < w && y < h => p.image.pixels.get(y * w + x).copied().unwrap_or(Color32::TRANSPARENT),
                    _ => Color32::TRANSPARENT,
                };
                if let Some(dst) = out.pixels.get_mut(oy * out_w + ox) {
                    *dst = px;
                }
            }
        }
    }
}

/// A clear picture as large as the paste: the workspace places and drags the paste by it while the preview shows the
/// paste itself, cut to the selection.
struct ClearPicture {
    size: PixelSize,
    revision: u64,
}

impl RasterSource for ClearPicture {
    fn size(&self) -> PixelSize {
        self.size
    }

    fn revision(&self) -> Revision {
        Revision::new(self.revision)
    }

    fn damage(&self, _: Revision) -> Option<PixelRect> {
        None
    }

    fn read(&self, _: PixelRect, _: u32, out: &mut ColorImage) {
        out.pixels.fill(Color32::TRANSPARENT);
    }
}

/// The workspace as the dialog host keeps it.
type Hosted = HostedWorkspace<VanishingPointWorkspace>;

/// The app's side of an open Vanishing Point: what OK needs and what the tests read.
pub(crate) struct VpApp {
    /// The document the workspace was opened on.
    pub(crate) document: DocId,
    /// The layer it was opened on.
    pub(crate) layer: LayerId,
    /// The workspace's dialog.
    pub(crate) dialog: DialogId,
    /// What the workspace shows.
    pub(crate) source: Arc<PcVanishingSource>,
    /// The session as the picture was last brought up to date with it: an undo or redo changes the session and reports
    /// no event, so `take` compares against this.
    seen: VanishingPointSession,
    /// The plane selected as the picture was last brought up to date with it: a click on another plane moves the paste
    /// to it and reports no event.
    selected: Option<usize>,
    /// Whether a plane or paste drag is running, as the last event of either said.
    gesture: bool,
}

/// The clipboard image the paste lands as, with its content bounds.
#[derive(Clone)]
struct Clip {
    surface: Surface,
    rect: Rect,
}

/// What the preview paints over: the document as the workspace opened, its layer and the clipboard.
struct Inputs {
    base: Arc<Document>,
    layer: LayerId,
    canvas: Rect,
    clip: Option<Clip>,
}

/// The bar's choices that change what the strokes paint on: New Layer and the paste (plane, top-left, width).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct PaintContext {
    new_layer: bool,
    paste: Option<(usize, [f64; 2], f64)>,
}

/// What the workspace's command takes besides the session: New Layer, whether the paste is on and the selected plane.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Bar {
    new_layer: bool,
    /// Paste is on and the clipboard holds an image.
    paste_on: bool,
    selected: Option<usize>,
}

impl Bar {
    fn of(workspace: &VanishingPointWorkspace, has_paste: bool) -> Self {
        let settings = workspace.settings();
        Bar { new_layer: settings.new_layer, paste_on: settings.paste && has_paste, selected: workspace.editor().selected() }
    }

    /// The context the workspace's OK would answer with for `session`, so the preview paints what OK will: the paste
    /// goes on the selected plane, else the first.
    fn context(&self, session: &VanishingPointSession) -> PaintContext {
        let planes = session.planes.len();
        let plane = self.selected.filter(|i| *i < planes).or((planes > 0).then_some(0));
        PaintContext { new_layer: self.new_layer, paste: plane.filter(|_| self.paste_on).map(|plane| (plane, session.paste.at, session.paste.width)) }
    }
}

/// What a painted preview depends on besides the strokes: any change repaints it from scratch.
#[derive(Clone, PartialEq)]
struct Key {
    planes: Vec<VanishingPlane>,
    context: PaintContext,
    /// New Layer without strokes: the picture is the document in layer order, not the strokes' working image.
    layered: bool,
}

/// The clone strokes painted onto the target layer so far.
struct StampState {
    key: Key,
    /// On a new layer: the visible image the strokes sample, with the strokes so far.
    work: Option<Surface>,
    /// On a new layer without strokes: the document as OK leaves it, the new layer directly above the opened one.
    layered: Option<Surface>,
    /// The sampled image before the current stroke, retained across batches.
    source: Option<(usize, Surface)>,
    /// With a selection: the sampled image with the whole current stroke on it. The dabs of its batches build up here,
    /// so a soft selection edge mixes the stroke in once, as OK does.
    stroke: Option<Surface>,
    /// The target layer's pixels as painted so far.
    out: Surface,
    /// The strokes painted, the last one possibly in part.
    painted: Vec<StampStroke>,
}

/// Whether `strokes` continue what `painted` holds: the same strokes, the last of `painted` possibly shorter.
fn extends(painted: &[StampStroke], strokes: &[StampStroke]) -> bool {
    let Some((last, before)) = painted.split_last() else { return true };
    if strokes.len() < painted.len() || before != &strokes[..before.len()] {
        return false;
    }
    let next = &strokes[before.len()];
    next.source == last.source
        && next.size == last.size
        && next.hardness == last.hardness
        && next.opacity == last.opacity
        && next.points.starts_with(&last.points)
}

fn union(a: Rect, b: Rect) -> Rect {
    if a.is_empty() {
        b
    } else if b.is_empty() {
        a
    } else {
        a.union(&b)
    }
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn pixel_rect(r: Rect) -> PixelRect {
    PixelRect::new(r.x0, r.y0, r.x1, r.y1)
}

/// The clone strokes painted onto a copy of the layer, shared between the UI thread (batches as the strokes come) and
/// the preview job (from scratch after an undo or a plane change). One function paints both.
struct Preview {
    inputs: Inputs,
    scene: PcVanishingScene,
    state: Mutex<Option<StampState>>,
    /// The bar's choices as the app last saw them; the paint takes its context from them and the session it paints.
    latest: Mutex<Bar>,
    picture: OnceLock<SharedPicture>,
    shown: AtomicBool,
    /// Counts the repaints and hides the app ran itself after a change of the session. A preview job that started
    /// before one paints an older session and must not publish it.
    epoch: AtomicU64,
}

impl Preview {
    fn hide(&self, state: &mut Option<StampState>) -> bool {
        self.shown.store(false, Ordering::Release);
        state.take().is_some()
    }

    /// Drops the picture of a paste without strokes while the paste or a plane is dragged: the workspace's own overlay
    /// follows the pointer, and the paste is cut to the selection again when the drag ends.
    /// True when the picture went.
    fn hide_dragged_paste(&self, session: &VanishingPointSession) -> bool {
        if !session.strokes.is_empty() {
            return false;
        }
        self.epoch.fetch_add(1, Ordering::AcqRel);
        self.hide(&mut locked(&self.state))
    }

    /// Paints `session`'s strokes with the context that belongs to it: the bar's choices the app last saw, and the
    /// session's own paste. A job gives the epoch it started in, and paints nothing when the app has repainted since
    /// (checked under the state lock, so a hide cannot be undone by it).
    fn paint_latest(&self, session: &VanishingPointSession, epoch: Option<u64>) -> bool {
        let context = locked(&self.latest).context(session);
        self.paint(session, context, epoch)
    }

    /// The document with `out` as the new layer OK inserts directly above the opened layer, flattened. The layer goes in
    /// empty, as OK's does: `Place::AutoEditable` picks the artboard from the content a layer already has.
    fn in_layer_order(&self, out: &Surface) -> Surface {
        let mut doc = (*self.inputs.base).clone();
        let layer = Layer::raster(doc.next_layer_name("Vanishing Point"), doc.pixel_format());
        let id = insert_new(&mut doc, Some(self.inputs.layer), layer, Place::AutoEditable);
        if let Some(surface) = doc.layer_mut(id).and_then(Layer::surface_mut) {
            *surface = out.clone();
        }
        visible_image(&doc)
    }

    /// Paints what the picture does not show yet: the strokes after the ones painted, or everything when the planes,
    /// the paste or New Layer changed or the strokes are not a continuation. True when the picture changed.
    fn paint(&self, session: &VanishingPointSession, context: PaintContext, epoch: Option<u64>) -> bool {
        let mut guard = locked(&self.state);
        if epoch.is_some_and(|epoch| epoch != self.epoch.load(Ordering::Acquire)) {
            return false;
        }
        // A paste alone is the workspace's own overlay, except with a selection, which cuts it.
        let cut_paste = self.inputs.base.selection.is_some() && self.inputs.clip.is_some() && context.paste.is_some();
        if session.strokes.is_empty() && !cut_paste {
            return self.hide(&mut guard);
        }
        let Some(sc) = self.scene.algo(&session.planes) else { return self.hide(&mut guard) };
        let canvas = self.inputs.canvas;
        let selection = self.inputs.base.selection.as_ref();
        let layered = context.new_layer && session.strokes.is_empty();
        let key = Key { planes: session.planes.clone(), context, layered };
        let stale = guard.as_ref().is_none_or(|s| s.key != key || !extends(&s.painted, &session.strokes));
        let mut area = Rect::EMPTY;
        if stale {
            let Some(layer) = self.inputs.base.layer(self.inputs.layer).and_then(Layer::surface) else { return self.hide(&mut guard) };
            let mut out = if context.new_layer { Surface::new(layer.format()) } else { layer.clone() };
            // OK pastes first and the strokes then paint over (and sample) the pasted pixels.
            if let (Some((i, at, width)), Some(c)) = (context.paste, self.inputs.clip.as_ref())
                && session.planes.get(i).is_some_and(|p| self.scene.check_plane(p) != PlaneCheck::Invalid)
            {
                // A paste alone that fails is not shown as the unchanged layer: that would hide the overlay. The next change retries.
                if paste_onto(&sc, &mut out, i, &c.surface, c.rect, at, width, selection).is_err() && session.strokes.is_empty() {
                    return self.hide(&mut guard);
                }
            }
            // Strokes sample the visible image; a paste alone shows as OK composes it, under the layers above.
            let work = (context.new_layer && !layered).then(|| {
                let mut w = visible_image(&self.inputs.base);
                over(&mut w, &out);
                w
            });
            let layered = layered.then(|| self.in_layer_order(&out));
            *guard = Some(StampState { key, work, layered, source: None, stroke: None, out, painted: Vec::new() });
        }
        let Some(st) = guard.as_mut() else { return false };
        let first = st.painted.len().saturating_sub(1);
        let skip_first = st.painted.last().map_or(0, |c| c.points.len());
        for (si, c) in session.strokes.iter().enumerate().skip(first) {
            let skip = if si == first { skip_first } else { 0 };
            let (Some(anchor), Some(points)) = (c.points.first(), c.points.get(skip..)) else { continue };
            if points.is_empty() {
                continue;
            }
            if st.source.as_ref().is_none_or(|(stroke, _)| *stroke != si) {
                let source = st.work.as_ref().unwrap_or(&st.out).clone();
                st.stroke = selection.map(|_| source.clone());
                st.source = Some((si, source));
            }
            let Some((_, source)) = st.source.as_ref() else { continue };
            let opacity = c.opacity as f32;
            let mut dabs = |surface: &mut Surface| match st.stroke.as_mut() {
                Some(stroke) => {
                    let (_, a) = clone_dabs_from(&sc, stroke, source, c.source, *anchor, points, c.size, c.hardness, opacity, Some(canvas));
                    let a = a.intersect(&canvas);
                    keep_unselected(surface, stroke, source, a, selection);
                    a
                }
                None => clone_dabs_from(&sc, surface, source, c.source, *anchor, points, c.size, c.hardness, opacity, Some(canvas)).1,
            };
            let changed = match st.work.as_mut() {
                Some(work) => {
                    let before = work.clone();
                    let a = dabs(work);
                    // As OK does: only the canvas (the dabs' boxes can span far off it).
                    let a = a.intersect(&canvas);
                    copy_changed(&mut st.out, &before, work, a);
                    a
                }
                None => dabs(&mut st.out),
            };
            area = union(area, changed);
        }
        for (si, c) in session.strokes.iter().enumerate().skip(first) {
            match st.painted.get_mut(si) {
                Some(done) => {
                    let have = done.points.len();
                    done.points.extend_from_slice(&c.points[have..]);
                }
                None => st.painted.push(c.clone()),
            }
        }
        let shown = st.layered.as_ref().or(st.work.as_ref()).unwrap_or(&st.out);
        let changed = if stale {
            let image = surface_image(shown, canvas, usize::MAX);
            match self.picture.get() {
                Some(picture) => picture.replace(image),
                None => {
                    let _ = self.picture.set(SharedPicture::new(image));
                }
            }
            true
        } else if let (false, Some(picture)) = (area.is_empty(), self.picture.get()) {
            let sub = surface_image(shown, area, usize::MAX);
            let at = [(area.x0 - canvas.x0) as usize, (area.y0 - canvas.y0) as usize];
            picture.edit(pixel_rect(area), move |image| {
                let width = image.size[0];
                for (row, pixels) in sub.pixels.chunks(sub.size[0]).enumerate() {
                    let start = (at[1] + row) * width + at[0];
                    image.pixels[start..start + pixels.len()].copy_from_slice(pixels);
                }
            });
            true
        } else {
            false
        };
        self.shown.store(true, Ordering::Release);
        changed
    }
}

/// What the workspace reads from the app: the scene, the layer, the strokes painted on a copy of it and the clipboard.
pub(crate) struct PcVanishingSource {
    scene: PcVanishingScene,
    image: SharedPicture,
    paste: Option<SharedPicture>,
    clear_paste: Option<ClearPicture>,
    preview: Arc<Preview>,
}

impl PcVanishingSource {
    fn new(base: Arc<Document>, layer: LayerId, surface: &Surface, canvas: Rect, clip: Option<Clip>) -> Self {
        let scene = PcVanishingScene::new(canvas);
        let paste = clip.as_ref().map(|c| SharedPicture::new(surface_image(&c.surface, c.rect, 1024)));
        let clear_paste = paste.as_ref().map(|p| ClearPicture { size: p.size(), revision: fresh_revision() });
        let preview = Arc::new(Preview {
            inputs: Inputs { base, layer, canvas, clip },
            scene,
            state: Mutex::new(None),
            latest: Mutex::new(Bar::default()),
            picture: OnceLock::new(),
            shown: AtomicBool::new(false),
            epoch: AtomicU64::new(0),
        });
        PcVanishingSource { scene, image: SharedPicture::new(surface_image(surface, canvas, usize::MAX)), paste, clear_paste, preview }
    }

    /// Whether the clipboard holds an image the paste can use.
    fn has_paste(&self) -> bool {
        self.preview.inputs.clip.is_some()
    }
}

impl VanishingPointSource for PcVanishingSource {
    fn scene(&self) -> &dyn VanishingScene {
        &self.scene
    }

    /// The layer, or the painted preview while it shows: without strokes the workspace asks only for this picture.
    fn image(&self) -> &dyn RasterSource {
        self.stamp_preview().unwrap_or(&self.image)
    }

    fn stamp_preview(&self) -> Option<&dyn RasterSource> {
        if !self.preview.shown.load(Ordering::Acquire) {
            return None;
        }
        self.preview.picture.get().map(|p| p as &dyn RasterSource)
    }

    fn paste(&self) -> Option<&dyn RasterSource> {
        if self.preview.shown.load(Ordering::Acquire) {
            return self.clear_paste.as_ref().map(|p| p as &dyn RasterSource);
        }
        self.paste.as_ref().map(|p| p as &dyn RasterSource)
    }

    fn preview_job(&self, request: &VanishingPreviewRequest) -> Job<PreviewDone, String> {
        let preview = self.preview.clone();
        let session = request.session.clone();
        let epoch = preview.epoch.load(Ordering::Acquire);
        Job::new(move |_, cancel| {
            let start = Instant::now();
            if cancel.is_cancelled() {
                return Err("cancelled".to_string());
            }
            preview.paint_latest(&session, Some(epoch));
            Ok(PreviewDone::new(start.elapsed()).backend("CPU"))
        })
    }
}

/// The perspective geometry of `photocraft_algo::vanishing`, for the framework's editor.
#[derive(Clone, Copy)]
pub(crate) struct PcVanishingScene {
    center: [f64; 2],
    /// The focal length when the first plane gives none: the canvas's longer side.
    fallback: f64,
}

fn algo_plane(p: &VanishingPlane) -> VpPlane {
    VpPlane { corners: p.corners }
}

fn plane_of(p: VpPlane) -> VanishingPlane {
    VanishingPlane::new(p.corners)
}

/// The engine's edge; `None` for an edge the engine does not know (the enum is non-exhaustive).
fn algo_edge(e: PlaneEdge) -> Option<Edge> {
    match e {
        PlaneEdge::Top => Some(Edge::Top),
        PlaneEdge::Right => Some(Edge::Right),
        PlaneEdge::Bottom => Some(Edge::Bottom),
        PlaneEdge::Left => Some(Edge::Left),
        _ => None,
    }
}

impl PcVanishingScene {
    fn new(canvas: Rect) -> Self {
        PcVanishingScene {
            center: [f64::from(canvas.x0 + canvas.x1) / 2.0, f64::from(canvas.y0 + canvas.y1) / 2.0],
            fallback: f64::from(canvas.width().max(canvas.height())),
        }
    }

    /// The planes with the shared camera the engine derives from the first one.
    fn algo(&self, planes: &[VanishingPlane]) -> Option<Scene> {
        let mut scene = Scene::new(algo_plane(planes.first()?), self.center, None, self.fallback);
        scene.planes.extend(planes.iter().skip(1).map(algo_plane));
        Some(scene)
    }

    fn check_plane(&self, plane: &VanishingPlane) -> PlaneCheck {
        match algo_plane(plane).check(self.center) {
            AlgoCheck::Valid => PlaneCheck::Valid,
            AlgoCheck::Questionable => PlaneCheck::Questionable,
            AlgoCheck::Invalid => PlaneCheck::Invalid,
        }
    }

    /// Plane `i`'s frame in the algo scene, when its metric sides are usable.
    fn algo_frame(sc: &Scene, i: usize) -> Option<(photocraft_algo::transform::Homography, f64, f64)> {
        if i >= sc.planes.len() {
            return None;
        }
        let (h, lu, lv) = sc.frame(i)?;
        (lu.is_finite() && lv.is_finite() && lu > 1e-12 && lv > 1e-12).then_some((h, lu, lv))
    }
}

impl VanishingScene for PcVanishingScene {
    fn normalized(&self, plane: VanishingPlane) -> VanishingPlane {
        plane_of(algo_plane(&plane).normalized())
    }

    fn resolve(&self, planes: &[VanishingPlane], torn: &[Option<TornPlane>]) -> Vec<VanishingPlane> {
        let Some(first) = planes.first() else { return Vec::new() };
        let mut sc = Scene::new(algo_plane(first), self.center, None, self.fallback);
        for (i, plane) in planes.iter().enumerate().skip(1) {
            match torn.get(i).and_then(Option::as_ref).filter(|t| t.from < i) {
                Some(t) => {
                    if algo_edge(t.edge).and_then(|e| sc.tear_off(t.from, e, t.angle, t.depth)).is_none() {
                        sc.planes.push(VpPlane { corners: [[0.0; 2]; 4] });
                    }
                }
                None => sc.planes.push(algo_plane(plane)),
            }
        }
        sc.planes.into_iter().map(plane_of).collect()
    }

    fn check(&self, planes: &[VanishingPlane], index: usize) -> PlaneCheck {
        planes.get(index).map_or(PlaneCheck::Invalid, |p| self.check_plane(p))
    }

    fn plane_at(&self, planes: &[VanishingPlane], at: [f64; 2]) -> Option<usize> {
        self.algo(planes)?.plane_at(at)
    }

    fn frame(&self, planes: &[VanishingPlane], index: usize) -> Option<(Homography, f64, f64)> {
        let (h, lu, lv) = Self::algo_frame(&self.algo(planes)?, index)?;
        let m = h.0;
        Some((Homography::from_rows([[m[0], m[1], m[2]], [m[3], m[4], m[5]], [m[6], m[7], m[8]]]), lu, lv))
    }

    fn stamp_ring(&self, planes: &[VanishingPlane], at: [f64; 2], diameter: f64) -> Option<Vec<Point>> {
        let sc = self.algo(planes)?;
        let i = sc.plane_at(at)?;
        let (h, lu, lv) = Self::algo_frame(&sc, i)?;
        let inv = h.inverse()?;
        let metric = |q: [f64; 2]| {
            let (u, v) = inv.apply(q[0], q[1]);
            [u * lu, v * lv]
        };
        let (m, probe) = (metric(at), metric([at[0] + diameter / 2.0, at[1]]));
        let r = (probe[0] - m[0]).hypot(probe[1] - m[1]);
        if !r.is_finite() || r <= 0.0 {
            return None;
        }
        let ring: Vec<Point> = (0..48)
            .map(|k| {
                let a = f64::from(k) / 48.0 * std::f64::consts::TAU;
                let (x, y) = h.apply((m[0] + r * a.cos()) / lu, (m[1] + r * a.sin()) / lv);
                Point::new(x, y)
            })
            .collect();
        ring.iter().all(|q| q.x.is_finite() && q.y.is_finite()).then_some(ring)
    }

    fn clone_source(&self, planes: &[VanishingPlane], source: [f64; 2], anchor: [f64; 2], at: [f64; 2]) -> Option<[f64; 2]> {
        clone_source(&self.algo(planes)?, source, anchor, at)
    }
}

/// A Vanishing Point commit running as a background job (#210), with what it closed: a failed or cancelled job gives
/// the workspace back with its own planes, paste and strokes ([`on_job_event`]). One per job, since commits on
/// different documents can run at once.
pub(crate) struct VpCommitting {
    /// The commit's job.
    job: JobId,
    /// The document and layer the workspace was opened on.
    document: DocId,
    layer: LayerId,
    /// The clipboard image the workspace pasted.
    clip: Option<Clip>,
    /// The workspace's planes, paste and strokes, and its bar.
    session: VanishingPointSession,
    settings: VanishingPointSettings,
}

/// Starts Vanishing Point on the active pixel layer.
pub fn begin(app: &mut PhotocraftApp, _ctx: &egui::Context) -> Result<(), String> {
    if app.ui.transform.is_some() {
        return Err("finish Free Transform first".into());
    }
    // OK names the workspace's layer, so several layers selected already are refused here, as the menu entry is (#30202).
    if photocraft_engine::cmd::filter_must_name_layer(&app.session, VP, &json!({}))
        && let Some(why) = app.session.disabled_reason(VP)
    {
        return Err(why);
    }
    let st = app.session.active().ok_or("no document")?;
    let layer = st.active_layer.ok_or("no active layer")?;
    let clip = app.session.clipboard.as_ref().and_then(|c| {
        let r = c.surface.content_bounds();
        (!r.is_empty()).then(|| Clip { surface: c.surface.clone(), rect: r })
    });
    open_on(app, layer, clip, None)
}

/// Opens the workspace on `layer` of the active document with `clip` to paste, from `restore`'s planes, paste, strokes
/// and bar when given (a commit given back), else with no planes or strokes and the last Stamp options and Grid Size.
fn open_on(
    app: &mut PhotocraftApp,
    layer: LayerId,
    clip: Option<Clip>,
    restore: Option<(VanishingPointSession, VanishingPointSettings)>,
) -> Result<(), String> {
    if app.ui.transform.is_some() {
        return Err("finish Free Transform first".into());
    }
    let st = app.session.active().ok_or("no document")?;
    let (name, surface) = match st.doc.layer(layer) {
        Some(l) => match &l.content {
            LayerContent::Raster(s) => (l.name.clone(), s.clone()),
            other => return Err(format!("Vanishing Point needs a pixel layer (active layer is {} {} layer)", other.article(), other.kind_name())),
        },
        None => return Err("no active layer".into()),
    };
    let canvas = st.doc.bounds();
    let (base, document) = (st.doc.clone(), st.doc.id);
    let source = Arc::new(PcVanishingSource::new(base, layer, &surface, canvas, clip));
    let restored = restore.is_some();
    let (session, mut settings) = restore.unwrap_or_else(|| {
        let mut settings = VanishingPointSettings::default();
        settings.grid_size = app.vanishing_settings.grid_size;
        settings.stamp = app.vanishing_settings.stamp;
        (VanishingPointSession::default(), settings)
    });
    let seen = session.clone();
    settings.paste = source.has_paste();

    let open = VanishingPointOpen::new([canvas.width(), canvas.height()], name, StampLimits::new(MAX_CLONE_STROKES, MAX_CLONE_DABS))
        .settings(settings)
        .session(session)
        .navigation(crate::canvas::document_display::navigation(app))
        .checkerboard(crate::canvas::document_display::checkerboard(app).unwrap_or_default());
    let dynamic: Arc<dyn VanishingPointSource> = source.clone();
    let dialog = app.framework.dialogs.open(HostedWorkspace::new(VanishingPointWorkspace::new(open), dynamic).held_ok());
    let mut selected = None;
    if let Some(hosted) = app.framework.dialogs.get_by_id::<Hosted>(dialog) {
        let bar = Bar::of(hosted.workspace(), source.has_paste());
        *locked(&source.preview.latest) = bar;
        selected = bar.selected;
        // Given back strokes show at once, as they did before OK.
        if restored {
            source.preview.paint_latest(hosted.workspace().session(), None);
        }
    }
    app.vanishing = Some(VpApp { document, layer, dialog, source, seen, selected, gesture: false });
    app.ui.status = tl!("Vanishing Point: click four corners to create a plane").into();
    Ok(())
}

/// Whether an edit event belongs to a gesture still running: its result is painted when the gesture ends.
fn in_flight<T>(event: &EditEvent<T>) -> bool {
    matches!(event, EditEvent::Begin { .. } | EditEvent::Update { .. })
}

/// Runs OK's command: `filter.vanishingPoint` with the planes, the paste and the strokes, on the layer the workspace
/// opened on. With nothing to paste or clone there is nothing to run. With background jobs on, the command is a job
/// (#210): its id comes back, and the edit lands when the job ends. The paste is `clip`, the image the workspace
/// showed, not whatever the clipboard holds now (a workspace given back after a cancel keeps its own image).
fn apply(app: &mut PhotocraftApp, layer: LayerId, clip: Option<&Clip>, command: &VanishingPointCommand) -> Result<Option<JobId>, String> {
    if command.paste.is_empty() && command.clone.is_empty() {
        return Ok(None);
    }
    let mut params = serde_json::to_value(command).map_err(|e| e.to_string())?;
    // The layer is named only when another one became active or was selected as well meanwhile (#30202), so a recorded
    // action stays portable.
    if let Some(st) = app.session.active()
        && (st.active_layer != Some(layer) || photocraft_engine::cmd::filter_must_name_layer(&app.session, VP, &params))
        && st.doc.layer(layer).is_some()
    {
        params["layer"] = json!(layer.0);
    }
    if !command.paste.is_empty() {
        app.session.vanishing_paste = clip.map(|c| c.surface.clone());
    }
    let r = app.run(VP, params);
    // The command takes it; a call refused before it ran must not leave it for the next one.
    app.session.vanishing_paste = None;
    let r = r?;
    let pending = r.get("pending").and_then(Value::as_bool) == Some(true);
    Ok(r.get("job").and_then(Value::as_u64).filter(|_| pending).map(JobId))
}

/// The workspace's pump (a `TAKERS` row): paints the strokes the workspace reported, shows its refusals, answers a held
/// OK, and drops the app's side once the workspace closed.
pub(crate) fn take(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let Some(vp) = app.vanishing.as_ref() else { return };
    let (id, layer, source) = (vp.dialog, vp.layer, vp.source.clone());
    let Some(hosted) = app.framework.dialogs.get_mut_by_id::<Hosted>(id) else {
        // Closed: OK ran when it was held, so the finished answer carries nothing more.
        let _ = app.framework.dialogs.take_by_id::<Hosted>(id);
        app.vanishing = None;
        return;
    };
    let events = hosted.take_events();
    let ok = hosted.take_ok();
    // Kept while open: a closed workspace can no longer be read, and Cancel keeps them too.
    app.vanishing_settings = *hosted.workspace().settings();
    let (mut paint, mut refresh, mut refused) = (false, false, Vec::new());
    let (mut dragging, mut changed) = (false, false);
    let mut gesture = None;
    for event in events {
        match &event {
            VanishingPointEvent::Planes(e) => (dragging, gesture) = (in_flight(e), Some(in_flight(e))),
            VanishingPointEvent::Paste(e) => (dragging, gesture) = (in_flight(e), Some(in_flight(e))),
            _ => {}
        }
        match event {
            VanishingPointEvent::Refused(message) => refused.push(message),
            VanishingPointEvent::Settings(_) => (paint, refresh) = (true, true),
            VanishingPointEvent::Planes(e) if !in_flight(&e) => (paint, refresh) = (true, true),
            VanishingPointEvent::Paste(e) if !in_flight(&e) => (paint, refresh) = (true, true),
            VanishingPointEvent::Stamp(_) => paint = true,
            _ => {}
        }
    }
    // An undo or redo inside the workspace changes the session, and a click on another plane moves the paste to it,
    // without an event: the picture follows both. While a plane or the paste is dragged the session moves with the
    // pointer, and the drop paints it.
    let bar = Bar::of(hosted.workspace(), source.has_paste());
    if let Some(vp) = app.vanishing.as_mut() {
        vp.gesture = gesture.unwrap_or(vp.gesture);
        if !vp.gesture {
            let session = hosted.workspace().session();
            if vp.selected != bar.selected {
                // Only a paste follows the selected plane.
                refresh = true;
                paint |= bar.paste_on;
            }
            // With strokes left, the preview job the workspace starts for the new session paints it, off the UI thread;
            // its epoch stays. Without strokes there is no job: the hide, or the paste alone, is painted here.
            if vp.seen != *session && session.strokes.is_empty() {
                (paint, refresh) = (true, true);
            }
            vp.seen = session.clone();
            vp.selected = bar.selected;
        }
    }
    if refresh {
        *locked(&source.preview.latest) = bar;
    }
    if paint {
        // A job that started before this paints an older session.
        source.preview.epoch.fetch_add(1, Ordering::AcqRel);
        changed = source.preview.paint_latest(hosted.workspace().session(), None);
    }
    if dragging {
        changed |= source.preview.hide_dragged_paste(hosted.workspace().session());
    }
    // The workspace was drawn before this: without input after a drop, nothing else would show the new picture.
    if changed {
        ctx.request_repaint();
    }
    for message in refused {
        app.ui.status = message.text.as_str().to_string();
        app.ui.status_error = message.tone == Tone::Bad;
    }
    if let Some(command) = ok {
        let answer = apply(app, layer, source.preview.inputs.clip.as_ref(), &command);
        match &answer {
            // A background job: the workspace closes while it runs, and its session waits for the job, so a failure
            // or a cancel can give it back.
            Ok(Some(job)) => {
                if let (Some(hosted), Some(vp)) = (app.framework.dialogs.get_by_id::<Hosted>(id), app.vanishing.as_ref()) {
                    app.vanishing_committing.push(VpCommitting {
                        job: *job,
                        document: vp.document,
                        layer,
                        clip: source.preview.inputs.clip.clone(),
                        session: hosted.workspace().session().clone(),
                        settings: *hosted.workspace().settings(),
                    });
                }
            }
            Ok(None) => {}
            Err(e) => {
                // The planes, source and strokes stay so the user can fix the cause and retry.
                app.ui.status = e.clone();
                app.ui.status_error = true;
            }
        }
        if let Some(hosted) = app.framework.dialogs.get_mut_by_id::<Hosted>(id) {
            hosted.answer_ok(answer.map(|_| ()).map_err(Into::into));
        }
    }
}

/// A job ended (see [`crate::jobs_ui`]): when it was a Vanishing Point commit that failed or was cancelled, the
/// workspace comes back with that commit's planes, paste and strokes, as after an inline error, so the user can fix the
/// cause and retry. Only when no workspace is open, the document is still the active one and the layer still exists.
/// The commit's entry goes either way; other commits' entries stay. Its status and errors are reported like any job's.
pub fn on_job_event(app: &mut PhotocraftApp, e: &JobEvent) {
    let Some(i) = app.vanishing_committing.iter().position(|c| c.job == e.id) else { return };
    let c = app.vanishing_committing.remove(i);
    if matches!(e.outcome, JobOutcome::Done(_)) {
        return;
    }
    let back = app.vanishing.is_none() && app.session.active().is_some_and(|st| st.doc.id == c.document && st.doc.layer(c.layer).is_some());
    // A refusal (Free Transform began meanwhile) leaves the workspace closed; the job's own report stands.
    if back {
        let _ = open_on(app, c.layer, c.clip, Some((c.session, c.settings)));
    }
}

/// The open workspace's command fields for the automation surface, with the document and layer it works on.
pub(crate) fn describe(app: &PhotocraftApp) -> Option<Value> {
    let vp = app.vanishing.as_ref()?;
    let hosted = app.framework.dialogs.get_by_id::<Hosted>(vp.dialog)?;
    let mut fields: Value = serde_json::to_value(hosted.workspace().command(vp.source.has_paste())).ok()?;
    if let Some(object) = fields.as_object_mut() {
        object.insert("document".into(), json!(vp.document.0));
        object.insert("layer".into(), json!(vp.layer.0));
    }
    Some(fields)
}

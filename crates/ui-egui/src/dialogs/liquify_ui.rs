//! Filter › Liquify…: the framework's Liquify workspace, hosted on the app's dialog host.
//!
//! The workspace owns the session (steps, undo, settings) and every control. This module owns the
//! pixels: a CPU proxy (the layer box-downsampled once to at most 1600 px, `ProxyImage`) that is
//! re-rendered through the displacement field only where a dab changed it, shown to the workspace
//! through [`PcLiquifySource`]. Above 100 % the display asks for full-resolution regions, which are
//! rendered from the layer and the field on demand. Both stay working-space floats until the last
//! step, which converts them for the monitor as the canvas does (`encode_preview`). OK answers the
//! recorded steps, and `filter.liquify` replays them on the document, so it gets the same field as
//! the preview.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use craft::behavior::PixelSize;
use craft::behavior::kurbo::Point;
use craft::imaging::ui::liquify::{
    BackdropUse, LiquifyBrush, LiquifyDone, LiquifyEvent, LiquifyGlobal, LiquifyMesh, LiquifyOpen, LiquifySettings, LiquifySource, LiquifyStep,
    LiquifyStroke as StepStroke, LiquifyTool as StepTool, LiquifyWorkspace, MeshSize, StrokeEvent,
};
use craft::ui::canvas::{PixelRect, RasterSource};
use craft::ui::dialog::{DialogId, HostedWorkspace, PromptAnswer, PromptChoice, StandardPrompt};
use craft::ui::primitives::Revision;
use craft::ui::runtime::memory::{SaveKey, saved_value, set_saved_value};
use egui::{Color32, ColorImage};
use photocraft_algo::liquify::{LiquifyField, LiquifyStroke, LiquifyTool, ProxyImage, auto_cell};
use photocraft_doc::{DocId, Document, LayerId};
use photocraft_engine::jobs::{JobEvent, JobId, JobOutcome};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::PhotocraftApp;

/// Longest side of the preview proxy (px).
const PROXY_SIDE: usize = 1600;

/// The saved slot of the brush and view settings; the workspace writes it on every change.
const REMEMBERED: SaveKey = SaveKey::new("photocraft.filter.liquify");

/// Changed rectangles the picture remembers for `damage`; a display older than this reads everything.
const DAMAGE_RING: usize = 64;

type Hosted = HostedWorkspace<LiquifyWorkspace>;

type Display = photocraft_engine::display_color::CanvasDisplay;

/// Final texture encoding of premultiplied working-space samples, as the canvas shows them: through
/// the document's display conversion, or straight to bytes when it has none (#10847).
fn encode_preview(display: Option<&Display>, samples: &[[f32; 4]], out: &mut [[u8; 4]]) {
    if let Some(display) = display {
        display.premultiplied_rgba8(samples, out);
    } else {
        for (rgba, pixel) in samples.iter().zip(out) {
            *pixel = rgba.map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
        }
    }
}

/// Native component sampling keeps the other components and opacity at the destination. Work
/// stays bounded by the dirty proxy/viewport rectangle; a dab never scans the full source.
#[allow(clippy::too_many_arguments)]
fn render_components(
    source: &Surface,
    source_bounds: Rect,
    field: &LiquifyField,
    scale: f64,
    target: &Value,
    bounds: Rect,
    dirty: Rect,
    out: &mut [[u8; 4]],
    display: Option<&Display>,
) -> bool {
    let Ok(Some(colors)) = photocraft_engine::color_channels::explicit(&json!({"target":target}), source.format().mode.color_channels()) else { return false };
    let width = bounds.width() as usize;
    if source_bounds.is_empty() || bounds.is_empty() || !scale.is_finite() || scale <= 0.0 || width.checked_mul(bounds.height() as usize) != Some(out.len()) {
        return false;
    }
    let fmt = source.format();
    let mut native = vec![0.0; fmt.channels()];
    let dirty = dirty.intersect(&bounds);
    // Bounded batches of working floats for the display conversion, as the RGB samplers use.
    const BATCH: usize = 256;
    let mut samples = [[0.0; 4]; BATCH];
    for y in dirty.y0..dirty.y1 {
        let start = (y - bounds.y0) as usize * width + (dirty.x0 - bounds.x0) as usize;
        let Some(row) = out.get_mut(start..start + dirty.width() as usize) else { return false };
        for (batch, dest) in row.chunks_mut(BATCH).enumerate() {
            for (offset, sample) in samples.iter_mut().take(dest.len()).enumerate() {
                let x = dirty.x0 + (batch * BATCH + offset) as i32;
                let px = f64::from(field.bounds.x0) + (f64::from(x.saturating_sub(source_bounds.x0)) + 0.5) * scale;
                let py = f64::from(field.bounds.y0) + (f64::from(y.saturating_sub(source_bounds.y0)) + 0.5) * scale;
                let displacement = field.sample(px, py);
                let sx = (f64::from(x) + displacement[0] / scale).clamp(f64::from(source_bounds.x0), f64::from(source_bounds.x1 - 1));
                let sy = (f64::from(y) + displacement[1] / scale).clamp(f64::from(source_bounds.y0), f64::from(source_bounds.y1 - 1));
                let (x0, y0) = (sx.floor() as i32, sy.floor() as i32);
                let (fx, fy) = ((sx - f64::from(x0)) as f32, (sy - f64::from(y0)) as f32);
                let taps = [
                    (x0, y0, (1.0 - fx) * (1.0 - fy)),
                    (x0.saturating_add(1).min(source_bounds.x1 - 1), y0, fx * (1.0 - fy)),
                    (x0, y0.saturating_add(1).min(source_bounds.y1 - 1), (1.0 - fx) * fy),
                    (x0.saturating_add(1).min(source_bounds.x1 - 1), y0.saturating_add(1).min(source_bounds.y1 - 1), fx * fy),
                ];
                let alpha_index = fmt.mode.color_channels();
                let alpha = |tx, ty| if fmt.alpha { source.sample_channel(tx, ty, alpha_index) } else { 1.0 };
                let warped_alpha: f32 = taps.iter().map(|(tx, ty, w)| alpha(*tx, *ty) * w).sum();
                for (channel, value) in native.iter_mut().enumerate() {
                    *value = if colors.contains(channel) {
                        if warped_alpha > 0.0 {
                            taps.iter().map(|(tx, ty, w)| source.sample_channel(*tx, *ty, channel) * alpha(*tx, *ty) * w).sum::<f32>() / warped_alpha
                        } else {
                            0.0
                        }
                    } else {
                        source.sample_channel(x, y, channel)
                    };
                }
                let rgba = photocraft_raster::to_rgba(&fmt, &native);
                let a = rgba[3].clamp(0.0, 1.0);
                *sample = [rgba[0] * a, rgba[1] * a, rgba[2] * a, a];
            }
            encode_preview(display, &samples[..dest.len()], dest);
        }
    }
    true
}

/// The tools that exist on both sides: the workspace's and the engine's. The one table both
/// directions read.
const TOOLS: [(StepTool, LiquifyTool); 11] = [
    (StepTool::ForwardWarp, LiquifyTool::ForwardWarp),
    (StepTool::Reconstruct, LiquifyTool::Reconstruct),
    (StepTool::Smooth, LiquifyTool::Smooth),
    (StepTool::TwirlClockwise, LiquifyTool::TwirlCw),
    (StepTool::TwirlCounterclockwise, LiquifyTool::TwirlCcw),
    (StepTool::Pucker, LiquifyTool::Pucker),
    (StepTool::Bloat, LiquifyTool::Bloat),
    (StepTool::PushLeft, LiquifyTool::PushLeft),
    (StepTool::Freeze, LiquifyTool::Freeze),
    (StepTool::Thaw, LiquifyTool::Thaw),
    (StepTool::FreezeLasso, LiquifyTool::LassoMask),
];

/// The whole-field operations and the engine tools that run them.
const GLOBALS: [(LiquifyTool, fn() -> LiquifyGlobal); 3] = [
    (LiquifyTool::FreezeAll, || LiquifyGlobal::MaskAll),
    (LiquifyTool::ThawAll, || LiquifyGlobal::MaskNone),
    (LiquifyTool::InvertFreeze, || LiquifyGlobal::InvertAll),
];

/// The engine's stroke for a workspace stroke; `None` for a tool that paints nothing (Hand, Zoom).
fn engine_stroke(s: &StepStroke) -> Option<LiquifyStroke> {
    let tool = TOOLS.iter().find(|(f, _)| *f == s.tool).map(|(_, a)| *a)?;
    Some(LiquifyStroke {
        tool,
        size: s.size,
        density: s.density,
        pressure: s.pressure,
        rate: s.rate,
        points: s.points.iter().map(|p| p.to_vec()).collect(),
        amount: s.amount,
    })
}

/// The engine's stroke for a whole-field operation.
fn global_stroke(g: &LiquifyGlobal) -> Option<LiquifyStroke> {
    match g {
        LiquifyGlobal::Reconstruct { amount, .. } => {
            let mut s = LiquifyStroke::new(LiquifyTool::ReconstructAll, 1.0);
            s.amount = Some(*amount);
            Some(s)
        }
        other => {
            let tool = GLOBALS.iter().find(|(_, make)| make() == *other).map(|(t, _)| *t)?;
            Some(LiquifyStroke::new(tool, 1.0))
        }
    }
}

/// The engine's strokes for recorded steps, in replay order.
fn strokes_of(steps: &[LiquifyStep]) -> Vec<LiquifyStroke> {
    steps
        .iter()
        .filter_map(|step| match step {
            LiquifyStep::Stroke(s) => engine_stroke(s),
            LiquifyStep::Global(g) => global_stroke(g),
            _ => None,
        })
        .collect()
}

/// `s` with its points moved by `by`: the workspace's picture starts at the selection's corner,
/// the engine's field at the document's (#30784).
fn moved(mut s: LiquifyStroke, by: [f64; 2]) -> LiquifyStroke {
    for p in &mut s.points {
        for (v, d) in p.iter_mut().zip(by) {
            *v += d;
        }
    }
    s
}

/// A workspace point in document coordinates: moved by the picture's corner `origin`.
fn doc_point(p: [f64; 3], origin: [f64; 2]) -> [f64; 3] {
    [p[0] + origin[0], p[1] + origin[1], p[2]]
}

/// The recorded step for an engine stroke (a smart filter's parameters opened again).
fn step_of(s: &LiquifyStroke) -> Option<LiquifyStep> {
    if s.tool == LiquifyTool::ReconstructAll {
        return Some(LiquifyStep::Global(LiquifyGlobal::reconstruct(s.amount.unwrap_or(100.0))));
    }
    if let Some((_, make)) = GLOBALS.iter().find(|(t, _)| *t == s.tool) {
        return Some(LiquifyStep::Global(make()));
    }
    let tool = TOOLS.iter().find(|(_, a)| *a == s.tool).map(|(f, _)| *f)?;
    let mut brush = LiquifyBrush::default();
    brush.size = s.size;
    brush.density = s.density;
    brush.pressure = s.pressure;
    brush.rate = s.rate;
    let points = s.points.iter().map(|p| [p.first().copied().unwrap_or(0.0), p.get(1).copied().unwrap_or(0.0), p.get(2).copied().unwrap_or(1.0)]).collect();
    let mut stroke = StepStroke::new(tool, &brush, points);
    stroke.amount = s.amount;
    Some(LiquifyStep::Stroke(stroke))
}

/// Whether a stroke of `tool` changes the freeze mask.
fn edits_mask(tool: LiquifyTool) -> bool {
    matches!(tool, LiquifyTool::Freeze | LiquifyTool::Thaw | LiquifyTool::LassoMask)
}

/// The selection a Liquify preview is shown through, as the engine applies it on OK
/// (`distort_cmds::mix_by_selection`): the result over the original by its coverage. On a smart
/// object with a filter mask it is that mask, which the engine shows every filter through.
struct PreviewSelection {
    mask: photocraft_doc::LayerMask,
    /// Coverage at each proxy pixel (row-major, the proxy's size).
    proxy: Vec<f32>,
    /// What shows where the mask hides the result, when that isn't the dialog's source: a filter
    /// mask shows the smart object's placed pixels, without any filter (`filter_mask::mix`). With
    /// its proxy, the same size as the dialog's.
    base: Option<(Surface, ProxyImage)>,
}

impl PreviewSelection {
    /// `sel` with its coverage sampled at `proxy`'s pixels. Kept even when every proxy pixel is
    /// selected: a gap narrower than a proxy pixel still shows in the source-resolution crop.
    fn new(mask: photocraft_doc::LayerMask, proxy: &ProxyImage, base: Option<Surface>) -> Self {
        let (bx, by, s) = (f64::from(proxy.bounds.x0), f64::from(proxy.bounds.y0), proxy.scale);
        let mut cov = Vec::with_capacity(proxy.w * proxy.h);
        for y in 0..proxy.h {
            let dy = (by + (y as f64 + 0.5) * s).floor() as i32;
            for x in 0..proxy.w {
                let dx = (bx + (x as f64 + 0.5) * s).floor() as i32;
                cov.push(mask.value(dx, dy).clamp(0.0, 1.0));
            }
        }
        let base = base.map(|b| {
            let p = ProxyImage::new(&b, proxy.bounds, PROXY_SIDE);
            (b, p)
        });
        PreviewSelection { mask, proxy: cov, base }
    }
}

/// `new` over `old` (both premultiplied RGBA8 as shown) by coverage `c`.
fn mix(new: [u8; 4], old: [u8; 4], c: f32) -> [u8; 4] {
    std::array::from_fn(|k| (f32::from(new[k]) * c + f32::from(old[k]) * (1.0 - c) + 0.5).clamp(0.0, 255.0) as u8)
}

fn union(a: Option<[usize; 4]>, b: [usize; 4]) -> Option<[usize; 4]> {
    if b[0] >= b[2] || b[1] >= b[3] {
        return a;
    }
    Some(match a {
        Some(a) => [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])],
        None => b,
    })
}

fn pixel_rect(r: Rect) -> PixelRect {
    PixelRect::new(r.x0, r.y0, r.x1, r.y1)
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The stroke in progress: its engine form, the last point applied and how many points of the
/// workspace's stroke have been applied.
struct Running {
    stroke: LiquifyStroke,
    last: [f64; 3],
    applied: usize,
}

/// The field, the proxy and the warped proxy picture. The workspace's source reads it from the
/// render thread while `take` writes it, so it sits behind one mutex.
struct Engine {
    canvas: Rect,
    /// The document area the workspace shows, its picture's (0, 0) at the corner: the selected
    /// pixels' bounding box, or the whole canvas (#30784). Strokes, the mesh, the freeze mask and
    /// the backdrop move by its corner; the field and the proxy stay over the whole canvas.
    view: Rect,
    cell: f64,
    field: LiquifyField,
    proxy: ProxyImage,
    source: Surface,
    target: Value,
    native_proxy: Option<Surface>,
    /// The document's display conversion, as the canvas uses it; `None` shows the working values
    /// as they are, as the canvas does then (#10847).
    display: Option<Arc<Display>>,
    /// The proxy through the field and the selection, premultiplied and converted for the monitor.
    out: Vec<[u8; 4]>,
    /// Proxy pixels to re-render (x0, y0, x1, y1).
    dirty: Option<[usize; 4]>,
    /// The undisplaced field drawn while Preview is off; it exists only then.
    identity: Option<LiquifyField>,
    preview: bool,
    selection: Option<PreviewSelection>,
    running: Option<Running>,
    /// Counts every change of the picture.
    revision: u64,
    /// Changes at or before this revision are no longer in `ring`.
    floor: u64,
    /// The document rectangles of the latest dabs, with the revision each produced.
    ring: Vec<(u64, PixelRect)>,
    /// Counts the changes of the freeze mask.
    mask_revision: u64,
}

// FullWindowCanvas retains tiles across workspace closes. Give each opening a
// separate revision range so its first read cannot reuse another layer's pixels.
// Within the range the damage ring still permits partial uploads during a stroke.
fn opening_revision() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed) << 32
}

impl Engine {
    /// The document position of the picture's (0, 0).
    fn origin(&self) -> [f64; 2] {
        [f64::from(self.view.x0), f64::from(self.view.y0)]
    }

    /// Marks the proxy pixels under `doc_rect` stale and records the change for `damage`.
    fn mark(&mut self, doc_rect: Rect, mask: bool) {
        if doc_rect.is_empty() {
            return;
        }
        self.dirty = union(self.dirty, self.proxy.proxy_rect(doc_rect));
        self.mask_revision += u64::from(mask);
        self.revision += 1;
        self.ring.push((self.revision, pixel_rect(doc_rect)));
        if self.ring.len() > DAMAGE_RING {
            self.floor = self.ring.remove(0).0;
        }
    }

    /// Everything changed: a display of any earlier revision reads the whole picture.
    fn invalidate(&mut self) {
        self.revision += 1;
        self.floor = self.revision;
        self.ring.clear();
    }

    /// Marks `doc_rect` and renders it.
    fn settle(&mut self, doc_rect: Rect, mask: bool) {
        self.mark(doc_rect, mask);
        self.render_dirty();
    }

    /// Re-renders the dirty proxy pixels into `out`.
    fn render_dirty(&mut self) {
        if let Some(r) = self.dirty.take() {
            self.render_proxy(r);
        }
    }

    /// Renders proxy pixels `r` through the field, then through the selection.
    fn render_proxy(&mut self, r: [usize; 4]) {
        let field = self.identity.as_ref().filter(|_| !self.preview).unwrap_or(&self.field);
        if let Some(source) = &self.native_proxy {
            let bounds = Rect::new(0, 0, self.proxy.w as i32, self.proxy.h as i32);
            let dirty = Rect::new(r[0] as i32, r[1] as i32, r[2] as i32, r[3] as i32);
            render_components(source, bounds, field, self.proxy.scale, &self.target, bounds, dirty, &mut self.out, self.display.as_deref());
        } else {
            let display = self.display.as_deref();
            self.proxy.render_mapped(field, r, &mut self.out, |samples, out| encode_preview(display, samples, out));
        }
        let Some(sel) = &self.selection else { return };
        let w = self.proxy.w;
        let (x0, x1) = (r[0].min(w), r[2].min(w));
        if x0 >= x1 {
            return;
        }
        let originals = sel.base.as_ref().map_or(&self.proxy.px, |(_, p)| &p.px);
        // The originals go through the same display conversion as the warped pixels, a row at a time.
        let mut old = vec![[0u8; 4]; x1 - x0];
        for y in r[1]..r[3].min(self.proxy.h) {
            let Some(row) = originals.get(y * w + x0..y * w + x1) else { continue };
            encode_preview(self.display.as_deref(), row, &mut old);
            for (x, old) in (x0..x1).zip(&old) {
                let i = y * w + x;
                if let (Some(c), Some(new)) = (sel.proxy.get(i), self.out.get_mut(i))
                    && *c < 1.0
                {
                    *new = mix(*new, *old, *c);
                }
            }
        }
    }

    /// Mixes the source-resolution preview's `dirty` pixels (document px, within `bounds`) in `buf`
    /// over the original by the selection.
    fn select_view(&self, buf: &mut [[u8; 4]], bounds: Rect, dirty: Rect) {
        let Some(sel) = &self.selection else { return };
        let (w, dw) = (bounds.width() as usize, dirty.width() as usize);
        // One row of originals at a time: the crop can be millions of pixels.
        let mut old = vec![[0.0f32; 4]; dw];
        let mut shown = vec![[0u8; 4]; dw];
        for y in dirty.y0..dirty.y1 {
            sel.base.as_ref().map_or(&self.source, |(b, _)| b).read_rgba_into(Rect::new(dirty.x0, y, dirty.x1, y + 1), &mut old);
            // Straight to premultiplied, as the preview's pixels are, then through the display.
            for o in &mut old {
                *o = [o[0] * o[3], o[1] * o[3], o[2] * o[3], o[3]];
            }
            encode_preview(self.display.as_deref(), &old, &mut shown);
            for x in dirty.x0..dirty.x1 {
                let c = sel.mask.value(x, y).clamp(0.0, 1.0);
                if c >= 1.0 {
                    continue;
                }
                let at = ((y - bounds.y0) as usize) * w + (x - bounds.x0) as usize;
                if let (Some(new), Some(o)) = (buf.get_mut(at), shown.get((x - dirty.x0) as usize)) {
                    *new = mix(*new, *o, c);
                }
            }
        }
    }

    /// Renders the whole proxy.
    fn upload(&mut self) {
        self.dirty = Some([0, 0, self.proxy.w, self.proxy.h]);
        self.render_dirty();
        self.invalidate();
    }

    /// Shows the picture through `display` (the canvas's conversion changed: another monitor or
    /// document profile): the whole preview is redrawn.
    fn set_display(&mut self, display: Option<Arc<Display>>) {
        self.display = display;
        self.upload();
    }

    /// Turns Preview on or off: the whole preview is redrawn with, or without, the warp.
    fn set_preview(&mut self, on: bool) {
        if on == self.preview {
            return;
        }
        self.identity = (!on).then(|| LiquifyField::new(self.canvas, self.cell));
        self.preview = on;
        self.upload();
    }

    /// Rebuilds the field from `strokes`, after undo, redo, Restore All and a cancelled stroke.
    fn rebuild(&mut self, strokes: &[LiquifyStroke]) {
        self.running = None;
        self.field = LiquifyField::from_strokes(self.canvas, self.cell, strokes);
        self.mask_revision += 1;
        self.upload();
    }

    /// Applies a whole-field operation.
    fn global(&mut self, g: &LiquifyGlobal) {
        let Some(s) = global_stroke(g) else { return };
        self.running = None;
        let d = self.field.apply_stroke(&s);
        self.settle(d, true);
    }

    /// Applies a stroke event to the field. The points are the ones the workspace recorded, so OK
    /// replays the same.
    fn stroke(&mut self, event: StrokeEvent) {
        match event {
            StrokeEvent::Begin(s) => {
                let origin = self.origin();
                let (Some(stroke), Some(&p)) = (engine_stroke(&s).map(|e| moved(e, origin)), s.points.first()) else { return };
                let p = doc_point(p, origin);
                let d = self.field.stroke_begin(&stroke, p);
                self.settle(d, edits_mask(stroke.tool));
                self.running = Some(Running { stroke, last: p, applied: 1 });
            }
            StrokeEvent::Update(s) => self.extend(&s, false),
            StrokeEvent::Commit(s) => self.extend(&s, true),
            // The Replay that follows a cancel rebuilds the field.
            _ => self.running = None,
        }
    }

    /// Continues the running stroke by the points of `s` it has not applied. `Update` carries only
    /// new points, `Commit` the whole stroke. A commit with no stroke running is a lasso polygon.
    fn extend(&mut self, s: &StepStroke, commit: bool) {
        let origin = self.origin();
        let Some(mut run) = self.running.take() else {
            if commit && let Some(stroke) = engine_stroke(s).map(|e| moved(e, origin)) {
                let d = self.field.apply_stroke(&stroke);
                self.settle(d, edits_mask(stroke.tool));
            }
            return;
        };
        let skip = if commit { run.applied } else { 0 };
        let stationary = run.stroke.tool.is_stationary();
        for p in s.points.iter().skip(skip).map(|&p| doc_point(p, origin)) {
            let d =
                if stationary { self.field.stroke_segment(&run.stroke, run.last, p) } else { self.field.stroke_segment_live(&run.stroke, run.last, p, 0.0) };
            self.mark(d, edits_mask(run.stroke.tool));
            run.last = p;
            run.applied += 1;
        }
        self.render_dirty();
        if !commit {
            self.running = Some(run);
        }
    }

    /// The field the picture is drawn through.
    fn shown_field(&self) -> &LiquifyField {
        self.identity.as_ref().filter(|_| !self.preview).unwrap_or(&self.field)
    }

    /// The picture's size.
    fn size(&self) -> PixelSize {
        PixelSize::new(self.view.width(), self.view.height())
    }

    /// The part of the picture that changed after revision `since`; `None` when it cannot tell.
    fn damage(&self, since: u64) -> Option<PixelRect> {
        if since < self.floor || since > self.revision {
            return None;
        }
        let changed = self.ring.iter().filter(|(r, _)| *r > since).fold(PixelRect::default(), |acc, (_, r)| acc.union(r));
        if changed.is_empty() {
            return Some(changed);
        }
        // Document pixels to the picture's.
        let (x, y) = (self.view.x0, self.view.y0);
        Some(PixelRect::new(changed.x0.saturating_sub(x), changed.y0.saturating_sub(y), changed.x1.saturating_sub(x), changed.y1.saturating_sub(y)))
    }

    /// Writes `region` of the picture into `out`, one texel per `factor` pixels. A factor at or
    /// above the proxy's scale reads the proxy; a finer one renders the region at full resolution.
    fn read(&self, region: PixelRect, factor: u32, out: &mut ColorImage) {
        let factor = factor.max(1) as i32;
        let [ow, oh] = out.size;
        let scale = self.proxy.scale;
        let coarse = factor >= (scale.floor() as i32).max(1);
        // The picture's pixels to the document's.
        let (vx, vy) = (self.view.x0, self.view.y0);
        let region = PixelRect::new(region.x0.saturating_add(vx), region.y0.saturating_add(vy), region.x1.saturating_add(vx), region.y1.saturating_add(vy));
        let render = Rect::new(region.x0, region.y0, region.x1, region.y1).intersect(&self.view);
        let mut detail = Vec::new();
        if !coarse && !render.is_empty() {
            let mut buf = vec![[0u8; 4]; render.width() as usize * render.height() as usize];
            let field = self.shown_field();
            let rendered = if self.native_proxy.is_some() {
                render_components(&self.source, self.canvas, field, 1.0, &self.target, render, render, &mut buf, self.display.as_deref())
            } else {
                let mut scratch = Vec::new();
                let display = self.display.as_deref();
                ProxyImage::render_full_resolution_mapped(&self.source, field, render, render, &mut buf, &mut scratch, |samples, out| {
                    encode_preview(display, samples, out);
                })
            };
            if rendered {
                self.select_view(&mut buf, render, render);
                detail = buf;
            }
        }
        let (pw, ph) = (self.proxy.w as i32, self.proxy.h as i32);
        for oy in 0..oh {
            let y = region.y0 + oy as i32 * factor;
            for ox in 0..ow {
                let x = region.x0 + ox as i32 * factor;
                let p = if !detail.is_empty() {
                    if x >= render.x0 && x < render.x1 && y >= render.y0 && y < render.y1 {
                        detail[(y - render.y0) as usize * render.width() as usize + (x - render.x0) as usize]
                    } else {
                        [0; 4]
                    }
                } else if pw == 0 || ph == 0 || x < self.view.x0 || x >= self.view.x1 || y < self.view.y0 || y >= self.view.y1 {
                    // Outside the shown box is transparent, as in the full-resolution branch.
                    [0; 4]
                } else {
                    // The texel's centre, kept inside the shown box: the proxy covers the whole canvas.
                    let yc = (y + factor / 2).clamp(self.view.y0, self.view.y1 - 1);
                    let xc = (x + factor / 2).clamp(self.view.x0, self.view.x1 - 1);
                    let py = (f64::from(yc - self.proxy.bounds.y0) / scale).floor().clamp(0.0, f64::from(ph - 1)) as usize;
                    let px = (f64::from(xc - self.proxy.bounds.x0) / scale).floor().clamp(0.0, f64::from(pw - 1)) as usize;
                    self.out.get(py * self.proxy.w + px).copied().unwrap_or([0; 4])
                };
                out.pixels[oy * ow + ox] = Color32::from_rgba_premultiplied(p[0], p[1], p[2], p[3]);
            }
        }
    }

    /// The freeze mask's texel in picture pixels, and the field node size it shows (the cell,
    /// rounded). The texel is the node size when the picture's corner sits on the node grid, as
    /// without a selection; otherwise the largest size that divides both, so each texel still
    /// shows one node and the mask lines up with the picture.
    fn mask_texel(&self) -> (i32, i32) {
        fn gcd(a: i32, b: i32) -> i32 {
            if b == 0 { a } else { gcd(b, a % b) }
        }
        let node = self.cell.round().clamp(1.0, f64::from(i32::MAX)) as i32;
        let dx = self.view.x0.saturating_sub(self.canvas.x0).saturating_abs();
        let dy = self.view.y0.saturating_sub(self.canvas.y0).saturating_abs();
        (gcd(gcd(node, dx), dy).max(1), node)
    }

    /// The displaced mesh Show Mesh draws at `size`.
    fn mesh(&self, size: MeshSize) -> LiquifyMesh {
        let cells = match size {
            MeshSize::Small => 64.0,
            MeshSize::Large => 24.0,
            _ => 40.0,
        };
        // Over the picture, in its coordinates: the nodes sit at the picture's corner and step.
        let c = self.view;
        let step = f64::from(c.width().max(c.height())) / cells;
        let columns = (f64::from(c.width()) / step).ceil() as usize + 1;
        let rows = (f64::from(c.height()) / step).ceil() as usize + 1;
        let field = self.shown_field();
        let mut points = Vec::with_capacity(columns * rows);
        for j in 0..rows {
            for i in 0..columns {
                let (x, y) = (i as f64 * step, j as f64 * step);
                let v = field.sample(f64::from(c.x0) + x, f64::from(c.y0) + y);
                points.push(Point::new(x + v[0], y + v[1]));
            }
        }
        LiquifyMesh::new(columns, rows, points)
    }
}

/// The backdrop the workspace shows, rendered by the app.
struct Backdrop {
    image: Option<BackdropPixels>,
    /// The Use the image shows, so a display change can load it again.
    of: Option<Option<u64>>,
    /// The document area the image covers: the workspace's picture (`Engine::view`).
    canvas: Rect,
    revision: u64,
}

/// Show Backdrop's picture over the workspace's picture (the shown box), premultiplied, as levels: the first at document resolution, each next one
/// box-averaged by 2 from the one before. A read at factor 2^n with a region on that level's grid is a copy of
/// level n's rows, so the backdrop costs no more to draw than a point-sampled copy while every texel stays the
/// average of the pixels it covers.
struct BackdropPixels {
    levels: Vec<Grid>,
}

/// Premultiplied pixels, row-major.
struct Grid {
    w: usize,
    h: usize,
    px: Vec<Color32>,
}

impl Grid {
    /// The average of the pixels in `x0..x1` × `y0..y1`; pixels outside the grid count as transparent.
    fn average(&self, x0: i32, y0: i32, x1: i32, y1: i32) -> Color32 {
        let area = i64::from(x1) - i64::from(x0);
        let area = area * (i64::from(y1) - i64::from(y0));
        if area <= 0 {
            return Color32::TRANSPARENT;
        }
        let clip = |v: i32, max: usize| v.clamp(0, max as i32) as usize;
        let (cx0, cx1, cy0, cy1) = (clip(x0, self.w), clip(x1, self.w), clip(y0, self.h), clip(y1, self.h));
        let mut sum = [0u64; 4];
        for row in self.px.chunks_exact(self.w.max(1)).take(cy1).skip(cy0) {
            for p in &row[cx0..cx1] {
                for (s, c) in sum.iter_mut().zip(p.to_array()) {
                    *s += u64::from(c);
                }
            }
        }
        let area = area as u64;
        let [r, g, b, a] = sum.map(|s| ((s + area / 2) / area) as u8);
        Color32::from_rgba_premultiplied(r, g, b, a)
    }

    /// This grid box-averaged by 2 each way; an odd last row or column counts the pixels past the edge as
    /// transparent, so its coverage stays partial as a read at level 0 would give it.
    fn halved(&self) -> Grid {
        let (w, h) = (self.w.div_ceil(2), self.h.div_ceil(2));
        let mut px = vec![Color32::TRANSPARENT; w * h];
        let fill = |y: usize, row: &mut [Color32]| {
            for (x, o) in row.iter_mut().enumerate() {
                let (x0, y0) = (x as i32 * 2, y as i32 * 2);
                *o = self.average(x0, y0, x0 + 2, y0 + 2);
            }
        };
        #[cfg(not(target_arch = "wasm32"))]
        {
            use rayon::prelude::*;
            px.par_chunks_mut(w.max(1)).enumerate().for_each(|(y, row)| fill(y, row));
        }
        #[cfg(target_arch = "wasm32")]
        px.chunks_mut(w.max(1)).enumerate().for_each(|(y, row)| fill(y, row));
        Grid { w, h, px }
    }
}

impl BackdropPixels {
    /// `px` (straight RGBA working values, `w` × `h`) premultiplied and converted for the monitor
    /// through `display` as the canvas shows them (#10847), with its halved levels down to one pixel.
    fn new(px: &[[f32; 4]], w: usize, h: usize, display: Option<&Display>) -> Option<BackdropPixels> {
        if w == 0 || h == 0 || w.checked_mul(h) != Some(px.len()) {
            return None;
        }
        let row = |(src, dst): (&[[f32; 4]], &mut [Color32])| {
            let premultiplied: Vec<[f32; 4]> = src
                .iter()
                .map(|p| {
                    let a = p[3].clamp(0.0, 1.0);
                    [p[0] * a, p[1] * a, p[2] * a, a]
                })
                .collect();
            let mut bytes = vec![[0u8; 4]; src.len()];
            encode_preview(display, &premultiplied, &mut bytes);
            for (d, b) in dst.iter_mut().zip(bytes) {
                *d = Color32::from_rgba_premultiplied(b[0], b[1], b[2], b[3]);
            }
        };
        let mut full = vec![Color32::TRANSPARENT; px.len()];
        #[cfg(not(target_arch = "wasm32"))]
        {
            use rayon::prelude::*;
            px.par_chunks(w).zip(full.par_chunks_mut(w)).for_each(row);
        }
        #[cfg(target_arch = "wasm32")]
        px.chunks(w).zip(full.chunks_mut(w)).for_each(row);
        let mut levels = vec![Grid { w, h, px: full }];
        while let Some(last) = levels.last().filter(|g| g.w > 1 || g.h > 1) {
            let next = last.halved();
            levels.push(next);
        }
        Some(BackdropPixels { levels })
    }

    /// Writes `region` (picture pixels, relative to the corner of `Engine::view`) into `out`, one texel per `factor`
    /// pixels, each the average of the pixels it covers.
    fn read(&self, region: PixelRect, factor: u32, out: &mut ColorImage) {
        let factor = factor.clamp(1, 1 << 30);
        // The coarsest level whose pixels tile the texels exactly: 2^n dividing `factor` and the region's corner,
        // so no texel takes in a document pixel outside its own footprint.
        let level = factor.trailing_zeros().min(region.x0.trailing_zeros()).min(region.y0.trailing_zeros()) as usize;
        let level = level.min(self.levels.len().saturating_sub(1));
        let Some(grid) = self.levels.get(level) else { return };
        let step = 1i32 << level;
        let per_texel = (factor >> level) as i32;
        let ow = out.size[0].max(1);
        let (gx, gy) = (region.x0.div_euclid(step), region.y0.div_euclid(step));
        let fill = |oy: usize, row: &mut [Color32]| {
            if per_texel == 1 {
                // Texel = level pixel: copy the part of the row inside the grid.
                row.fill(Color32::TRANSPARENT);
                let y = gy.saturating_add(oy as i32);
                if y < 0 || y as usize >= grid.h {
                    return;
                }
                let (from, to) = (gx.max(0), gx.saturating_add(row.len() as i32).min(grid.w as i32));
                if from < to {
                    let src = &grid.px[y as usize * grid.w..][from as usize..to as usize];
                    row[(from - gx) as usize..(to - gx) as usize].copy_from_slice(src);
                }
                return;
            }
            // The level pixels texel `i` from level pixel `start` covers.
            let cells = |start: i32, i: usize| {
                let c0 = start.saturating_add((i as i32).saturating_mul(per_texel));
                (c0, c0.saturating_add(per_texel))
            };
            let (y0, y1) = cells(gy, oy);
            for (ox, o) in row.iter_mut().enumerate() {
                let (x0, x1) = cells(gx, ox);
                *o = grid.average(x0, y0, x1, y1);
            }
        };
        #[cfg(not(target_arch = "wasm32"))]
        {
            use rayon::prelude::*;
            out.pixels.par_chunks_mut(ow).enumerate().for_each(|(y, row)| fill(y, row));
        }
        #[cfg(target_arch = "wasm32")]
        out.pixels.chunks_mut(ow).enumerate().for_each(|(y, row)| fill(y, row));
    }
}

/// The warped proxy as the workspace's picture.
struct PictureView(Arc<Mutex<Engine>>);

impl RasterSource for PictureView {
    fn size(&self) -> PixelSize {
        lock(&self.0).size()
    }

    fn revision(&self) -> Revision {
        Revision::new(lock(&self.0).revision)
    }

    fn damage(&self, since: Revision) -> Option<PixelRect> {
        lock(&self.0).damage(since.get())
    }

    fn read(&self, region: PixelRect, factor: u32, out: &mut ColorImage) {
        lock(&self.0).read(region, factor, out);
    }
}

/// The freeze mask: each texel is `mask_texel().0` picture pixels and lies inside one field node,
/// white with the frozen amount as alpha.
struct MaskView(Arc<Mutex<Engine>>);

impl RasterSource for MaskView {
    /// Enough texels to cover the picture.
    fn size(&self) -> PixelSize {
        let e = lock(&self.0);
        let texel = e.mask_texel().0.unsigned_abs();
        PixelSize::new(e.view.width().div_ceil(texel), e.view.height().div_ceil(texel))
    }

    fn revision(&self) -> Revision {
        Revision::new(lock(&self.0).mask_revision)
    }

    fn damage(&self, _since: Revision) -> Option<PixelRect> {
        None
    }

    fn read(&self, region: PixelRect, factor: u32, out: &mut ColorImage) {
        let e = lock(&self.0);
        let factor = factor.max(1) as i32;
        let [ow, oh] = out.size;
        let (texel, node) = e.mask_texel();
        // Texel (x, y) starts at document pixel (x, y) × texel past the picture's corner; it shows the node there.
        let node_at = |t: i32, corner: i32, origin: i32| t.saturating_mul(texel).saturating_add(corner).saturating_sub(origin).div_euclid(node);
        for oy in 0..oh {
            let y = node_at(region.y0 + oy as i32 * factor, e.view.y0, e.canvas.y0);
            for ox in 0..ow {
                let x = node_at(region.x0 + ox as i32 * factor, e.view.x0, e.canvas.x0);
                let inside = x >= 0 && y >= 0 && (x as usize) < e.field.w && (y as usize) < e.field.h;
                let a = if inside { e.field.freeze.get(y as usize * e.field.w + x as usize).copied().unwrap_or(0.0) } else { 0.0 };
                out.pixels[oy * ow + ox] = Color32::from_white_alpha((a.clamp(0.0, 1.0) * 255.0).round() as u8);
            }
        }
    }
}

/// The backdrop image over the workspace's picture (the shown box).
struct BackdropView(Arc<Mutex<Backdrop>>);

impl RasterSource for BackdropView {
    fn size(&self) -> PixelSize {
        let b = lock(&self.0);
        PixelSize::new(b.canvas.width(), b.canvas.height())
    }

    fn revision(&self) -> Revision {
        Revision::new(lock(&self.0).revision)
    }

    fn damage(&self, _since: Revision) -> Option<PixelRect> {
        None
    }

    fn read(&self, region: PixelRect, factor: u32, out: &mut ColorImage) {
        let b = lock(&self.0);
        let Some(img) = &b.image else {
            out.pixels.fill(Color32::TRANSPARENT);
            return;
        };
        // The image starts at the picture's corner, so the picture's pixels are the image's.
        img.read(region, factor, out);
    }
}

/// What PhotoCraft gives the Liquify workspace to show: the warped proxy, the freeze mask, the
/// displaced mesh, the backdrop and the layer names.
pub struct PcLiquifySource {
    picture: PictureView,
    mask: MaskView,
    mask_texel: u32,
    backdrop: Option<BackdropView>,
    layers: Vec<(u64, String)>,
}

impl LiquifySource for PcLiquifySource {
    fn picture(&self) -> &dyn RasterSource {
        &self.picture
    }

    fn freeze_mask(&self) -> Option<(&dyn RasterSource, u32)> {
        Some((&self.mask, self.mask_texel))
    }

    fn mesh(&self, size: MeshSize) -> Option<LiquifyMesh> {
        Some(lock(&self.picture.0).mesh(size))
    }

    fn backdrop(&self) -> Option<&dyn RasterSource> {
        self.backdrop.as_ref().map(|b| b as &dyn RasterSource)
    }

    fn layers(&self) -> Vec<(u64, String)> {
        self.layers.clone()
    }
}

/// The app's side of the open Liquify workspace: the document and layer it edits, the hosted
/// dialog's id, and the pixels it shows.
pub struct LiquifyApp {
    /// Document the workspace belongs to (#5115).
    pub document: DocId,
    /// The layer being liquified.
    pub layer: LayerId,
    /// The hosted workspace's id on the dialog host.
    pub(crate) id: DialogId,
    /// The smart filter being edited: OK updates it instead of adding a new Liquify filter.
    smart_filter: Option<usize>,
    commit_target: Value,
    engine: Arc<Mutex<Engine>>,
    backdrop: Arc<Mutex<Backdrop>>,
    layers: Vec<(u64, String)>,
    /// The background job applying the strokes of a held OK: OK is answered when it ends.
    applying: Option<JobId>,
    /// Holds off conversions of the document's samples while the workspace shows them (#10847):
    /// the engine refuses them until this is dropped with the workspace.
    _profile_conversion: Arc<()>,
}

impl LiquifyApp {
    /// A source over the current state, for `set_source`.
    fn source(&self) -> PcLiquifySource {
        let has_backdrop = lock(&self.backdrop).image.is_some();
        PcLiquifySource {
            picture: PictureView(self.engine.clone()),
            mask: MaskView(self.engine.clone()),
            mask_texel: lock(&self.engine).mask_texel().0.unsigned_abs(),
            backdrop: has_backdrop.then(|| BackdropView(self.backdrop.clone())),
            layers: self.layers.clone(),
        }
    }
}

#[derive(PartialEq)]
struct LockedPixels {
    doc: DocId,
    revision: u64,
    layer: LayerId,
}

fn locked_pixels(app: &PhotocraftApp) -> Option<LockedPixels> {
    let st = app.session.active()?;
    let layer = st.active_layer?;
    let l = st.doc.layer(layer)?;
    if !st.doc.effective_locks(layer).transparency || st.doc.is_background(layer) || !matches!(l.content, photocraft_doc::LayerContent::Raster(_)) {
        return None;
    }
    let (_, _, target) = crate::distort_ui::dialog_source(app, photocraft_engine::distort_cmds::LIQUIFY).ok()?;
    (target == "pixels").then_some(LockedPixels { doc: st.doc.id, revision: st.revision, layer })
}

/// Warn before opening the workspace. Synthetic input and playback have nobody to ask, so they open it at once and
/// get the warning next to the workspace, and in the status for input that drops the reply. A control-channel menu
/// click is asked like a person's click: the client answers the prompt with `ui.dialog.confirm` or cancels it. A
/// recorded stroke has no dialog to confirm.
pub(crate) fn request_open(app: &mut PhotocraftApp, ctx: &egui::Context) -> Result<Value, String> {
    let Some(target) = locked_pixels(app) else {
        open(app, ctx)?;
        return Ok(json!({"liquify": describe(app)}));
    };
    let message = tl!("Transparent pixels are locked on this layer. Liquify may give unexpected results at its edges.");
    if app.automation_input || app.programmatic_playback {
        open(app, ctx)?;
        // An injected shortcut drops the returned value, so the warning is also put in the status.
        app.ui.status = message.to_string();
        app.ui.status_error = false;
        return Ok(json!({"liquify": describe(app), "warning": message}));
    }
    let prompt = StandardPrompt::custom(message)
        .title(tl!("Liquify"))
        .icon(craft::behavior::IconId::new("warning"))
        .button(PromptChoice::Proceed, tl!("OK"))
        .button(PromptChoice::Cancel, tl!("Cancel"))
        .tag(target);
    super::alerts::open_prompt(app, prompt).map_err(|_| tl!("Answer the open question before starting Liquify.").to_owned())?;
    Ok(json!({"warning": message}))
}

pub(crate) fn answer_transparency_warning(app: &mut PhotocraftApp, ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(original) = answer.take_tag::<LockedPixels>() else { return false };
    if answer.choice == PromptChoice::Proceed {
        if locked_pixels(app).as_ref() != Some(&original) {
            super::alerts::report_error(app, tl!("Liquify could not open because the document or target changed."));
        } else if let Err(error) = open(app, ctx) {
            super::alerts::report_error(app, error);
        }
    }
    true
}

/// Opens the workspace on the active layer.
pub fn open(app: &mut PhotocraftApp, _ctx: &egui::Context) -> Result<DialogId, String> {
    let (layer, surf, target) = crate::distort_ui::dialog_source(app, photocraft_engine::distort_cmds::LIQUIFY)?;
    let canvas = app.session.active().ok_or("no document")?.doc.bounds();
    open_on(app, layer, surf.clone(), target, Vec::new(), auto_cell(canvas), None)
}

/// Re-opens Liquify smart filter `index` of smart object `layer` with its recorded strokes and
/// mesh size, previewing on the pixels below it; OK updates that filter
/// (`layer.smartFilter.setParams`).
pub fn open_smart_filter(app: &mut PhotocraftApp, _ctx: &egui::Context, layer: LayerId, index: usize) -> Result<DialogId, String> {
    use photocraft_engine::distort_cmds::{LIQUIFY, liquify_params};
    let st = app.session.active().ok_or("no document")?;
    let Some(photocraft_doc::LayerContent::Smart(sm)) = st.doc.layer(layer).map(|l| &l.content) else {
        return Err("the layer is not a smart object".into());
    };
    let filter = sm.smart_filters.get(index).ok_or("no such smart filter")?;
    if filter.command != LIQUIFY {
        return Err("the smart filter is not a Liquify filter".into());
    }
    let (strokes, cell) = liquify_params(LIQUIFY, &filter.params, st.doc.bounds()).map_err(|e| e.to_string())?;
    let surf = photocraft_engine::smart_cmds::render_below_filter(&st.doc, sm, index)
        .map_err(|e| e.to_string())?
        .ok_or("the smart object's contents are unavailable (missing linked file?)")?;
    open_on(app, layer, surf, json!("pixels"), strokes, cell, Some(index))
}

fn open_on(
    app: &mut PhotocraftApp,
    layer: LayerId,
    mut surf: Surface,
    target: Value,
    strokes: Vec<LiquifyStroke>,
    cell: f64,
    smart_filter: Option<usize>,
) -> Result<DialogId, String> {
    let st = app.session.active().ok_or("no document")?;
    let canvas = st.doc.bounds();
    let name = st.doc.layer(layer).map(|l| l.name.clone()).unwrap_or_default();
    let params = json!({"target":target});
    let channel = photocraft_engine::channel_cmds::gray_target(&params).is_some();
    // Only a new smart filter edits the filtered pixels below the filter mask. A targeted
    // layer mask or channel is edited directly, even on a smart object.
    if !channel
        && smart_filter.is_none()
        && let Some(photocraft_doc::LayerContent::Smart(sm)) = st.doc.layer(layer).map(|l| &l.content)
        && sm.filter_mask.is_some()
        && let Ok(Some(filtered)) = photocraft_engine::smart_cmds::render_below_filter(&st.doc, sm, sm.smart_filters.len())
    {
        surf = filtered;
    }
    let proxy = ProxyImage::new(&surf, canvas, PROXY_SIDE);
    let colors = photocraft_engine::color_channels::explicit(&params, surf.format().mode.color_channels()).map_err(|e| e.to_string())?;
    let native_proxy = colors.map(|_| crate::gallery_ui::reduce(&surf, canvas, proxy.scale as u32));
    let out = vec![[0u8; 4]; proxy.w * proxy.h];
    // A smart object's filter mask shows every filter through it, a new Liquify too, whatever is
    // selected (`smart_cmds::add_smart_filter`), over the placed pixels without any filter.
    // Otherwise a new Liquify goes through the selection; a smart filter being edited has none.
    // The workspace shows the selected pixels' bounding box inside the canvas (#30784); with no
    // selection, through a filter mask or for a smart filter edited again, the whole canvas.
    let mut view = canvas;
    let selection = match st.doc.layer(layer).map(|l| &l.content) {
        Some(photocraft_doc::LayerContent::Smart(sm)) if !channel && sm.filter_mask.is_some() => sm.filter_mask.clone().map(|mask| {
            let placed = photocraft_engine::smart_cmds::render_below_filter(&st.doc, sm, 0).ok().flatten();
            PreviewSelection::new(mask, &proxy, placed)
        }),
        _ => st.doc.selection.clone().filter(|_| smart_filter.is_none()).map(|sel| {
            view = selected_box(&sel, canvas);
            PreviewSelection::new(photocraft_doc::LayerMask { surface: sel, ..photocraft_doc::LayerMask::reveal_all() }, &proxy, None)
        }),
    };
    // Show Backdrop › Use: All Layers or one layer, bottom to top as Photoshop lists them.
    let layers: Vec<(u64, String)> = st.doc.walk().into_iter().map(|(_, _, l)| (l.id.0, l.name.clone())).collect();
    // A remembered Use that names a layer this document lacks (another document's) opens on All Layers.
    let ctx = app.ctx().clone();
    if let Some(mut stored) = saved_value::<Option<LiquifySettings>>(&ctx, &REMEMBERED)
        && let BackdropUse::Layer(id) = stored.backdrop
        && !layers.iter().any(|(layer, _)| *layer == id)
    {
        stored.backdrop = BackdropUse::AllLayers;
        set_saved_value(&ctx, &REMEMBERED, Some(stored));
    }
    let document = st.doc.id;
    let (display, _) = crate::canvas::canvas_display(app, &st.doc, None);
    // A smart filter edited again shows the whole canvas, so its strokes need no move.
    let steps: Vec<LiquifyStep> = strokes.iter().filter_map(step_of).collect();
    let size = [view.width(), view.height()];
    let field = LiquifyField::from_strokes(canvas, cell, &strokes);
    let initial = opening_revision();
    let mut engine = Engine {
        canvas,
        view,
        cell,
        field,
        proxy,
        source: surf,
        target: target.clone(),
        native_proxy,
        display,
        out,
        dirty: None,
        identity: None,
        preview: true,
        selection,
        running: None,
        revision: initial,
        floor: initial,
        ring: Vec::new(),
        mask_revision: initial,
    };
    engine.upload();
    let open = LiquifyOpen::new(size, name)
        .steps(steps)
        .navigation(crate::canvas::document_display::navigation(app))
        .checkerboard(crate::canvas::document_display::checkerboard(app).unwrap_or_default());
    let mut state = LiquifyApp {
        document,
        layer,
        id: DialogId::NULL,
        smart_filter,
        commit_target: target,
        engine: Arc::new(Mutex::new(engine)),
        backdrop: Arc::new(Mutex::new(Backdrop { image: None, of: None, canvas: view, revision: initial })),
        layers,
        applying: None,
        _profile_conversion: app.session.hold_profile_conversion(document),
    };
    let source: Arc<dyn LiquifySource> = Arc::new(state.source());
    // OK is held: a failed apply keeps the workspace open with the reason (`take`).
    let hosted = HostedWorkspace::new(LiquifyWorkspace::new(open).remember(REMEMBERED), source).held_ok();
    let id = app.framework.dialogs.open(hosted);
    state.id = id;
    app.liquify = Some(state);
    Ok(id)
}

/// The bounding box of `selection`'s selected pixels inside `canvas`; the whole canvas when none
/// is selected there, or when `canvas` spans too many tiles to scan.
fn selected_box(selection: &Surface, canvas: Rect) -> Rect {
    photocraft_compose::bounds::nonzero_bounds(selection, canvas).map(|r| r.intersect(&canvas)).filter(|r| !r.is_empty()).unwrap_or(canvas)
}

/// A `stroke` sent by automation to the open Liquify workspace (`filter.liquify` key `stroke`), with its points moved
/// from document coordinates to the workspace picture's, which start at the selection's corner (#30784). Any other
/// field or value comes back as it was.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn stroke_from_document(app: &PhotocraftApp, key: Option<&str>, field: &str, mut value: Value) -> Value {
    if key != Some("filter.liquify") || field != "stroke" {
        return value;
    }
    let Some(origin) = app.liquify.as_ref().map(|l| lock(&l.engine).origin()) else { return value };
    if origin == [0.0, 0.0] {
        return value;
    }
    for point in value.get_mut("points").and_then(Value::as_array_mut).into_iter().flatten() {
        for (v, by) in point.as_array_mut().into_iter().flatten().zip(origin) {
            if let Some(n) = v.as_f64() {
                *v = json!(n - by);
            }
        }
    }
    value
}

/// Applies what the workspace reported since the last call to the field, loads a backdrop it
/// asked for, and answers a held OK. Called once per frame after the dialog host ran.
pub(crate) fn take(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let Some(id) = app.liquify.as_ref().map(|l| l.id) else { return };
    let Some(hosted) = app.framework.dialogs.get_mut_by_id::<Hosted>(id) else {
        // Cancelled, or finished by the answer to OK.
        app.liquify = None;
        return;
    };
    let events = hosted.take_events();
    let done = hosted.take_ok();
    let mut wanted = refresh_display(app);
    if !events.is_empty()
        && let Some(l) = app.liquify.as_ref()
    {
        let mut engine = lock(&l.engine);
        for event in events {
            match event {
                LiquifyEvent::Stroke(e) => engine.stroke(e),
                LiquifyEvent::Global(g) => engine.global(&g),
                LiquifyEvent::Replay(steps) => {
                    let origin = engine.origin();
                    engine.rebuild(&strokes_of(&steps).into_iter().map(|s| moved(s, origin)).collect::<Vec<_>>());
                }
                LiquifyEvent::BackdropWanted(of) => wanted = Some(of),
                LiquifyEvent::Preview(on) => engine.set_preview(on),
                _ => {}
            }
        }
        ctx.request_repaint();
    }
    if let Some(of) = wanted {
        let canvas = app.liquify.as_ref().map(|l| lock(&l.engine).view);
        if let Some(canvas) = canvas {
            let image = load_backdrop(app, of, canvas);
            if let Some(l) = app.liquify.as_ref() {
                {
                    let mut b = lock(&l.backdrop);
                    b.image = image;
                    b.of = Some(of);
                    b.revision += 1;
                }
                let source: Arc<dyn LiquifySource> = Arc::new(l.source());
                if let Some(hosted) = app.framework.dialogs.get_mut_by_id::<Hosted>(id) {
                    hosted.set_source(source);
                }
            }
        }
    }
    if let Some(done) = done {
        match commit(app, &done) {
            // A background apply can still fail or be cancelled: OK waits for the job's end (`on_job_event`).
            Ok(Some(job)) => {
                if let Some(l) = app.liquify.as_mut() {
                    l.applying = Some(job);
                }
            }
            answer => answer_ok(app, id, answer.map(|_| ())),
        }
        ctx.request_repaint();
    }
}

/// Follows the canvas's display conversion (another monitor, or the document's profile assigned
/// anew): when it changed, the picture is redrawn through the new one, and the Use of a loaded
/// backdrop comes back to be loaded again (#10847).
fn refresh_display(app: &PhotocraftApp) -> Option<Option<u64>> {
    let l = app.liquify.as_ref()?;
    let st = app.session.active().filter(|st| st.doc.id == l.document)?;
    let (display, _) = crate::canvas::canvas_display(app, &st.doc, None);
    let mut engine = lock(&l.engine);
    if engine.display.as_ref().map(|d| d.key) == display.as_ref().map(|d| d.key) {
        return None;
    }
    engine.set_display(display);
    lock(&l.backdrop).of
}

/// A background apply of a held OK ended: applied closes the workspace, failed or cancelled keeps it open with its
/// strokes and the reason.
pub(crate) fn on_job_event(app: &mut PhotocraftApp, e: &JobEvent) {
    let Some(l) = app.liquify.as_mut().filter(|l| l.applying == Some(e.id)) else { return };
    l.applying = None;
    let id = l.id;
    let answer = match &e.outcome {
        JobOutcome::Done(_) => Ok(()),
        JobOutcome::Failed(err) => Err(err.clone()),
        JobOutcome::Cancelled => Err(tl!("Liquify was canceled before it was applied.").into()),
    };
    answer_ok(app, id, answer);
}

fn answer_ok(app: &mut PhotocraftApp, id: DialogId, answer: Result<(), String>) {
    if let Some(hosted) = app.framework.dialogs.get_mut_by_id::<Hosted>(id) {
        hosted.answer_ok(answer.map_err(Into::into));
    }
}

/// OK: runs `filter.liquify` with the recorded strokes (one history step). When the workspace
/// edits a smart filter, OK updates that filter instead (also when Restore All left no strokes).
/// `app.run` shows a failed command's error in the status bar, and `take` hands it to the
/// workspace. `Some` is the background job still applying it.
fn commit(app: &mut PhotocraftApp, done: &LiquifyDone) -> Result<Option<JobId>, String> {
    let l = app.liquify.as_ref().ok_or("Liquify is not open")?;
    if app.session.active().is_none_or(|st| st.doc.id != l.document) {
        return Err(tl!("Liquify belongs to a different document").to_string());
    }
    let (layer, smart_filter) = (l.layer, l.smart_filter);
    let target = l.commit_target.clone();
    let (cell, origin) = {
        let e = lock(&l.engine);
        (e.cell, e.origin())
    };
    // The workspace records its picture's coordinates; the command takes the document's.
    let strokes: Vec<LiquifyStroke> = strokes_of(&done.steps).into_iter().map(|s| moved(s, origin)).collect();
    if let Some(index) = smart_filter {
        let params = json!({"strokes": strokes, "meshSize": cell});
        return app.run("layer.smartFilter.setParams", json!({"layer": layer.0, "index": index, "params": params})).map(|r| crate::jobs_ui::pending_job(&r));
    }
    if strokes.is_empty() {
        return Ok(None);
    }
    let p = crate::distort_ui::with_filter_target(json!({"strokes": strokes, "meshSize": cell, "layer": layer.0}), &target);
    app.run("filter.liquify", p).map(|r| crate::jobs_ui::pending_job(&r))
}

/// Records a Forward Warp stroke through `points` (x, y, pressure) in the open workspace, as a drag with the
/// default brush would, and lets the app apply it. For tests of other panels that need a stroke to commit.
#[cfg(test)]
pub(crate) fn record_stroke(app: &mut PhotocraftApp, points: &[[f64; 3]]) {
    let ctx = app.ctx().clone();
    let brush = craft::imaging::ui::liquify::LiquifySettings::default().brush;
    let stroke = StepStroke::new(StepTool::ForwardWarp, &brush, points.to_vec());
    app.framework.dialogs.get_mut::<Hosted>().expect("the Liquify workspace is open").workspace_mut().perform(LiquifyStep::Stroke(stroke));
    take(app, &ctx);
}

/// What the open workspace is shown (picture, freeze mask, mesh, backdrop), for tests of other modules.
#[cfg(test)]
pub(crate) fn shown_source(app: &PhotocraftApp) -> Option<PcLiquifySource> {
    app.liquify.as_ref().map(LiquifyApp::source)
}

/// The reply of `filter.liquify` while the workspace is open: the app's facts, with the steps
/// so far and the redo depth from the workspace.
pub(crate) fn describe(app: &PhotocraftApp) -> Option<Value> {
    let l = app.liquify.as_ref()?;
    let strokes = app.framework.dialogs.get_by_id::<Hosted>(l.id).map_or(0, |h| h.workspace().session().len());
    let redo = app.framework.dialogs.get_by_id::<Hosted>(l.id).map_or(0, |h| h.workspace().redo_len());
    let e = lock(&l.engine);
    Some(json!({
        "document": l.document.0,
        "layer": l.layer.0,
        "strokes": strokes,
        "redo": redo,
        "meshSize": e.cell,
        // The workspace's own checkbox: the engine's follows at the next pass.
        "preview": app.framework.dialogs.get_by_id::<Hosted>(l.id).map_or(e.preview, |h| h.workspace().preview()),
        "maxDisplacement": e.field.max_displacement(),
        "proxy": [e.proxy.w, e.proxy.h],
        "smartFilter": l.smart_filter,
    }))
}

/// The backdrop for Show Backdrop › Use `of`: the document as it is (All Layers, the liquified
/// layer's own pixels included, as in Photoshop) or that one layer alone. A layer that is gone
/// shows All Layers.
fn load_backdrop(app: &PhotocraftApp, of: Option<u64>, canvas: Rect) -> Option<BackdropPixels> {
    let st = app.session.active()?;
    let buf = photocraft_compose::render(&backdrop_doc(&st.doc, of), canvas);
    let (display, _) = crate::canvas::canvas_display(app, &st.doc, None);
    BackdropPixels::new(&buf.px, canvas.width() as usize, canvas.height() as usize, display.as_deref())
}

/// The document [`load_backdrop`] renders for Use `of`.
fn backdrop_doc(doc: &Document, of: Option<u64>) -> std::borrow::Cow<'_, Document> {
    match of.map(LayerId).filter(|id| doc.layer(*id).is_some()) {
        Some(id) => {
            let mut d = doc.clone();
            crate::transform_tool::solo_layer(&mut d.layers, id);
            // A hidden layer, or one in a hidden group, shows too: Use lists every layer.
            reveal(&mut d.layers, id);
            std::borrow::Cow::Owned(d)
        }
        None => std::borrow::Cow::Borrowed(doc),
    }
}

/// Makes layer `id` and the groups holding it visible; whether it was found.
fn reveal(layers: &mut [photocraft_doc::Layer], id: LayerId) -> bool {
    layers.iter_mut().any(|l| {
        let found = l.id == id
            || match &mut l.content {
                photocraft_doc::LayerContent::Group(g) => reveal(&mut g.children, id),
                _ => false,
            };
        if found {
            l.visible = true;
        }
        found
    })
}

#[cfg(test)]
mod tests;

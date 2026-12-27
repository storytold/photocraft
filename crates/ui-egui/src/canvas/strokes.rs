use photocraft_engine::brush_cmds::LiveStrokeExt;
use photocraft_engine::presets::PresetsExt;
use photocraft_engine::retouch_cmds::LiveRetouchExt;
use std::sync::Arc;

use craft::behavior::PixelSize;
use craft::ui::canvas::{PixelRect, RasterSource};
use craft::ui::primitives::Revision;
use egui::{Color32, ColorImage};

use super::PhotocraftApp;
use super::display::{canvas_display, display_image};
use super::gpu_dabs::{self, GpuUi};
use super::paint_thread::{Finishing, GpuMode, PaintThread, Step, Wait};
use super::paint_tool::PaintStroke;
use super::textures::shown_as_document;
use crate::state::{Tool, UiState};
use photocraft_geom::Rect as DRect;
use serde_json::json;

/// The clone overlay's pixels for the last hover point, kept because the dab coverage and
/// `clone_preview_periodic` are the expensive part and the key includes the hover point.
pub(crate) struct ClonePreviewCache {
    pub(super) key: String,
    // Reopening a file can retain its document id and revision; distinguish its new snapshot.
    // A weak reference detects that replacement without keeping a closed image's pixels alive.
    source_document: Option<std::sync::Weak<photocraft_doc::Document>>,
    /// The brush a clipped overlay took its coverage from: a hardness or tip change redraws it.
    pub(super) brush: Option<photocraft_paint::BrushSettings>,
    /// The document area the pixels cover.
    pub(super) rect: DRect,
    /// The overlay as it shows: opacity, invert, blend and the coverage clip are in the pixels.
    pub(super) pixels: Arc<ColorImage>,
    /// Counts the rebuilds, so the source's revision changes with the pixels.
    pub(super) revision: u64,
}

/// The clone overlay as a raster source: the source image under the brush, with its place in the
/// document. The display that shows it maps its pixels onto `corners`.
pub(crate) struct CloneSource {
    /// The document-space corners of the dab rect, in the order of the unit square's: top left,
    /// top right, bottom right, bottom left.
    pub(crate) corners: [[f64; 2]; 4],
    pixels: Arc<ColorImage>,
    revision: Revision,
}

impl RasterSource for CloneSource {
    fn size(&self) -> PixelSize {
        let [w, h] = self.pixels.size;
        PixelSize::new(u32::try_from(w).unwrap_or(u32::MAX), u32::try_from(h).unwrap_or(u32::MAX))
    }

    fn revision(&self) -> Revision {
        self.revision
    }

    /// The overlay is rebuilt whole when it changes, so a display always reads everything.
    fn damage(&self, _since: Revision) -> Option<PixelRect> {
        None
    }

    fn read(&self, region: PixelRect, factor: u32, out: &mut ColorImage) {
        let factor = usize::try_from(factor.max(1)).unwrap_or(1);
        let [w, h] = self.pixels.size;
        let [out_w, out_h] = out.size;
        for oy in 0..out_h {
            for ox in 0..out_w {
                let sx = i64::from(region.x0) + (ox * factor) as i64;
                let sy = i64::from(region.y0) + (oy * factor) as i64;
                let px = match (usize::try_from(sx), usize::try_from(sy)) {
                    (Ok(x), Ok(y)) if x < w && y < h => self.pixels.pixels.get(y * w + x).copied().unwrap_or(Color32::TRANSPARENT),
                    _ => Color32::TRANSPARENT,
                };
                if let Some(dst) = out.pixels.get_mut(oy * out_w + ox) {
                    *dst = px;
                }
            }
        }
    }
}

/// The most document pixels one dab's coverage is rendered over for the overlay: a 1000 px brush,
/// the largest the overlay draws, at hardness 0 reaches about 1.73 × its radius (`tip_reach`).
const CLONE_PREVIEW_MAX_PIXELS: u64 = 1800 * 1800;

/// The largest side `retouch_cmds::clone_preview_periodic` samples, for the overlay's area and for
/// the source area it reads (`Mapping::source_rect`: the overlay's, mapped, with a 2 px apron).
pub(super) const CLONE_PREVIEW_MAX_SIDE: u32 = 1024;

/// The coverage of one dab of `brush` at `at` at full flow, with its tip, angle, roundness and
/// hardness (a soft tip reaches past its radius); the overlay ignores Opacity and Flow. The area
/// it covers and its `width × height` coverage values in 0..1. A very large soft tip, or a source
/// the Clone Source panel scales down (which reads a larger area than it covers), is cropped
/// around `at` to the sampling budget, keeping the middle of the dab.
fn clone_dab_coverage(
    brush: &photocraft_paint::BrushSettings,
    at: [f64; 2],
    map: &photocraft_engine::presets::clone_source::Mapping,
) -> Option<(DRect, Vec<f32>)> {
    let brush = photocraft_paint::BrushSettings { opacity: 1.0, flow: 1.0, erase: false, ..brush.clone() };
    let stroke = photocraft_paint::Stroke { brush, points: vec![photocraft_paint::StrokePoint::new(at[0], at[1], 1.0)] };
    let (rect, cov) = photocraft_paint::retouch::stroke_coverage_within(&stroke, CLONE_PREVIEW_MAX_PIXELS)?;
    let fits = |r: DRect| r.width() <= CLONE_PREVIEW_MAX_SIDE && r.height() <= CLONE_PREVIEW_MAX_SIDE;
    let (cx, cy) = (at[0].floor() as i32, at[1].floor() as i32);
    let around = |half: i32| rect.intersect(&DRect::new(cx.saturating_sub(half), cy.saturating_sub(half), cx.saturating_add(half), cy.saturating_add(half)));
    // The source area scales with the overlay's: shrink by what overflows, a few times for the
    // apron's rounding.
    let mut half = i32::try_from((CLONE_PREVIEW_MAX_SIDE - 4) / 2).unwrap_or(510);
    let mut window = around(half);
    for _ in 0..8 {
        let src = map.source_rect(window);
        if fits(window) && fits(src) {
            break;
        }
        let over = f64::from(src.width().max(src.height())) / f64::from(CLONE_PREVIEW_MAX_SIDE - 4);
        half = ((f64::from(half) / over.max(1.0)).floor() as i32).saturating_sub(2).max(1);
        window = around(half);
    }
    if window.is_empty() || !fits(window) || !fits(map.source_rect(window)) {
        return None;
    }
    if window == rect {
        return Some((rect, cov));
    }
    let stride = rect.width() as usize;
    let mut cropped = Vec::with_capacity(window.width() as usize * window.height() as usize);
    for y in window.y0..window.y1 {
        let row = (y - rect.y0) as usize * stride;
        let from = row + (window.x0 - rect.x0) as usize;
        cropped.extend_from_slice(cov.get(from..from + window.width() as usize)?);
    }
    Some((window, cropped))
}

/// The transient source image beneath the brush outline at document point `at`; never part of the
/// document render. The Clone Source panel drives the Clone Stamp and the Healing Brush alike, so
/// both show it. `None` when the overlay is off, hidden by Auto Hide during a stroke, or there is
/// nothing to show; the pixels are rebuilt only when the key (document, revision, hover point,
/// source mapping and document, overlay settings) changes.
///
/// PLAN: the contract's `(app, at)` has no display argument, so the overlay is drawn for the main
/// display's colour management; a second window on another monitor shows it through the main one's.
pub(crate) fn clone_source(app: &mut PhotocraftApp, at: [f64; 2]) -> Option<CloneSource> {
    use photocraft_engine::presets::clone_source::overlay_blend;
    let overlay = app.session.presets().clone.overlay.clone();
    let tool = app.ui.tool;
    if !matches!(tool, Tool::CloneStamp | Tool::Healing) || !overlay.show || (overlay.auto_hide && super::paint_tool::stroking(app).is_some()) {
        return None;
    }
    let slot = app.session.presets().clone.active().clone();
    let map = crate::preset_panels::clone_mapping_at(app, Some(at))?;
    let radius = f64::from(app.session.tools.brush.size) / 2.0;
    if !radius.is_finite() || radius <= 0.0 || radius > 500.0 || !at.iter().all(|v| v.is_finite() && v.abs() < 1_000_000.0) {
        return None;
    }
    // Both tools repeat source reads in Pattern Preview; this also refreshes a stationary hover.
    let wrap = app.ui.view.pattern_preview;
    let ignore_adjustments = tool == Tool::Healing && app.ui.tool_options.healing_ignore_adjustments;
    let st = app.session.active()?;
    let target = paint_target(app);
    if slot.document.is_some_and(|id| id != st.doc.id) && photocraft_engine::channel_cmds::gray_target(&json!({"target": target})).is_some() {
        // Strokes reject these cross-document targets, including a mask selected only in the UI.
        return None;
    }
    let source_revision =
        slot.document.and_then(|id| app.session.documents().iter().find(|st| st.doc.id == id)).map(|st| (st.doc.id, st.revision, st.active_layer));
    let source_document = slot.document.and_then(|id| app.session.documents().iter().find(|st| st.doc.id == id)).map(|st| Arc::downgrade(&st.doc));
    let (display, display_key) = canvas_display(app, &st.doc, None);
    // The overlay shows the source at full strength whatever the brush Opacity and Flow; only the
    // panel's overlay Opacity applies (measured in #13177).
    let key = format!(
        "{tool:?}:{source_revision:?}:{:?}:{}:{:?}:{:?}:{map:?}:{:?}:{}:{ignore_adjustments}:{}:{}:{}:{wrap}:{}:{}:{}",
        st.doc.id,
        st.revision,
        st.active_layer,
        at.map(f64::to_bits),
        slot.layer,
        app.ui.tool_options.clone_sample,
        display_key,
        overlay.invert,
        overlay.blend,
        overlay.clipped,
        overlay.opacity.to_bits(),
        radius.to_bits()
    );
    let brush = overlay.clipped.then_some(&*app.session.tools.brush);
    if app.clone_preview.as_ref().is_none_or(|c| {
        let same_source = match (&c.source_document, &source_document) {
            (Some(a), Some(b)) => std::sync::Weak::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        c.key != key || c.brush.as_ref() != brush || !same_source
    }) {
        // Clipped (Photoshop's default): the dab the tool paints here, so a soft brush previews
        // soft and a shaped tip keeps its outline. Unclipped: the brush's whole square.
        let (rect, coverage) = match brush {
            Some(b) => {
                let (rect, coverage) = clone_dab_coverage(b, at, &map)?;
                (rect, Some(coverage))
            }
            None => (
                DRect::new((at[0] - radius).floor() as i32, (at[1] - radius).floor() as i32, (at[0] + radius).ceil() as i32, (at[1] + radius).ceil() as i32),
                None,
            ),
        };
        let mut buf = if tool == Tool::Healing {
            photocraft_engine::retouch_cmds::healing_preview_with_options(&app.session, rect, &map, &app.ui.tool_options.clone_sample, wrap, ignore_adjustments)
        } else {
            photocraft_engine::retouch_cmds::clone_preview_periodic(&app.session, rect, &map, &app.ui.tool_options.clone_sample, wrap)
        }
        .ok()?;
        if overlay.invert {
            for px in &mut buf.px {
                for c in px.iter_mut().take(3) {
                    *c = 1.0 - *c;
                }
            }
        }
        // Darken, Lighten and Difference mix the source with the image under the brush (the
        // composite, whatever Sample reads), so Difference turns black where they line up.
        if overlay.blend != "normal" {
            let under = photocraft_engine::retouch_cmds::clone_destination_preview(&app.session, rect, wrap).ok()?;
            for (px, d) in buf.px.iter_mut().zip(&under.px) {
                *px = overlay_blend(&overlay.blend, *px, *d);
            }
        }
        if let Some(coverage) = &coverage {
            for (px, c) in buf.px.iter_mut().zip(coverage) {
                px[3] *= c.clamp(0.0, 1.0);
            }
        }
        let mut image = display_image(display.as_deref(), &buf);
        // The overlay's opacity, in the pixels: the display that shows them applies none.
        let alpha = f32::from((overlay.opacity.clamp(0.0, 100.0) * 2.55).round() as u8) / 255.0;
        for px in &mut image.pixels {
            *px = px.gamma_multiply(alpha);
        }
        let brush = brush.cloned();
        let revision = app.clone_preview.as_ref().map_or(0, |c| c.revision + 1);
        app.clone_preview = Some(ClonePreviewCache { key, source_document, brush, rect, pixels: Arc::new(image), revision });
    }
    let cache = app.clone_preview.as_ref()?;
    let r = cache.rect;
    let (x0, y0, x1, y1) = (f64::from(r.x0), f64::from(r.y0), f64::from(r.x1), f64::from(r.y1));
    Some(CloneSource { corners: [[x0, y0], [x1, y0], [x1, y1], [x0, y1]], pixels: Arc::clone(&cache.pixels), revision: Revision::of(&cache.revision) })
}

/// The engine's live stroke of a tool: the Brush, Pencil and Eraser paint dabs; the Clone Stamp,
/// Healing Brush and History Brush composite their source.
pub(super) enum EngineStroke {
    Brush(Box<photocraft_engine::brush_cmds::LiveStroke>),
    Retouch(Box<photocraft_engine::retouch_cmds::LiveRetouch>),
    Dab(Box<photocraft_engine::retouch_cmds::LiveDab>),
    Mixer(Box<photocraft_engine::brush_cmds::mixer_live::LiveMixer>),
}

impl EngineStroke {
    fn auto_erase_background(&self) -> Option<bool> {
        match self {
            Self::Brush(stroke) => stroke.auto_erase_background,
            _ => None,
        }
    }

    /// The brush engine's strokes can change while the pointer is held still (see
    /// `LiveStroke::wants_time`); of the retouch strokes only the History Brush's Airbrush does (and
    /// the Eraser's Erase to History with Airbrush, #18659), and a Dodge or Burn stroke with the
    /// brush's Airbrush build-up on keeps laying dabs while the pointer is held (#12682, #12665).
    pub(super) fn wants_time(&self) -> bool {
        match self {
            EngineStroke::Brush(l) => l.wants_time(),
            EngineStroke::Mixer(l) => l.wants_time(),
            EngineStroke::Retouch(l) => l.wants_time(),
            EngineStroke::Dab(l) => l.wants_time(),
        }
    }

    pub(crate) fn doc(&self) -> &std::sync::Arc<photocraft_doc::Document> {
        match self {
            Self::Brush(s) => &s.doc,
            Self::Retouch(s) => &s.doc,
            Self::Dab(s) => &s.doc,
            Self::Mixer(s) => &s.doc,
        }
    }
    fn bounds(&self) -> DRect {
        match self {
            Self::Brush(s) => s.bounds(),
            Self::Retouch(s) => s.bounds(),
            Self::Dab(s) => s.bounds(),
            Self::Mixer(s) => s.bounds(),
        }
    }
    /// Include live gradient relayout in the first update; other live tools use their bounds.
    fn initial_damage(&self) -> DRect {
        match self {
            Self::Brush(stroke) => stroke.initial_damage(),
            Self::Retouch(stroke) => stroke.initial_damage(),
            _ => self.bounds(),
        }
    }
    pub(super) fn push(&mut self, pts: &[photocraft_engine::paint::StrokePoint]) -> photocraft_engine::Result<DRect> {
        match self {
            Self::Brush(s) => s.push(pts),
            Self::Retouch(s) => s.push(pts),
            Self::Dab(s) => s.push(pts),
            Self::Mixer(s) => s.push(pts),
        }
    }
    /// The jitter seed the commit must reuse (the Clone Stamp's comes from the session brush).
    fn seed(&self) -> Option<u64> {
        match self {
            Self::Brush(s) => Some(s.seed),
            Self::Mixer(s) => Some(s.seed),
            Self::Retouch(_) => None,
            Self::Dab(_) => None,
        }
    }
}

/// A stroke shown while it is drawn: the engine renders the real result onto a copy of the
/// document, on a thread of its own (`PaintThread`), and the canvas redraws only what each step
/// changed.
pub(crate) struct LiveStroke {
    pub(super) preview_failed: bool,
    pub(super) paint: PaintThread,
    /// The jitter seed the commit must reuse (`EngineStroke::seed`).
    pub(super) seed: Option<u64>,
    auto_erase_background: Option<bool>,
    pub(super) doc: photocraft_doc::DocId,
    revision: u64,
    /// Preview key of the stroke; step `n` displays as `key + n`.
    pub(super) key: u64,
    /// Damage of each step (step 0 = the document before the stroke).
    pub(super) damage: Vec<DRect>,
    /// Drag points rendered so far.
    fed: usize,
    /// The Smoothing the stroke is drawn with: the session brush's when it began. Smoothing changed during the drag
    /// (⌥+digit) leaves it alone, and its pixels are still the ones the commit takes.
    smoothing: photocraft_paint::Smoothing,
    /// A stroke whose dabs the GPU draws (`gpu_dabs`): the canvas's side of it. It holds the
    /// stroke's external mask in the compositor and clears it when dropped.
    pub(super) gpu: Option<GpuUi>,
}

/// The previous Pencil decision belongs to the exact paint target that produced its endpoint.
#[derive(Clone, Debug)]
pub(crate) struct PencilAutoEraseChain {
    target: (photocraft_doc::DocId, Option<photocraft_doc::LayerId>, serde_json::Value),
    background: Option<bool>,
}

impl PencilAutoEraseChain {
    pub(super) fn at_press(app: &PhotocraftApp, connecting: bool) -> Option<Self> {
        let st = app.session.active().filter(|st| st.symmetry.is_none())?;
        let target = (st.doc.id, st.active_layer, paint_target(app));
        let background = app.pencil_auto_erase_chain.as_ref().filter(|chain| connecting && chain.target == target).and_then(|chain| chain.background);
        Some(Self { target, background })
    }
}

impl LiveStroke {
    /// A GPU stroke the canvas no longer draws with the GPU compositor (see `gpu_dabs::drawn_on_gpu`).
    fn gpu_lost(&self, gpu: Option<&crate::gpu_canvas::GpuCanvas>, path: &crate::render_path::RenderPath) -> bool {
        self.gpu.is_some() && !gpu_dabs::drawn_on_gpu(gpu, path, self.doc)
    }

    /// A GPU stroke: do the work of the steps the canvas just took, which stamps their dabs and asks
    /// for the tiles that went calm, before the canvas draws those steps. `Some(why)` when the GPU
    /// couldn't.
    fn run_gpu_work(&mut self) -> Option<String> {
        let work = self.paint.take_gpu_work();
        let done = self.gpu.as_mut()?.run(work, false);
        if done.is_ok() {
            self.paint.readback_asked();
        }
        done.err()
    }

    /// Drag points handed to the stroke so far (tests).
    #[cfg(test)]
    pub(crate) fn fed(&self) -> usize {
        self.fed
    }

    /// Steps painted so far, plus the document before the stroke (tests).
    #[cfg(test)]
    pub(crate) fn damage_len(&self) -> usize {
        self.damage.len()
    }

    /// The document as the stroke last painted it.
    pub(crate) fn doc(&self) -> &std::sync::Arc<photocraft_doc::Document> {
        &self.paint.shown().doc
    }

    /// See `EngineStroke::wants_time`.
    pub(super) fn wants_time(&self) -> bool {
        self.paint.shown().wants_time
    }

    /// See `photocraft_engine::brush_cmds::LiveStroke::smoothing_string`.
    pub(crate) fn smoothing_string(&self) -> Option<([f64; 2], [f64; 2])> {
        self.paint.shown().smoothing_string
    }

    /// See `photocraft_engine::brush_cmds::LiveStroke::pulled_string`.
    pub(crate) fn pulled_string(&self) -> Option<([f64; 2], f64)> {
        self.paint.shown().pulled_string
    }

    pub(super) fn display_key(&self) -> u64 {
        self.key + self.damage.len() as u64
    }

    /// What changed since the canvas showed preview `key` (0 = the document before the stroke).
    pub(super) fn since(&self, key: u64) -> Option<DRect> {
        let seen = if key == 0 { 0 } else { usize::try_from(key.checked_sub(self.key)?).ok()? };
        Some(self.damage.get(seen..)?.iter().fold(DRect::EMPTY, |a, r| a.union(r)))
    }
}

/// A live stroke whose pixels its commit took over (`"fromLive"`): document `doc` at `revision`
/// holds exactly the live stroke's last step, so a cache that showed step `n` of it only misses
/// the steps after `n` (step 0 = the document before the stroke: everything).
pub(crate) struct CommittedStroke {
    pub(crate) doc: photocraft_doc::DocId,
    pub(crate) revision: u64,
    key: u64,
    damage: Vec<DRect>,
    /// What the commit repaints beyond the stroke whatever a cache showed: the layer's whole
    /// composite when effects laid out over its frame moved with it (a Gradient Overlay spans the
    /// grown layer, #4053; `photocraft_compose::relayout_damage`).
    pub(super) relayout: DRect,
}

impl CommittedStroke {
    #[cfg(test)]
    pub(crate) fn for_test(key: u64, damage: Vec<DRect>) -> Self {
        Self { doc: photocraft_doc::DocId(0), revision: 0, key, damage, relayout: DRect::EMPTY }
    }

    /// The raw preview key of the live stroke's last step: what a cache showed at release.
    #[cfg(test)]
    pub(crate) fn last_key(&self) -> u64 {
        self.key + self.damage.len() as u64
    }

    /// What a cache that showed raw preview `key` of this stroke at the revision before misses.
    pub(crate) fn since(&self, key: u64) -> Option<DRect> {
        let seen = if key == 0 { 0 } else { usize::try_from(key.checked_sub(self.key)?).ok()? };
        Some(self.damage.get(seen..)?.iter().fold(DRect::EMPTY, |a, r| a.union(r)))
    }
}

/// What a stroke's thread made of it at pen-up (`PaintThread::finish_with`).
pub(super) struct Settled {
    /// The damage of the steps painted after the last one the canvas took; `None` when one failed
    /// or the thread stopped mid-step: the commit then renders the stroke itself.
    damage: Option<Vec<DRect>>,
    /// The Brush's commit, to offer the command; `None` for any other stroke.
    commit: Option<photocraft_engine::Result<photocraft_engine::brush_cmds::LiveCommit>>,
    /// What an overlay stroke showed without the commit's dither (`LiveStroke::overlay_bounds`).
    undithered: DRect,
}

impl Settled {
    /// Runs on the stroke's thread: the whole-stroke composite of the commit is the slow part.
    fn of(steps: Vec<Step>, stroke: Option<EngineStroke>) -> Self {
        let damage = steps.into_iter().map(Result::ok).collect::<Option<Vec<_>>>();
        let (Some(damage), Some(stroke)) = (damage, stroke) else { return Self { damage: None, commit: None, undithered: DRect::EMPTY } };
        match stroke {
            EngineStroke::Brush(stroke) => {
                let undithered = stroke.overlay_bounds().unwrap_or(DRect::EMPTY);
                Self { damage: Some(damage), commit: Some(stroke.into_commit()), undithered }
            }
            _ => Self { damage: Some(damage), commit: None, undithered: DRect::EMPTY },
        }
    }
}

/// A released stroke whose commit is still being made on its thread: the canvas keeps showing the
/// live stroke's last step meanwhile, and the commit lands once the thread is done
/// (`settle_pending_stroke`). Nothing may read or change the document before that.
pub(crate) struct PendingStroke {
    finishing: Finishing<Settled>,
    /// The document as the stroke last showed it.
    shown: Arc<photocraft_doc::Document>,
    doc: photocraft_doc::DocId,
    revision: u64,
    /// Preview key of the stroke (`LiveStroke::key`).
    key: u64,
    /// Damage of each step the canvas took (step 0 = the document before the stroke).
    damage: Vec<DRect>,
    cmd: &'static str,
    params: serde_json::Value,
    /// A GPU stroke's mask, which the live document the canvas keeps showing needs until the
    /// commit lands (it is cleared when this is dropped).
    gpu: Option<GpuUi>,
    auto_erase_background: Option<bool>,
    brush_end: Option<[f64; 3]>,
}

/// How long `PendingStroke::wait` sleeps between looks at the work a GPU stroke's thread hands
/// the canvas at the release.
const GPU_SERVE_SLICE: std::time::Duration = std::time::Duration::from_millis(1);

impl PendingStroke {
    pub(super) fn doc(&self) -> &Arc<photocraft_doc::Document> {
        &self.shown
    }

    /// A GPU stroke at the release: do the work its thread handed over (the last stamps, the
    /// requests for the tiles still unread), if it has, and tell it whether that worked. It
    /// reads those tiles back and feeds them before it makes the commit.
    fn serve_gpu(&mut self) {
        let Some(gpu) = self.gpu.as_mut() else { return };
        let Some(work) = self.finishing.take_gpu_work() else { return };
        let done = gpu.run(work, true);
        if let Err(why) = &done {
            log::warn!("GPU dabs stopped, the stroke is rendered on release: {why}");
        }
        self.finishing.gpu_served(done.is_ok());
    }

    /// Wait up to `budget` for the commit, doing a GPU stroke's work for its thread meanwhile.
    fn wait(&mut self, budget: std::time::Duration) -> Wait<Settled> {
        let deadline = web_time::Instant::now().checked_add(budget);
        loop {
            self.serve_gpu();
            let left = deadline.map_or(std::time::Duration::MAX, |d| d.saturating_duration_since(web_time::Instant::now()));
            let slice = if self.gpu.is_some() { left.min(GPU_SERVE_SLICE) } else { left };
            match self.finishing.wait(slice) {
                Wait::Pending if slice < left => {}
                outcome => return outcome,
            }
        }
    }

    pub(super) fn display_key(&self) -> u64 {
        self.key + self.damage.len() as u64
    }

    /// See `LiveStroke::since`.
    pub(super) fn since(&self, key: u64) -> Option<DRect> {
        let seen = if key == 0 { 0 } else { usize::try_from(key.checked_sub(self.key)?).ok()? };
        Some(self.damage.get(seen..)?.iter().fold(DRect::EMPTY, |a, r| a.union(r)))
    }
}

/// The pending stroke on document `idx`, while it is current.
pub(crate) fn pending_stroke(app: &PhotocraftApp, idx: usize) -> Option<&PendingStroke> {
    let st = app.session.documents().get(idx)?;
    app.pending_stroke.as_ref().filter(|p| p.doc == st.doc.id && p.revision == st.revision)
}

/// Land the pending stroke, if there is one: with `wait`, once its thread is done; without, only if
/// it already is (the canvas calls it each frame). Whatever could read or change the document calls
/// it with `wait` first, so a stroke never lands out of order.
pub(crate) fn settle_pending_stroke(app: &mut PhotocraftApp, wait: bool) {
    // Taken first: the commands it runs find nothing pending.
    let Some(mut pending) = app.pending_stroke.take() else { return };
    let outcome = pending.wait(if wait { std::time::Duration::MAX } else { std::time::Duration::ZERO });
    let _ = resolve_pending(app, pending, outcome);
}

fn resolve_pending(app: &mut PhotocraftApp, pending: PendingStroke, outcome: Wait<Settled>) -> (Option<bool>, bool) {
    match outcome {
        Wait::Ready(settled) => land_pending_stroke(app, pending, settled),
        Wait::Pending => {
            // The thread asks for a frame when it is done; this one catches a thread that stopped
            // without asking (a panic while it finished), which the next frame then reports lost.
            app.ctx().request_repaint_after(std::time::Duration::from_millis(50));
            app.pending_stroke = Some(pending);
            (None, false)
        }
        // The thread stopped without a result: the commit renders the stroke itself.
        Wait::Lost => land_pending_stroke(app, pending, Settled::of(Vec::new(), None)),
    }
}

/// Runs a pending stroke's command on the document it was drawn on, `doc`, even when another became
/// active while its commit was made: that document is active for the command, then the one in front
/// is again. `None` once `doc` is closed.
fn run_on_stroke_document(
    app: &mut PhotocraftApp,
    doc: photocraft_doc::DocId,
    cmd: &str,
    params: serde_json::Value,
) -> Option<Result<serde_json::Value, String>> {
    let home = app.session.documents().iter().position(|st| st.doc.id == doc)?;
    let front = app.session.active().map(|st| st.doc.id).filter(|front| *front != doc);
    if app.session.active_index() != Some(home) {
        app.session.set_active(home);
    }
    let result = app.run(cmd, params);
    // By id: the command's bookkeeping may move tabs.
    if let Some(i) = front.and_then(|front| app.session.documents().iter().position(|st| st.doc.id == front)) {
        app.session.set_active(i);
    }
    Some(result)
}

/// Does `event` come from something that can read or change the document (a key, a click, text, a
/// drop), as pointer motion, scrolling, zooming and focus changes do not? A touch or pen contact
/// also arrives as emulated pointer events, which are judged instead (a pen-down still counts through
/// `PointerButton` with `pressed: true`).
pub(crate) fn event_reaches_document(event: &egui::Event) -> bool {
    !matches!(
        event,
        egui::Event::PointerMoved(_)
            | egui::Event::Touch { .. }
            | egui::Event::MouseMoved(_)
            | egui::Event::MouseWheel { .. }
            | egui::Event::Zoom(_)
            | egui::Event::WindowFocused(_)
            | egui::Event::PointerGone
    )
}

/// Does this frame's input [`events_reach_document`]?
pub(crate) fn frame_input_reaches_document(ctx: &egui::Context) -> bool {
    ctx.input(|i| events_reach_document(&i.events))
}

/// Do `events` hold one that [`event_reaches_document`]? A button release doesn't count: the press
/// before it already landed the stroke, and a pass of the release's own frame (egui can run a frame
/// twice) still holds the release that made the stroke pending.
pub(super) fn events_reach_document(events: &[egui::Event]) -> bool {
    events.iter().any(|e| event_reaches_document(e) && !matches!(e, egui::Event::PointerButton { pressed: false, .. }))
}

/// How long a release waits for the stroke's commit before the canvas goes on without it. Tests
/// wait for it, so they see the commit land; they set a shorter wait to see it pending.
pub(crate) const STROKE_COMMIT_WAIT: std::time::Duration = if cfg!(test) { std::time::Duration::MAX } else { std::time::Duration::from_millis(6) };

/// The live stroke on document `idx`, while it is current. The paint tool drops `app.live_stroke`
/// with its stroke, so a live stroke that exists belongs to a running gesture.
pub(crate) fn live_stroke(app: &PhotocraftApp, idx: usize) -> Option<&LiveStroke> {
    let st = app.session.documents().get(idx)?;
    app.live_stroke.as_ref().filter(|l| l.doc == st.doc.id && l.revision == st.revision)
}

/// Starts the live preview of `d` again on the document as it is now, when something else (a
/// control-channel edit) changed the document under a stroke that is still held. The old preview
/// is a copy of the document from before that edit, so it would be hidden (`live_stroke`) until
/// the release; the stroke's points are all still in the drag, so the new one renders them all and
/// shows the edit with the stroke on top. The commit at the release is unchanged.
pub(super) fn rebase_live_stroke(app: &mut PhotocraftApp, d: &PaintStroke) {
    let Some(st) = app.session.active() else { return };
    let stale = app.live_stroke.as_ref().is_some_and(|l| l.doc == st.doc.id && l.revision != st.revision);
    if stale {
        // The stroke keeps the jitter seed its stale preview showed: a seed taken from the longer
        // drag would move the dabs already on screen, and the release commit reuses this one.
        let seed = app.live_stroke.as_ref().and_then(|l| l.seed);
        app.live_stroke = begin_live_stroke_seeded(app, d, seed);
    }
}

/// `paint.stroke` params for a Brush/Eraser drag (shared by the live preview and the commit). The
/// stroke smoothing is the session brush's (the options bar's Smoothing %), except on a ⇧-click
/// line, which isn't smoothed (#11887).
pub(super) fn stroke_params(app: &PhotocraftApp, d: &PaintStroke, points: &[Vec<f64>]) -> serde_json::Value {
    let tool = d.tool;
    let mut p = json!({ "points": points, "erase": d.erase, "zoom": app.point_zoom(), "target": paint_target(app) });
    // Project opt-in stylus eraser tip geometry into both live preview and commit params.
    if tool == Tool::Eraser
        && let Some(tip) = crate::stylus::Stylus::eraser_tip_params(app)
    {
        p["brush"] = tip;
    }
    unsmoothed_line(&mut p, d.line);
    if d.clear {
        p["mode"] = json!("clear");
    }
    if tool == Tool::Pencil {
        p["autoErase"] = json!(app.ui.tool_options.pencil_auto_erase);
        if let Some(background) = d.pencil_auto_erase_chain.as_ref().and_then(|chain| chain.background) {
            p["autoEraseBackground"] = json!(background);
        }
    }
    // Block mode: the engine sizes the square from the stroke's zoom (16 / zoom px, #2770).
    if crate::eraser_ui::block_mode(app, tool) {
        p["block"] = json!(true);
        p["displayScale"] = json!(app.canvas_ppp());
    }
    p
}

/// A ⇧-click line isn't smoothed, so it ends at the click whatever Catch-up on Stroke End is set
/// to (#11887), and its joints stay sharp: Smoothing at 0 % would still round them (#2138).
/// Applied to the params of every painting tool's live preview and commit alike, so a retouching
/// stroke's commit still takes the pixels its preview drew.
pub(crate) fn unsmoothed_line(p: &mut serde_json::Value, line: bool) {
    if line && let Some(o) = p.as_object_mut() {
        o.insert("smoothing".into(), json!(false));
    }
}

/// Tools whose strokes the engine renders while they are drawn (`LiveStroke`).
pub(crate) fn strokes_live(tool: Tool) -> bool {
    matches!(
        tool,
        Tool::Brush
            | Tool::Pencil
            | Tool::MixerBrush
            | Tool::Eraser
            | Tool::ColorReplacement
            | Tool::Blur
            | Tool::Sharpen
            | Tool::Smudge
            | Tool::Dodge
            | Tool::Burn
            | Tool::Sponge
    ) || live_retouch_command(tool).is_some()
}

/// The retouching tools drawn live (`LiveRetouch`; the Background Eraser's and an Impressionist
/// Pattern Stamp's dabs are laid one by one, `LiveDab`), by the command their live stroke
/// previews. The Healing Brush shows its texture while drawing; the blend comes on release.
pub(super) fn live_retouch_command(tool: Tool) -> Option<&'static str> {
    match tool {
        Tool::CloneStamp => Some("paint.cloneStamp"),
        Tool::Healing => Some("paint.healingBrush"),
        Tool::HistoryBrush => Some("paint.historyBrush"),
        Tool::PatternStamp => Some("paint.patternStamp"),
        Tool::BackgroundEraser => Some("paint.backgroundEraser"),
        _ => None,
    }
}

/// The command a live-stroking tool commits: the Pencil's (and the Pencil- or Block-mode
/// Eraser's) `paint.pencil`, else `paint.stroke`.
pub(crate) fn stroke_command(app: &PhotocraftApp, tool: Tool) -> &'static str {
    if tool == Tool::Pencil || crate::eraser_ui::pencil_mode(app, tool) || crate::eraser_ui::block_mode(app, tool) { "paint.pencil" } else { "paint.stroke" }
}

/// The seed (jitter and 8-bit dither) of a Brush, Pencil or Eraser drag: from its first position
/// and the document's revision, so a stroke started where the last one started still rounds
/// differently and repeated soft dabs on one spot don't build up a fixed grain (#9156). The live
/// stroke begins with it and the commit reuses it; nothing edits the document in between.
pub(super) fn brush_seed(app: &PhotocraftApp, d: &PaintStroke) -> Option<u64> {
    let st = app.session.active()?;
    let first = d.points.first()?;
    Some(photocraft_engine::paint::rng::seed_from_bytes(json!([first[0], first[1], st.revision]).to_string().as_bytes()))
}

/// Starts the live preview of `d`, from the params its tool commits. `None` without an active
/// document, or when the tool's preview can't begin.
pub(super) fn begin_live_stroke(app: &mut PhotocraftApp, d: &PaintStroke) -> Option<LiveStroke> {
    begin_live_stroke_seeded(app, d, None)
}

/// A press's preview of a retouching stroke. One refused as too large says so on the status bar at
/// once, as [`take_steps`] does for a later point. Any other failure only leaves the stroke without
/// a preview (Sample All Layers has none by design): the release reports what the command refuses.
fn previewed<T>(ui: &mut UiState, preview: photocraft_engine::Result<T>) -> Option<T> {
    preview
        .map_err(|e| {
            let message = e.to_string();
            if message.contains("stroke too large") {
                ui.status = message;
                ui.status_error = true;
            }
        })
        .ok()
}

/// [`begin_live_stroke`] with the jitter `seed` a Brush or Mixer stroke reuses, when it replaces a
/// preview that already showed dabs placed by that seed.
///
/// The preview renders outside any command and the release commit takes its pixels, so an injected
/// stroke's preview puts the automation gate on the session itself, as its commit does: it must not
/// read a file the commit may not (a working space that is a profile file, #28505).
fn begin_live_stroke_seeded(app: &mut PhotocraftApp, d: &PaintStroke, seed: Option<u64>) -> Option<LiveStroke> {
    let gate = if d.automated && app.session.authorize.is_none() { app.services.automation_authorize } else { None };
    if gate.is_some() {
        app.session.authorize = gate;
    }
    let live = render_live_stroke(app, d, seed);
    if gate.is_some() {
        app.session.authorize = None;
    }
    live
}

/// [`begin_live_stroke_seeded`] under whatever gate the session has.
fn render_live_stroke(app: &mut PhotocraftApp, d: &PaintStroke, seed: Option<u64>) -> Option<LiveStroke> {
    static STROKES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let st = app.session.active()?;
    // A Brush stroke the GPU can draw: its dabs, not its pixels, are made on the thread.
    let mut gpu = None;
    // The points the press rendered: a drag's first, or both ends of a ⇧-click line. A retouching
    // preview begins with only these, so restarting it under a long held drag doesn't render the
    // whole drag on the calling thread (#17592).
    let pressed = d.points.get(..if d.line { 2 } else { 1 }).unwrap_or(&d.points);
    // Drag points the engine stroke already holds; `feed_live_stroke` hands it the rest.
    let mut fed = pressed.len();
    let stroke = if d.tool == Tool::MixerBrush {
        fed = 1;
        let points = app.stylus.stroke_points(&d.points);
        let mut p = stroke_params(app, d, points.get(..1)?);
        if let Some(seed) = seed {
            p["seed"] = json!(seed);
        }
        EngineStroke::Mixer(Box::new(photocraft_engine::brush_cmds::mixer_live::LiveMixer::begin(&app.session, &p).ok()?))
    } else if d.tool == Tool::ColorReplacement {
        // The params `retouch_ui::finish_stroke` commits.
        let mut p = crate::retouch_ui::color_replacement_params(app);
        p["points"] = crate::retouch_ui::dab_points(app, d.tool, pressed);
        unsmoothed_line(&mut p, d.line);
        let live = photocraft_engine::brush_cmds::live_color_replacement(&app.session, &p);
        EngineStroke::Dab(Box::new(previewed(&mut app.ui, live)?))
    } else if let Some((cmd, mut p)) = crate::retouch_ui::dab_params(app, d.tool) {
        // The params `retouch_ui::finish_stroke` commits; Sample All Layers isn't previewed.
        crate::retouch_ui::alt_finger_painting(d.tool, d.modifiers.alt, &mut p);
        crate::retouch_ui::alt_swap(d.tool, d.modifiers.alt, &mut p);
        p["points"] = crate::retouch_ui::dab_points(app, d.tool, pressed);
        p["target"] = paint_target(app);
        unsmoothed_line(&mut p, d.line);
        let live = photocraft_engine::retouch_cmds::LiveDab::begin(&app.session, cmd, &p);
        EngineStroke::Dab(Box::new(previewed(&mut app.ui, live)?))
    } else if d.tool == Tool::PatternStamp {
        // The params `retouch_ui::finish_stroke` commits.
        let mut p = crate::retouch_ui::pattern_stamp_params(app, pressed);
        p["points"] = json!(pressed);
        p["target"] = paint_target(app);
        unsmoothed_line(&mut p, d.line);
        if app.ui.tool_options.pattern_stamp_impressionist {
            let live = photocraft_engine::retouch_cmds::live_pattern_impressionist(&app.session, &p);
            EngineStroke::Dab(Box::new(previewed(&mut app.ui, live)?))
        } else {
            let live = photocraft_engine::retouch_cmds::LiveRetouch::begin(&app.session, "paint.patternStamp", &p);
            EngineStroke::Retouch(Box::new(previewed(&mut app.ui, live)?))
        }
    } else if d.tool == Tool::BackgroundEraser {
        // The params `eraser_ui::finish_stroke` commits (layer pixels only).
        let mut p = crate::eraser_ui::background_eraser_params(app, pressed, d.line, crate::eraser_ui::mouse_stroke(&app.stylus, d.pen));
        unsmoothed_line(&mut p, d.line);
        let live = photocraft_engine::eraser_cmds::live_background_eraser(&app.session, &p);
        EngineStroke::Dab(Box::new(previewed(&mut app.ui, live)?))
    } else if let Some(cmd) = live_retouch_command(d.tool) {
        // The params `retouch_ui::finish_stroke` commits.
        let mut p = if d.tool == Tool::HistoryBrush {
            d.history_params.clone().unwrap_or_else(|| crate::retouch_ui::history_brush_params(app))
        } else {
            crate::retouch_ui::clone_params(app)?
        };
        p["points"] = json!(pressed);
        p["target"] = paint_target(app);
        unsmoothed_line(&mut p, d.line);
        let live = photocraft_engine::retouch_cmds::LiveRetouch::begin(&app.session, cmd, &p);
        EngineStroke::Retouch(Box::new(previewed(&mut app.ui, live)?))
    } else {
        fed = d.points.len().min(1);
        begin_brush_stroke(app, d, seed, &mut gpu)?
    };
    let n = STROKES.fetch_add(1, std::sync::atomic::Ordering::Relaxed) & 0xff_ffff;
    let mut damage = vec![if gpu.is_some() { stroke.bounds() } else { stroke.initial_damage() }];
    let mut brush_seed = stroke.seed();
    let mut auto_erase_background = stroke.auto_erase_background();
    let (paint, gpu) = match gpu {
        None => (PaintThread::start(stroke), None),
        Some((ui, mode)) => match PaintThread::start_gpu(stroke, mode) {
            Some(paint) => (paint, Some(ui)),
            // A GPU stroke needs a thread of its own (its release waits for the canvas). Without
            // one its mask goes, and the stroke is the CPU overlay's, which can paint inline.
            None => {
                drop(ui);
                let (cmd, p) = brush_stroke_request(app, d, seed);
                let stroke = begin_overlay_stroke(app, cmd, &p)?;
                damage = vec![stroke.initial_damage()];
                brush_seed = stroke.seed();
                auto_erase_background = stroke.auto_erase_background();
                (PaintThread::start(stroke), None)
            }
        },
    };
    Some(LiveStroke {
        seed: brush_seed,
        auto_erase_background,
        paint,
        doc: st.doc.id,
        revision: st.revision,
        key: (1 << 44) | (n << 20),
        damage,
        fed,
        preview_failed: false,
        gpu,
        smoothing: app.session.tools.brush.smoothing.clone(),
    })
}

/// The live stroke of a Brush, Pencil or Eraser drag: one whose dabs the GPU draws when the stroke
/// and the canvas allow it (`gpu` then takes the canvas's and the thread's side of it), else the
/// CPU overlay stroke, which gives the same pixels. `None` if neither can begin.
fn begin_brush_stroke(app: &PhotocraftApp, d: &PaintStroke, seed: Option<u64>, gpu: &mut Option<(GpuUi, GpuMode)>) -> Option<EngineStroke> {
    let (cmd, p) = brush_stroke_request(app, d, seed);
    if let Some(begun) = gpu_dabs::begin(app, cmd, &p) {
        *gpu = Some((begun.ui, begun.mode));
        return Some(EngineStroke::Brush(begun.live));
    }
    begin_overlay_stroke(app, cmd, &p)
}

/// The command and params a live Brush, Pencil or Eraser stroke of `d` begins with.
fn brush_stroke_request(app: &PhotocraftApp, d: &PaintStroke, seed: Option<u64>) -> (&'static str, serde_json::Value) {
    // Render only the first point here. After a preview restart the paint thread gets the rest.
    let points = app.stylus.stroke_points(&d.points);
    let mut p = stroke_params(app, d, points.get(..1).unwrap_or_default());
    if let Some(seed) = seed.or_else(|| brush_seed(app, d)) {
        p["seed"] = json!(seed);
    }
    (stroke_command(app, d.tool), p)
}

/// The CPU overlay stroke of `cmd` with `params`.
fn begin_overlay_stroke(app: &PhotocraftApp, cmd: &str, params: &serde_json::Value) -> Option<EngineStroke> {
    let live = photocraft_engine::brush_cmds::LiveStroke::begin_overlay(&app.session, cmd, params).ok()?;
    Some(EngineStroke::Brush(Box::new(live)))
}

/// Render the points of `stroke` the live stroke hasn't seen yet, with the pen pressure, tilt and
/// rotation the commit's `paint.stroke` gets for them. The paint tool calls it once per pass, after
/// the pass's moves, and again at the release; a second call in a pass with no new points feeds
/// nothing.
pub(super) fn feed_live_stroke(app: &mut PhotocraftApp, stroke: &PaintStroke) {
    // Still on the last frame's points, the stroke won't catch up in this one: don't wait longer.
    let behind = app.live_stroke.as_ref().is_some_and(|l| l.paint.painting());
    let rest_ms = if behind { 0.0 } else { app.slow_frames.rest_ms(app.perf.stage.t) };
    feed_live_stroke_waiting(app, stroke, live_stroke_wait(rest_ms));
}

/// [`feed_live_stroke`], waiting at most `wait` for the stroke to paint (tests: not at all, to
/// hand points to a stroke that is busy).
pub(super) fn feed_live_stroke_waiting(app: &mut PhotocraftApp, stroke: &PaintStroke, wait: std::time::Duration) {
    let Some(l) = app.live_stroke.as_mut() else { return };
    if l.preview_failed {
        return;
    }
    // A GPU stroke shows only on the GPU canvas. When a frame drew the document some other way (a
    // budget, a lost device: `render_path`), the canvas would show its live document with no
    // stroke: the stroke stops here, keeping the last step it showed, and the release renders it
    // from the points (`commit_brush_stroke`), as for a preview that failed.
    if l.gpu_lost(app.gpu.as_ref(), &app.render_path) {
        l.preview_failed = true;
        return;
    }
    // The Background Eraser's samples as its commit gets them (`eraser_ui::background_eraser_sample`).
    let mouse = (stroke.tool == Tool::BackgroundEraser).then(|| crate::eraser_ui::mouse_stroke(&app.stylus, stroke.pen));
    let pts: Vec<_> = (l.fed..stroke.points.len())
        .filter_map(|i| {
            let p = stroke.points.get(i)?;
            Some(match mouse {
                Some(mouse) => crate::eraser_ui::background_eraser_sample(&app.stylus, i, p, mouse),
                None => app.stylus.stroke_point(i, p),
            })
        })
        .collect();
    l.fed = stroke.points.len();
    let started = crate::gpu_canvas::now_ms();
    l.paint.push(pts);
    let steps = l.paint.catch_up(wait);
    if let Some(why) = l.run_gpu_work() {
        // As a failed preview: the mask goes now, and the release renders the stroke from the
        // points, with the seed the preview used.
        log::warn!("GPU dabs stopped, the stroke is rendered on release: {why}");
        l.preview_failed = true;
        l.gpu = None;
    } else {
        take_steps(app, stroke.tool, steps);
    }
    app.perf.stage.stroke_ms += crate::gpu_canvas::now_ms() - started;
}

/// How long a frame waits for the live stroke to paint the points it was just given. A light
/// brush is done well within it and shows them in the same frame, as when it painted on the UI
/// thread; a heavy one shows them in a later frame instead of holding this one up. Tests wait for
/// every step, so they see each one.
///
/// A step that misses the wait shows a whole frame later. So where frames are slow anyway
/// (`rest_ms`, [`crate::frame_stages::SlowFrames::rest_ms`]) the wait is up to half of one. The
/// upper limit keeps a heavy brush from freezing the cursor.
fn live_stroke_wait(rest_ms: f64) -> std::time::Duration {
    if cfg!(test) { std::time::Duration::MAX } else { std::time::Duration::from_secs_f64((rest_ms / 2.0).clamp(6.0, 200.0) / 1000.0) }
}

/// Record painted steps on the live stroke. A failed one says why on the status bar and drops the
/// live stroke (the commit then renders the stroke itself), except the Mixer Brush's, which keeps
/// its last valid preview.
fn take_steps(app: &mut PhotocraftApp, tool: Tool, steps: Vec<Step>) {
    let Some(l) = app.live_stroke.as_mut() else { return };
    for step in steps {
        match step {
            Ok(r) => l.damage.push(r),
            Err(e) => {
                app.ui.status = e.to_string();
                app.ui.status_error = true;
                if tool == Tool::MixerBrush {
                    // Keep the last valid preview and its document/revision guard. All input
                    // stays in the drag; release replays it without the preview tile budget.
                    l.preview_failed = true;
                } else {
                    app.live_stroke = None;
                }
                return;
            }
        }
    }
}

/// Is the live stroke still painting points it was given? One whose preview failed is fed no
/// more: nothing will take what it still paints.
pub(super) fn live_stroke_busy(app: &PhotocraftApp) -> bool {
    app.live_stroke.as_ref().is_some_and(|l| !l.preview_failed && l.paint.busy())
}

impl PhotocraftApp {
    /// Is the live stroke still painting, or holding steps the canvas hasn't shown yet? Lets a
    /// test read the canvas only once what it shows is the whole stroke so far (#13477).
    pub fn live_stroke_busy(&self) -> bool {
        live_stroke_busy(self)
    }
}

/// The points the live retouching stroke has rendered.
#[cfg(test)]
pub(crate) fn live_retouch_points(app: &PhotocraftApp) -> Option<Vec<photocraft_engine::paint::StrokePoint>> {
    app.live_stroke.as_ref()?.paint.peek(|stroke| match stroke {
        EngineStroke::Retouch(l) => Some(l.points().to_vec()),
        _ => None,
    })?
}

/// Offer the Clone Stamp's or History Brush's live stroke, or a Dodge, Burn, Sponge, Blur, Sharpen
/// or Smudge one, with the drag points it hasn't rendered yet, to the command
/// `retouch_ui::finish_stroke` commits, which then takes its pixels instead of rendering the
/// stroke again.
pub(super) fn offer_live_retouch(app: &mut PhotocraftApp, d: &PaintStroke) {
    let dab = crate::retouch_ui::dab_params(app, d.tool).is_some();
    if !dab && !matches!(d.tool, Tool::CloneStamp | Tool::HistoryBrush) {
        return;
    }
    let Some(LiveStroke { paint, fed, .. }) = app.live_stroke.take() else { return };
    let (steps, Some(stroke)) = paint.finish() else { return };
    if steps.iter().any(Result::is_err) {
        return;
    }
    let rest = d.points.get(fed..).unwrap_or_default();
    // A refused offer (the brush changed mid-stroke, say) leaves the commit to render the stroke.
    match stroke {
        EngineStroke::Retouch(live) if !dab => {
            // `feed_live_stroke`'s own points: the time and the pressure-presence marker as well.
            let rest: Vec<_> = rest.iter().enumerate().map(|(i, point)| app.stylus.stroke_point(fed + i, point)).collect();
            offer_retouch(app, live, &rest);
        }
        EngineStroke::Dab(live) if dab => {
            // The same times `feed_live_stroke` gave the points before them, so the points the live
            // stroke rendered are the points the committing command parses from its params - the
            // one point the release frame adds would otherwise be missing a time, and the command
            // would render the stroke itself instead of taking these pixels.
            let t0 = app.stylus.point_ms(0);
            let rest: Vec<_> = rest
                .iter()
                .enumerate()
                .map(|(k, q)| {
                    let mut sp = photocraft_engine::paint::StrokePoint::new(q[0], q[1], q[2] as f32);
                    sp.time = app.stylus.point_ms(fed + k) - t0;
                    sp
                })
                .collect();
            offer_dab(app, live, &rest);
        }
        _ => {}
    }
}

fn offer_retouch(app: &mut PhotocraftApp, mut live: Box<photocraft_engine::retouch_cmds::LiveRetouch>, rest: &[photocraft_engine::paint::StrokePoint]) {
    if rest.is_empty() || live.push(rest).is_ok() {
        let _ = app.session.offer_live_retouch(*live);
    }
}

fn offer_dab(app: &mut PhotocraftApp, mut live: Box<photocraft_engine::retouch_cmds::LiveDab>, rest: &[photocraft_engine::paint::StrokePoint]) {
    if rest.is_empty() || live.push(rest).is_ok() {
        let _ = app.session.offer_live_dab(*live);
    }
}

/// A pen tap (a drag still at its one press point when released) paints its dab at the highest
/// pressure the pen reached during the contact, not just the first sample's (#1798). A mouse is
/// unchanged at full pressure.
// PLAN: the contract says `&PaintStroke`; the tap raises the stroke's one point, so this takes `&mut`.
pub(super) fn tap_at_peak_pressure(app: &mut PhotocraftApp, stroke: &mut PaintStroke) {
    if app.stylus.sample().is_none() || stroke.points.len() != 1 {
        return;
    }
    let peak = f64::from(app.stylus.tap_pressure());
    let Some(p) = stroke.points.first_mut() else { return };
    let refresh_mixer = stroke.tool == Tool::MixerBrush && peak > p[2];
    p[2] = p[2].max(peak);
    if refresh_mixer {
        settle_pending_stroke(app, true);
        app.live_stroke = begin_live_stroke(app, stroke);
    }
}

/// While a stroke is held still, its point repeats this often (in ms) so time-based brush
/// features (airbrush build-up, smoothing catch-up) keep going, as when the pen moves.
pub(super) const HOLD_REPEAT_MS: f64 = 16.0;

/// Is the live stroke one that changes while the pointer is held still (airbrush Build-up, or
/// smoothing catching up)? Only then does a held pointer repeat its point and keep repainting.
pub(super) fn stroke_wants_time(app: &PhotocraftApp) -> bool {
    app.live_stroke.as_ref().is_some_and(LiveStroke::wants_time)
}

/// The document, History and swatches that still allow the preceding Pencil endpoint.
#[derive(PartialEq)]
pub(crate) struct PencilAutoEraseEndpoint {
    doc: photocraft_doc::DocId,
    history: u64,
    colors: [[f32; 4]; 2],
    inks: [Option<[f32; 4]>; 2],
}

impl PencilAutoEraseEndpoint {
    fn current(app: &PhotocraftApp) -> Option<Self> {
        let st = app.session.active()?;
        let tools = &app.session.tools;
        Some(Self {
            doc: st.doc.id,
            history: st.history.generation(),
            colors: [tools.foreground, tools.background],
            inks: [tools.picked_role_cmyk(0), tools.picked_role_cmyk(1)],
        })
    }
}

/// Where a document's History stood when a stroke was done.
#[derive(Clone, Copy)]
pub(crate) struct StrokeHistory {
    generation: u64,
    state: u64,
}

impl StrokeHistory {
    /// Notes the current state, and makes the History follow it so that leaving it is noticed whenever it happens.
    fn current(app: &mut PhotocraftApp) -> Option<Self> {
        let history = &mut app.session.active_mut()?.history;
        let state = history.current_id();
        history.watch(state);
        Some(Self { generation: history.generation(), state })
    }

    /// Whether History has moved since: any step back since the stroke (also when it was redone after that or other
    /// steps were recorded after that, in linear or non-linear History), and so dropping the stroke's own state. A
    /// step recorded on top of the stroke is no move, and nor is a History Brush source set, the stroke's row
    /// dropped for the state limit, or a row deleted from the History panel.
    fn moved(self, app: &PhotocraftApp) -> bool {
        let Some(st) = app.session.active() else { return true };
        let history = &st.history;
        // Latched by any step back, also one that undid only a later step: Redo, or a new step in non-linear History,
        // can put the state among the past rows again.
        if history.left_since_watch(self.state) {
            return true;
        }
        if history.generation() == self.generation {
            return false;
        }
        if history.current_id() < self.state {
            return true;
        }
        match history.row_of(self.state) {
            Some(row) => row > history.past_len(),
            // Off the list: a step back from it has latched above, so it was dropped as an old state (the state limit
            // keeps an older pinned source in front of it) or deleted, and its mark is still in the document.
            None => false,
        }
    }
}

/// The endpoint both the actual Shift gesture and its cursor preview may use.
pub(crate) fn previous_stroke_end(app: &PhotocraftApp, tool: Tool) -> Option<[f64; 3]> {
    // After a step back through History the Dodge tool's next ⇧-click lightens a lone spot (#33522); the note
    // on the other tools below leaves it out.
    if tool == Tool::Dodge && app.last_stroke_history.is_some_and(|stroke| stroke.moved(app)) {
        return None;
    }
    let st = app.session.active()?;
    let (doc, point) = app.last_stroke_end?;
    // After a step back through History the Clone Stamp's next ⇧-click clones a lone dab too (#33271); what is said of
    // the other tools below leaves it out.
    if tool == Tool::CloneStamp && app.last_stroke_history.is_some_and(|stroke| stroke.moved(app)) {
        return None;
    }
    if doc != st.doc.id {
        return None;
    }
    // Only the Pencil (#33044) and the Eraser in every mode (#28495, #33103): the other tools keep their line.
    if matches!(tool, Tool::Pencil | Tool::Eraser) && app.last_stroke_history.is_some_and(|stroke| stroke.moved(app)) {
        return None;
    }
    if tool == Tool::Pencil && app.ui.tool_options.pencil_auto_erase && PencilAutoEraseEndpoint::current(app) != app.last_pencil_auto_erase {
        return None;
    }
    // After an Undo the Brush goes on from the last stroke still in effect, if there is one (#31941).
    let in_effect = app.session.active()?.history.stroke_end();
    if tool == Tool::Brush && in_effect != app.brush_history_end {
        return in_effect;
    }
    Some(point)
}

/// Ends a painting gesture at its release: the painting part of the old gesture finish. A click
/// with no drag leaves the one press point (already snapped at the press), so it commits that
/// one dab and moves nothing.
pub(crate) fn finish(app: &mut PhotocraftApp, stroke: PaintStroke) {
    // All of it is the frame's stroke time: waiting for the stroke's thread, points it hasn't
    // painted yet and the commit. Set, not added to: a feed in here has counted itself already.
    let (started, before) = (crate::gpu_canvas::now_ms(), app.perf.stage.stroke_ms);
    let connects = crate::stroke_constraint::connects(stroke.tool);
    commit(app, stroke);
    if connects {
        app.last_stroke_history = StrokeHistory::current(app);
    }
    app.perf.stage.stroke_ms = before + crate::gpu_canvas::now_ms() - started;
}

fn commit(app: &mut PhotocraftApp, d: PaintStroke) {
    // Control can select a different tool and release before the next frame cancels the gesture.
    // Cancel before even recording a Shift-stroke anchor, including the preview fallback paths.
    if d.tool == Tool::MixerBrush && app.ui.tool != Tool::MixerBrush {
        app.live_stroke = None;
        return;
    }
    let auto_erase_start = if d.tool == Tool::Pencil && app.ui.tool_options.pencil_auto_erase { PencilAutoEraseEndpoint::current(app) } else { None };
    let connects = crate::stroke_constraint::connects(d.tool);
    if connects {
        app.last_pencil_auto_erase = None;
    }
    // Where the next ⇧-click line starts: where the live stroke's paint ended, as the commit takes its pixels.
    let live_smoothing = app.live_stroke.as_ref().map(|l| l.smoothing.clone());
    let mut history_changed = false;
    if connects && app.session.active().is_some() {
        history_changed = crate::eraser_ui::history_changed_since_press(app, &d);
        if history_changed {
            app.last_stroke_end = None;
        } else {
            set_stroke_end(app, &d, live_smoothing.as_ref());
        }
        app.pencil_auto_erase_chain = None;
    }
    if d.tool == Tool::MixerBrush {
        finish_mixer(app, &d);
        return;
    }
    // A live retouching preview ends here; the commit below replaces it (the Clone Stamp's,
    // History Brush's and sequential-dab tools' with the pixels it already drew).
    offer_live_retouch(app, &d);
    // The Healing Brush's stays on screen until its stroke is computed.
    let healing = d.tool == Tool::Healing;
    if (live_retouch_command(d.tool).is_some() && !healing) || crate::retouch_ui::dab_params(app, d.tool).is_some() || d.tool == Tool::ColorReplacement {
        app.live_stroke = None;
    }
    let finished = crate::adjustment_brush::finish_stroke(app, d.tool, &d.points, d.line)
        || crate::eraser_ui::finish_stroke(app, d.tool, &d.points, d.line, d.background_mouse_line, crate::eraser_ui::mouse_stroke(&app.stylus, d.pen))
        || crate::retouch_ui::finish_stroke_with(app, d.tool, &d.points, d.modifiers, d.line, d.history_params.clone());
    app.session.clear_live_stroke();
    if healing && crate::jobs_ui::healing_job(app).is_none() {
        app.live_stroke = None;
    }
    if finished {
        if d.tool == Tool::HistoryBrush
            && d.history_params.as_ref().and_then(|params| params.get("eraseToHistory")).and_then(serde_json::Value::as_bool) == Some(true)
            && app.ui.status_error
            && app.ui.status == "Cannot erase to history because the source history state has no matching layer."
        {
            // Only the missing-layer mask refusal is an alert. A source without the mask itself,
            // channels, and the History Brush keep their existing status-bar handling.
            app.ui.status.clear();
            app.ui.status_error = false;
            let _ = crate::dialogs::alerts::alert(app, tl!("Cannot erase to history because the source history state has no matching layer."));
        }
        return;
    }
    if matches!(d.tool, Tool::Brush | Tool::Pencil | Tool::Eraser) {
        let revision_before = app.session.active().map(|st| st.revision);
        let new_layer = crate::rasterize_prompt::brush_new_layer_step(app, d.tool);
        // These releases inspect the committed state immediately.
        let wait = new_layer.is_some()
            || auto_erase_start.is_some()
            || crate::eraser_ui::block_mode(app, d.tool)
            || live_smoothing.as_ref().is_some_and(|smoothing| *smoothing != app.session.tools.brush.smoothing);
        let (background, from_live) = commit_brush_stroke(app, &d, new_layer.as_ref().map(|(key, _)| key.as_str()), wait);
        crate::rasterize_prompt::name_brush_new_layer_step(app, new_layer);
        // A commit that rendered the stroke again used the session's Smoothing, which changed during the drag: the
        // paint ends where that leaves it, unless the stroke changed Erase to History: it keeps no end.
        if !from_live
            && !history_changed
            && crate::stroke_constraint::connects(d.tool)
            && live_smoothing.is_some_and(|smoothing| smoothing != app.session.tools.brush.smoothing)
        {
            set_stroke_end(app, &d, None);
        }
        if let (Some(mut chain), Some(background)) = (d.pencil_auto_erase_chain, background) {
            chain.background = Some(background);
            app.pencil_auto_erase_chain = Some(chain);
        }
        if d.tool == Tool::Brush && app.pending_stroke.is_none() {
            note_brush_end(app, revision_before);
        }
    }
    if let Some(before) = auto_erase_start {
        app.last_pencil_auto_erase = PencilAutoEraseEndpoint::current(app).filter(|after| before.doc == after.doc && before.history != after.history);
    }
}

/// Records where the stroke's paint ended ([`brush_end`] with `smoothing`, else its last point), snapped to the
/// Pencil's pixel grid, as the start of the next ⇧-click line on the active document.
fn set_stroke_end(app: &mut PhotocraftApp, d: &PaintStroke, smoothing: Option<&photocraft_paint::Smoothing>) {
    let released = || {
        let (i, last) = d.points.iter().enumerate().next_back()?;
        Some(app.stylus.stroke_point(i, last))
    };
    let end = brush_end(app, d, smoothing).or_else(released).unwrap_or_else(|| photocraft_paint::StrokePoint::new(d.start[0], d.start[1], 1.0));
    let (x, y) = snap_aliased_tip(app, d.tool, end.x, end.y);
    if let Some(st) = app.session.active() {
        app.last_stroke_end = Some((st.doc.id, [x, y, f64::from(end.pressure)]));
        app.stylus.stroke_end_tilt = [end.tilt_x, end.tilt_y];
    }
}

/// Keeps the Brush stroke's end with the History state it made, so Undo brings back the end of the stroke before it
/// (#31941). A stroke that painted nothing (the document is still at `revision_before`) leaves the state's end alone.
fn note_brush_end(app: &mut PhotocraftApp, revision_before: Option<u64>) {
    let end = app.last_stroke_end;
    let Some(st) = app.session.active_mut() else { return };
    if Some(st.revision) != revision_before
        && let Some((doc, point)) = end
        && doc == st.doc.id
    {
        st.history.set_stroke_end(Some(point));
    }
    app.brush_history_end = st.history.stroke_end();
}

/// Where a Brush, Pencil or Eraser stroke's paint ended: Smoothing without Catch-up on Stroke End
/// leaves the brush behind the pointer, most after a quick stroke, and the next ⇧-click line
/// continues from the paint, not from where the pointer came up (#17941). The smoothing the
/// painted pixels were drawn with (`smoothing`, the live stroke's; the session brush's when
/// `None`), at the stroke's zoom, run over the same timed points.
/// `None` for other tools, for the Eraser in Block mode (its block isn't smoothed) and for a ⇧-click line,
/// which isn't smoothed.
fn brush_end(app: &PhotocraftApp, d: &PaintStroke, smoothing: Option<&photocraft_paint::Smoothing>) -> Option<photocraft_paint::StrokePoint> {
    if d.line || !matches!(d.tool, Tool::Brush | Tool::Pencil | Tool::Eraser) || crate::eraser_ui::block_mode(app, d.tool) {
        return None;
    }
    let points: Vec<_> = d.points.iter().enumerate().map(|(i, p)| app.stylus.stroke_point(i, p)).collect();
    let smoothing = smoothing.unwrap_or(&app.session.tools.brush.smoothing);
    photocraft_paint::dynamics::smooth_points(smoothing, app.point_zoom(), &points).last().copied()
}

/// The Mixer Brush's release: its live stroke's pixels are committed when the preview held, else
/// the whole stroke is rendered by the command.
fn finish_mixer(app: &mut PhotocraftApp, d: &PaintStroke) {
    // The release can carry a new endpoint. Feed those samples before offering the
    // already-rendered document for commit.
    feed_live_stroke(app, d);
    let Some(l) = app.live_stroke.take() else {
        // No preview (a tip above its size): render the whole stroke now.
        let p = stroke_params(app, d, &app.stylus.stroke_points(&d.points));
        let _ = app.run("paint.mixerBrush", p);
        return;
    };
    // What the stroke's thread was still painting.
    let (painted, engine) = l.paint.finish();
    let failed = l.preview_failed || painted.iter().any(Result::is_err);
    let steps = (l.damage.len() + painted.len()) as u64;
    let (doc, key, seed) = (l.doc, l.key, l.seed);
    match engine {
        Some(EngineStroke::Mixer(mixer)) if !failed => match mixer.prepare_commit(&mut app.session) {
            Ok(p) => {
                if app.run("paint.mixerBrush", p).is_ok() {
                    shown_as_document(app, doc, |k| k == 0 || (key..=key + steps).contains(&k));
                }
            }
            Err(e) => {
                app.ui.status = e.to_string();
                app.ui.status_error = true;
            }
        },
        // A step failed, or the thread stopped mid-step: render the whole stroke.
        other => {
            drop(other);
            let mut p = stroke_params(app, d, &app.stylus.stroke_points(&d.points));
            if let Some(seed) = seed {
                p["seed"] = json!(seed);
            }
            let _ = app.run("paint.mixerBrush", p);
        }
    }
}

/// Commit a Brush, Pencil or Eraser drag. The live stroke already rendered it: its pixels are
/// offered to the commit (`Session::offer_live_stroke`), so release costs no second render, and
/// the canvas then refreshes only what it hadn't shown yet (`CommittedStroke`). The Pencil's
/// auto-erase background decision, and whether the commit took the live stroke's pixels.
pub(super) fn commit_brush_stroke(app: &mut PhotocraftApp, d: &PaintStroke, coalesce: Option<&str>, wait: bool) -> (Option<bool>, bool) {
    // A stroke still pending lands first (a new press settles it already).
    settle_pending_stroke(app, true);
    let live = app.live_stroke.take();
    let mut p = stroke_params(app, d, &app.stylus.stroke_points(&d.points));
    // The step a Create new layer when brushing press opened, which the stroke joins (#25924).
    if let Some(key) = coalesce {
        p["coalesce"] = json!(key);
    }
    // Without a live stroke (its preview failed or never started), the seed it would have had.
    if let Some(seed) = live.as_ref().and_then(|l| l.seed).or_else(|| brush_seed(app, d)) {
        p["seed"] = json!(seed);
    }
    let rendered = |app: &mut PhotocraftApp, p| {
        let background = app.run(stroke_command(app, d.tool), p).ok().and_then(|r| r.get("autoEraseBackground").and_then(serde_json::Value::as_bool));
        (background, false)
    };
    let Some(l) = live else {
        return rendered(app, p);
    };
    // Points the live stroke hasn't rendered yet (the release frame's last moves).
    let rest: Vec<_> = (l.fed..d.points.len())
        .filter_map(|i| {
            let q = d.points.get(i)?;
            Some(app.stylus.stroke_point(i, q))
        })
        .collect();
    // The stroke's thread paints what it was still painting, then those points, and makes the
    // commit; the canvas waits a little for it, then goes on with the stroke shown.
    let LiveStroke { paint, doc, revision, key, damage, gpu, preview_failed, auto_erase_background, .. } = l;
    if preview_failed {
        // A GPU stroke the canvas stopped feeding (it drew the document on the CPU): the command
        // renders the whole stroke. Its mask goes with the stroke.
        drop((paint, gpu));
        return rendered(app, p);
    }
    let shown = paint.shown().doc.clone();
    let cmd = stroke_command(app, d.tool);
    let wake = {
        let ctx = app.ctx().clone();
        move || ctx.request_repaint()
    };
    let finishing = paint.finish_with(rest, Settled::of, wake);
    let mut pending = PendingStroke { finishing, shown, doc, revision, key, damage, cmd, params: p, auto_erase_background, brush_end: None, gpu };
    // A click or key in the release's frame acts on the document next: land the stroke first.
    let after = wait || frame_input_reaches_document(app.ctx());
    let outcome = pending.wait(if after { std::time::Duration::MAX } else { app.stroke_commit_wait });
    if matches!(outcome, Wait::Pending) && d.tool == Tool::Brush {
        pending.brush_end = app.last_stroke_end.filter(|(id, _)| *id == doc).map(|(_, point)| point);
    }
    resolve_pending(app, pending, outcome)
}

/// The old tail of the commit: the stroke's pixels are offered to the command, which takes them
/// (`"fromLive"`), and the canvas refreshes only what it hadn't shown yet (`CommittedStroke`).
fn land_pending_stroke(app: &mut PhotocraftApp, pending: PendingStroke, settled: Settled) -> (Option<bool>, bool) {
    // Keep the external mask until the commit has landed.
    let had_gpu = pending.gpu.is_some();
    let PendingStroke { doc, revision: revision_before, key, mut damage, cmd, params, auto_erase_background, brush_end, .. } = pending;
    damage.extend(settled.damage.unwrap_or_default());
    let before = app.session.documents().iter().find(|st| st.doc.id == doc).map(|st| st.doc.clone());
    // An overlay stroke showed a masked colour layer, without the 8-bit dither the commit adds:
    // the canvas redraws its bounds from the committed document.
    let undithered = settled.undithered;
    if let Some(commit) = settled.commit {
        match commit {
            Ok(commit) => app.session.offer_live_commit(commit),
            Err(_) => app.session.clear_live_stroke(),
        }
    }
    let started = crate::gpu_canvas::now_ms();
    let result = run_on_stroke_document(app, doc, cmd, params);
    app.perf.stage.stroke_ms += crate::gpu_canvas::now_ms() - started;
    app.session.clear_live_stroke();
    let Some(Ok(r)) = result else { return (None, false) };
    if let Some(end) = brush_end
        && let Some(st) = app.session.document_mut(doc).filter(|st| st.revision != revision_before)
    {
        st.history.set_stroke_end(Some(end));
        if app.session.active().is_some_and(|st| st.doc.id == doc) {
            app.brush_history_end = Some(end);
        }
    }
    let after = app.session.documents().iter().find(|st| st.doc.id == doc).map(|st| (st.revision, st.doc.clone()));
    let from_live = r.get("fromLive").and_then(serde_json::Value::as_bool) == Some(true);
    if from_live && let Some((revision, after)) = after {
        // Only a commit that took the live pixels is the GPU's.
        app.perf.gpu_dab_strokes += u64::from(had_gpu);
        let relayout = before.map_or(DRect::EMPTY, |b| photocraft_compose::relayout_damage(&b, &after)).union(&undithered);
        app.committed_stroke = Some(CommittedStroke { doc, revision, key, damage, relayout });
    } else {
        // Rendered again from scratch: the commit's damage rect refreshes the stroke.
        let shown = CommittedStroke { doc, revision: 0, key, damage, relayout: DRect::EMPTY };
        // Raw preview key 0 = the document itself (its colour display folded in).
        shown_as_document(app, doc, |k| shown.since(k).is_some());
    }
    (if from_live { auto_erase_background } else { r.get("autoEraseBackground").and_then(serde_json::Value::as_bool) }, from_live)
}

/// Pencil (and a Pencil-mode Eraser) dabs sit on the pixel grid. Clicks anywhere inside one
/// pixel must produce the same point, or a ⇧-click line changes with the sub-pixel position.
pub(super) fn snap_aliased_tip(app: &PhotocraftApp, tool: Tool, x: f64, y: f64) -> (f64, f64) {
    snap_press_tip(app, tool, false, x, y)
}

/// [`snap_aliased_tip`] at a press, where the tool is still the Eraser though the stroke may turn into the History
/// Brush (`history`, from `eraser_ui::planned_drag_tool`). That stroke paints with the session brush, not a stylus
/// eraser's borrowed tip, so it snaps with the session brush's size.
pub(super) fn snap_press_tip(app: &PhotocraftApp, tool: Tool, history: bool, x: f64, y: f64) -> (f64, f64) {
    let pencil = tool == Tool::Pencil || crate::eraser_ui::pencil_mode(app, tool);
    if !pencil {
        return (x, y);
    }
    // The size the stroke paints: a stylus eraser's borrowed tip has its own, and an odd and an even size snap differently.
    let borrowed = if tool == Tool::Eraser && !history { crate::stylus::Stylus::eraser_tip_brush(app) } else { None };
    let size = borrowed.unwrap_or(&app.session.tools.brush).size;
    let (cx, cy) = photocraft_engine::paint::grid_center(x, y, size);
    (f64::from(cx), f64::from(cy))
}

/// "mask" when the Layers panel targets (or the canvas shows) the active layer's mask, or the layer
/// is an adjustment layer with one (it has no pixels: #4298), else "pixels".
pub fn paint_target(app: &PhotocraftApp) -> serde_json::Value {
    app.session.active().map_or_else(|| json!("pixels"), |st| paint_target_for_document(app, st))
}

/// The same target policy for a live document that is not necessarily the active tab.
pub(crate) fn paint_target_for_document(app: &PhotocraftApp, st: &photocraft_engine::DocState) -> serde_json::Value {
    paint_target_for_document_with_mixer_load(app, st, false)
}

/// The Mixer Brush's Alt-click load uses the selected target, including an adjustment layer's mask.
pub(crate) fn mixer_alt_load_target(app: &PhotocraftApp) -> serde_json::Value {
    app.session.active().map_or_else(|| json!("pixels"), |st| paint_target_for_document_with_mixer_load(app, st, true))
}

/// `paint_target` once a request sets the Layers panel's mask target to `mask_target`: `ui.set` checks the Gradient
/// mode it carries against the target the same request leaves (#26504). As `apply_mask_targets` does, that ends a
/// filter mask's target and view, and a mask target moves off selected colour rows. `layer`: the layer the request
/// makes active first (a frame selection), else `None` for the active one.
pub(crate) fn paint_target_with_mask_target(app: &PhotocraftApp, mask_target: bool, layer: Option<photocraft_doc::LayerId>) -> serde_json::Value {
    app.session.active().map_or_else(|| json!("pixels"), |st| paint_target_of(app, st, false, Some(mask_target), layer.or(st.active_layer)))
}

fn paint_target_for_document_with_mixer_load(app: &PhotocraftApp, st: &photocraft_engine::DocState, mixer_alt_load: bool) -> serde_json::Value {
    paint_target_of(app, st, mixer_alt_load, None, st.active_layer)
}

/// `mask_target`: the Layers panel's mask target a request is about to set, else `None` for the current one. `active`:
/// the layer that is (or the request makes) active; a layer other than the active one has no mask view.
fn paint_target_of(
    app: &PhotocraftApp,
    st: &photocraft_engine::DocState,
    mixer_alt_load: bool,
    mask_target: Option<bool>,
    active: Option<photocraft_doc::LayerId>,
) -> serde_json::Value {
    use photocraft_engine::channel_cmds::ChannelTarget;
    let view = photocraft_engine::mask_view_cmds::current(st).filter(|_| active == st.active_layer);
    let layer = active.and_then(|id| st.doc.layer(id));
    // Setting the mask target ends a filter mask's view.
    let view = view.filter(|v| !(v.filter && mask_target.is_some()));
    // A targeted alpha channel (Channels panel) or Quick Mask mode wins over the layer.
    match st.channel_view.target {
        ChannelTarget::Alpha(i) if i < st.doc.channels.len() => return json!({ "channel": i }),
        ChannelTarget::Composite if st.channel_view.quick_mask_takes_composite(&st.doc) => return json!("quickMask"),
        ChannelTarget::LayerMask => return json!("mask"),
        ChannelTarget::Color(_) => {
            if let Some(view) = view {
                return json!(if view.filter { "filterMask" } else { "mask" });
            }
            // A colour set edits a raster layer's own pixels. The rows stay selected across layer
            // switches, so an adjustment layer's mask and a layer that needs rasterizing first
            // keep the layer's own target below.
            let raster = layer.is_some_and(|l| matches!(l.content, photocraft_doc::LayerContent::Raster(_)));
            // Targeting the mask of a raster layer moves the target off the rows (`target_mask_over_colour_rows`).
            if raster && mask_target == Some(true) && layer.is_some_and(|l| l.mask.is_some()) {
                return json!("mask");
            }
            if raster && let Some(colors) = st.channel_view.color_selection(photocraft_engine::channel_cmds::color_count(&st.doc)) {
                return colors.params();
            }
        }
        _ => {}
    }
    // A smart object's targeted (or shown) filter mask takes the paint (FILE-215-3).
    if mask_target.is_none() && app.filter_mask_targeted_for_document(st) {
        return json!("filterMask");
    }
    let has_mask = layer.is_some_and(|l| l.mask.is_some());
    // Viewing the mask (⌥-click its thumbnail, #196) paints the mask.
    let viewing = view.is_some_and(|v| !v.filter);
    // An adjustment layer usually has no pixels, so paint falls back to its mask (#4298). The Mixer
    // Brush with the content targeted does not: it refuses instead of painting the mask (#17750).
    let adjustment_mask = layer.is_some_and(|l| matches!(l.content, photocraft_doc::LayerContent::Adjustment(_)))
        && (mixer_alt_load
            || !(app.ui.tool == crate::state::Tool::MixerBrush
                && layer.is_some_and(crate::app::mixer_refuses_layer)
                && !mask_target.unwrap_or(app.ui.mask_target)
                && !app.vector_mask_targeted()
                && st.channel_view.target != ChannelTarget::LayerMask
                && view.is_none()));
    let mask = mask_target.unwrap_or(app.ui.mask_target) || viewing || adjustment_mask;
    json!(if mask && has_mask { "mask" } else { "pixels" })
}

/// Colour rows can remain selected behind a viewed mask; restrictions follow what is edited.
/// Several rows stop Move and transforms on any layer, which the engine refuses there too.
pub(crate) fn multiple_color_target(app: &PhotocraftApp) -> bool {
    let Some(st) = app.session.active() else { return false };
    matches!(st.channel_view.target, photocraft_engine::channel_cmds::ChannelTarget::Color(_))
        && photocraft_engine::mask_view_cmds::current(st).is_none()
        && photocraft_engine::color_channels::selected(&app.session).is_some_and(|colors| colors.len() > 1)
}

/// A real Eraser mode change starts a new sequence of Shift-click strokes.
pub(crate) fn set_eraser_mode(app: &mut PhotocraftApp, mode: &str) {
    if app.ui.tool_options.eraser_mode != mode {
        app.ui.tool_options.eraser_mode = mode.into();
        app.last_stroke_end = None;
    }
}

#[cfg(test)]
#[path = "eraser_shift_click_mode_change_tests.rs"]
mod eraser_shift_click_mode_change_tests;

#[cfg(test)]
#[path = "shift_line_tilt_tests.rs"]
mod shift_line_tilt_tests;

#[cfg(test)]
#[path = "eraser_shift_click_history_change_tests.rs"]
mod eraser_shift_click_history_change_tests;

#[cfg(test)]
#[path = "eraser_block_anchor_tests.rs"]
mod eraser_block_anchor_tests;

#[cfg(test)]
#[path = "shift_line_document_switch_tests.rs"]
mod shift_line_document_switch_tests;

#[cfg(test)]
#[path = "eraser_shift_click_undo_tests.rs"]
mod eraser_shift_click_undo_tests;

#[cfg(test)]
#[path = "dodge_shift_click_undo_tests.rs"]
mod dodge_shift_click_undo_tests;

#[cfg(test)]
#[path = "eraser_shift_click_tool_switch_tests.rs"]
mod eraser_shift_click_tool_switch_tests;

#[cfg(test)]
#[path = "brush_shift_click_undo_tests.rs"]
mod brush_shift_click_undo_tests;

#[cfg(test)]
#[path = "eraser_history_build_up_tests.rs"]
mod eraser_history_build_up_tests;

#[cfg(test)]
#[path = "clone_stamp_shift_click_undo_tests.rs"]
mod clone_stamp_shift_click_undo_tests;

#[cfg(test)]
mod live_gradient_tests;

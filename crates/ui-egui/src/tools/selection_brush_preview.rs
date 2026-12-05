//! The Selection Brush's live preview (#20340): while a stroke is dragged, the canvas shows the
//! selection the stroke will commit, the old selection with the stroke so far composited over it
//! (Add or Subtract, the tool's size, hardness and opacity), as a tint on the selected area in place
//! of the marching ants.
//!
//! The coverage and the compositing are the command's own (`selection_brush_cmds::LiveStroke` and
//! `composite_rect`), so release changes nothing the preview showed. Each new segment rewrites only
//! the area its dabs reach, and the canvas display reads back only that area ([`RasterSource::damage`]),
//! so a stroke on a large document costs what the stroke covers, not the canvas. The closed-stroke
//! fill is not previewed: the reference application fills a closed loop's inside with the release.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};

use craft::behavior::PixelSize;
use craft::ui::canvas::{PixelRect, RasterSource};
use craft::ui::primitives::Revision;
use egui::{Color32, ColorImage};
use photocraft_color::PixelFormat;
use photocraft_doc::DocId;
use photocraft_engine::selection_brush_cmds::{LiveStroke, composite_rect};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::PhotocraftApp;
use crate::state::Tool;

/// The tint over the selected area: the reference application's default overlay colour, Magenta
/// (237, 89, 169), at alpha 140/255 times the selection value (measured, #16849).
const TINT: [u8; 3] = [237, 89, 169];
const TINT_ALPHA: f32 = 140.0 / 255.0;

/// How many changes a preview remembers for [`RasterSource::damage`]: a display that lags further
/// behind reads the whole document once.
const LOG_LEN: usize = 16;

/// Keeps each preview's revisions apart from every earlier preview's.
static SERIAL: AtomicU64 = AtomicU64::new(1);

/// One stroke's preview.
pub struct Preview {
    doc: DocId,
    /// The document revision and size the preview was built over: an undo, a canvas resize or a
    /// rotation in the middle of the drag rebuilds it over the new selection.
    revision: u64,
    size: [u32; 2],
    /// The stroke's tip, opacity and mode, as the command will get them.
    params: Params,
    stroke: LiveStroke,
    /// Drag points fed so far.
    fed: usize,
    /// The selection before the stroke (GRAY8), `None` for no selection.
    base: Option<Surface>,
    /// The selection the stroke commits if released now.
    shown: Surface,
    serial: u64,
    step: u64,
    /// The area each step changed, oldest first.
    log: VecDeque<(u64, Rect)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Params {
    size: f32,
    hardness: f32,
    opacity: f32,
    subtract: bool,
}

impl Params {
    /// The values `retouch_ui::selection_brush_stroke` sends to `select.brush`, in the command's units.
    fn of(app: &PhotocraftApp, subtract: bool) -> Self {
        let brush = &app.session.tools.brush;
        // Per cent and back, as the command reads them, so both composite with the same f32 values.
        Params {
            size: brush.size.clamp(1.0, 5000.0),
            hardness: (brush.hardness * 100.0).clamp(0.0, 100.0) / 100.0,
            opacity: (brush.opacity * 100.0).clamp(1.0, 100.0) / 100.0,
            subtract,
        }
    }
}

impl Preview {
    fn new(doc: DocId, revision: u64, size: [u32; 2], selection: Option<&Surface>, params: Params) -> Self {
        let base = selection.map(|s| if s.format() == PixelFormat::GRAY8 { s.clone() } else { s.convert(PixelFormat::GRAY8) });
        let shown = base.clone().unwrap_or_else(|| Surface::new(PixelFormat::GRAY8));
        let canvas = Rect::new(0, 0, size[0] as i32, size[1] as i32);
        Preview {
            doc,
            revision,
            size,
            params,
            stroke: LiveStroke::new(params.size, params.hardness, canvas),
            fed: 0,
            base,
            shown,
            serial: SERIAL.fetch_add(1, Ordering::Relaxed),
            step: 0,
            log: VecDeque::new(),
        }
    }

    /// Feeds the drag points not seen yet and rewrites the selection where they changed it.
    fn feed(&mut self, points: &[[f64; 3]]) {
        let new: Vec<[f64; 2]> = points.get(self.fed..).unwrap_or(&[]).iter().map(|p| [p[0], p[1]]).collect();
        self.fed = points.len();
        if new.is_empty() {
            return;
        }
        let area = self.stroke.push(&new);
        let Params { opacity, subtract, .. } = self.params;
        let mut changed = Rect::EMPTY;
        // Subtracting from no selection leaves none, as the command does.
        if !area.is_empty() && !(subtract && self.base.is_none()) {
            // Rows of at most 256 pixels, so a big tip never needs one large buffer.
            let mut y = area.y0;
            while y < area.y1 {
                let r = Rect::new(area.x0, y, area.x1, (y + 256).min(area.y1));
                y = r.y1;
                let cov = self.stroke.values(r);
                if composite_rect(self.base.as_ref(), &mut self.shown, r, &cov, opacity, subtract) {
                    changed = changed.union(&r);
                }
            }
        }
        if changed.is_empty() {
            return;
        }
        self.step += 1;
        self.log.push_back((self.step, changed));
        if self.log.len() > LOG_LEN {
            self.log.pop_front();
        }
    }

    /// The selection the stroke commits if released now (GRAY8; empty for none).
    pub fn selection(&self) -> &Surface {
        &self.shown
    }

    /// The tint over document `idx`'s canvas, for the canvas's raster display.
    pub fn source(&self) -> TintSource<'_> {
        TintSource { preview: self }
    }

    fn revision_at(&self, step: u64) -> Revision {
        Revision::of(&(self.serial, step, self.size))
    }
}

/// Feeds the Selection Brush stroke's drag `points` (the whole stroke so far) to the preview, which
/// the first call of a stroke makes. `subtract`: Alt was held at the press. A Bitmap document shows no
/// preview, as the command selects nothing there.
pub(crate) fn feed(app: &mut PhotocraftApp, points: &[[f64; 3]], subtract: bool) {
    let Some(st) = app.session.active() else {
        app.selection_brush_preview = None;
        return;
    };
    if st.doc.mode == photocraft_doc::ColorMode::Bitmap {
        app.selection_brush_preview = None;
        return;
    }
    let (doc, revision, size) = (st.doc.id, st.revision, [st.doc.size.width, st.doc.size.height]);
    let params = Params::of(app, subtract);
    let stale = app.selection_brush_preview.as_ref().is_none_or(|p| p.doc != doc || p.revision != revision || p.size != size || p.params != params);
    if stale {
        // A new stroke, or the document changed under it: the whole stroke again over today's selection.
        let selection = app.session.active().and_then(|st| st.doc.selection.as_ref());
        app.selection_brush_preview = Some(Preview::new(doc, revision, size, selection, params));
    }
    if let Some(preview) = app.selection_brush_preview.as_mut() {
        preview.feed(points);
    }
}

/// Drops the preview: the stroke ended (committed, cancelled or replaced by another).
pub(crate) fn clear(app: &mut PhotocraftApp) {
    app.selection_brush_preview = None;
}

/// The preview document `doc` shows now: only while a Selection Brush stroke is being dragged on it.
pub(crate) fn live(app: &PhotocraftApp, doc: DocId) -> Option<&Preview> {
    let stroking = crate::canvas::paint_tool::stroking(app).is_some_and(|s| s.tool == Tool::SelectionBrush);
    let current = app.session.documents().iter().find(|st| st.doc.id == doc).map(|st| (st.revision, [st.doc.size.width, st.doc.size.height]));
    app.selection_brush_preview.as_ref().filter(|p| stroking && p.doc == doc && current == Some((p.revision, p.size)))
}

/// The preview's tint as a raster display reads it.
pub struct TintSource<'a> {
    preview: &'a Preview,
}

impl RasterSource for TintSource<'_> {
    fn size(&self) -> PixelSize {
        PixelSize::new(self.preview.size[0], self.preview.size[1])
    }

    fn revision(&self) -> Revision {
        self.preview.revision_at(self.preview.step)
    }

    fn damage(&self, since: Revision) -> Option<PixelRect> {
        let p = self.preview;
        if since == self.revision() {
            return Some(PixelRect::default());
        }
        // The step `since` showed, if still remembered; the changes after it are what it lacks.
        let first = p.log.front().map_or(p.step, |(s, _)| s - 1);
        let seen = (first..p.step).find(|&s| p.revision_at(s) == since)?;
        let r = p.log.iter().filter(|(s, _)| *s > seen).fold(Rect::EMPTY, |acc, (_, r)| acc.union(r));
        Some(PixelRect::new(r.x0, r.y0, r.x1, r.y1))
    }

    fn read(&self, region: PixelRect, factor: u32, out: &mut ColorImage) {
        let factor = factor.max(1);
        let r = Rect::new(region.x0, region.y0, region.x1, region.y1);
        let px = tint_pixels(&self.preview.shown, r, factor);
        if px.len() == out.pixels.len() {
            out.pixels = px;
        }
    }
}

/// The tint over `r` of the selection `s`, one texel per `factor` pixels each way, premultiplied.
pub(crate) fn tint_pixels(s: &Surface, r: Rect, factor: u32) -> Vec<Color32> {
    crate::canvas::channel_view::mask_px(s, r, factor, tint)
}

/// The tint over a pixel of selection value `v` (0..1), premultiplied.
fn tint(v: f32) -> Color32 {
    let a = v.clamp(0.0, 1.0) * TINT_ALPHA;
    let c = |x: u8| (f32::from(x) * a + 0.5) as u8;
    Color32::from_rgba_premultiplied(c(TINT[0]), c(TINT[1]), c(TINT[2]), (a * 255.0 + 0.5) as u8)
}

#[cfg(test)]
#[path = "../selection_brush_preview_tests.rs"]
mod selection_brush_preview_tests;

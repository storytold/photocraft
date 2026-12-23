//! Whether the Eyedropper would find a colour under a hovering pointer (#28276). The pointer asks on every move, so
//! nothing here runs a command, and a large sample box is not composited for each pixel the pointer crosses.

use photocraft_doc::{DocId, LayerId};
use photocraft_engine::DocState;
use photocraft_engine::sample_cmds::{SampleLayers, sample_color_at, sample_rect_at, sampled_document};
use photocraft_geom::Rect;

use super::PhotocraftApp;

/// Sample boxes up to this many pixels are averaged exactly, as the press does.
const EXACT_PIXELS: f64 = 65_536.0;

/// The longer side of a [`Coverage`] map.
const COVERAGE_SIDE: u32 = 512;

/// The open documents (a closed document's id and revision can come back with another file), document, revision, active
/// layer and sampled layers an answer holds for.
type Key = (u64, DocId, u64, Option<LayerId>, SampleLayers);

/// The last answer, and what the next point in the same document state can reuse.
pub(crate) struct HoverSample {
    key: Key,
    /// The last sample box (which carries the pointer's pixel, the Sample Size and the zoom) and its answer.
    last: Option<(Rect, bool)>,
    /// Built for the first large box that needs it.
    coverage: Option<Coverage>,
}

/// Whether `sampling::eyedropper_color` finds a colour at document point `at`. Exact for a box up to [`EXACT_PIXELS`]; a
/// larger one, zoomed out, is read from a reduced composite, so only paint near the least alpha a sample can have may
/// be judged differently from the press.
pub(super) fn eyedropper_finds_color(app: &mut PhotocraftApp, [x, y]: [f64; 2]) -> bool {
    let options = app.ui.tool_options.eyedropper;
    let zoom = f64::from(app.current_zoom());
    let kept = app.alt_hover_sample.take();
    let (Some(st), Some(source)) = (app.session.active(), SampleLayers::parse(options.source.id())) else { return false };
    let size = options.size.pixels();
    let key = (app.session.documents_generation(), st.doc.id, st.revision, st.active_layer, source);
    let mut kept = kept.filter(|kept| kept.key == key).unwrap_or(HoverSample { key, last: None, coverage: None });
    let found = match (sample_rect_at(x, y, size, Some(zoom), st.doc.bounds()), kept.last) {
        (None, _) => false,
        (Some(rect), Some((last, found))) if last == rect => found,
        (Some(rect), _) => {
            let alpha = |zoom: f64| f64::from(sample_color_at(&st.doc, st.active_layer, x, y, size, Some(zoom), source)[3]);
            let found = if area(rect) <= EXACT_PIXELS {
                alpha(zoom) > 0.0
            } else {
                // Over paint the middle of the box, a sixteenth of its side, settles it without a map.
                let near = (zoom * 16.0).min(1.0);
                let middle = sample_rect_at(x, y, size, Some(near), st.doc.bounds()).map_or(0.0, area);
                reaches_a_level(st, alpha(near) * middle / area(rect))
                    || reaches_a_level(st, kept.coverage.get_or_insert_with(|| Coverage::new(st, source)).mean(rect))
            };
            kept.last = Some((rect, found));
            found
        }
    };
    app.alt_hover_sample = Some(kept);
    found
}

fn area(r: Rect) -> f64 {
    f64::from(r.width()) * f64::from(r.height())
}

/// Whether a mean alpha is still above zero once rounded to the document's depth, as the sample is.
fn reaches_a_level(st: &DocState, alpha: f64) -> bool {
    match st.doc.depth {
        photocraft_color::SampleType::U8 => alpha * 255.0 >= 0.5,
        photocraft_color::SampleType::U16 => alpha * 65_535.0 >= 0.5,
        photocraft_color::SampleType::F32 => alpha > 0.0,
    }
}

/// The alpha of the sampled layers' composite over the whole canvas, reduced.
struct Coverage {
    width: u32,
    height: u32,
    alpha: Vec<f32>,
    canvas: Rect,
}

impl Coverage {
    fn new(st: &DocState, source: SampleLayers) -> Self {
        let canvas = st.doc.bounds();
        let Some(doc) = sampled_document(&st.doc, st.active_layer, source) else { return Self { width: 0, height: 0, alpha: Vec::new(), canvas } };
        let map = photocraft_compose::thumbnail_buffer(&doc, COVERAGE_SIDE);
        Self { width: map.rect.width(), height: map.rect.height(), alpha: map.px.iter().map(|p| p[3]).collect(), canvas }
    }

    /// The mean alpha over `rect`, a part of the canvas: each cell counts by how much of it lies in `rect`.
    fn mean(&self, rect: Rect) -> f64 {
        let cols = overlaps(self.width, (self.canvas.x0, self.canvas.x1), (rect.x0, rect.x1));
        let rows = overlaps(self.height, (self.canvas.y0, self.canvas.y1), (rect.y0, rect.y1));
        let row_sum = |row: usize| -> f64 {
            let line = self.alpha.get(row * self.width as usize..).unwrap_or_default();
            cols.iter().filter_map(|&(col, w)| Some(f64::from(*line.get(col)?) * w)).sum()
        };
        let sum: f64 = rows.iter().map(|&(row, h)| row_sum(row) * h).sum();
        if sum.is_finite() { sum / area(rect).max(1.0) } else { 0.0 }
    }
}

/// The cells of an axis of `cells` equal cells over `canvas` that meet `span`, each with the length they share.
fn overlaps(cells: u32, canvas: (i32, i32), span: (i32, i32)) -> Vec<(usize, f64)> {
    let (start, end) = (f64::from(canvas.0), f64::from(canvas.1));
    let cell = (end - start) / f64::from(cells.max(1));
    let shared = |i: u32| {
        let from = start + f64::from(i) * cell;
        (from + cell).min(f64::from(span.1)) - from.max(f64::from(span.0))
    };
    (0..cells).map(|i| (i as usize, shared(i))).filter(|(_, shared)| *shared > 0.0).collect()
}

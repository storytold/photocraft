//! Whether the Eyedropper would find a colour under a hovering pointer (#28276). The pointer asks on every move, so
//! nothing here runs a command, and a large sample box is not composited for each pixel the pointer crosses.

use std::ops::Range;

use photocraft_compose::proxy;
use photocraft_doc::{DocId, LayerId};
use photocraft_engine::DocState;
use photocraft_engine::sample_cmds::{SampleLayers, sample_color_at, sample_rect_at, sampled_document};
use photocraft_geom::Rect;

use super::PhotocraftApp;

/// Sample boxes up to this many pixels are averaged exactly, as the press does.
const EXACT_PIXELS: f64 = 65_536.0;

/// The most cells along a side of a [`Coverage`] map.
const COVERAGE_SIDE: u32 = 512;

/// The open documents (a closed document's id and revision can come back with another file), document, revision, active
/// layer and sampled layers an answer holds for.
type Key = (u64, DocId, u64, Option<LayerId>, SampleLayers);

/// The last answer, and what the next point in the same document state can reuse.
pub(crate) struct HoverSample {
    key: Key,
    /// The last Sample Size and box (which carries the pointer's pixel and the zoom), and the answer. A Point Sample and an
    /// average can share a box and still differ: only the average is rounded.
    last: Option<(u32, Rect, bool)>,
    /// Built for the first large box that needs it.
    coverage: Option<Coverage>,
}

/// Whether `sampling::eyedropper_color` finds a colour at document point `at`. A box over [`EXACT_PIXELS`], zoomed out, is
/// read from a [`Coverage`] map instead of being composited again for each pixel the pointer crosses.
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
        (Some(rect), Some((last_size, last, found))) if (last_size, last) == (size, rect) => found,
        (Some(rect), _) => {
            let alpha = |zoom: f64| f64::from(sample_color_at(&st.doc, st.active_layer, x, y, size, Some(zoom), source)[3]);
            let found = if area(rect) <= EXACT_PIXELS {
                alpha(zoom) > 0.0
            } else {
                // Over paint the middle of the box settles it without a map: a sixteenth of its side, at most 256 pixels.
                let near = (zoom * 16.0).max(f64::from(size + 1) / 256.0).min(1.0);
                let middle = sample_rect_at(x, y, size, Some(near), st.doc.bounds()).map_or(0.0, area);
                reaches_a_level(st, alpha(near) * middle / area(rect)) || kept.coverage.get_or_insert_with(|| Coverage::new(st, source)).finds(st, source, rect)
            };
            kept.last = Some((size, rect, found));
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

/// The alpha of the sampled layers' composite over the canvas, averaged over square cells of whole pixels. A very large
/// document is reduced from a proxy, as its thumbnails are, which can miss detail finer than half a cell.
struct Coverage {
    canvas: Rect,
    /// The side of a cell in document pixels; the last column and row are cut off at the canvas.
    cell: u32,
    columns: usize,
    alpha: Vec<f32>,
}

impl Coverage {
    fn new(st: &DocState, source: SampleLayers) -> Self {
        let canvas = st.doc.bounds();
        let longest = canvas.width().max(canvas.height()).max(1);
        let Some(doc) = sampled_document(&st.doc, st.active_layer, source) else { return Self { canvas, cell: longest, columns: 1, alpha: Vec::new() } };
        let k = longest.div_ceil(COVERAGE_SIDE * 2);
        let (map, cell) = if doc.size.area() > photocraft_compose::PROXY_THUMBNAIL_PIXELS && proxy::proxy_faithful(&doc) {
            let small = proxy::proxy_document(&doc, k);
            (photocraft_compose::render_reduced_by(&small, small.bounds(), 2), k * 2)
        } else {
            let cell = longest.div_ceil(COVERAGE_SIDE);
            (photocraft_compose::render_reduced_by(&doc, canvas, cell), cell)
        };
        Self { canvas, cell, columns: map.rect.width() as usize, alpha: map.px.iter().map(|p| p[3]).collect() }
    }

    /// Whether the mean alpha over `rect`, a part of the canvas, reaches a level. The cells inside `rect` count as they
    /// are. Of the cells its edge cuts, the map can't tell which part holds the paint: when that matters, the strip they
    /// cover, less than a cell wide, is composited.
    fn finds(&self, st: &DocState, source: SampleLayers, rect: Rect) -> bool {
        let (columns, inner_columns) = self.cells((self.canvas.x0, self.canvas.x1), (rect.x0, rect.x1));
        let (rows, inner_rows) = self.cells((self.canvas.y0, self.canvas.y1), (rect.y0, rect.y1));
        let (mut inside, mut edge) = (0.0, 0.0);
        for row in rows {
            for column in columns.clone() {
                let alpha = self.alpha.get(row * self.columns + column).copied().filter(|a| a.is_finite()).map_or(0.0, f64::from);
                let cell = self.cell_rect(column, row);
                if inner_columns.contains(&column) && inner_rows.contains(&row) {
                    inside += alpha * area(cell);
                } else {
                    edge += (alpha * area(cell)).min(area(cell.intersect(&rect)));
                }
            }
        }
        let reaches = |alpha: f64| reaches_a_level(st, alpha / area(rect).max(1.0));
        if reaches(inside) || !reaches(inside + edge) {
            return reaches(inside);
        }
        let Some(doc) = sampled_document(&st.doc, st.active_layer, source) else { return false };
        let inner = if inner_columns.is_empty() || inner_rows.is_empty() {
            Rect::new(rect.x0, rect.y0, rect.x0, rect.y0)
        } else {
            let (first, last) = (self.cell_rect(inner_columns.start, inner_rows.start), self.cell_rect(inner_columns.end - 1, inner_rows.end - 1));
            Rect::new(first.x0, first.y0, last.x1, last.y1)
        };
        let strips = [
            Rect::new(rect.x0, rect.y0, rect.x1, inner.y0),
            Rect::new(rect.x0, inner.y1, rect.x1, rect.y1),
            Rect::new(rect.x0, inner.y0, inner.x0, inner.y1),
            Rect::new(inner.x1, inner.y0, rect.x1, inner.y1),
        ];
        let paint = |strip: &Rect| -> f64 { photocraft_compose::render(&doc, *strip).px.iter().map(|p| f64::from(p[3])).filter(|a| a.is_finite()).sum() };
        reaches(inside + strips.iter().filter(|strip| !strip.is_empty()).map(paint).sum::<f64>())
    }

    /// The cells of an axis over `canvas` that meet `span`, and those that lie inside it.
    fn cells(&self, canvas: (i32, i32), span: (i32, i32)) -> (Range<usize>, Range<usize>) {
        let cell = self.cell.max(1);
        let (start, end) = (canvas.0.abs_diff(span.0), canvas.0.abs_diff(span.1));
        let touched = (start / cell) as usize..end.div_ceil(cell) as usize;
        // The last cell ends with the canvas.
        let inner_end = if span.1 == canvas.1 { end.div_ceil(cell) } else { end / cell };
        (touched, start.div_ceil(cell) as usize..inner_end as usize)
    }

    fn cell_rect(&self, column: usize, row: usize) -> Rect {
        let at = |start: i32, i: usize| start.saturating_add(i32::try_from(i as u64 * u64::from(self.cell)).unwrap_or(i32::MAX));
        Rect::new(at(self.canvas.x0, column), at(self.canvas.y0, row), at(self.canvas.x0, column + 1), at(self.canvas.y0, row + 1)).intersect(&self.canvas)
    }
}

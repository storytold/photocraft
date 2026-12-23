//! Whether the Eyedropper would find a colour under a hovering pointer (#28276). The pointer asks on every move, so
//! nothing here runs a command, and a large sample box is not composited for each pixel the pointer crosses.

use std::collections::HashMap;
use std::ops::Range;

use photocraft_doc::{DocId, Document, LayerId};
use photocraft_engine::DocState;
use photocraft_engine::sample_cmds::{SampleLayers, sample_color_at, sample_rect_at, sampled_document};
use photocraft_geom::Rect;

use super::PhotocraftApp;

/// Sample boxes up to this many pixels are averaged exactly, as the press does.
const EXACT_PIXELS: f64 = 65_536.0;

/// The side of a [`Coverage`] cell in document pixels.
const CELL: u32 = 16;

/// The side of the tiles [`Coverage`] is composited in, a whole number of cells.
const TILE: u32 = 256;

/// How far a sum of [`Coverage`] cells can be off, as a share of it: their means are rounded to `f32`.
const ROUNDING: f64 = 1e-4;

/// The open documents (a closed document's id and revision can come back with another file), document, revision, active
/// layer and sampled layers an answer holds for.
type Key = (u64, DocId, u64, Option<LayerId>, SampleLayers);

/// The last answer, and what the next point in the same document state can reuse.
pub(crate) struct HoverSample {
    key: Key,
    /// The last Sample Size and box (which carries the pointer's pixel and the zoom), and the answer. A Point Sample and an
    /// average can share a box and still differ: only the average is rounded.
    last: Option<(u32, Rect, bool)>,
    coverage: Coverage,
}

/// Whether `sampling::eyedropper_color` finds a colour at document point `at`. A box over [`EXACT_PIXELS`], zoomed out, is
/// read from the [`Coverage`] map, which composites each part of the document once however far the pointer moves.
pub(super) fn eyedropper_finds_color(app: &mut PhotocraftApp, [x, y]: [f64; 2]) -> bool {
    let options = app.ui.tool_options.eyedropper;
    let zoom = f64::from(app.current_zoom());
    let kept = app.alt_hover_sample.take();
    let (Some(st), Some(source)) = (app.session.active(), SampleLayers::parse(options.source.id())) else { return false };
    let size = options.size.pixels();
    let key = (app.session.documents_generation(), st.doc.id, st.revision, st.active_layer, source);
    let mut kept = kept.filter(|kept| kept.key == key).unwrap_or(HoverSample { key, last: None, coverage: Coverage::new(st.doc.bounds()) });
    let found = match (sample_rect_at(x, y, size, Some(zoom), st.doc.bounds()), kept.last) {
        (None, _) => false,
        (Some(rect), Some((last_size, last, found))) if (last_size, last) == (size, rect) => found,
        (Some(rect), _) => {
            let alpha = |zoom: f64| f64::from(sample_color_at(&st.doc, st.active_layer, x, y, size, Some(zoom), source)[3]);
            let found = if area(rect) <= EXACT_PIXELS {
                alpha(zoom) > 0.0
            } else {
                // Over paint the middle of the box settles it without the map: a sixteenth of its side, at most 256 pixels.
                // Its alpha is rounded already, up by half a level at most.
                let near = (zoom * 16.0).max(f64::from(size + 1) / 256.0).min(1.0);
                let middle = sample_rect_at(x, y, size, Some(near), st.doc.bounds()).map_or(0.0, area);
                reaches_a_level(st, (alpha(near) - half_a_level(st)) * middle / area(rect))
                    || kept.coverage.finds(st, source, rect).unwrap_or_else(|| alpha(zoom) > 0.0)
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

/// Half the smallest alpha the document's depth can store, which is where a sample's mean alpha rounds to zero.
fn half_a_level(st: &DocState) -> f64 {
    match st.doc.depth {
        photocraft_color::SampleType::U8 => 0.5 / 255.0,
        photocraft_color::SampleType::U16 => 0.5 / 65_535.0,
        photocraft_color::SampleType::F32 => 0.0,
    }
}

/// Whether a mean alpha is still above zero once rounded to the document's depth, as the sample is.
fn reaches_a_level(st: &DocState, alpha: f64) -> bool {
    alpha > 0.0 && alpha >= half_a_level(st)
}

/// The mean alpha of the sampled layers' composite in square cells counted from the canvas' corner, composited tile by
/// tile where a sample box needs them. The last cells of a row and column are cut off at the canvas.
struct Coverage {
    canvas: Rect,
    /// By the tile's column and row; the cells row by row.
    tiles: HashMap<(u32, u32), Vec<f32>>,
}

impl Coverage {
    fn new(canvas: Rect) -> Self {
        Self { canvas, tiles: HashMap::new() }
    }

    /// Whether the mean alpha over `rect`, a part of the canvas, reaches a level. The cells inside `rect` count as they
    /// are. Of the cells its edge cuts, the map can't tell which part holds the paint: when that matters, the strips they
    /// cover, less than a cell wide, are composited. `None` when the total is too close to the level for the map.
    fn finds(&mut self, st: &DocState, source: SampleLayers, rect: Rect) -> Option<bool> {
        let Some(doc) = sampled_document(&st.doc, st.active_layer, source) else { return Some(false) };
        let (x0, x1) = (self.canvas.x0.abs_diff(rect.x0), self.canvas.x0.abs_diff(rect.x1));
        let (y0, y1) = (self.canvas.y0.abs_diff(rect.y0), self.canvas.y0.abs_diff(rect.y1));
        let surely = |paint: f64| reaches_a_level(st, paint * (1.0 - ROUNDING) / area(rect).max(1.0));
        let maybe = |paint: f64| reaches_a_level(st, paint * (1.0 + ROUNDING) / area(rect).max(1.0));
        let columns = x0 / TILE..x1.div_ceil(TILE);
        let (mut inside, mut edge) = (0.0, 0.0);
        for row in y0 / TILE..y1.div_ceil(TILE) {
            self.fill_row(&doc, columns.clone(), row);
            for column in columns.clone() {
                let across = self.square(column * TILE, row * TILE, TILE).width().div_ceil(CELL).max(1);
                for (i, alpha) in (0u32..).zip(self.tiles.get(&(column, row)).into_iter().flatten()) {
                    let cell = self.square(column * TILE + i % across * CELL, row * TILE + i / across * CELL, CELL);
                    let (paint, shared) = (f64::from(*alpha) * area(cell), area(cell.intersect(&rect)));
                    if shared == area(cell) { inside += paint } else { edge += paint.min(shared) }
                }
            }
            // Most paint settles it within a row or two of tiles.
            if surely(inside) {
                return Some(true);
            }
        }
        if !maybe(inside + edge) {
            return Some(false);
        }
        // The whole cells inside `rect`, and the strips around them.
        let up = |v: u32| v.div_ceil(CELL) * CELL;
        let down = |v: u32, end: u32| if v == end { v } else { v / CELL * CELL };
        let corner = self.square(up(x0), up(y0), 0);
        let end = self.square(down(x1, self.canvas.width()), down(y1, self.canvas.height()), 0);
        let (left, top) = (corner.x0.min(rect.x1), corner.y0.min(rect.y1));
        let (right, bottom) = (end.x0.max(left), end.y0.max(top));
        let strips = [
            Rect::new(rect.x0, rect.y0, rect.x1, top),
            Rect::new(rect.x0, bottom, rect.x1, rect.y1),
            Rect::new(rect.x0, top, left, bottom),
            Rect::new(right, top, rect.x1, bottom),
        ];
        let paint = |strip: &Rect| -> f64 { photocraft_compose::render(&doc, *strip).px.iter().map(|p| f64::from(p[3])).filter(|a| a.is_finite()).sum() };
        let total = inside + strips.iter().filter(|strip| !strip.is_empty()).map(paint).sum::<f64>();
        (surely(total) == maybe(total)).then(|| surely(total))
    }

    /// Composites the tiles of `columns` in `row` that are not there yet, neighbours together.
    fn fill_row(&mut self, doc: &Document, columns: Range<u32>, row: u32) {
        let mut next = columns.start;
        while next < columns.end {
            let start = next;
            while next < columns.end && !self.tiles.contains_key(&(next, row)) {
                next += 1;
            }
            if start == next {
                next += 1;
                continue;
            }
            let (first, last) = (self.square(start * TILE, row * TILE, TILE), self.square((next - 1) * TILE, row * TILE, TILE));
            let map = photocraft_compose::render_reduced_by(doc, Rect::new(first.x0, first.y0, last.x1, last.y1), CELL);
            for line in map.px.chunks(map.rect.width().max(1) as usize) {
                for (column, cells) in (start..).zip(line.chunks((TILE / CELL) as usize)) {
                    let alpha = cells.iter().map(|p| if p[3].is_finite() { p[3] } else { 0.0 });
                    self.tiles.entry((column, row)).or_default().extend(alpha);
                }
            }
        }
    }

    /// The square of `side` pixels at (`x`, `y`) from the canvas' corner, cut off at the canvas.
    fn square(&self, x: u32, y: u32, side: u32) -> Rect {
        let at = |start: i32, end: i32, offset: u32| start.saturating_add_unsigned(offset).min(end);
        let (across, down) = (|x| at(self.canvas.x0, self.canvas.x1, x), |y| at(self.canvas.y0, self.canvas.y1, y));
        Rect::new(across(x), down(y), across(x.saturating_add(side)), down(y.saturating_add(side)))
    }
}

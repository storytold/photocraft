//! Shape layers painted with a pattern from the document (#15471). The vector crate renders a
//! shape's coverage but cannot reach the document's pattern table, so the pattern is resolved
//! here and sampled as a pattern fill layer samples it.

use std::sync::Arc;

use photocraft_color::PixelFormat;
use photocraft_doc::{Document, Fill, Pattern, ShapeLayer};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use photocraft_vector::{CompiledShape, Paint, PaintSource};

use crate::pattern::{PatternSpace, Placement, Tile};

/// A pattern laid out for one shape.
struct PatternPaint {
    tile: Tile,
    place: Placement,
}

impl std::fmt::Debug for PatternPaint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PatternPaint").field("place", &self.place).finish_non_exhaustive()
    }
}

impl PaintSource for PatternPaint {
    fn at(&self, x: f64, y: f64) -> [f32; 4] {
        self.tile.sample_area(&self.place, x, y)
    }
}

/// The frame a shape's linked pattern starts from: the path's bounds on whole pixels within
/// `canvas`, as a pattern fill layer's vector mask places it (`fill_frame`); the canvas when
/// that is empty.
fn shape_frame(bounds: (f64, f64, f64, f64), canvas: Rect) -> Rect {
    let (x0, y0, x1, y1) = bounds;
    let b = Rect::new(x0.floor() as i32, y0.floor() as i32, x1.ceil() as i32, y1.ceil() as i32).intersect(&canvas);
    if b.is_empty() { canvas } else { b }
}

/// The paint of a pattern `fill` on a shape whose path has the control bounds `bounds`, sampled
/// from `patterns` as it paints in `space`. `None` for other fills, and for a pattern that is
/// missing or not paintable (the shape then draws no paint there, as a pattern fill layer).
pub fn pattern_paint(patterns: &[Pattern], space: PatternSpace, fill: &Fill, bounds: (f64, f64, f64, f64), canvas: Rect) -> Option<Paint> {
    let Fill::Pattern { name, scale, id, angle, link, phase } = fill else { return None };
    let tile = Tile::new_in(photocraft_doc::pattern::find(patterns, id, name)?, space)?;
    let place = Placement::new(shape_frame(bounds, canvas), *link, *phase, *scale, *angle);
    Some(Paint::Source(Arc::new(PatternPaint { tile, place })))
}

/// [`photocraft_vector::render_shape`] for a shape in `doc`, with pattern fills and strokes
/// painted from the document's patterns: the pixels a shape layer's cache holds.
pub fn render_shape(doc: &Document, shape: &ShapeLayer, format: PixelFormat, clip: Rect) -> Surface {
    let (space, canvas) = (PatternSpace::of(doc), doc.bounds());
    photocraft_vector::render_shape_with(shape, format, clip, &|fill, bounds| pattern_paint(&doc.patterns, space, fill, bounds, canvas))
}

/// [`CompiledShape::with_frames`] for a shape in `doc` (gradients laid out in the document's
/// frame), with pattern fills and strokes painted from the document's patterns as
/// [`render_shape`] paints them: for measuring and hit-testing a shape beyond its cache.
pub fn compile_shape(doc: &Document, shape: &ShapeLayer, tol: f64, coverage: Rect) -> CompiledShape {
    let (space, canvas) = (PatternSpace::of(doc), doc.bounds());
    CompiledShape::with_paints(shape, tol, coverage, canvas, &|fill, bounds| pattern_paint(&doc.patterns, space, fill, bounds, canvas))
}

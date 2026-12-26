//! Shape layers painted with a pattern from the document (#15471). The vector crate renders a
//! shape's coverage but cannot reach the document's pattern table, so the pattern is resolved
//! here and sampled as a pattern fill layer samples it.

use std::sync::Arc;

use photocraft_color::PixelFormat;
use photocraft_doc::{Document, Fill, Pattern, ShapeLayer};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use photocraft_vector::{CompiledShape, Paint, PaintSource};

use crate::pattern::{PREPARED_PATTERN_BYTES, PatternSpace, Placement, PreparedPatterns, Tile};

/// A pattern laid out for one shape.
struct PatternPaint {
    tile: Arc<Tile>,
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

/// Whether a crop changes a shape paint's placement after translating the prior canvas by
/// `(dx, dy)`. Shape bounds must come from the post-crop path, matching the renderer's aligned
/// path preparation. This decides whether a clipped cache can retain its paint pixels.
pub fn crop_changes_paint_layout(shape: &ShapeLayer, translated_old_canvas: Rect, new_canvas: Rect, dx: i32, dy: i32) -> bool {
    let moved = dx != 0 || dy != 0;
    let paint_changes = |fill: &Fill| match fill {
        Fill::Gradient { align: false, .. } => translated_old_canvas != new_canvas,
        Fill::Gradient { dither: true, .. } => moved,
        Fill::Pattern { link: false, .. } => moved,
        _ => false,
    };
    let active_stroke = shape.stroke.as_ref().filter(|stroke| stroke.width > 0.0 && stroke.opacity > 0.0);
    let mut fills = shape.fill.iter().chain(active_stroke.map(|stroke| &stroke.paint));
    if fills.clone().any(paint_changes) {
        return true;
    }
    if !fills.any(|fill| matches!(fill, Fill::Pattern { link: true, .. })) {
        return false;
    }
    let path = photocraft_vector::align_edges::aligned_path(shape, photocraft_vector::DEFAULT_TOLERANCE);
    let bounds = path.as_ref().unwrap_or(&shape.path).control_bounds().unwrap_or((0.0, 0.0, 0.0, 0.0));
    let old = shape_frame(bounds, translated_old_canvas);
    let new = shape_frame(bounds, new_canvas);
    (old.x0, old.y0) != (new.x0, new.y0)
}

/// The paint of a pattern `fill` on a shape whose path has the control bounds `bounds`, sampled
/// from `patterns` as it paints in `space`. `None` for other fills, and for a pattern that is
/// missing or not paintable (the shape then draws no paint there, as a pattern fill layer).
pub fn pattern_paint(patterns: &[Pattern], space: PatternSpace, fill: &Fill, bounds: (f64, f64, f64, f64), canvas: Rect) -> Option<Paint> {
    let Fill::Pattern { name, id, .. } = fill else { return None };
    let tile = Tile::new_in(photocraft_doc::pattern::find(patterns, id, name)?, space)?;
    place_pattern(Arc::new(tile), fill, bounds, canvas)
}

/// `tile`, the pattern of the pattern `fill`, laid out for a shape whose path has the control
/// bounds `bounds`. `None` for other fills.
pub(crate) fn place_pattern(tile: Arc<Tile>, fill: &Fill, bounds: (f64, f64, f64, f64), canvas: Rect) -> Option<Paint> {
    let Fill::Pattern { scale, angle, link, phase, .. } = fill else { return None };
    let place = Placement::new(shape_frame(bounds, canvas), *link, *phase, *scale, *angle);
    Some(Paint::Source(Arc::new(PatternPaint { tile, place })))
}

/// [`photocraft_vector::render_shape`] for a shape in `doc`, with pattern fills and strokes
/// painted from the document's patterns: the pixels a shape layer's cache holds.
pub fn render_shape(doc: &Document, shape: &ShapeLayer, format: PixelFormat, clip: Rect) -> Surface {
    let (space, canvas) = (PatternSpace::of(doc), doc.bounds());
    super::par::nested(|| photocraft_vector::render_shape_with(shape, format, clip, &|fill, bounds| pattern_paint(&doc.patterns, space, fill, bounds, canvas)))
}

/// [`CompiledShape::with_frames`] for a shape in `doc` (gradients laid out in the document's
/// frame), with pattern fills and strokes painted from the document's patterns as
/// [`render_shape`] paints them: for measuring and hit-testing a shape beyond its cache.
pub fn compile_shape(doc: &Document, shape: &ShapeLayer, tol: f64, coverage: Rect) -> CompiledShape {
    ShapePaints::new(doc).compile(shape, tol, coverage)
}

/// [`compile_shape`] for many shapes or many parts of one in `doc` (a click over every layer, a
/// marquee probing a shape tile by tile): each pattern is converted once for all of them, as a
/// compositing call converts it once for all its tiles, not once per shape and part.
pub struct ShapePaints<'a> {
    patterns: PreparedPatterns<'a>,
    canvas: Rect,
}

impl<'a> ShapePaints<'a> {
    pub fn new(doc: &'a Document) -> Self {
        Self { patterns: PreparedPatterns::new(&doc.patterns, PREPARED_PATTERN_BYTES).in_doc(doc), canvas: doc.bounds() }
    }

    /// Whether `fill` is a pattern that paints: one `doc` holds and can convert. A missing pattern paints nothing.
    pub fn paints_pattern(&self, fill: &Fill) -> bool {
        matches!(fill, Fill::Pattern { name, id, .. } if self.patterns.get(id, name).is_some())
    }

    /// [`compile_shape`] with the patterns converted so far.
    pub fn compile(&self, shape: &ShapeLayer, tol: f64, coverage: Rect) -> CompiledShape {
        CompiledShape::with_paints(shape, tol, coverage, self.canvas, &|fill, bounds| {
            let Fill::Pattern { name, id, .. } = fill else { return None };
            place_pattern(self.patterns.get(id, name)?, fill, bounds, self.canvas)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_color::{ColorMode, SampleType};
    use photocraft_doc::vector::{Path, ShapeStroke, Subpath};
    use photocraft_geom::Size;

    /// A 40×40 document with a 4×4 two-colour pattern, and a square filled and stroked with it.
    fn patterned() -> (Document, ShapeLayer) {
        let mut doc = Document::new("t", Size::new(40, 40), ColorMode::Rgb, SampleType::U8);
        let mut tile = Surface::new(PixelFormat::RGBA8);
        tile.fill_rect(Rect::new(0, 0, 4, 4), &[0.0, 0.0, 1.0, 1.0]);
        tile.fill_rect(Rect::new(0, 0, 2, 2), &[1.0, 0.0, 0.0, 1.0]);
        let mut pattern = Pattern::new("checks", tile, 4, 4);
        pattern.id = "checks".into();
        doc.patterns.push(pattern);
        let paint = Fill::Pattern { name: "checks".into(), id: "checks".into(), scale: 1.0, angle: 0.0, link: true, phase: (0.0, 0.0) };
        let shape = ShapeLayer {
            path: Path::new(vec![Subpath::polygon(&[(-10.0, 5.0), (30.0, 5.0), (30.0, 25.0), (-10.0, 25.0)])]),
            fill: Some(paint.clone()),
            stroke: Some(ShapeStroke { width: 3.0, paint, ..ShapeStroke::default() }),
            ..ShapeLayer::default()
        };
        (doc, shape)
    }

    /// Review of #25214: the parts of a shape compiled through one [`ShapePaints`] (a marquee's probe tiles, a click
    /// over every layer) share one converted pattern, instead of converting it for each part.
    #[test]
    fn compiled_parts_share_one_converted_pattern() {
        let (doc, shape) = patterned();
        let paints = ShapePaints::new(&doc);
        let parts: Vec<CompiledShape> = [Rect::new(-12, 0, 0, 30), Rect::new(0, 0, 12, 30)].iter().map(|&r| paints.compile(&shape, 0.1, r)).collect();
        let tile = paints.patterns.get("checks", "").expect("a paintable pattern");
        // Held by the prepared table, by this lookup, and by the fill and stroke paint of each part.
        assert_eq!(Arc::strong_count(&tile), 2 + 2 * parts.len(), "each part converted the pattern again");
    }

    /// Shared or not, the pattern paints a part as the shape's cache paints it there.
    #[test]
    fn compiled_parts_paint_as_the_cache_does() {
        let (doc, shape) = patterned();
        let paints = ShapePaints::new(&doc);
        let format = doc.pixel_format();
        let cache = render_shape(&doc, &shape, format, doc.bounds());
        for r in [Rect::new(0, 0, 12, 30), Rect::new(12, 0, 40, 30)] {
            let part = paints.compile(&shape, photocraft_vector::DEFAULT_TOLERANCE, r).render(format, r);
            let (mut a, mut b) = (vec![[0.0f32; 4]; r.width() as usize * r.height() as usize], vec![[0.0f32; 4]; r.width() as usize * r.height() as usize]);
            part.read_rgba_into(r, &mut a);
            cache.read_rgba_into(r, &mut b);
            assert!(a.iter().any(|p| p[3] > 0.0), "the part draws in {r:?}");
            assert_eq!(a, b, "{r:?}");
        }
    }
}

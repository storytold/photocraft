//! Rendering of stroke layers ([`photocraft_doc::StrokeLayer`]): each stroke is the area its round
//! brush tip sweeps along the stroke's points, with the width and opacity interpolated between
//! points, so it is continuous at any spacing and stays sharp at any size. A stroke covers each
//! pixel once (its own overlaps do not build up) and is composited over the strokes beneath it.

use photocraft_color::PixelFormat;
use photocraft_doc::{StrokeLayer, StrokePoint, VectorStroke};
use photocraft_geom::{Rect, TILE_SIZE};
use photocraft_raster::Surface;

/// Whole-pixel bounds of `stroke`, or `None` without points or with a non-finite point.
pub fn stroke_bounds(stroke: &VectorStroke) -> Option<Rect> {
    let (x0, y0, x1, y1) = stroke.bounds()?;
    if !(x0.is_finite() && y0.is_finite() && x1.is_finite() && y1.is_finite()) {
        return None;
    }
    let ix = |v: f32| v.clamp(i32::MIN as f32, i32::MAX as f32) as i32;
    Some(Rect::new(ix(x0.floor()), ix(y0.floor()), ix(x1.ceil()), ix(y1.ceil())))
}

/// Whole-pixel bounds of every stroke of `layer`.
pub fn strokes_bounds(layer: &StrokeLayer) -> Option<Rect> {
    layer.strokes.iter().filter_map(stroke_bounds).reduce(|a, b| a.union(&b))
}

/// Coverage `0..=1` of a round tip of diameter `width` and `hardness` at distance `d` from its
/// centre, anti-aliased over one pixel at the edge.
fn tip_coverage(d: f32, width: f32, hardness: f32) -> f32 {
    let r = width.max(0.0) / 2.0;
    if r <= 0.0 {
        return 0.0;
    }
    // A hard edge: the pixel's share inside the circle, approximated over one pixel.
    let edge = (r - d + 0.5).clamp(0.0, 1.0);
    let h = hardness.clamp(0.0, 1.0);
    if h >= 1.0 {
        return edge;
    }
    // A soft edge fades from `h * r` out to `r` with a smoothstep.
    let inner = h * r;
    if d <= inner {
        return edge;
    }
    let t = ((r - d) / (r - inner)).clamp(0.0, 1.0);
    edge.min(t * t * (3.0 - 2.0 * t))
}

/// Coverage of `stroke` at pixel centre `(x, y)`: the largest coverage of any of its segments.
fn segment_coverage(a: &StrokePoint, b: &StrokePoint, x: f32, y: f32, hardness: f32) -> f32 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 { (((x - a.x) * dx + (y - a.y) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
    let (px, py) = (a.x + dx * t, a.y + dy * t);
    let d = ((x - px).powi(2) + (y - py).powi(2)).sqrt();
    let width = a.width + (b.width - a.width) * t;
    let opacity = a.opacity + (b.opacity - a.opacity) * t;
    tip_coverage(d, width, hardness) * opacity.clamp(0.0, 1.0)
}

/// The segments of `stroke`: consecutive point pairs, or the one point twice for a dot.
fn segments(stroke: &VectorStroke) -> Vec<(&StrokePoint, &StrokePoint)> {
    match stroke.points.as_slice() {
        [one] => vec![(one, one)],
        pts => pts.windows(2).filter_map(|p| Some((p.first()?, p.get(1)?))).collect(),
    }
}

/// Whole-pixel bounds of the area segment `a`–`b` can cover.
fn segment_bounds(a: &StrokePoint, b: &StrokePoint) -> Rect {
    let r = a.width.max(b.width).max(0.0) / 2.0 + 1.0;
    let ix = |v: f32| if v.is_finite() { v.clamp(i32::MIN as f32, i32::MAX as f32) as i32 } else { 0 };
    Rect::new(ix((a.x.min(b.x) - r).floor()), ix((a.y.min(b.y) - r).floor()), ix((a.x.max(b.x) + r).ceil()), ix((a.y.max(b.y) + r).ceil()))
}

/// Straight RGBA of every pixel of `rect` with `layer`'s strokes composited bottom to top.
pub fn render_strokes_rgba(layer: &StrokeLayer, rect: Rect) -> Vec<[f32; 4]> {
    let w = rect.width() as usize;
    let h = rect.height() as usize;
    let mut out = vec![[0.0f32; 4]; w * h];
    let mut cov = vec![0.0f32; w * h];
    for stroke in &layer.strokes {
        let Some(bounds) = stroke_bounds(stroke) else { continue };
        let area = bounds.intersect(&rect);
        if area.is_empty() {
            continue;
        }
        cov.iter_mut().for_each(|c| *c = 0.0);
        for (a, b) in segments(stroke) {
            let seg = segment_bounds(a, b).intersect(&area);
            for py in seg.y0..seg.y1 {
                let row = (py - rect.y0) as usize * w;
                for px in seg.x0..seg.x1 {
                    let c = segment_coverage(a, b, px as f32 + 0.5, py as f32 + 0.5, stroke.hardness);
                    if let Some(slot) = cov.get_mut(row + (px - rect.x0) as usize)
                        && c > *slot
                    {
                        *slot = c;
                    }
                }
            }
        }
        let rgb = stroke.color.to_rgb();
        let alpha = stroke.color.alpha.clamp(0.0, 1.0);
        for (o, c) in out.iter_mut().zip(&cov) {
            let sa = c * alpha;
            if sa <= 0.0 {
                continue;
            }
            let da = o[3];
            let a = sa + da * (1.0 - sa);
            for k in 0..3 {
                o[k] = (rgb[k] * sa + o[k] * da * (1.0 - sa)) / a;
            }
            o[3] = a;
        }
    }
    out
}

/// How far from the origin stroke pixels are kept (px, each way): strokes past it are cut there,
/// so a stroke with far-off points can't make a render allocate without bound.
pub const STROKE_REACH: i32 = 1 << 20;

fn reach() -> Rect {
    Rect::new(-STROKE_REACH, -STROKE_REACH, STROKE_REACH, STROKE_REACH)
}

/// The whole tiles of `area` that a segment of `layer` reaches, in row order.
fn touched_tiles(layer: &StrokeLayer, area: Rect) -> Vec<Rect> {
    let mut tiles = std::collections::BTreeSet::new();
    for stroke in &layer.strokes {
        if stroke_bounds(stroke).is_none() {
            continue;
        }
        for (a, b) in segments(stroke) {
            let seg = segment_bounds(a, b).intersect(&area);
            if seg.is_empty() {
                continue;
            }
            for ty in seg.y0.div_euclid(TILE_SIZE)..=(seg.y1 - 1).div_euclid(TILE_SIZE) {
                for tx in seg.x0.div_euclid(TILE_SIZE)..=(seg.x1 - 1).div_euclid(TILE_SIZE) {
                    tiles.insert((ty, tx));
                }
            }
        }
    }
    tiles
        .into_iter()
        .map(|(ty, tx)| {
            let (x0, y0) = (tx.saturating_mul(TILE_SIZE), ty.saturating_mul(TILE_SIZE));
            Rect::new(x0, y0, x0.saturating_add(TILE_SIZE), y0.saturating_add(TILE_SIZE)).intersect(&area)
        })
        .collect()
}

/// `rect` of `layer` as samples of `format`; `clear` (the format's default pixel) where no stroke
/// covers a pixel.
fn render_piece(layer: &StrokeLayer, format: &PixelFormat, clear: &[f32], rect: Rect) -> Vec<f32> {
    let ch = format.channels();
    let rgba = render_strokes_rgba(layer, rect);
    let mut vals = vec![0.0f32; rgba.len() * ch];
    for (p, o) in rgba.iter().zip(vals.chunks_exact_mut(ch)) {
        if p[3] > 0.0 {
            photocraft_raster::from_rgba_into(format, *p, o);
        } else if clear.len() == ch {
            o.copy_from_slice(clear);
        }
    }
    vals
}

/// Draws every tile of `area` a stroke reaches into `target` (in its format) from all of `layer`'s
/// strokes.
fn draw_tiles(layer: &StrokeLayer, target: &mut Surface, area: Rect) {
    let format = target.format();
    let clear = Surface::new(format).default_pixel();
    let tiles = touched_tiles(layer, area);
    let space = photocraft_color::convert::active_cmyk_space();
    let piece = |r: &Rect| photocraft_color::convert::with_cmyk_space(space.as_ref(), || render_piece(layer, &format, &clear, *r));
    #[cfg(not(target_arch = "wasm32"))]
    let pieces: Vec<Vec<f32>> = {
        use rayon::prelude::*;
        tiles.par_iter().map(piece).collect()
    };
    #[cfg(target_arch = "wasm32")]
    let pieces: Vec<Vec<f32>> = tiles.iter().map(piece).collect();
    for (r, v) in tiles.iter().zip(&pieces) {
        target.write_region(*r, v);
    }
}

/// Renders `layer`'s strokes into a new surface of `format` (with alpha).
pub fn render_strokes(layer: &StrokeLayer, format: PixelFormat) -> Surface {
    let mut s = Surface::new(format);
    if let Some(b) = strokes_bounds(layer) {
        draw_tiles(layer, &mut s, b.intersect(&reach()));
        s.prune();
    }
    s
}

/// Redraws `rect` of `layer.cache` from every stroke, in the cache's own format: pixels there that
/// no stroke covers any more become clear.
pub fn render_strokes_area(layer: &mut StrokeLayer, rect: Rect) {
    let rect = rect.intersect(&reach());
    if rect.is_empty() {
        return;
    }
    let format = layer.cache.format();
    let mut fresh = Surface::new(format);
    draw_tiles(layer, &mut fresh, rect);
    let px = fresh.read_region(rect);
    layer.cache.write_region(rect, &px);
    layer.cache.prune();
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_color::{Color, ColorMode, SampleType};

    fn line(x0: f32, x1: f32, y: f32, width: f32) -> VectorStroke {
        let p = |x| StrokePoint { x, y, width, opacity: 1.0 };
        VectorStroke { points: vec![p(x0), p(x1)], color: Color::BLACK, hardness: 1.0 }
    }

    fn alpha_at(s: &Surface, x: i32, y: i32) -> f32 {
        s.pixel(x, y).last().copied().unwrap_or(0.0)
    }

    #[test]
    fn a_stroke_covers_its_path_and_not_beyond_its_width() {
        let fmt = PixelFormat::new(ColorMode::Rgb, SampleType::U8, true);
        let layer = StrokeLayer { strokes: vec![line(10.0, 50.0, 20.0, 6.0)], ..StrokeLayer::new(fmt) };
        let s = render_strokes(&layer, fmt);
        // On the path, every pixel between the end points is opaque: no gaps between points.
        for x in 10..50 {
            assert!(alpha_at(&s, x, 20) > 0.99, "gap at x={x}");
        }
        assert_eq!(alpha_at(&s, 30, 30), 0.0, "beyond half the width");
        assert_eq!(alpha_at(&s, 60, 20), 0.0, "beyond the end");
    }

    #[test]
    fn per_point_width_tapers_the_stroke() {
        let p = |x, width| StrokePoint { x, y: 32.0, width, opacity: 1.0 };
        let stroke = VectorStroke { points: vec![p(4.0, 2.0), p(60.0, 20.0)], color: Color::BLACK, hardness: 1.0 };
        let fmt = PixelFormat::new(ColorMode::Rgb, SampleType::U8, true);
        let layer = StrokeLayer { strokes: vec![stroke], ..StrokeLayer::new(fmt) };
        let s = render_strokes(&layer, fmt);
        let thickness = |x| (0..64).filter(|y| alpha_at(&s, x, *y) > 0.5).count();
        assert!(thickness(55) > thickness(10), "the wide end is thicker");
    }
}

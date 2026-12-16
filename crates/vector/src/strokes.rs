//! Rendering of stroke layers ([`photocraft_doc::StrokeLayer`]): each stroke is the area its round
//! brush tip sweeps along the stroke's points, with the width and opacity interpolated between
//! points, so it is continuous at any spacing and stays sharp at any size. A stroke covers each
//! pixel once (its own overlaps do not build up) and is composited over the strokes beneath it, in
//! the colour model of the pixels it is drawn into.
//!
//! The work follows the strokes, not their bounding boxes: only the tiles a segment's swept tip can
//! reach are drawn, only a batch of tiles' samples is held at a time, and a partial redraw
//! touches only the tiles it has to.

use std::collections::{BTreeSet, HashMap, HashSet};

use photocraft_color::{Color, PixelFormat};
use photocraft_doc::{StrokeLayer, StrokePoint, VectorStroke};
use photocraft_geom::{Rect, TILE_SIZE};
use photocraft_raster::{Cancelled, Interrupt, Surface};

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

/// Coverage of a point's own dab at pixel centre `(x, y)`.
fn dab_coverage(p: &StrokePoint, x: f32, y: f32, hardness: f32) -> f32 {
    let d = ((x - p.x).powi(2) + (y - p.y).powi(2)).sqrt();
    tip_coverage(d, p.width, hardness) * p.opacity.clamp(0.0, 1.0)
}

/// Coverage of segment `a`–`b` at pixel centre `(x, y)`: the tip swept from `a` to `b`, its
/// radius and opacity changing linearly between theirs; the most any tip along it gives the pixel.
///
/// Each end point's own dab always counts, so a pressure change at one position (a zero-length
/// segment) keeps its wider dab. Between them, the tip that reaches the pixel best is not the one
/// at the pixel's projection onto the centreline when the width changes: for a radius that grows
/// by `dr` over the length `L`, the edge distance `|P - C(t)| - r(t)` is least where the pixel's
/// offset along the segment from `C(t)` is `k h / sqrt(1 - k²)`, with `k = -dr / L` and `h` the
/// pixel's distance from the centreline (when `|k| >= 1` one end's dab holds the other's, so the
/// ends decide). When the opacity changes along the segment, a tip nearer the more opaque end can
/// give more (less coverage, more opacity): from that best-reaching tip towards the more opaque
/// end, coverage only falls and opacity only rises, so the product rises to one peak and falls,
/// and a search along that stretch finds it.
fn segment_coverage(a: &StrokePoint, b: &StrokePoint, x: f32, y: f32, hardness: f32) -> f32 {
    let ends = dab_coverage(a, x, y, hardness).max(dab_coverage(b, x, y, hardness));
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len = (dx * dx + dy * dy).sqrt();
    if !len.is_finite() || len <= 0.0 {
        return ends;
    }
    let (ux, uy) = (dx / len, dy / len);
    let (rx, ry) = (x - a.x, y - a.y);
    // Along the segment from `a`, and the distance from its line.
    let along = rx * ux + ry * uy;
    let h = (rx * uy - ry * ux).abs();
    let k = -(b.width - a.width) / 2.0 / len;
    if !k.is_finite() || k.abs() >= 1.0 {
        return ends;
    }
    let offset = k * h / (1.0 - k * k).sqrt();
    let t = ((along - offset) / len).clamp(0.0, 1.0);
    let (oa, ob) = (a.opacity.clamp(0.0, 1.0), b.opacity.clamp(0.0, 1.0));
    // The tip at `t` along the segment: its coverage of the pixel, and its opacity.
    let tip = |t: f32| {
        let (px, py) = (a.x + dx * t, a.y + dy * t);
        let d = ((x - px).powi(2) + (y - py).powi(2)).sqrt();
        (tip_coverage(d, a.width + (b.width - a.width) * t, hardness), oa + (ob - oa) * t)
    };
    let (cov, op) = tip(t);
    let mut best = ends.max(cov * op);
    let end = if ob > oa { 1.0 } else { 0.0 };
    if oa != ob && cov * oa.max(ob) > best {
        // `s` runs from the best-reaching tip (`s = 0`, which covers the pixel) to the more opaque
        // end; where the product is zero it stays zero to that end, so equal samples move `hi`.
        let at = |s: f32| {
            let (c, o) = tip(t + (end - t) * s);
            c * o
        };
        let (mut lo, mut hi) = (0.0f32, 1.0f32);
        for _ in 0..SEARCH_STEPS {
            let (m1, m2) = (lo + (hi - lo) / 3.0, hi - (hi - lo) / 3.0);
            if at(m1) >= at(m2) {
                hi = m2;
            } else {
                lo = m1;
            }
        }
        best = best.max(at((lo + hi) / 2.0));
    }
    best
}

/// Steps of the search for the most a tip of changing opacity gives a pixel: each keeps two
/// thirds of the stretch, so 18 narrow it to under 0.1 % of the segment.
const SEARCH_STEPS: usize = 18;

/// A segment of a stroke: two consecutive points of one of its parts.
type Segment<'a> = (&'a StrokePoint, &'a StrokePoint);

/// The segments of `stroke`: consecutive point pairs of each of its parts, or a part's one point
/// twice for a dot. A stroke with a non-finite point has none (an empty list): it is not drawn.
fn segments(stroke: &VectorStroke) -> Vec<Segment<'_>> {
    if stroke_bounds(stroke).is_none() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(stroke.points.len());
    for part in stroke.polylines() {
        match part {
            [one] => out.push((one, one)),
            pts => out.extend(pts.windows(2).filter_map(|p| Some((p.first()?, p.get(1)?)))),
        }
    }
    out
}

/// How far past its centreline segment `a`–`b` can cover (px): half its wider dab, plus the
/// one-pixel anti-aliased edge.
fn segment_reach(a: &StrokePoint, b: &StrokePoint) -> f32 {
    a.width.max(b.width).max(0.0) / 2.0 + 1.0
}

/// Whole-pixel bounds of the area segment `a`–`b` can cover.
fn segment_bounds(a: &StrokePoint, b: &StrokePoint) -> Rect {
    let r = segment_reach(a, b);
    let ix = |v: f32| if v.is_finite() { v.clamp(i32::MIN as f32, i32::MAX as f32) as i32 } else { 0 };
    Rect::new(ix((a.x.min(b.x) - r).floor()), ix((a.y.min(b.y) - r).floor()), ix((a.x.max(b.x) + r).ceil()), ix((a.y.max(b.y) + r).ceil()))
}

/// Calls `f` with each tile (as `(ty, tx)`) of `area` that segment `a`–`b` can reach, until `f`
/// returns `false`; returns whether every tile was visited. Per row of tiles, only the columns the
/// segment passes within its reach of that row: a long thin diagonal touches a few tiles per row,
/// not every tile of its bounding box.
fn segment_tiles(a: &StrokePoint, b: &StrokePoint, area: Rect, f: &mut dyn FnMut((i32, i32)) -> bool) -> bool {
    let seg = segment_bounds(a, b).intersect(&area);
    if seg.is_empty() {
        return true;
    }
    let r = f64::from(segment_reach(a, b));
    let (ax, ay) = (f64::from(a.x), f64::from(a.y));
    let (dx, dy) = (f64::from(b.x) - ax, f64::from(b.y) - ay);
    let size = f64::from(TILE_SIZE);
    let (tx0, tx1) = (i64::from(seg.x0.div_euclid(TILE_SIZE)), i64::from((seg.x1 - 1).div_euclid(TILE_SIZE)));
    for ty in seg.y0.div_euclid(TILE_SIZE)..=(seg.y1 - 1).div_euclid(TILE_SIZE) {
        // The part of the segment within `r` of this row, vertically. The swept tip lies inside the
        // segment grown by a square of half-side `r`, so this never misses a covered pixel.
        let (band0, band1) = (f64::from(ty) * size - r, (f64::from(ty) + 1.0) * size + r);
        let (t0, t1) = if dy.abs() < 1e-12 {
            if ay < band0 || ay > band1 {
                continue;
            }
            (0.0, 1.0)
        } else {
            let (u, v) = ((band0 - ay) / dy, (band1 - ay) / dy);
            (u.min(v).max(0.0), u.max(v).min(1.0))
        };
        if t0 > t1 {
            continue;
        }
        let (x0, x1) = (ax + dx * t0, ax + dx * t1);
        let first = (((x0.min(x1) - r) / size).floor() as i64).max(tx0);
        let last = (((x0.max(x1) + r) / size).floor() as i64).min(tx1);
        for tx in first..=last {
            // Within `tx0..=tx1`, which are `i32` tile columns.
            if !f((ty, tx as i32)) {
                return false;
            }
        }
    }
    true
}

/// Every tile (as `(ty, tx)`) of `area` a segment of `strokes` reaches, in row order; `None` once
/// there are more than `max` of them (the walk stops there).
fn touched_tiles(strokes: &[VectorStroke], area: Rect, max: usize) -> Option<BTreeSet<(i32, i32)>> {
    let mut tiles = BTreeSet::new();
    for stroke in strokes {
        for (a, b) in segments(stroke) {
            let within = segment_tiles(a, b, area, &mut |c| {
                tiles.insert(c);
                tiles.len() <= max
            });
            if !within {
                return None;
            }
        }
    }
    Some(tiles)
}

/// How many tiles drawing `strokes` writes (what they cost to draw and to keep), or `None` when
/// that is more than `max`: the count stops at the first tile past it.
pub fn tile_count_within(strokes: &[VectorStroke], max: usize) -> Option<usize> {
    touched_tiles(strokes, reach(), max).map(|t| t.len())
}

/// The part of `area` in tile `(ty, tx)`.
fn tile_rect((ty, tx): (i32, i32), area: Rect) -> Rect {
    let (x0, y0) = (tx.saturating_mul(TILE_SIZE), ty.saturating_mul(TILE_SIZE));
    Rect::new(x0, y0, x0.saturating_add(TILE_SIZE), y0.saturating_add(TILE_SIZE)).intersect(&area)
}

/// The tile (as `(ty, tx)`) that holds the top-left pixel of `r`.
fn tile_of(r: &Rect) -> (i32, i32) {
    (r.y0.div_euclid(TILE_SIZE), r.x0.div_euclid(TILE_SIZE))
}

/// `color` as samples of `format`'s colour channels: its own values when it is already in the
/// format's model (a colour a mode change converted keeps exactly that result), else through sRGB
/// as pixels are written ([`photocraft_raster::from_rgba_into`]).
pub fn native_color(color: &Color, format: &PixelFormat) -> Vec<f32> {
    let nc = format.mode.color_channels();
    if color.mode == format.mode
        && let Some(c) = color.c.get(..nc)
    {
        return c.to_vec();
    }
    let rgb = color.to_rgb();
    let mut px = vec![0.0f32; format.channels().max(4)];
    photocraft_raster::from_rgba_into(format, [rgb[0], rgb[1], rgb[2], 1.0], &mut px);
    px.truncate(nc);
    px
}

/// Raises `cov` (row-major over `rect`) to segment `a`–`b`'s coverage where that is more.
fn segment_cover(a: &StrokePoint, b: &StrokePoint, hardness: f32, rect: Rect, cov: &mut [f32]) {
    let w = rect.width() as usize;
    let seg = segment_bounds(a, b).intersect(&rect);
    for py in seg.y0..seg.y1 {
        let row = (py - rect.y0) as usize * w;
        for px in seg.x0..seg.x1 {
            let c = segment_coverage(a, b, px as f32 + 0.5, py as f32 + 0.5, hardness);
            if let Some(slot) = cov.get_mut(row + (px - rect.x0) as usize)
                && c > *slot
            {
                *slot = c;
            }
        }
    }
}

/// Composites straight `color` (one sample per colour channel) at `coverage × stroke_alpha` over
/// the straight colour `ink` (`color.len()` samples a pixel) and `alpha` drawn so far.
fn composite_over(ink: &mut [f32], alpha: &mut [f32], cov: &[f32], color: &[f32], stroke_alpha: f32) {
    for ((dst, da), c) in ink.chunks_exact_mut(color.len().max(1)).zip(alpha.iter_mut()).zip(cov) {
        let sa = c * stroke_alpha;
        if sa <= 0.0 {
            continue;
        }
        let a = sa + *da * (1.0 - sa);
        for (o, s) in dst.iter_mut().zip(color) {
            *o = (s * sa + *o * *da * (1.0 - sa)) / a;
        }
        *da = a;
    }
}

/// `ink` and `alpha` as samples of `format` (`nc` colour samples a pixel in `ink`); `clear` (the
/// format's default pixel) where nothing covers a pixel.
fn to_samples(ink: &[f32], alpha: &[f32], nc: usize, format: &PixelFormat, clear: &[f32]) -> Vec<f32> {
    let ch = format.channels().max(1);
    let mut vals = vec![0.0f32; alpha.len() * ch];
    for ((o, src), a) in vals.chunks_exact_mut(ch).zip(ink.chunks_exact(nc.max(1))).zip(alpha) {
        if *a <= 0.0 {
            if clear.len() == o.len() {
                o.copy_from_slice(clear);
            }
            continue;
        }
        o.iter_mut().zip(src).for_each(|(o, s)| *o = *s);
        if format.alpha
            && let Some(slot) = o.get_mut(format.mode.color_channels())
        {
            *slot = *a;
        }
    }
    vals
}

/// What drawing a set of tiles needs from the strokes, built once per redraw: each stroke's
/// segments, its colour in the target's model and alpha, and for each tile drawn the segments
/// that reach it (as `(stroke, segment)` indices, in stroke order).
struct Plan<'a> {
    strokes: &'a [VectorStroke],
    segments: Vec<Vec<Segment<'a>>>,
    colors: Vec<(Vec<f32>, f32)>,
    reaching: HashMap<(i32, i32), Vec<(u32, u32)>>,
}

impl<'a> Plan<'a> {
    /// The plan for drawing `tiles` of `strokes` in `format`; `Err` once `ctl` is cancelled. A
    /// stroke, or a segment, whose bounds miss the area of `tiles` is passed over without walking
    /// its tiles, so adding a small stroke to a layer of many costs about one bounds test per
    /// earlier stroke, not the tiles of every earlier segment.
    fn new(strokes: &'a [VectorStroke], format: &PixelFormat, tiles: &[Rect], ctl: &Interrupt) -> Result<Self, Cancelled> {
        let want: HashSet<(i32, i32)> = tiles.iter().map(tile_of).collect();
        let area = tiles.iter().fold(Rect::EMPTY, |a, b| a.union(b)).intersect(&reach());
        let nc = format.mode.color_channels().max(1);
        let mut all = Vec::with_capacity(strokes.len());
        let mut colors = Vec::with_capacity(strokes.len());
        let mut reaching: HashMap<(i32, i32), Vec<(u32, u32)>> = HashMap::new();
        for (si, stroke) in strokes.iter().enumerate() {
            ctl.check()?;
            let segs = if stroke_bounds(stroke).is_some_and(|b| !b.intersect(&area).is_empty()) { segments(stroke) } else { Vec::new() };
            for (ki, (a, b)) in segs.iter().enumerate() {
                segment_tiles(a, b, area, &mut |c| {
                    if want.contains(&c) {
                        // Stroke and segment counts fit `u32`: a stroke's parts index its points as `u32`.
                        reaching.entry(c).or_default().push((si as u32, ki as u32));
                    }
                    true
                });
            }
            all.push(segs);
            let mut color = native_color(&stroke.color, format);
            color.resize(nc, 0.0);
            colors.push((color, stroke.color.alpha.clamp(0.0, 1.0)));
        }
        Ok(Plan { strokes, segments: all, colors, reaching })
    }

    /// `rect` (inside one tile) of the strokes as samples of `format`; `clear` (the format's
    /// default pixel) where no stroke covers a pixel.
    fn piece(&self, format: &PixelFormat, clear: &[f32], rect: Rect) -> Vec<f32> {
        let n = rect.width() as usize * rect.height() as usize;
        let nc = format.mode.color_channels().max(1);
        // Straight colour and alpha of the strokes composited so far, and one stroke's coverage.
        let mut ink = vec![0.0f32; n * nc];
        let mut alpha = vec![0.0f32; n];
        let mut cov = vec![0.0f32; n];
        let list = self.reaching.get(&tile_of(&rect)).map_or(&[][..], Vec::as_slice);
        for run in list.chunk_by(|x, y| x.0 == y.0) {
            let Some(&(si, _)) = run.first() else { continue };
            let si = si as usize;
            let (Some(stroke), Some(segs), Some((color, stroke_alpha))) = (self.strokes.get(si), self.segments.get(si), self.colors.get(si)) else {
                continue;
            };
            cov.iter_mut().for_each(|c| *c = 0.0);
            for (_, ki) in run {
                if let Some((a, b)) = segs.get(*ki as usize) {
                    segment_cover(a, b, stroke.hardness, rect, &mut cov);
                }
            }
            composite_over(&mut ink, &mut alpha, &cov, color, *stroke_alpha);
        }
        to_samples(&ink, &alpha, nc, format, clear)
    }
}

/// How many tiles are drawn at once. Each holds its samples until it is written, so a redraw of a
/// stroke across a large canvas never holds more than this many tiles of floats.
const BATCH: usize = 32;

/// Draws `tiles` (parts of whole tiles) into `target`, in its format, from all of `strokes`,
/// [`BATCH`] tiles at a time. Each tile is drawn from only the segments that reach it. Stops with
/// `Err` when `ctl` is cancelled, between strokes while planning and between batches.
fn draw_tiles(strokes: &[VectorStroke], target: &mut Surface, tiles: &[Rect], ctl: &Interrupt) -> Result<(), Cancelled> {
    if tiles.is_empty() {
        return Ok(());
    }
    let format = target.format();
    let clear = Surface::new(format).default_pixel();
    // Colours are converted here, on the caller's thread, where its CMYK profile is in effect.
    let plan = Plan::new(strokes, &format, tiles, ctl)?;
    let piece = |r: &Rect| plan.piece(&format, &clear, *r);
    for batch in tiles.chunks(BATCH) {
        ctl.check()?;
        #[cfg(not(target_arch = "wasm32"))]
        let pieces: Vec<Vec<f32>> = {
            use rayon::prelude::*;
            batch.par_iter().map(&piece).collect()
        };
        #[cfg(target_arch = "wasm32")]
        let pieces: Vec<Vec<f32>> = batch.iter().map(&piece).collect();
        for (r, v) in batch.iter().zip(&pieces) {
            target.write_region(*r, v);
        }
    }
    Ok(())
}

/// How far from the origin stroke pixels are kept (px, each way): strokes past it are cut there,
/// so a stroke with far-off points can't make a render allocate without bound.
pub const STROKE_REACH: i32 = 1 << 20;

fn reach() -> Rect {
    Rect::new(-STROKE_REACH, -STROKE_REACH, STROKE_REACH, STROKE_REACH)
}

/// Renders `layer`'s strokes into a new surface of `format` (with alpha).
pub fn render_strokes(layer: &StrokeLayer, format: PixelFormat) -> Surface {
    // Never cancelled, so always drawn.
    render_strokes_with(layer, format, &Interrupt::NONE).unwrap_or_else(|_| Surface::new(format))
}

/// [`render_strokes`] that stops with `Err` when `ctl` is cancelled (a cancelled transform).
pub fn render_strokes_with(layer: &StrokeLayer, format: PixelFormat, ctl: &Interrupt) -> Result<Surface, Cancelled> {
    let mut s = Surface::new(format);
    let area = reach();
    let touched = touched_tiles(&layer.strokes, area, usize::MAX).unwrap_or_default();
    let tiles: Vec<Rect> = touched.into_iter().map(|c| tile_rect(c, area)).collect();
    draw_tiles(&layer.strokes, &mut s, &tiles, ctl)?;
    s.prune();
    Ok(s)
}

/// Draws `added`, the strokes just pushed on top of `layer.strokes`, into `layer.cache` (in its own
/// format): only the tiles `added` reaches are drawn again, from every stroke that reaches them,
/// so the work and the pixels written are those the added strokes were priced on.
pub fn render_added_strokes(layer: &mut StrokeLayer, added: &[VectorStroke]) {
    let area = reach();
    let touched = touched_tiles(added, area, usize::MAX).unwrap_or_default();
    let tiles: Vec<Rect> = touched.into_iter().map(|c| tile_rect(c, area)).collect();
    // Never cancelled, so always drawn.
    let _ = draw_tiles(&layer.strokes, &mut layer.cache, &tiles, &Interrupt::NONE);
    layer.cache.prune();
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_color::{ColorMode, SampleType};
    use std::sync::Arc;

    fn rgba8() -> PixelFormat {
        PixelFormat::new(ColorMode::Rgb, SampleType::U8, true)
    }

    fn stroke(points: Vec<StrokePoint>) -> VectorStroke {
        VectorStroke { points: Arc::new(points), color: Color::BLACK, hardness: 1.0, parts: Arc::default() }
    }

    fn line(x0: f32, x1: f32, y: f32, width: f32) -> VectorStroke {
        let p = |x| StrokePoint { x, y, width, opacity: 1.0 };
        stroke(vec![p(x0), p(x1)])
    }

    fn layer_of(strokes: Vec<VectorStroke>, fmt: PixelFormat) -> StrokeLayer {
        StrokeLayer { strokes: Arc::new(strokes), ..StrokeLayer::new(fmt) }
    }

    fn alpha_at(s: &Surface, x: i32, y: i32) -> f32 {
        s.pixel(x, y).last().copied().unwrap_or(0.0)
    }

    #[test]
    fn a_stroke_covers_its_path_and_not_beyond_its_width() {
        let s = render_strokes(&layer_of(vec![line(10.0, 50.0, 20.0, 6.0)], rgba8()), rgba8());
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
        let s = render_strokes(&layer_of(vec![stroke(vec![p(4.0, 2.0), p(60.0, 20.0)])], rgba8()), rgba8());
        let thickness = |x| (0..64).filter(|y| alpha_at(&s, x, *y) > 0.5).count();
        assert!(thickness(55) > thickness(10), "the wide end is thicker");
    }

    /// A pen that presses harder without moving leaves the wider dab, the same pixels as a lone
    /// dab of that width.
    #[test]
    fn a_pressure_change_in_place_keeps_the_wider_dab() {
        let p = |width| StrokePoint { x: 40.0, y: 40.0, width, opacity: 1.0 };
        let got = render_strokes(&layer_of(vec![stroke(vec![p(2.0), p(20.0)])], rgba8()), rgba8());
        let want = render_strokes(&layer_of(vec![stroke(vec![p(20.0)])], rgba8()), rgba8());
        let r = Rect::new(20, 20, 60, 60);
        assert!(alpha_at(&want, 47, 40) > 0.99, "the wide dab reaches 7 px out");
        assert_eq!(got.read_region(r), want.read_region(r), "the in-place stroke is the wide dab");
    }

    /// Along a segment that widens quickly, the stroke's edge is the outline of the swept tip: a
    /// pixel beside the segment that neither end's dab reaches, and that the tip at the pixel's
    /// projection onto the centreline does not reach either, is inside the outline.
    #[test]
    fn a_widening_segment_covers_its_swept_outline() {
        let a = StrokePoint { x: 20.0, y: 40.0, width: 2.0, opacity: 1.0 };
        let b = StrokePoint { x: 60.0, y: 40.0, width: 36.0, opacity: 1.0 };
        let s = render_strokes(&layer_of(vec![stroke(vec![a, b])], rgba8()), rgba8());
        // Pixel centre (45.5, 52.5): 19.1 px from the wide end (radius 18), 12.5 px from the
        // centreline where the projected tip's radius is 11.8; the swept tip at t = 0.78
        // (radius 14.3, 13.8 px away) covers it.
        assert!(alpha_at(&s, 45, 52) > 0.99);
        assert_eq!(alpha_at(&s, 45, 60), 0.0, "and the outline ends where the tips do");
    }

    /// A long thin diagonal stroke is drawn along its whole length, through every tile corner it
    /// crosses, and only in a few tiles per row of its bounding box.
    #[test]
    fn a_long_thin_stroke_is_drawn_along_its_whole_length() {
        let p = |v: f32| StrokePoint { x: v, y: v, width: 8.0, opacity: 1.0 };
        let s = render_strokes(&layer_of(vec![stroke(vec![p(0.0), p(16384.0)])], rgba8()), rgba8());
        for v in (0..16384).step_by(97) {
            assert!(alpha_at(&s, v, v) > 0.99, "drawn at ({v}, {v})");
        }
        for k in 1..64 {
            let c = k * TILE_SIZE;
            assert!(alpha_at(&s, c, c - 1) > 0.5 && alpha_at(&s, c - 1, c) > 0.5, "drawn on both sides of corner {k}");
        }
        assert_eq!(alpha_at(&s, 8000, 100), 0.0, "and nothing far from it");
        // Rows -1 to 64: the end dabs reach one pixel row of tiles past each end.
        let rows = (16384 / TILE_SIZE) as usize + 2;
        assert!(s.tile_count() <= 3 * rows, "{} tiles for {rows} rows, not the {} of the bounding box", s.tile_count(), rows * rows);
    }

    /// Drawing an added stroke draws it, keeps the rest, and gives the same pixels as drawing
    /// every stroke again, also where it crosses an earlier stroke.
    #[test]
    fn drawing_an_added_stroke_matches_a_full_redraw() {
        let mut layer = layer_of(vec![line(0.0, 4000.0, 10.0, 6.0)], rgba8());
        layer.cache = render_strokes(&layer, rgba8());
        let mut added = stroke(vec![StrokePoint { x: 100.0, y: 0.0, width: 6.0, opacity: 0.5 }, StrokePoint { x: 120.0, y: 200.0, width: 6.0, opacity: 0.5 }]);
        added.color = Color::rgba(1.0, 0.0, 0.0, 1.0);
        Arc::make_mut(&mut layer.strokes).push(added.clone());
        render_added_strokes(&mut layer, &[added]);
        assert!(alpha_at(&layer.cache, 110, 100) > 0.45, "the new stroke is drawn");
        assert!(alpha_at(&layer.cache, 3000, 10) > 0.99, "the first stroke is kept");
        let all = Rect::new(0, 0, 4100, 256);
        assert_eq!(layer.cache.read_region(all), render_strokes(&layer, rgba8()).read_region(all), "the same pixels as a full redraw");
    }

    /// Adding a short stroke to a layer that is drawn all over redraws only the tiles the new
    /// stroke reaches, not every tile of the area it spans.
    #[test]
    fn an_added_stroke_redraws_only_the_tiles_it_reaches() {
        let t = TILE_SIZE as f32;
        let mut layer = layer_of(vec![line(0.0, 4.0 * t, 1.5 * t, t)], rgba8());
        layer.cache = render_strokes(&layer, rgba8());
        // A marker in a tile the added stroke does not reach, as a stale pixel would be.
        let marker = Rect::new(3 * TILE_SIZE + 10, TILE_SIZE + 10, 3 * TILE_SIZE + 11, TILE_SIZE + 11);
        layer.cache.write_region(marker, &[0.0, 1.0, 0.0, 1.0]);
        let added = line(10.0, 20.0, 1.5 * t, 4.0);
        Arc::make_mut(&mut layer.strokes).push(added.clone());
        render_added_strokes(&mut layer, &[added]);
        assert_eq!(layer.cache.pixel(marker.x0, marker.y0), vec![0.0, 1.0, 0.0, 1.0], "a tile the stroke does not reach is not drawn again");
    }

    /// Along a segment whose opacity fades out towards its wide end, a pixel the best-reaching tip
    /// covers only at a low opacity is covered by a tip nearer the opaque end at more: here the
    /// tip at t = 0.7 (radius 12, opacity 0.3) covers the pixel whole.
    #[test]
    fn a_fading_segment_covers_at_its_most_opaque_reaching_tip() {
        let a = StrokePoint { x: 0.0, y: 40.0, width: 10.0, opacity: 1.0 };
        let b = StrokePoint { x: 40.0, y: 40.0, width: 30.0, opacity: 0.0 };
        let s = render_strokes(&layer_of(vec![stroke(vec![a, b])], rgba8()), rgba8());
        let got = alpha_at(&s, 30, 50);
        assert!(got >= 0.3 - 1.0 / 255.0, "at least the opacity of a tip that covers it whole: {got}");
        assert!(got < 0.5, "and not that of a tip that doesn't reach it: {got}");
    }

    /// Planning the tiles an added stroke reaches passes over the earlier strokes that can't reach
    /// them, rather than walking every tile of each of their segments, and still draws the ones
    /// that do.
    #[test]
    fn planning_a_few_tiles_passes_over_strokes_that_miss_them() {
        let far: Vec<VectorStroke> = (0..200).map(|i| line(5000.0, 9000.0, 3000.0 + i as f32, 4000.0)).collect();
        let near = line(10.0, 20.0, 10.0, 4.0);
        let strokes: Vec<VectorStroke> = far.into_iter().chain([near]).collect();
        let tile = tile_rect((0, 0), reach());
        let plan = Plan::new(&strokes, &rgba8(), &[tile], &Interrupt::NONE).unwrap_or_else(|_| panic!("never cancelled"));
        let planned: Vec<usize> = plan.segments.iter().map(Vec::len).collect();
        assert!(planned[..200].iter().all(|n| *n == 0), "the far strokes' segments are not walked");
        assert!(planned[200] > 0 && plan.reaching.contains_key(&(0, 0)), "the stroke that reaches the tile is planned");
    }

    /// Counting the tiles of a stroke stops at the limit it is asked about.
    #[test]
    fn counting_tiles_stops_past_the_limit() {
        let wide = line(0.0, 64.0 * TILE_SIZE as f32, 10.0, 6.0);
        let all = tile_count_within(std::slice::from_ref(&wide), usize::MAX).unwrap_or(0);
        assert!(all >= 64, "{all}");
        assert_eq!(tile_count_within(std::slice::from_ref(&wide), all), Some(all));
        assert_eq!(tile_count_within(&[wide], all - 1), None);
    }

    /// A cancelled render stops instead of drawing the rest.
    #[test]
    fn a_cancelled_render_stops() {
        let layer = layer_of(vec![line(0.0, 64.0 * TILE_SIZE as f32, 10.0, 6.0)], rgba8());
        let cancel = || true;
        assert!(render_strokes_with(&layer, rgba8(), &Interrupt::cancel_only(&cancel)).is_err());
    }

    /// A stroke whose colour is in the pixels' own model (a colour a mode change converted) is
    /// drawn with exactly those values, not through sRGB.
    #[test]
    fn a_colour_in_the_pixels_model_is_drawn_exactly() {
        let fmt = PixelFormat::new(ColorMode::Cmyk, SampleType::F32, true);
        let mut cmyk = line(10.0, 50.0, 20.0, 6.0);
        cmyk.color = Color { mode: ColorMode::Cmyk, c: [0.1, 0.2, 0.3, 0.9], alpha: 1.0 };
        let s = render_strokes(&layer_of(vec![cmyk], fmt), fmt);
        assert_eq!(s.pixel(30, 20), vec![0.1, 0.2, 0.3, 0.9, 1.0]);
    }
}
